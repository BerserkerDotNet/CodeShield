using System.Text.Json;

namespace CodeShield.IntegrationTests;

/// <summary>Runs only when CODESHIELD_INSTALLED_EXE points at an installed executable; skipped otherwise.</summary>
public sealed class InstalledFactAttribute : FactAttribute
{
    public const string Variable = "CODESHIELD_INSTALLED_EXE";

    public InstalledFactAttribute()
    {
        if (string.IsNullOrEmpty(Environment.GetEnvironmentVariable(Variable)))
        {
            Skip = $"Set {Variable} to an installed codeshield executable to run installed-package tests.";
        }
    }
}

/// <summary>The packaged tool, started as `codeshield mcp` from an unrelated directory, must behave like the source build.</summary>
public sealed class InstalledToolTests
{
    private const string Tsconfig = "{\"compilerOptions\":{\"strict\":true,\"noEmit\":true,\"target\":\"ES2022\"},\"include\":[\"**/*.ts\"]}\n";
    private const string Package = "{\"name\":\"fixture\",\"version\":\"1.0.0\",\"private\":true}\n";

    private static Task<McpSession> StartAsync(IReadOnlyDictionary<string, string>? environment = null)
    {
        var unrelated = Path.Combine(Path.GetTempPath(), "cs installed cwd");
        Directory.CreateDirectory(unrelated);
        return McpSession.StartInstalledAsync(Environment.GetEnvironmentVariable(InstalledFactAttribute.Variable)!, unrelated, environment, "mcp");
    }

    [InstalledFact]
    public async Task EvaluatesRustWithTheBundledNativeHelperAndUserClippy()
    {
        using var repo = new GitFixture();
        var baseline = repo.Commit(new Dictionary<string, string>
        {
            ["Cargo.toml"] = "[package]\nname=\"installed\"\nversion=\"0.1.0\"\nedition=\"2021\"\n",
            ["src/lib.rs"] = "pub fn a() {}",
        });
        repo.Write("src/lib.rs", "pub fn b(a:u8,b:u8,c:u8,d:u8,e:u8,f:u8) {}");
        var node = OperatingSystem.IsWindows() ? "node.exe" : "node";
        var directories = (Environment.GetEnvironmentVariable("PATH") ?? "").Split(Path.PathSeparator);
        var retained = directories.Where(directory => !File.Exists(Path.Combine(directory, node))).ToList();
        var tools = Directory.CreateTempSubdirectory("codeshield-node-free-");
        try
        {
            if (!OperatingSystem.IsWindows())
            {
                foreach (var name in new[] { "git", "cargo", "rustc", "cargo-clippy", "clippy-driver", "rustup", "cc", "gcc", "ld", "as" })
                {
                    var executable = directories.Select(directory => Path.Combine(directory, name)).FirstOrDefault(File.Exists);
                    if (executable is not null)
                    {
                        File.CreateSymbolicLink(Path.Combine(tools.FullName, name), executable);
                    }
                }

                retained.Insert(0, tools.FullName);
            }

            var path = string.Join(Path.PathSeparator, retained);
            await using var session = await StartAsync(new Dictionary<string, string>
            {
                ["PATH"] = path,
                ["CODESHIELD_NODE"] = Path.Combine(repo.Root, "no-node-installed"),
            });
            var result = await session.EvaluateAsync(repo.Root, baseline);
            Assert.True(result.GetProperty("status").GetString() == "complete", result.ToString());
            Assert.Contains(result.GetProperty("findings").EnumerateArray(), f => f.GetProperty("ruleId").GetString() == "readability.parameter-count");
            Assert.False(File.Exists(Path.Combine(repo.Root, "Cargo.lock")));
            Assert.False(Directory.Exists(Path.Combine(repo.Root, "target")));
        }
        finally
        {
            tools.Delete(recursive: true);
        }
    }

    [InstalledFact]
    public async Task ExposesTheTwoToolsAndEvaluatesTypeScriptWithThePackagedWorker()
    {
        using var repo = new GitFixture();
        var baseline = repo.Commit(new Dictionary<string, string>
        {
            ["package.json"] = Package,
            ["tsconfig.json"] = Tsconfig,
            ["api.ts"] = "export const revision = 1;\n",
        });
        repo.Write("api.ts", "export function h(a: number, b: number, c: number, d: number, e: number, f: number) { return a + b + c + d + e + f; }\n");

        await using var session = await StartAsync();
        var response = await session.EvaluateAsync(repo.Root, baseline);

        Assert.Equal(["evaluate_quality", "get_rule_details"], await session.ToolNamesAsync());
        Assert.Equal("complete", response.GetProperty("status").GetString());
        Assert.True(response.GetProperty("score").GetInt32() < 100);
        Assert.Contains(response.GetProperty("findings").EnumerateArray(),
            finding => finding.GetProperty("ruleId").GetString() == "readability.parameter-count");
    }

    [InstalledFact]
    public async Task EvaluatesCSharpWithThePackagedAnalyzers()
    {
        using var repo = new GitFixture();
        var baseline = repo.Commit(new Dictionary<string, string>
        {
            ["App.csproj"] = "<Project Sdk=\"Microsoft.NET.Sdk\"><PropertyGroup><TargetFramework>net10.0</TargetFramework><OutputType>Library</OutputType></PropertyGroup></Project>\n",
            ["Api.cs"] = "public static class Api { public static int Revision => 1; }\n",
        });
        repo.Write("Api.cs", "public static class Api { public static int Revision => 2; }\n");

        await using var session = await StartAsync();
        var response = await session.EvaluateAsync(repo.Root, baseline);

        Assert.Equal(JsonValueKind.Number, response.GetProperty("score").ValueKind);
        Assert.NotEqual("error", response.GetProperty("status").GetString());
    }

    /// <summary>The package carries the worker jar; Java and detekt-cli come from the user's machine (PATH or CODESHIELD_DETEKT).</summary>
    [InstalledFact]
    public async Task EvaluatesKotlinWithThePackagedWorkerAndUserDetekt()
    {
        using var repo = new GitFixture();
        var baseline = repo.Commit(new Dictionary<string, string>
        {
            ["build.gradle.kts"] = KotlinFixture.JvmBuild,
            ["src/main/kotlin/app/Api.kt"] = "package app\n\nval revision = 1\n",
        });
        repo.Write("src/main/kotlin/app/Api.kt", "package app\n\nfun h(a: Int, b: Int, c: Int, d: Int, e: Int, f: Int): Int = a + b + c + d + e + f\n");

        await using var session = await StartAsync();
        var response = KotlinFixture.RequireToolchain(await session.EvaluateAsync(repo.Root, baseline));

        Assert.Equal("complete", response.GetProperty("status").GetString());
        Assert.Equal(95, response.GetProperty("score").GetInt32());
        Assert.Contains(response.GetProperty("findings").EnumerateArray(),
            finding => finding.GetProperty("ruleId").GetString() == "readability.parameter-count");
    }
}
