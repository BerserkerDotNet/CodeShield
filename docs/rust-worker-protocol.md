# Rust worker protocol and measurement

The bundled `codeshield-rust-worker` is a native executable, not a Rust toolchain.
It reads one UTF-8 JSON request from stdin and writes one JSON response to stdout.
Protocol version is `1`; progress, compiler output and errors never become protocol stdout.
The host uses the same worker transport as TypeScript and Kotlin.

## Requests

- `version`: `{ "protocol": 1, "command": "version" }`. Returns exact helper, protocol,
  runtime architecture, syn, lexer, Cargo, rustc and Clippy versions. Missing prerequisites
  exit with code 3; invalid protocol/arguments exit nonzero.
- `tokenize`: includes `root` and repository-relative `files`. Returns `files` with exact
  token kind/text, inclusive one-based spans and UTF-16 offsets, plus explicit failures.
- `analyze`: includes `root`, classified `files`, `focusFiles`, `changedConfigFiles`,
  `isBaseline`, full admitted `snapshotFiles`, evaluation-owned `scratchRoot`, original
  checkout `workspaceRoot` (for external-relative dependencies and inherited configuration), and
  `correctnessRules` (`analyzerId`, `evaluatorId`, `options`).

Analysis returns the shared `language`, `analyzerVersions`, `contexts`, `graph`, `inputs`,
`unownedFiles` and `failures` records. Contexts additionally carry `graphContextId`, so
target-specific source facts use their workspace's production graph without conflating
test and production types. Other adapters do not need this optional field.

## Compilation and contexts

Cargo/rustc/Clippy 1.85+ must already be installed. The producer uses locked dependencies
and Rust 1.100.1; the helper binary can analyze projects using a different supported
toolchain. Rustup toolchain/component auto-installation is disabled during evaluation.

Each snapshot is copied independently before Cargo runs. Cargo may resolve/download
dependencies, but locks and compiler output are written only to evaluation-owned paths.
Effective locks are reused on the second discovery pass. Cargo's normal default features,
configured target and `--all-targets` apply; application/test/benchmark executables do
not run. Build scripts and procedural macros **do execute with the user's permissions**.
The MCP evaluation tool therefore advertises write/open-world/non-idempotent capabilities.
Temporary copies are not a sandbox.

Cargo metadata establishes workspace/package identity. A native compiler wrapper records
each real compiler invocation, its source target, test role, effective cfg values and
diagnostic JSON. Distinct target/test/feature configurations remain separate; repeated
invocations with the same logical identity are deduplicated. Source discovery follows
active modules, conditional paths, inline modules and resolvable includes.

Context IDs start with the repository-relative Cargo manifest, followed by workspace,
platform, target, role and configuration identity. A package's `Cargo.toml` is its module.
Graph IDs use `<workspace Cargo.toml>|rust:<platform>`; both manifest identities follow
Git-recognized workspace moves. The same issue in library and harness contexts receives
separate deductions, as for other languages.
Only active repository-local normal dependencies form production coupling edges;
development/build-only and external dependencies are excluded. Cargo-rejected cycles
retain edges resolvable from no-dependency metadata while reporting incomplete compilation.
The TypeScript file-cycle rule remains TypeScript-only.

## Authored-source measurements

| Metric | Rust mapping |
| --- | --- |
| Units | Free functions, impl methods, trait default bodies, closures and async blocks; declarations without bodies are excluded. |
| Complexity | One plus `if`/`if let`, loops, `let-else`, non-wildcard match arms, match guards, `&&`, `||` and `?`. Or-patterns count once per arm. Nested units are independent. |
| Nesting | Control-flow bodies increase depth; else-if stays at its matching depth. Plain/unsafe/async container blocks do not add control-flow depth. |
| Length | Physical source-token lines, excluding blank/comment-only lines. Nested text contributes to enclosing length. |
| Parameters | Explicit value parameters; a destructured parameter counts once. Receivers, lifetimes and generic parameters are excluded. |
| Cohesion | Nonempty struct receiver methods across local impls; shared fields and direct receiver calls connect methods. Tuple fields, local import aliases/globs, simple receiver aliases/destructuring and expression-list macro arguments are supported. Nested executable bodies are excluded. Enums/unions/traits are not LCOM4 classes. |
| Abstractness | Traits abstract; structs, enums and unions concrete. Type aliases and generated declarations excluded. |
| Duplication | Exact Rust lexical kind/text; comments/whitespace removed. Existing 10-code-line and 50-token minimums remain unchanged. |

Generated macro/build output is tracked as an input but is not charged as authored
structural code. Clippy analyzes the expanded/type-checked compilation. Expansion
diagnostics map to authored invocation spans only when rustc supplies such a location.

All twelve selected Clippy checks are listed in `release-manifest.json`. Their options
are evaluator-owned and the helper uses `--force-warn` even when the project uses
`allow`, `expect`, `forbid` or a lint cap. Repository Clippy configuration is replaced,
not build-relevant Cargo settings. Unknown/renamed selected checks are `MISSING_ANALYZER`.

## Input identity and failures

Physical inputs retain original paths and SHA-256 hashes of analyzed bytes. External
local dependencies are copied and fingerprinted; compiler dep-info and declared
build-script inputs are tracked. Effective locks, cfg/environment and generated input
digests use stable `derived` logical identities qualified by current/baseline.
Derived inputs are compared between passes but are not looked up as files on disk.
Physical inputs still undergo final disk validation.

Compilation, dependency, parsing and ownership failures return explicit incomplete
coverage, never a successful syntax-only fallback. Cancellation terminates the worker
process tree and waits for exit before scratch cleanup.

Cargo cannot describe arbitrary undeclared filesystem/environment/network reads.
Observed and declared inputs are tracked, not hermetic reproducibility. Ambiguous
multi-inclusion, dynamic include ownership and external directory symlinks are reported
instead of guessed. Complex receiver alias mutation, opaque receiver-access macros and
unresolved qualified receiver calls fail cohesion explicitly instead of inventing edges.
Inactive targets/files are not claimed as compiler-checked.

## Distribution

Universal packages contain six helpers under `rust-worker/bin/<rid>/`, for Windows,
Linux and macOS, each x64/ARM64. Matching CI runners produce each payload and its
original redistribution notices. Aggregation validates binary architecture, protocol
metadata and notices before packing. Installed tests consume that same package on the
host matrix; Unix executable permissions are restored for the bundled helper if NuGet
did not retain them. Host-only developer packages are named `CodeShield.Tool.HostOnly`.
Neither format includes rustc, Cargo, Clippy, rustup or project dependencies.
