using System.Text.Json;

namespace CodeShield.IntegrationTests;

public sealed class RustRuleBoundaryTests
{
    private const string Manifest = "[package]\nname='boundaries'\nversion='0.1.0'\nedition='2021'\n[lib]\ntest=false\nbench=false\n";

    private static string Function(string body) => $"pub fn f(n:u32) {{\n{body}\n}}\n";

    [Fact]
    public async Task MovingAnEntireWorkspacePreservesStructuralAndGraphContextIdentity()
    {
        using var repo = new GitFixture();
        const string source = "pub fn f(a:u8,b:u8,c:u8,d:u8,e:u8,f:u8) {\n let _v=1;\n}";
        var baseline = repo.Commit(new Dictionary<string, string>
        {
            ["old/Cargo.toml"] = Manifest,
            ["old/src/lib.rs"] = source,
        });
        repo.Git("mv", "old", "moved");
        repo.Write("moved/src/lib.rs", source.Replace("_v=1", "_v=2", StringComparison.Ordinal));
        repo.Stage("moved/src/lib.rs");
        await using var session = await McpSession.StartAsync();
        var result = await session.EvaluateAsync(repo.Root, baseline);
        Assert.True(result.GetProperty("status").GetString() == "complete", result.ToString());
        Assert.Equal("pre_existing", Assert.Single(Findings(result, "readability.parameter-count")).GetProperty("attribution").GetString());
    }

    public static TheoryData<string, string, bool> Cases => new()
    {
        { "complexity.cyclomatic", Function(string.Join('\n', Enumerable.Range(0, 5).Select(i => $"if n == {i} {{}}"))), false },
        { "complexity.cyclomatic", Function(string.Join('\n', Enumerable.Range(0, 6).Select(i => $"if n == {i} {{}}"))), true },
        { "complexity.nesting", Function("if n > 0 { if n > 1 {} }"), false },
        { "complexity.nesting", Function("if n > 0 { if n > 1 { if n > 2 {} } }"), true },
        { "complexity.method-length", Function(string.Join('\n', Enumerable.Range(0, 38).Select(i => $"let _v{i} = {i};"))), false },
        { "complexity.method-length", Function(string.Join('\n', Enumerable.Range(0, 39).Select(i => $"let _v{i} = {i};"))), true },
        { "readability.parameter-count", "pub fn f(a:u8,b:u8,c:u8,d:u8,e:u8) {}", false },
        { "readability.parameter-count", "pub fn f(a:u8,b:u8,c:u8,d:u8,e:u8,f:u8) {}", true },
        { "structure.file-length", string.Join('\n', Enumerable.Range(0, 400).Select(i => $"pub const C{i}:u32 = {i};")), false },
        { "structure.file-length", string.Join('\n', Enumerable.Range(0, 401).Select(i => $"pub const C{i}:u32 = {i};")), true },
    };

    [Theory]
    [MemberData(nameof(Cases))]
    public async Task SharedLimitsTriggerOnlyAboveTheirBoundary(string ruleId, string source, bool triggered)
    {
        using var repo = new GitFixture();
        var baseline = repo.Commit(new Dictionary<string, string> { ["Cargo.toml"] = Manifest, ["src/lib.rs"] = "" });
        repo.Write("src/lib.rs", source);
        await using var session = await McpSession.StartAsync();
        var result = await session.EvaluateAsync(repo.Root, baseline);
        Assert.True(result.GetProperty("status").GetString() == "complete", result.ToString());
        Assert.Equal(triggered, Findings(result, ruleId).Count == 1);
    }

    [Theory]
    [InlineData(3, false)]
    [InlineData(12, true)]
    public async Task ExactTokenDuplicationUsesRustOnlyAndEnforcesBothMinimums(int statements, bool triggered)
    {
        using var repo = new GitFixture();
        var baseline = repo.Commit(new Dictionary<string, string>
        {
            ["Cargo.toml"] = Manifest,
            ["src/lib.rs"] = "pub mod one;\npub mod two;",
            ["src/one.rs"] = "",
            ["src/two.rs"] = "",
        });
        var source = Function(string.Join('\n', Enumerable.Range(0, statements).Select(i => $"let _v{i} = n * {i + 2} + {i};")));
        repo.Write("src/one.rs", source);
        repo.Write("src/two.rs", source);
        await using var session = await McpSession.StartAsync();
        var result = await session.EvaluateAsync(repo.Root, baseline);
        Assert.True(result.GetProperty("status").GetString() == "complete", result.ToString());
        var findings = Findings(result, "structure.duplication");
        Assert.Equal(triggered, findings.Count == 1);
        if (triggered)
        {
            Assert.Equal(2, findings[0].GetProperty("locations").GetArrayLength());
            var details = await session.DetailsAsync(result.GetProperty("evaluationId").GetString()!, "structure.duplication");
            Assert.Contains("one.rs", details.ToString(), StringComparison.Ordinal);
            Assert.Contains("two.rs", details.ToString(), StringComparison.Ordinal);
        }
    }

    [Fact]
    public async Task GitRenamePreservesAttributionAndCascadingPolicyAppliesToRust()
    {
        using var repo = new GitFixture();
        const string source = "pub fn f(a:u8,b:u8,c:u8,d:u8,e:u8,f:u8) {\n let _v = 1;\n}";
        var baseline = repo.Commit(new Dictionary<string, string>
        {
            ["Cargo.toml"] = Manifest,
            ["src/lib.rs"] = "#[path=\"old.rs\"] pub mod api;",
            ["src/old.rs"] = source,
        });
        repo.Git("mv", "src/old.rs", "src/moved.rs");
        repo.Write("src/lib.rs", "#[path=\"moved.rs\"] pub mod api;");
        repo.Write("src/moved.rs", source.Replace("_v = 1", "_v = 2", StringComparison.Ordinal));
        repo.Stage("src/moved.rs");
        await using var session = await McpSession.StartAsync();
        var result = await session.EvaluateAsync(repo.Root, baseline);
        Assert.True(result.GetProperty("status").GetString() == "complete", result.ToString());
        Assert.Equal("pre_existing", Assert.Single(Findings(result, "readability.parameter-count")).GetProperty("attribution").GetString());

        repo.Write(".codeshield.json", """{"version":1,"rules":{"readability.parameter-count":{"limit":6,"reason":"legacy signatures"}}}""");
        var relaxed = await session.EvaluateAsync(repo.Root, baseline);
        Assert.Equal(100, relaxed.GetProperty("score").GetInt32());
        repo.Write("src/.codeshield.json", """{"version":1,"exclude":true,"reason":"vendored code"}""");
        repo.Write("src/moved.rs", source.Replace("f:u8)", "f:u8,g:u8)", StringComparison.Ordinal));
        var excluded = await session.EvaluateAsync(repo.Root, baseline);
        Assert.Equal(100, excluded.GetProperty("score").GetInt32());
        Assert.NotEmpty(excluded.GetProperty("configuration").GetProperty("excludedFindings").EnumerateArray());
    }

    private static List<JsonElement> Findings(JsonElement result, string ruleId) =>
        [.. result.GetProperty("findings").EnumerateArray().Where(f => f.GetProperty("ruleId").GetString() == ruleId)];
}
