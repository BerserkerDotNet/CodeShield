namespace CodeShield.IntegrationTests;

public sealed class LanguageIsolationTests
{
    [Fact]
    public async Task RustAndTypeScriptShareScoringWithoutSharingPrerequisites()
    {
        using var repo = new GitFixture();
        var baseline = repo.Commit(new Dictionary<string, string>
        {
            ["Cargo.toml"] = "[package]\nname='mixed'\nversion='0.1.0'\nedition='2021'\n",
            ["src/lib.rs"] = "",
            ["package.json"] = "{\"name\":\"mixed\",\"version\":\"1.0.0\",\"private\":true}",
            ["tsconfig.json"] = "{\"compilerOptions\":{\"strict\":true,\"noEmit\":true},\"include\":[\"*.ts\"]}",
            ["api.ts"] = "",
        });
        repo.Write("src/lib.rs", "pub fn f(a:u8,b:u8,c:u8,d:u8,e:u8,f:u8) {}");
        repo.Write("api.ts", "export function f(a:number,b:number,c:number,d:number,e:number,f:number) { return a; }");
        await using (var session = await McpSession.StartAsync())
        {
            var result = await session.EvaluateAsync(repo.Root, baseline);
            Assert.True(result.GetProperty("status").GetString() == "complete", result.ToString());
            Assert.Equal(85, result.GetProperty("score").GetInt32());
        }

        await using var missing = await McpSession.StartAsync(new Dictionary<string, string> { ["CODESHIELD_CARGO"] = Path.Combine(repo.Root, "no-cargo") });
        var incomplete = await missing.EvaluateAsync(repo.Root, baseline);
        Assert.Equal("incomplete", incomplete.GetProperty("status").GetString());
        Assert.Contains(incomplete.GetProperty("findings").EnumerateArray(),
            f => f.GetProperty("locations").EnumerateArray().Any(l => l.GetProperty("file").GetString() == "api.ts"));
    }
}
