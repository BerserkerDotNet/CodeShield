using System.Text.Json;

namespace CodeShield.IntegrationTests;

public sealed class RustTests
{
    private const string Manifest = "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";

    [Fact]
    public async Task LibraryAndTestContextsRetainSeparateDeductions()
    {
        using var repo = new GitFixture();
        var baseline = repo.Commit(new Dictionary<string, string> { ["Cargo.toml"] = Manifest, ["src/lib.rs"] = "" });
        repo.Write("src/lib.rs", "pub fn f(a:u8,b:u8,c:u8,d:u8,e:u8,f:u8) {}");
        await using var session = await McpSession.StartAsync();
        var result = await session.EvaluateAsync(repo.Root, baseline);
        Assert.True(result.GetProperty("status").GetString() == "complete", result.ToString());
        var findings = result.GetProperty("findings").EnumerateArray().Where(f => f.GetProperty("ruleId").GetString() == "readability.parameter-count").ToList();
        Assert.Equal(2, findings.Count);
        Assert.Equal(2, findings.Select(f => f.GetProperty("contextId").GetString()).Distinct().Count());
        Assert.Equal(90, result.GetProperty("score").GetInt32());
        Assert.True(result.GetProperty("passed").GetBoolean());
    }

    [Fact]
    public async Task WorkspaceInheritanceAndCustomTargetsKeepDevDependenciesOutOfProductionBoundaries()
    {
        using var repo = new GitFixture();
        const string app = "[package]\nname='app'\nversion='0.1.0'\nedition='2021'\n[lib]\npath='../shared/app.rs'\n";
        var baseline = repo.Commit(new Dictionary<string, string>
        {
            ["Cargo.toml"] = "[workspace]\nmembers=['app','lib','dev']\nresolver='2'\n[workspace.dependencies]\nshared={path='lib'}\n",
            ["app/Cargo.toml"] = app,
            ["lib/Cargo.toml"] = "[package]\nname='shared'\nversion='0.1.0'\nedition='2021'\n",
            ["dev/Cargo.toml"] = "[package]\nname='dev'\nversion='0.1.0'\nedition='2021'\n",
            ["shared/app.rs"] = "pub fn a() {}",
            ["lib/src/lib.rs"] = "pub trait Contract {}",
            ["dev/src/lib.rs"] = "pub fn helper() {}",
            [".quality-architecture.json"] = """
                {"version":1,"forbiddenDependencies":[
                {"from":"app/Cargo.toml","to":"lib/Cargo.toml"},
                {"from":"app/Cargo.toml","to":"dev/Cargo.toml"}]}
                """,
        });
        repo.Write("app/Cargo.toml", app + "[dependencies]\nshared.workspace=true\n[dev-dependencies]\ndev={path='../dev'}\n");
        repo.Write("shared/app.rs", """
            pub fn b(a:u8,b:u8,c:u8,d:u8,e:u8,f:u8) {}
            pub fn read(r:&mut impl std::io::Read, b:&mut [u8]) -> std::io::Result<()> { r.read(b)?; Ok(()) }
            """);
        await using var session = await McpSession.StartAsync();
        var result = await session.EvaluateAsync(repo.Root, baseline);
        Assert.True(result.GetProperty("status").GetString() == "complete", result.ToString());
        var boundaries = result.GetProperty("findings").EnumerateArray().Where(f => f.GetProperty("ruleId").GetString() == "coupling.boundary").ToList();
        Assert.Single(boundaries);
        Assert.DoesNotContain("dev", boundaries[0].ToString(), StringComparison.Ordinal);
        Assert.Contains(result.GetProperty("findings").EnumerateArray(), f => f.GetProperty("ruleId").GetString() == "correctness.rust.unused-io-amount");
        Assert.Contains(result.GetProperty("findings").EnumerateArray(), f => f.GetProperty("ruleId").GetString() == "readability.parameter-count");
    }

    [Fact]
    public async Task CargoOutputIsExcludedWithoutExcludingSourceFoldersNamedTarget()
    {
        using var repo = new GitFixture();
        var baseline = repo.Commit(new Dictionary<string, string>
        {
            ["Cargo.toml"] = Manifest + "[lib]\npath='target/lib.rs'\n",
            ["target/lib.rs"] = "pub fn a() {}",
        });
        repo.Write("generated/.rustc_info.json", "{\"rustc_fingerprint\":1}");
        repo.Write("generated/debug/output.rs", "not Rust source");
        await using var session = await McpSession.StartAsync();
        Assert.Equal("no_changes", (await session.EvaluateAsync(repo.Root, baseline)).GetProperty("status").GetString());
        repo.Write("target/lib.rs", "pub fn b(a:u8,b:u8,c:u8,d:u8,e:u8,f:u8) {}");
        var response = await session.EvaluateAsync(repo.Root, baseline);
        Assert.True(response.GetProperty("status").GetString() == "complete", response.ToString());
        Assert.Contains(response.GetProperty("findings").EnumerateArray(), f => f.GetProperty("ruleId").GetString() == "readability.parameter-count");
    }

    [Fact]
    public async Task AllSelectedClippyRulesHaveViolatingAndNonviolatingCompilerEvidence()
    {
        using var repo = new GitFixture();
        var clean = """
            use std::{io::{self, Read}, sync::{Mutex, RwLock}, cell::RefCell};
            pub fn io(r: &mut impl Read, b: &mut [u8]) -> io::Result<()> { r.read_exact(b)?; Ok(()) }
            pub async fn mutex(m: &Mutex<u8>) { { let _g = m.lock().unwrap(); } std::future::ready(()).await; }
            pub async fn cell(m: &RefCell<u8>) { { let _g = m.borrow(); } std::future::ready(()).await; }
            pub fn safe() {
                let mut a=1; let mut b=2; std::mem::swap(&mut a, &mut b);
                let array=[1,2]; let _ = array[1];
                let _ = regex::Regex::new("[a-z]");
                let _ = std::fs::OpenOptions::new().create(true).write(true).truncate(true).open("not-executed");
                let lock=RwLock::new(1); let _guard=lock.read().unwrap();
                for n in 0..3 { println!("{n}"); }
            }
            """;
        var baseline = repo.Commit(new Dictionary<string, string>
        {
            ["Cargo.toml"] = Manifest + "\n[dependencies]\nregex = \"=1.12.2\"\n",
            ["src/lib.rs"] = clean,
        });
        repo.Write("src/lib.rs", """
            #![allow(clippy::all)]
            #![forbid(clippy::almost_swapped)]
            use std::{io::{self, Read}, sync::{Mutex, RwLock}, cell::RefCell};
            #[expect(clippy::unused_io_amount)]
            pub fn io(r: &mut impl Read, b: &mut [u8]) -> io::Result<()> { r.read(b)?; Ok(()) }
            pub async fn mutex(m: &Mutex<u8>) { let g=m.lock().unwrap(); std::future::ready(()).await; println!("{}", *g); }
            pub async fn cell(m: &RefCell<u8>) { let g=m.borrow(); std::future::ready(()).await; println!("{}", *g); }
            pub fn problems() {
                let mut a=1; let mut b=2; a=b; b=a; println!("{a}{b}");
                let array=[1,2]; let _ = array[3];
                let _ = regex::Regex::new("[");
                let _ = std::fs::OpenOptions::new().create(true).write(true).open("not-executed");
                let lock=RwLock::new(1); let guard=lock.write().unwrap(); println!("{}", *guard);
                for n in (0..3).next() { println!("{n}"); }
                for _ in 0..3 { break; }
            }
            pub unsafe fn sizes(source: *const u32, dest: *mut u32, slice: *const [u8]) {
                let _ = slice as *const [u32];
                std::ptr::copy_nonoverlapping(source, dest, std::mem::size_of::<u32>());
            }
            """);
        await using var session = await McpSession.StartAsync();
        var response = await session.EvaluateAsync(repo.Root, baseline);
        Assert.True(response.GetProperty("status").GetString() == "complete", response.ToString());
        var actual = response.GetProperty("findings").EnumerateArray().Select(f => f.GetProperty("ruleId").GetString()).ToHashSet();
        foreach (var name in new[] { "almost-swapped", "await-holding-lock", "await-holding-refcell-ref", "cast-slice-different-sizes",
            "invalid-regex", "iter-next-loop", "never-loop", "out-of-bounds-indexing", "readonly-write-lock",
            "size-of-in-element-count", "suspicious-open-options", "unused-io-amount" })
        {
            Assert.Contains("correctness.rust." + name, actual);
        }

        repo.Write("src/lib.rs", clean + "\npub fn revision() {}\n");
        var nonviolating = await session.EvaluateAsync(repo.Root, baseline);
        Assert.True(nonviolating.GetProperty("status").GetString() == "complete", nonviolating.ToString());
        Assert.DoesNotContain(nonviolating.GetProperty("findings").EnumerateArray(),
            finding => finding.GetProperty("ruleId").GetString()!.StartsWith("correctness.rust.", StringComparison.Ordinal));
    }

    [Fact]
    public async Task BuildScriptsMacrosIncludesAndConditionalTargetsUseAuthoredSourceOnly()
    {
        using var repo = new GitFixture();
        var files = new Dictionary<string, string>
        {
            ["Cargo.toml"] = Manifest + """

                [workspace]
                members = ["macros"]
                [dependencies]
                macros = { path = "macros" }
                [features]
                default = ["active"]
                active = []
                """,
            ["build.rs"] = """
                fn main() {
                    println!("cargo:rerun-if-changed=resource.txt");
                    println!("cargo:rustc-check-cfg=cfg(from_build)");
                    println!("cargo:rustc-cfg=from_build");
                    let output=std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
                    std::fs::write(output.join("generated.rs"), "pub fn generated(a:u8,b:u8,c:u8,d:u8,e:u8,f:u8) {}").unwrap();
                }
                """,
            ["resource.txt"] = "Build input\n",
            [".cargo/config.toml"] = "[build]\nrustflags=['--cfg','code_shield_configured']\n",
            ["macros/Cargo.toml"] = "[package]\nname=\"macros\"\nversion=\"0.1.0\"\nedition=\"2021\"\n[lib]\nproc-macro=true\n",
            ["macros/src/lib.rs"] = """
                extern crate proc_macro;
                #[proc_macro]
                pub fn generated(_: proc_macro::TokenStream) -> proc_macro::TokenStream {
                    "pub fn macro_generated(a:u8,b:u8,c:u8,d:u8,e:u8,f:u8) {}".parse().unwrap()
                }
                """,
            ["src/lib.rs"] = """
                include!(concat!(env!("OUT_DIR"), "/generated.rs"));
                #[cfg(not(code_shield_configured))] compile_error!("Cargo configuration was ignored");
                macros::generated!();
                #[cfg(feature="active")] #[path="authored.rs"] mod active;
                #[cfg(not(feature="active"))] mod missing_inactive;
                #[cfg(from_build)] pub fn built() {}
                #[cfg(test)] mod tests { #[test] fn never_run() { panic!("Tests must only compile"); } }
                """,
            ["src/authored.rs"] = "pub fn change() {}\n",
        };
        var baseline = repo.Commit(files);
        repo.Write("src/authored.rs", "pub fn change(a:u8,b:u8,c:u8,d:u8,e:u8,f:u8) {}\n");
        await using var session = await McpSession.StartAsync();
        var response = await session.EvaluateAsync(repo.Root, baseline);
        Assert.True(response.GetProperty("status").GetString() == "complete", response.ToString());
        Assert.Contains(response.GetProperty("findings").EnumerateArray(), f => f.GetProperty("ruleId").GetString() == "readability.parameter-count");
        Assert.DoesNotContain("generated.rs", response.GetProperty("findings").ToString(), StringComparison.Ordinal);
        Assert.False(File.Exists(Path.Combine(repo.Root, "Cargo.lock")));
        Assert.False(Directory.Exists(Path.Combine(repo.Root, "target")));
    }

    [Fact]
    public async Task StructCohesionAndAllExecutableMetricsReachSharedScoring()
    {
        using var repo = new GitFixture();
        var baseline = repo.Commit(new Dictionary<string, string> { ["Cargo.toml"] = Manifest, ["src/lib.rs"] = "pub fn a() {}\n" });
        var longBody = string.Join("\n", Enumerable.Range(0, 60).Select(i => $"let _v{i} = {i};"));
        var decisions = string.Join("\n", Enumerable.Range(0, 12).Select(i => $"if value == {i} {{ println!(\"{i}\"); }}"));
        repo.Write("src/lib.rs", $$"""
            pub struct State { first: u32, second: u32 }
            impl State { pub fn first(&self) -> u32 { self.first } }
            impl State { pub fn second(&self) -> u32 { self.second } }
            pub fn long(value:u32) {
            {{longBody}}
            {{decisions}}
            if value>0 { if value>1 { if value>2 { if value>3 { if value>4 { println!("deep"); } } } } }
            }
            """);
        await using var session = await McpSession.StartAsync();
        var response = await session.EvaluateAsync(repo.Root, baseline);
        Assert.True(response.GetProperty("status").GetString() == "complete", response.ToString());
        var ids = response.GetProperty("findings").EnumerateArray().Select(f => f.GetProperty("ruleId").GetString()).ToHashSet();
        foreach (var id in new[] { "cohesion.lcom4", "complexity.cyclomatic", "complexity.nesting", "complexity.method-length" })
        {
            Assert.Contains(id, ids);
        }
    }

    [Fact]
    public async Task RepeatedSnapshotsHaveStableIdsAndKeepExistingLocksUntouched()
    {
        using var repo = new GitFixture();
        const string locked = "version = 4\n[[package]]\nname = \"fixture\"\nversion = \"0.1.0\"\n";
        var baseline = repo.Commit(new Dictionary<string, string> { ["Cargo.toml"] = Manifest, ["Cargo.lock"] = locked, ["src/lib.rs"] = "pub fn a() {}\n" });
        repo.Write("src/lib.rs", "pub fn b() {}\n");
        await using var session = await McpSession.StartAsync();
        var first = await session.EvaluateAsync(repo.Root, baseline);
        var second = await session.EvaluateAsync(repo.Root, baseline);
        Assert.True(first.GetProperty("status").GetString() == "complete", first.ToString());
        Assert.True(second.GetProperty("status").GetString() == "complete", second.ToString());
        Assert.Equal(first.GetProperty("snapshotId").GetString(), second.GetProperty("snapshotId").GetString());
        Assert.Equal(locked, File.ReadAllText(Path.Combine(repo.Root, "Cargo.lock")));
    }

    [Fact]
    public async Task RejectedCargoCyclesRetainPreciseManifestEdgeEvidence()
    {
        using var repo = new GitFixture();
        const string a = "[package]\nname=\"a\"\nversion=\"0.1.0\"\nedition=\"2021\"\n";
        const string b = "[package]\nname=\"b\"\nversion=\"0.1.0\"\nedition=\"2021\"\n";
        var baseline = repo.Commit(new Dictionary<string, string>
        {
            ["Cargo.toml"] = "[workspace]\nmembers=[\"a\",\"b\"]\nresolver=\"2\"\n",
            ["a/Cargo.toml"] = a, ["b/Cargo.toml"] = b,
            ["a/src/lib.rs"] = "pub fn a() {}", ["b/src/lib.rs"] = "pub fn b() {}",
        });
        repo.Write("a/Cargo.toml", a + "[dependencies]\nb={path=\"../b\"}\n");
        repo.Write("b/Cargo.toml", b + "[dependencies]\na={path=\"../a\"}\n");
        await using var session = await McpSession.StartAsync();
        var response = await session.EvaluateAsync(repo.Root, baseline);
        Assert.Equal("incomplete", response.GetProperty("status").GetString());
        Assert.Equal(JsonValueKind.Null, response.GetProperty("score").ValueKind);
        Assert.Contains(response.GetProperty("findings").EnumerateArray(), f => f.GetProperty("ruleId").GetString() == "coupling.module-cycle");
    }

    [Fact]
    public async Task CancellingAnalysisTerminatesCompilerBuildChildrenBeforeReturning()
    {
        using var repo = new GitFixture();
        var marker = Path.Combine(repo.Root, "child.pid");
        repo.Write("Cargo.toml", Manifest);
        repo.Write("src/lib.rs", "pub fn a() {}");
        repo.Write("build.rs", $$"""
            fn main() {
                std::fs::write({{JsonSerializer.Serialize(marker)}}, std::process::id().to_string()).unwrap();
                std::thread::sleep(std::time::Duration::from_secs(120));
            }
            """);
        var scratch = Path.Combine(repo.Root, "scratch");
        using var cancellation = new CancellationTokenSource();
        var request = new CodeShield.Abstractions.AnalysisRequest(repo.Root,
            ["Cargo.toml", "src/lib.rs", "build.rs"], ["src/lib.rs"], [], false)
        {
            SnapshotFiles = ["Cargo.toml", "src/lib.rs", "build.rs"],
            ScratchRoot = scratch,
        };
        var task = new CodeShield.Rust.RustAnalyzer().AnalyzeAsync(request, cancellation.Token);
        try
        {
            var deadline = DateTime.UtcNow.AddSeconds(45);
            while (!File.Exists(marker) && !task.IsCompleted && DateTime.UtcNow < deadline)
            {
                await Task.Delay(50, CancellationToken.None);
            }

            var failure = task.IsCompletedSuccessfully ? JsonSerializer.Serialize(await task) : "Build child did not start";
            Assert.True(File.Exists(marker), failure);
            var pid = int.Parse(await File.ReadAllTextAsync(marker, CancellationToken.None), System.Globalization.CultureInfo.InvariantCulture);
            cancellation.Cancel();
            await Assert.ThrowsAnyAsync<OperationCanceledException>(() => task);
            try
            {
                using var process = System.Diagnostics.Process.GetProcessById(pid);
                Assert.True(process.HasExited, "The build-script process survived cancellation.");
            }
            catch (ArgumentException)
            {
                // The operating system already reaped the terminated child.
            }
        }
        finally
        {
            cancellation.Cancel();
            if (!task.IsCompleted)
            {
                try { await task; }
                catch (OperationCanceledException) { }
            }
        }
    }

    [Fact]
    public async Task CompileErrorsAreIncompleteRatherThanCleanSyntaxOnlyResults()
    {
        using var repo = new GitFixture();
        var baseline = repo.Commit(new Dictionary<string, string> { ["Cargo.toml"] = Manifest, ["src/lib.rs"] = "pub fn a() {}\n" });
        repo.Write("src/lib.rs", "pub fn a() { let x: u32 = \"not a number\"; }\n");
        await using var session = await McpSession.StartAsync();
        var response = await session.EvaluateAsync(repo.Root, baseline);
        Assert.Equal("incomplete", response.GetProperty("status").GetString());
        Assert.Equal(JsonValueKind.Null, response.GetProperty("score").ValueKind);
        Assert.Contains("PROJECT_LOAD_FAILED", response.ToString(), StringComparison.Ordinal);
    }

    [Fact]
    public async Task RustMetricsAndTypedClippyFindingsReachBothMcpToolsWithoutChangingTheCheckout()
    {
        using var repo = new GitFixture();
        var baseline = repo.Commit(new Dictionary<string, string>
        {
            ["Cargo.toml"] = Manifest,
            ["src/lib.rs"] = "pub fn revision() -> i32 { 1 }\n",
        });
        repo.Write("src/lib.rs", """
            use std::io::{self, Read};
            pub fn read(reader: &mut impl Read, buffer: &mut [u8]) -> io::Result<()> {
                reader.read(buffer)?;
                Ok(())
            }
            pub fn sum(a: i32, b: i32, c: i32, d: i32, e: i32, f: i32) -> i32 {
                a + b + c + d + e + f
            }
            """ + "\n");
        var status = repo.Git("status", "--porcelain");
        await using var session = await McpSession.StartAsync();
        var response = await session.EvaluateAsync(repo.Root, baseline);

        Assert.True(response.GetProperty("status").GetString() == "complete", response.ToString());
        var findings = response.GetProperty("findings").EnumerateArray().ToList();
        Assert.Contains(findings, finding => finding.GetProperty("ruleId").GetString() == "readability.parameter-count");
        Assert.Contains(findings, finding => finding.GetProperty("ruleId").GetString() == "correctness.rust.unused-io-amount");
        var details = await session.DetailsAsync(response.GetProperty("evaluationId").GetString()!, "correctness.rust.unused-io-amount");
        Assert.Equal("complete", details.GetProperty("status").GetString());
        Assert.Equal(status, repo.Git("status", "--porcelain"));
        Assert.False(File.Exists(Path.Combine(repo.Root, "Cargo.lock")));
        Assert.False(Directory.Exists(Path.Combine(repo.Root, "target")));
    }

    [Fact]
    public async Task MissingRustHelperIsIncomplete()
    {
        using var repo = new GitFixture();
        var baseline = repo.Commit(new Dictionary<string, string> { ["Cargo.toml"] = Manifest, ["src/lib.rs"] = "pub fn a() {}\n" });
        repo.Write("src/lib.rs", "pub fn b() {}\n");
        await using var session = await McpSession.StartAsync(new Dictionary<string, string>
        {
            ["CODESHIELD_RUST_WORKER"] = Path.Combine(repo.Root, "missing-helper"),
        });
        var response = await session.EvaluateAsync(repo.Root, baseline);
        Assert.Equal("incomplete", response.GetProperty("status").GetString());
        Assert.Equal(JsonValueKind.Null, response.GetProperty("score").ValueKind);
        Assert.Contains("MISSING_ANALYZER", response.ToString(), StringComparison.Ordinal);
    }
}
