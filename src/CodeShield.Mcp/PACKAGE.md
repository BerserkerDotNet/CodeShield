# CodeShield.Tool

CodeShield is a deterministic code-quality evaluator for AI coding agents. This .NET tool provides the `codeshield` command, which runs a local MCP server (`codeshield mcp`) that scores C#, TypeScript, Kotlin and Rust changes against a Git baseline.

```
dotnet tool install --global CodeShield.Tool
codeshield doctor
```

Requires the .NET 10 SDK and Git. TypeScript analysis also needs Node.js 22.13 or newer in the 22.x line, or Node.js 24 or newer. Kotlin analysis (Android, Kotlin Multiplatform and JVM backends built with Gradle) also needs a Java 17+ runtime and detekt-cli 1.23.x. Register the server through the CodeShield agent plugin for your client; see the project README.

Rust analysis needs user-installed Rust/Cargo 1.85+ and matching Clippy. Only CodeShield's native helper is bundled, for Windows/Linux/macOS x64 and ARM64. Cargo compiles snapshot-local copies, may fetch dependencies, and executes build scripts and procedural macros with user permissions. It does not execute application binaries or tests. Only analyze projects you trust to build. `CodeShield.Tool.HostOnly` is an explicitly host-only source-development package, not the universal release.
