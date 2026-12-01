# CodeShield

A deterministic code-quality evaluator for AI coding agents, exposed as a local MCP server (stdio). It scores Git changes against a baseline commit. C# uses Roslyn, TypeScript a bundled Node worker, and Kotlin a bundled JVM worker with your detekt-cli. Rust uses a bundled native CodeShield helper and your Cargo/rustc/Clippy toolchain. No LLM is involved. The full contract is in [`docs/specification.md`](docs/specification.md).

Tools: `evaluate_quality` (contract version `"1"`, pass threshold 90) and `get_rule_details` (details are held in memory only, so they expire when the server restarts).

## Quickstart

1. **Install the tool.** It needs the .NET 10 SDK and Git. TypeScript also needs Node.js 22.13+ (22.x line) or 24+. Kotlin also needs Java 17+ and detekt-cli 1.23.x (see [Requirements](#requirements)). `CodeShield.Tool` is **not yet published** to NuGet, so install it from a local pack for now:

   ```powershell
   dotnet pack src/CodeShield.Mcp -c Release -o artifacts/feed -p:RustWorkerPayloadMode=HostOnly
   dotnet tool install --global CodeShield.Tool.HostOnly --add-source artifacts/feed
   codeshield doctor
   ```

   This explicitly named development package contains the local host helper. The universal release package remains `CodeShield.Tool`; CI aggregates all six native helpers before packing it. Once published, install that with `dotnet tool install --global CodeShield.Tool`.

2. **Install the plugin** in your agent. The plugin registers the MCP server and adds the `quality-check` skill; your own MCP and instruction files are never edited.

   | Client | How |
   | --- | --- |
   | GitHub Copilot app | Open **Customize**, add the plugin marketplace `BerserkerDotNet/CodeShield`, and install `codeshield` (not verified in the GUI here) |
   | GitHub Copilot CLI | `copilot plugin marketplace add BerserkerDotNet/CodeShield` then `copilot plugin install codeshield@codeshield` |
   | Claude Code | `claude plugin marketplace add BerserkerDotNet/CodeShield` then `claude plugin install codeshield@codeshield` |
   | VS Code | **Chat: Open Customizations**, then install the plugin from this repository (marketplace or source). Not verified against a running VS Code here |

3. **Ask your agent:** "Check my changes with CodeShield."

Update or remove with the client's own commands (`copilot plugin update|uninstall codeshield`, `claude plugin update|uninstall codeshield@codeshield`) and `dotnet tool update|uninstall --global CodeShield.Tool`.

Run `codeshield doctor` first when something is off. It checks:

- the packaged analyzers;
- the TypeScript worker and its locked dependencies;
- Git and the Node.js version;
- Java, detekt-cli and the Kotlin worker;
- the native Rust helper, its protocol/parser/architecture, and installed Rust/Cargo/Clippy.

A missing runtime only affects its own language: without Node.js only TypeScript is `incomplete`, and without Java or detekt-cli only Kotlin is. C# analysis never restores packages: run `dotnet restore` in the analysed repository first, otherwise affected checks are `incomplete`.

## Requirements

To run the host:

- .NET runtime 10 and Git on `PATH`.
- For TypeScript analysis: Node.js 22.13+ (22.x line) or 24+. The ESLint engine ranges exclude 22.0-22.12 and 23.
- For Kotlin analysis: Java 17+ and detekt-cli 1.23.x.
- For Rust analysis: Rust/Cargo 1.85+ with matching Clippy and the project's targets, linkers and native build prerequisites. No Node.js or Java is needed for Rust.

To build from source: .NET SDK 10.0.100 or newer in the 10.0 feature bands (`global.json` uses `rollForward: latestFeature`), npm, a JDK 17+, and Rust 1.100.1 with Clippy (the pinned native-helper producer toolchain).

For full C# evaluation you also need the project's SDK, reference/targeting packs and restored NuGet packages. C# evaluation never restores or builds; missing pieces make affected checks `incomplete`. Rust compilation is described below.

### Kotlin prerequisites

CodeShield does not bundle detekt or the Kotlin compiler. The Kotlin worker runs on your Java and loads the Kotlin parser and correctness rules from your detekt-cli. Responses that analyzed Kotlin report the exact detekt, Kotlin and Java versions in `analyzerVersions`.

- **Java 17+** (JDK or JRE) is found through `CODESHIELD_JAVA` (the `java` executable), then `JAVA_HOME`, then `java` on `PATH`.
- **detekt-cli 1.23.x.** Every 1.23 release is accepted; CI tests 1.23.0 and 1.23.8. Other lines such as 1.22 and 2.x are rejected.
  - Install it with `brew install detekt` or `scoop install detekt`, or unpack `detekt-cli-1.23.x.zip` from the [detekt releases](https://github.com/detekt/detekt/releases).
  - CodeShield finds it through `CODESHIELD_DETEKT` (a `detekt-cli-1.23.x-all.jar` or an installation directory), then a `detekt-cli` or `detekt` launcher on `PATH`.
- **Analysis is static.** Gradle builds are read, never run: no Gradle, daemon, plugin or build logic executes, and nothing is downloaded. Your `detekt.yml` and Gradle `detekt { }` settings do not affect the score.
- **Worker location.** `CODESHIELD_KOTLIN_WORKER` overrides the location of the bundled worker jar.

### Rust prerequisites and execution

CodeShield bundles **only its native helper**, not rustc, Cargo, Clippy, rustup or project dependencies. Install the project's toolchain yourself, including Clippy (`rustup component add clippy`). Evaluation does not install toolchains or components.

Rust runs compiler-backed `cargo clippy` with default features, the configured target platform and all target kinds (libraries, binaries, tests, examples and benches). Tests and applications are compiled, not executed. Cargo may download dependencies, and **build scripts and procedural macros execute with your permissions**. Analyze only repositories you would trust to build; temporary copies are not a security sandbox.

Current and baseline compile in separate temporary copies containing admitted assets as well as source. Locks are preserved where possible, resolved only in the copies when necessary, and frozen between discovery passes. Compiler output stays outside the checkout. Physical inputs and stable derived fingerprints detect drift; an incomplete build never becomes a clean parser-only result. Structural metrics measure authored source, while Clippy uses expanded, type-checked code.

`CODESHIELD_RUST_WORKER` overrides the helper executable; `CODESHIELD_CARGO` overrides Cargo. Exact helper, parser and toolchain versions appear in `analyzerVersions`. Missing prerequisites affect Rust only. See [`docs/rust-worker-protocol.md`](docs/rust-worker-protocol.md) for contexts, input tracking and limitations.

## Build from source

```powershell
scripts\setup.ps1        # or: sh scripts/setup.sh
```

Both the portable folder and the .NET tool are produced by the same payload target in `src/CodeShield.Mcp`. It:

- runs `npm ci` and `npm run build` in `worker/`, and installs production `node_modules` from the lockfile;
- builds `kotlin-worker/dist/codeshield-kotlin-worker.jar` with the pinned Gradle wrapper. The jar contains only CodeShield code, and the wrapper downloads Gradle on first use;
- builds/stages the host's native Rust helper with `Cargo.lock`, including dependency and Rust-library notices; universal packing requires all six matching-runner helper payloads;
- stages `schemas/`, `agent-instructions/` and `release-manifest.json`.

`setup` publishes to `artifacts/codeshield`; `dotnet pack` produces the tool package. The host finds `worker/dist/main.js` and the Kotlin worker jar next to itself. Override them with `CODESHIELD_TS_WORKER` and `CODESHIELD_NODE`, and with `CODESHIELD_KOTLIN_WORKER`, `CODESHIELD_JAVA` and `CODESHIELD_DETEKT`.

`scripts/verify-install.ps1 -HostOnlyDevelopment` verifies a locally built development package. CI uses `-PackagePath` to install the exact aggregated universal package on every host. The five installed-tool tests need Java/detekt-cli and Rust/Clippy as well as Node.

## Contract artifacts

- JSON schemas for both tools and the structured evidence: [`docs/schemas`](docs/schemas).
- Exact ruleset (`default@1.0.0`), per-rule limits and deductions, selected correctness rules, analyzer versions/options and runtime set: [`docs/release-manifest.json`](docs/release-manifest.json) (a test keeps it identical to the compiled ruleset).
- Calibration is **unreviewed**: limits and deductions are fixed by the specification. Deterministic conformance fixtures verify the implementation; they are not empirical calibration.

## Manual MCP registration

Only needed without the plugin. Use the tool command, or point at a portable build:

```json
{
  "mcpServers": {
    "codeshield": { "command": "codeshield", "args": ["mcp"] }
  }
}
```

For a portable build use `"command": "dotnet", "args": ["<install-dir>/codeshield.dll"]`.

## Agent instructions

The plugin's `quality-check` skill carries the same guidance as the opt-in file [`docs/agent-instructions/copilot-instructions.md`](docs/agent-instructions/copilot-instructions.md) (and in `<install-dir>/agent-instructions/`). Copy it to `<your-repository>/.github/copilot-instructions.md`, or append it to the existing file. Setup never modifies your repositories or global instructions. It covers when to evaluate, retaining `baselineCommit` and `ruleset@version`, reading each finding's own `deduction` and `attribution` (a `pre_existing` finding in a changed unit can still be deducted), the distinct `complete` / `incomplete` / `error` / `no_changes` outcomes, overrides, and the ☑/☒/☐ summary card (failed metric, measured value against limit, deduction, target and previous score).

Condensed form for other agents' always-loaded instructions:

```markdown
After finishing a change, call `evaluate_quality` with the absolute workspace path, contractVersion "1",
and a baseline (the user's, otherwise `HEAD`). Retain `baselineCommit` and the exact
`ruleset@rulesetVersion` from the first response and pass both on later evaluations of the same task.
Present every result. Use each finding's `deduction` and `attribution` independently; pre_existing
findings in changed units may still be deducted, ambiguous ones are deducted as new. Treat `complete`,
`incomplete`, `error` and `no_changes` as different outcomes: only `complete` has a score. Never edit
thresholds, suppress rules or change the ruleset to pass. Follow section 4 of docs/specification.md.
```

An optional `.quality-architecture.json` at the repository root declares forbidden module dependencies; this repository's own file is an example.

## Configuration (`.codeshield.json`)

Cascading `.codeshield.json` files tune limits or exclude code from charging. The root file is global; a file in a folder applies to its subtree and the nearest folder wins, setting by setting. Schema: [`docs/schemas/codeshield-config.v1.schema.json`](docs/schemas/codeshield-config.v1.schema.json).

```jsonc
{
  "version": 1,
  "exclude": false,
  "rules": {
    "complexity.cyclomatic": { "limit": 10, "reason": "legacy parser" },
    "coupling.main-sequence-distance": { "enabled": false, "reason": "stable shared contract kernel" }
  }
}
```

- `reason` is required for `exclude: true`, `enabled: false` and any limit looser than the default. Unknown properties and rule IDs are rejected (`INVALID_CONFIGURATION`, no score).
- Configurable limits: cyclomatic, nesting, method length, parameter count, `cohesion.lcom4`, file length (integers up to 2147483647) and main-sequence distance (0–1). Duplication thresholds, the pass score and deductions are fixed.
- Exclusions affect charging only: excluded code is still analyzed and stays in the graph, Ca/Ce and the duplicate corpus. Affected coverage reads `excluded`.
- Responses disclose a `configuration` block (files with change status, exclusions, overrides, excluded-finding counts). Configs are part of the snapshot identity; a config-only change returns `no_changes`.
- Agents must not add or edit configs to raise a score without explicit user direction. See section 3.5 of the specification.

## Development

```powershell
dotnet build CodeShield.slnx
cargo test --manifest-path rust-worker/Cargo.toml --locked
cargo build --manifest-path rust-worker/Cargo.toml --locked
$env:CODESHIELD_DETEKT = scripts\fetch-detekt.ps1   # detekt-cli for the Kotlin tests (pinned SHA-256, downloaded outside the repository)
dotnet test CodeShield.slnx          # unit + real-MCP integration tests (temporary Git fixture repos)
cd worker; npm test
cd ..\kotlin-worker; .\gradlew.bat build                         # worker tests on detekt 1.23.8
.\gradlew.bat test '-PdetektVersion=1.23.0'                       # oldest supported detekt
```

Unit tests fake Git. Integration tests create isolated temporary Git repositories and drive the real server over stdio, including all three scenarios in `docs/acceptance-vectors.json`. The Kotlin integration tests need Java 17+ and detekt-cli; without them they fail with setup instructions. The Kotlin worker protocol is described in [`docs/kotlin-worker-protocol.md`](docs/kotlin-worker-protocol.md).

## Releases, CI and license

- **CI** (`.github/workflows/package.yml`) runs on pushes to `main`, pull requests and manual dispatch. Pull requests use one current Windows, macOS and Linux image; the full Windows, macOS and Linux x64/ARM64 matrix remains enabled on `main`, manual runs and releases. Unit tests, three parallel integration-test shards per image (Kotlin against detekt-cli 1.23.8 on Java 17), and package/install verification run as separate stages. A coverage check confirms every discovered integration test ran exactly once per image. A separate job runs the Kotlin worker and integration tests against detekt-cli 1.23.0, the oldest supported release.
- **Releasing** is incremental and tag-driven: update `CHANGELOG.md` (move items from *Unreleased* into a dated `## [X.Y.Z]` section), set the same version in `src/CodeShield.Mcp/CodeShield.Mcp.csproj` and both `integrations/codeshield` plugin manifests, then push the tag `vX.Y.Z`. `scripts/check-release.ps1` enforces that all of these agree; the release workflow then re-runs the full matrix and attaches the package, `SHA256SUMS.txt` and the changelog notes to a GitHub Release. The product version is independent of the ruleset version (`default@1.0.0`) and the contract version (`"1"`).
- **NuGet** publishing is intentionally not configured; `CodeShield.Tool` stays unpublished until its identity and credentials are explicitly set up.
- **License**: MIT, see [`LICENSE`](LICENSE). Redistributed third-party components and their notices are listed in [`THIRD-PARTY-NOTICES.md`](THIRD-PARTY-NOTICES.md) and shipped inside the tool package under `licenses/`.

## Known limitations of this MVP

- Calibration is unreviewed: deterministic conformance fixtures verify the contract, they are not empirical calibration of the thresholds.
- Method-metric findings are labelled `pre_existing`, `introduced` or `ambiguous` by matching units in the rename-mapped baseline file (Git's own rename detection; no custom rename heuristics). A unique match is `pre_existing`/`introduced` by metric comparison; an unmatched or duplicated identity is `ambiguous` and charged. Changed units are always charged.
- Graph facts are kept per context: one per target framework for C# (`<project>|<tfm>`), one per owning tsconfig for TypeScript, a `main` graph for Kotlin, and one per workspace/platform for Rust (`<Cargo.toml>|rust:<platform>`). Rust production edges exclude development/build-only dependencies; compiler target/harness/cfg source contexts remain distinct. Equivalent source findings receive separate deductions per context. Cycle and boundary findings are charged once per affected context; disjoint contexts contribute only supporting edges. For main-sequence distance, afferent coupling counts distinct dependents across all contexts and efferent coupling counts the context's own dependencies.
- External inputs are re-discovered after analysis (a second analysis pass), so an input that newly becomes resolvable yields `STALE_SNAPSHOT` with null score/pass and retained evidence. The cost is a second analysis pass per evaluation.
- Duplication detection has no bucket cap (verified with 70 identical files).
- The baseline is exported blob-by-blob and sealed read-only. C# projects must already be restored. Rust builds a separate writable copy of that export; it never compiles in the sealed export or checkout.
- Rust tracks compiler dependencies, declared build-script inputs and observed generated inputs, but cannot discover arbitrary undeclared filesystem, environment or network reads performed by arbitrary build logic. Ambiguous source ownership is incomplete rather than guessed. Cross-platform native payloads and installed execution are verified by CI, not inferred from a single development host.
- JavaScript files are not scored. `.tsx/.mts/.cts` sources and `allowJs` configurations are covered by integration tests.
- Kotlin limitations:
  - **Gradle reading.**
    - Gradle builds are read statically. Project paths, source directories and project dependencies must be literal or use the supported forms (`project(":x")`, `projects.x`, `file(...)`, `"$rootDir/..."`).
    - Values built by helper functions, plugins or convention plugins are reported as unresolved, as are dependencies declared in `subprojects`/`allprojects` blocks.
    - Composite builds are not linked to each other.
    - Groovy dollar-slashy strings are not supported.
  - **Source sets.**
    - Android build variants and Kotlin Multiplatform source sets are merged into one `main` and one `test` context per Gradle project.
    - Test-only project dependencies are not module edges.
    - `.kts` scripts and `.java` files are not scored.
  - **Syntax only.** Kotlin analysis has no type resolution.
    - LCOM4 resolves member names syntactically within a class.
    - Correctness rules are limited to detekt rules that work on syntax alone.
    - A file that does not parse makes its context `incomplete`.
  - **Suppression.** A `@Suppress` of a selected detekt rule anywhere in a file marks that rule `SUPPRESSED_RULE` for the whole context.
- Dogfood result (this repository, measured against a fixed baseline): with default rules the status is `complete` with score 88/100 and one `coupling.main-sequence-distance` finding on the stable `Abstractions` contract module, so the 90 gate is **not met**. With the maintainer-approved `src/CodeShield.Abstractions/.codeshield.json` (disables that rule, with a stated reason) the policy-based score is 100/100. The exemption is disclosed in the response's `configuration` block; the default-rules score is the unadjusted figure.
