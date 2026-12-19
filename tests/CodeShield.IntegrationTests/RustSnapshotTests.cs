using System.Text.Json;

namespace CodeShield.IntegrationTests;

public sealed class RustSnapshotTests
{
    private const string Manifest = "[package]\nname='snapshot'\nversion='0.1.0'\nedition='2021'\n";

    [Fact]
    public async Task MissingClippyFailsTheRealHelperHandshakeWithoutInstallingComponents()
    {
        using var repo = new GitFixture();
        using var rustc = System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo("rustc", ["--print", "sysroot"])
        {
            RedirectStandardOutput = true, RedirectStandardError = true,
        })!;
        var sysroot = (await rustc.StandardOutput.ReadToEndAsync()).Trim();
        var error = await rustc.StandardError.ReadToEndAsync();
        await rustc.WaitForExitAsync();
        Assert.True(rustc.ExitCode == 0, error);
        var suffix = OperatingSystem.IsWindows() ? ".exe" : "";
        var cargo = Path.Combine(repo.Root, "cargo" + suffix);
        File.Copy(Path.Combine(sysroot, "bin", "cargo" + suffix), cargo);
        if (!OperatingSystem.IsWindows())
        {
            File.SetUnixFileMode(cargo, UnixFileMode.UserRead | UnixFileMode.UserExecute);
        }

        var start = new System.Diagnostics.ProcessStartInfo(CodeShield.Rust.RustLocation.Discover().Executable!)
        {
            RedirectStandardInput = true, RedirectStandardOutput = true, RedirectStandardError = true,
            WorkingDirectory = repo.Root,
        };
        start.Environment["CODESHIELD_CARGO"] = cargo;
        start.Environment["CARGO_HOME"] = Path.Combine(repo.Root, "empty-cargo-home");
        start.Environment["PATH"] = string.Join(Path.PathSeparator, (Environment.GetEnvironmentVariable("PATH") ?? "")
            .Split(Path.PathSeparator).Where(directory => !File.Exists(Path.Combine(directory, "cargo-clippy" + suffix))));
        using var helper = System.Diagnostics.Process.Start(start)!;
        await helper.StandardInput.WriteLineAsync("""{"protocol":1,"command":"version"}""");
        helper.StandardInput.Close();
        var output = helper.StandardOutput.ReadToEndAsync();
        var errors = helper.StandardError.ReadToEndAsync();
        await helper.WaitForExitAsync();
        Assert.Equal(3, helper.ExitCode);
        Assert.Empty(await output);
        Assert.Contains("clippy", await errors, StringComparison.OrdinalIgnoreCase);
        Assert.False(Directory.Exists(Path.Combine(repo.Root, "empty-cargo-home", "bin")));
    }

    [Fact]
    public async Task IndependentWorkspacesKeepConditionalGraphsAndMainSequenceFactsSeparate()
    {
        using var repo = new GitFixture();
        var types = string.Join('\n', Enumerable.Range(0, 10).Select(i => i < 5 ? $"pub trait T{i} {{}}" : $"pub struct T{i};"));
        var b = "[package]\nname='b'\nversion='0.1.0'\nedition='2021'\n";
        var baseline = repo.Commit(new Dictionary<string, string>
        {
            ["shared/Cargo.toml"] = Manifest,
            ["shared/src/lib.rs"] = types,
            ["a/Cargo.toml"] = "[package]\nname='a'\nversion='0.1.0'\nedition='2021'\n[dependencies]\nsnapshot={path='../shared'}\n",
            ["a/src/lib.rs"] = "pub fn a() {}",
            ["b/Cargo.toml"] = b,
            ["b/src/lib.rs"] = "pub fn b() {}",
            [".quality-architecture.json"] = """{"version":1,"forbiddenDependencies":[{"from":"b/Cargo.toml","to":"shared/Cargo.toml"}]}""",
        });
        repo.Write("shared/src/lib.rs", types.Replace("pub trait T4 {}", "pub struct T4;", StringComparison.Ordinal));
        repo.Write("b/Cargo.toml", b + "[target.'cfg(any())'.dependencies]\nsnapshot={path='../shared'}\n");
        await using var session = await McpSession.StartAsync();
        var result = await session.EvaluateAsync(repo.Root, baseline);
        Assert.True(result.GetProperty("status").GetString() == "complete", result.ToString());
        var findings = result.GetProperty("findings").EnumerateArray().ToList();
        Assert.DoesNotContain(findings, f => f.GetProperty("ruleId").GetString() == "coupling.boundary");
        Assert.Contains(findings, f => f.GetProperty("ruleId").GetString() == "coupling.main-sequence-distance");
        var contexts = result.GetProperty("coverage").EnumerateArray().Select(c => c.GetProperty("contextId").GetString()!.Replace('\\', '/')).ToList();
        Assert.Contains(contexts, c => c.Contains("|a/Cargo.toml|rust:", StringComparison.Ordinal));
        Assert.Contains(contexts, c => c.Contains("|b/Cargo.toml|rust:", StringComparison.Ordinal));
    }

    [Theory]
    [InlineData("clippy::codeshield_unknown_lint")]
    [InlineData("clippy::almost_swapped_typo")]
    public async Task UnknownUnselectedLintDoesNotBlockCompilerCoverage(string lint)
    {
        using var repo = new GitFixture();
        var attributes = $"#![allow({lint})]\n";
        var baseline = repo.Commit(new Dictionary<string, string>
        {
            ["Cargo.toml"] = Manifest,
            ["src/lib.rs"] = attributes + "pub fn f() {}",
        });
        repo.Write("src/lib.rs", attributes + "pub fn changed() {}");
        await using var session = await McpSession.StartAsync();
        var result = await session.EvaluateAsync(repo.Root, baseline);
        Assert.True(result.GetProperty("status").GetString() == "complete", result.ToString());
    }

    [Fact]
    public async Task UnknownSelectedClippyLintFailsCoverageExplicitly()
    {
        using var repo = new GitFixture();
        repo.Write("Cargo.toml", Manifest);
        repo.Write("src/lib.rs", "pub fn f() {}");
        var selection = new CodeShield.Abstractions.CorrectnessSelection(
            [new(CodeShield.Abstractions.Languages.Rust, "clippy::codeshield_unknown_lint", "capability fixture")]);
        var analyzer = new CodeShield.Rust.RustAnalyzer(CodeShield.Rust.RustLocation.Discover(), selection);
        var request = new CodeShield.Abstractions.AnalysisRequest(repo.Root, ["Cargo.toml", "src/lib.rs"], ["src/lib.rs"], [], false)
        {
            SnapshotFiles = ["Cargo.toml", "src/lib.rs"],
            ScratchRoot = Path.Combine(repo.Root, "scratch"),
        };
        var result = await analyzer.AnalyzeAsync(request, CancellationToken.None);
        Assert.Contains(result.Failures.Concat(result.Contexts.SelectMany(c => c.Failures)), r => r.Code == "MISSING_ANALYZER");
    }

    [Fact]
    public async Task InvalidNativeHelperIsReportedAsMissingAnalyzer()
    {
        using var repo = new GitFixture();
        var baseline = repo.Commit(new Dictionary<string, string> { ["Cargo.toml"] = Manifest, ["src/lib.rs"] = "" });
        repo.Write("src/lib.rs", "pub fn changed() {}");
        var helper = Path.Combine(repo.Root, "invalid-helper.exe");
        File.WriteAllText(helper, "not a native executable");
        if (!OperatingSystem.IsWindows())
        {
            File.SetUnixFileMode(helper, UnixFileMode.UserRead | UnixFileMode.UserExecute);
        }

        await using var session = await McpSession.StartAsync(new Dictionary<string, string> { ["CODESHIELD_RUST_WORKER"] = helper });
        var result = await session.EvaluateAsync(repo.Root, baseline);
        Assert.Equal("incomplete", result.GetProperty("status").GetString());
        Assert.Equal(JsonValueKind.Null, result.GetProperty("score").ValueKind);
        Assert.Contains(result.GetProperty("reasons").EnumerateArray(), r => r.GetProperty("code").GetString() == "MISSING_ANALYZER");
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public async Task ExternalPathDependencyCompilesWithoutMutatingEitherCheckout(bool absolutePath)
    {
        using var dependency = new GitFixture();
        dependency.Commit(new Dictionary<string, string>
        {
            ["Cargo.toml"] = "[package]\nname='external'\nversion='0.1.0'\nedition='2021'\n",
            ["src/lib.rs"] = "pub fn value() -> u8 { 1 }",
        });
        using var repo = new GitFixture();
        var path = absolutePath ? dependency.Root : Path.GetRelativePath(repo.Root, dependency.Root);
        var manifest = Manifest + $"[dependencies]\nexternal={{path='{path.Replace('\\', '/')}'}}\n";
        var baseline = repo.Commit(new Dictionary<string, string>
        {
            ["Cargo.toml"] = manifest,
            ["src/lib.rs"] = "pub fn value() -> u8 { external::value() }",
        });
        repo.Write("src/lib.rs", "pub fn value(a:u8,b:u8,c:u8,d:u8,e:u8,f:u8) -> u8 { external::value() }");
        var status = repo.Git("status", "--porcelain");
        await using var session = await McpSession.StartAsync();
        var result = await session.EvaluateAsync(repo.Root, baseline);
        Assert.True(result.GetProperty("status").GetString() == "complete", result.ToString());
        Assert.Contains(result.GetProperty("findings").EnumerateArray(), f => f.GetProperty("ruleId").GetString() == "readability.parameter-count");
        Assert.Equal(status, repo.Git("status", "--porcelain"));
        Assert.Empty(dependency.Git("status", "--porcelain"));
        Assert.Equal(manifest, File.ReadAllText(Path.Combine(repo.Root, "Cargo.toml")));
    }

    [Fact]
    public async Task ConcurrentDeclaredResourceEditInvalidatesTheSnapshot()
    {
        using var repo = new GitFixture();
        var root = repo.Root;
        var baseline = repo.Commit(new Dictionary<string, string>
        {
            ["Cargo.toml"] = Manifest,
            ["src/lib.rs"] = "pub const DATA: &str = include_str!(\"../asset.txt\");",
            ["asset.txt"] = "original",
            ["build.rs"] = $$"""
                fn main() {
                    let root = std::path::Path::new(r#"{{root}}"#);
                    std::fs::write(root.join("started"), "ready").unwrap();
                    while root.join("gate").exists() { std::thread::sleep(std::time::Duration::from_millis(10)); }
                    println!("cargo:rerun-if-changed=asset.txt");
                }
                """,
        });
        repo.Write("src/lib.rs", "pub const DATA: &str = include_str!(\"../asset.txt\");\npub fn revision() {}");
        repo.Write("gate", "wait");
        await using var session = await McpSession.StartAsync();
        var evaluation = session.EvaluateAsync(root, baseline);
        try
        {
            var deadline = DateTime.UtcNow.AddSeconds(60);
            while (!File.Exists(Path.Combine(root, "started")) && !evaluation.IsCompleted && DateTime.UtcNow < deadline)
            {
                await Task.Delay(25);
            }

            Assert.True(File.Exists(Path.Combine(root, "started")), "The real Cargo build script did not start.");
            repo.Write("asset.txt", "changed during compilation");
        }
        finally
        {
            repo.Delete("gate");
        }

        var result = await evaluation;
        Assert.Equal("incomplete", result.GetProperty("status").GetString());
        Assert.Equal(JsonValueKind.Null, result.GetProperty("score").ValueKind);
        Assert.Contains(result.GetProperty("reasons").EnumerateArray(), r => r.GetProperty("code").GetString() == "STALE_SNAPSHOT");
    }

    [Theory]
    [InlineData("CODESHIELD_CARGO")]
    [InlineData("CODESHIELD_RUST_WORKER")]
    public async Task MissingPrerequisitesNeverReturnAParserOnlyScore(string variable)
    {
        using var repo = new GitFixture();
        var baseline = repo.Commit(new Dictionary<string, string> { ["Cargo.toml"] = Manifest, ["src/lib.rs"] = "" });
        repo.Write("src/lib.rs", "pub fn changed() {}");
        await using var session = await McpSession.StartAsync(new Dictionary<string, string> { [variable] = Path.Combine(repo.Root, "missing-tool") });
        var result = await session.EvaluateAsync(repo.Root, baseline);
        Assert.Equal("incomplete", result.GetProperty("status").GetString());
        Assert.Equal(JsonValueKind.Null, result.GetProperty("score").ValueKind);
        Assert.Contains(result.GetProperty("reasons").EnumerateArray(), r => r.GetProperty("code").GetString() == "MISSING_ANALYZER");
    }
}
