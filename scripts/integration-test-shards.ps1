# Discover integration cases and assign whole xUnit classes to stable, disjoint CI shards.
[CmdletBinding()]
param(
    [Parameter(Mandatory)]
    [ValidateSet('Run', 'Verify')]
    [string] $Mode,
    [ValidateRange(1, 20)]
    [int] $ShardCount = 3,
    [ValidateRange(0, 19)]
    [int] $ShardIndex = 0,
    [string] $RunnerOs,
    [string[]] $ExpectedOs = @(),
    [Parameter(Mandatory)]
    [string] $ResultsDirectory
)

$ErrorActionPreference = 'Stop'
$project = 'tests/CodeShield.IntegrationTests'

function Get-TestInventory([switch] $Build) {
    $arguments = @('test', $project, '-c', 'Release', '--list-tests', '--verbosity', 'quiet')
    if (-not $Build) { $arguments += '--no-build' }
    $output = @(& dotnet @arguments 2>&1 | ForEach-Object { "$_" })
    if ($LASTEXITCODE -ne 0) { throw 'Failed to discover integration tests.' }

    $cases = [Collections.Generic.List[object]]::new()
    foreach ($line in $output) {
        if ($line -match '^\s+(?<name>CodeShield\.IntegrationTests\.(?<class>[A-Za-z_][A-Za-z0-9_]*)\.[^\s(]+)') {
            $cases.Add([pscustomobject]@{ Name = $Matches.name; Class = $Matches.class })
        }
    }

    if ($cases.Count -eq 0) { throw 'Test discovery returned no CodeShield integration test cases.' }
    $classCounts = @{}
    foreach ($case in $cases) { $classCounts[$case.Class] = 1 + [int]$classCounts[$case.Class] }
    [pscustomobject]@{
        Cases = @($cases)
        ClassCounts = $classCounts
        TestCount = $cases.Count
    }
}

function Get-ShardPlan([hashtable] $ClassCounts, [int] $Count) {
    # Historical per-case timings keep expensive classes apart; new classes use a conservative 15-second estimate.
    $secondsPerCase = @{
        AcceptanceTests = 22.5; AttributionTests = 25.1; CSharpCorrectnessRuleTests = 22.8
        CommandLineTests = 0.2; ConfigurationRemovalTests = 26.4; ConfigurationSchemaTests = 0.2
        ConfigurationTests = 9.5; ContextGraphTests = 25.2; ErrorOutcomeTests = 11.5
        EvidenceContractTests = 10.5; ExternalInputTests = 34.7; GraphAndCorrectnessTests = 20.0
        IndexOnlyRemovalTests = 13.5; InstalledToolTests = 0.2; KotlinCorrectnessRuleTests = 14.0
        KotlinModuleGraphTests = 14.6; KotlinOutcomeTests = 13.1; KotlinRuleBoundaryTests = 13.1
        PluginManifestTests = 0.1; ReleaseContractTests = 0.8; RestoredDependencyTests = 21.5
        RuleBoundaryTests = 14.2; SchemaConformanceTests = 11.6; ScopeTests = 19.9
        SourceKindTests = 28.6; TypeScriptCorrectnessRuleTests = 23.4; UnreadableInputTests = 28.8
    }

    $workloads = @($ClassCounts.Keys | ForEach-Object {
        $rate = if ($secondsPerCase.ContainsKey($_)) { $secondsPerCase[$_] } else { 15.0 }
        [pscustomobject]@{ Class = $_; Weight = $rate * [int]$ClassCounts[$_] }
    } | Sort-Object -Property @{ Expression = 'Weight'; Descending = $true }, @{ Expression = 'Class'; Ascending = $true })
    $loads = [double[]]::new($Count)
    $plan = @{}
    foreach ($workload in $workloads) {
        $target = 0
        for ($index = 1; $index -lt $Count; $index++) {
            if ($loads[$index] -lt $loads[$target]) { $target = $index }
        }
        $plan[$workload.Class] = $target
        $loads[$target] += [double]$workload.Weight
    }
    $plan
}

function Get-TrxTotal([string] $Path) {
    [xml] $trx = Get-Content -LiteralPath $Path -Raw
    $counters = $trx.GetElementsByTagName('Counters') | Select-Object -First 1
    if ($null -eq $counters -or -not $counters.HasAttribute('total')) {
        throw "TRX file has no test counters: $Path"
    }
    [int]$counters.GetAttribute('total')
}

if ($Mode -eq 'Run') {
    if ([string]::IsNullOrWhiteSpace($RunnerOs)) { throw '-RunnerOs is required in Run mode.' }
    if ($ShardIndex -ge $ShardCount) { throw 'ShardIndex must be less than ShardCount.' }

    $inventory = Get-TestInventory
    $plan = Get-ShardPlan $inventory.ClassCounts $ShardCount
    $classes = @($plan.Keys | Where-Object { $plan[$_] -eq $ShardIndex } | Sort-Object)
    if ($classes.Count -eq 0) { throw "Shard $ShardIndex received no test classes; adjust ShardCount." }

    $expectedTests = 0
    foreach ($class in $classes) { $expectedTests += [int]$inventory.ClassCounts[$class] }
    $filter = [string]::Join('|', @($classes | ForEach-Object { "FullyQualifiedName~CodeShield.IntegrationTests.$_." }))
    New-Item -ItemType Directory -Path $ResultsDirectory -Force | Out-Null

    $manifestPath = Join-Path $ResultsDirectory 'IntegrationShard.json'
    $manifest = [pscustomobject]@{
        RunnerOs = $RunnerOs
        ShardIndex = $ShardIndex
        ShardCount = $ShardCount
        TestCount = $expectedTests
        Classes = $classes
    }
    [IO.File]::WriteAllText($manifestPath, ($manifest | ConvertTo-Json -Depth 4), [Text.UTF8Encoding]::new($false))

    & dotnet test $project -c Release --no-build --filter $filter `
        --logger 'trx;LogFileName=IntegrationShard.trx' --results-directory $ResultsDirectory --verbosity quiet
    if ($LASTEXITCODE -ne 0) { throw "Integration test shard $ShardIndex failed." }

    $trxPath = Join-Path $ResultsDirectory 'IntegrationShard.trx'
    $actualTests = Get-TrxTotal $trxPath
    if ($actualTests -ne $expectedTests) {
        throw "Shard $ShardIndex discovered $expectedTests cases but TRX reports $actualTests."
    }
    Write-Host "Shard $ShardIndex/$ShardCount on $RunnerOs passed $actualTests test cases across $($classes.Count) classes."
    exit 0
}

if ($ExpectedOs.Count -eq 0) { throw '-ExpectedOs is required in Verify mode.' }
$inventory = Get-TestInventory -Build
$plan = Get-ShardPlan $inventory.ClassCounts $ShardCount
$manifestFiles = @(Get-ChildItem -LiteralPath $ResultsDirectory -Filter 'IntegrationShard.json' -Recurse -File)
$manifests = @($manifestFiles | ForEach-Object {
    [pscustomobject]@{
        Path = $_.DirectoryName
        Data = (Get-Content -LiteralPath $_.FullName -Raw | ConvertFrom-Json)
    }
})

foreach ($os in $ExpectedOs) {
    $runnerManifests = @($manifests | Where-Object { $_.Data.RunnerOs -eq $os })
    if ($runnerManifests.Count -ne $ShardCount) {
        throw "$os uploaded $($runnerManifests.Count) shard manifests; expected $ShardCount."
    }

    $indices = @($runnerManifests | ForEach-Object { [int]$_.Data.ShardIndex } | Sort-Object)
    if ([string]::Join(',', $indices) -ne [string]::Join(',', (0..($ShardCount - 1)))) {
        throw "$os is missing one or more shard indices."
    }

    $seenClasses = @{}
    $totalTests = 0
    foreach ($entry in $runnerManifests) {
        $data = $entry.Data
        if ([int]$data.ShardCount -ne $ShardCount) { throw "$os shard $($data.ShardIndex) used an unexpected shard count." }

        foreach ($class in $data.Classes) {
            if ($seenClasses.ContainsKey($class)) { throw "$os ran class $class in more than one shard." }
            if (-not $inventory.ClassCounts.ContainsKey($class)) { throw "$os reported unknown test class $class." }
            if ($plan[$class] -ne [int]$data.ShardIndex) { throw "$os assigned class $class to the wrong shard." }
            $seenClasses[$class] = $true
        }

        $expectedShardTests = 0
        foreach ($class in $data.Classes) { $expectedShardTests += [int]$inventory.ClassCounts[$class] }
        if ($expectedShardTests -ne [int]$data.TestCount) { throw "$os shard $($data.ShardIndex) has an invalid manifest test count." }
        $trxPath = Join-Path $entry.Path 'IntegrationShard.trx'
        if (-not (Test-Path -LiteralPath $trxPath)) { throw "$os shard $($data.ShardIndex) did not upload its TRX results." }
        $actualShardTests = Get-TrxTotal $trxPath
        if ($actualShardTests -ne $expectedShardTests) { throw "$os shard $($data.ShardIndex) reports $actualShardTests tests; expected $expectedShardTests." }
        $totalTests += $actualShardTests
    }

    $missingClasses = @($inventory.ClassCounts.Keys | Where-Object { -not $seenClasses.ContainsKey($_) })
    if ($missingClasses.Count -gt 0) { throw "$os did not run classes: $([string]::Join(', ', $missingClasses))." }
    if ($totalTests -ne $inventory.TestCount) {
        throw "$os ran $totalTests test cases across its shards; discovery found $($inventory.TestCount)."
    }
    Write-Host "${os}: all $totalTests discovered test cases ran exactly once across $ShardCount shards."
}

$unexpectedOs = @($manifests | ForEach-Object { $_.Data.RunnerOs } | Sort-Object -Unique | Where-Object { $_ -notin $ExpectedOs })
if ($unexpectedOs.Count -gt 0) { throw "Unexpected OS shard artifacts: $([string]::Join(', ', $unexpectedOs))." }
