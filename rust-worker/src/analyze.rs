use crate::{
    cargo_model::*,
    compiler, execution, inputs, metrics,
    protocol::*,
    snapshot::{self, Snapshot},
    sources,
};
use anyhow::{bail, Context as _, Result};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    process::Command,
};

pub fn analyze(request: &Request) -> Analysis {
    let mut result = Analysis {
        language: "rust".into(),
        ..Analysis::default()
    };
    match perform(request, &mut result) {
        Ok(()) => {}
        Err(error) => result
            .failures
            .push(Reason::new("PROJECT_LOAD_FAILED", format!("{error:#}"))),
    }
    result
}

fn perform(request: &Request, result: &mut Analysis) -> Result<()> {
    let mut snapshot = Snapshot::create(request)?;
    let manifests = request
        .files
        .iter()
        .filter(|file| file.rsplit('/').next() == Some("Cargo.toml"))
        .collect::<Vec<_>>();
    if manifests.is_empty() {
        result.unowned_files = request.focus_files.clone();
        return Ok(());
    }
    let mut visited = BTreeSet::new();
    for manifest in manifests {
        let path = snapshot.root.join(manifest);
        match execution::versions(path.parent().unwrap()) {
            Ok(versions) => {
                for (name, version) in versions {
                    result.analyzer_versions.entry(name).or_insert(version);
                }
            }
            Err(error) => {
                result.failures.push(Reason::new(
                    "MISSING_ANALYZER",
                    format!("{manifest} requires installed Rust, Cargo and Clippy: {error:#}"),
                ));
                continue;
            }
        }
        let located = execution::run(
            execution::cargo(),
            &[
                "locate-project",
                "--workspace",
                "--message-format",
                "plain",
                "--manifest-path",
                path.to_str().context("Non-UTF8 manifest path")?,
            ],
            path.parent().unwrap(),
        )?;
        if !located.status.success() {
            result.failures.push(Reason::new(
                "PROJECT_LOAD_FAILED",
                format!("{manifest}: {}", String::from_utf8_lossy(&located.stderr)),
            ));
            continue;
        }
        let workspace_manifest = PathBuf::from(String::from_utf8(located.stdout)?.trim());
        if !visited.insert(workspace_manifest.clone()) {
            continue;
        }
        let workspace = workspace_manifest
            .parent()
            .context("Workspace manifest has no parent")?;
        for platform in crate::staging::targets(workspace)? {
            if let Err(error) = workspace_analysis(
                request,
                &mut snapshot,
                &workspace_manifest,
                workspace,
                &platform,
                result,
            ) {
                result.failures.push(Reason::new(
                    "PROJECT_LOAD_FAILED",
                    format!("{manifest}: {error:#}"),
                ));
            }
        }
    }
    let owned = result
        .contexts
        .iter()
        .flat_map(|context| context.owned_files.iter())
        .collect::<BTreeSet<_>>();
    result.unowned_files = request
        .focus_files
        .iter()
        .filter(|path| !owned.contains(path))
        .cloned()
        .collect();
    result.inputs = snapshot.inputs.into_values().collect();
    result.graph.modules.sort();
    result.graph.modules.dedup();
    result.graph.edges.sort();
    result.graph.edges.dedup();
    result
        .contexts
        .sort_by(|a, b| a.context_id.cmp(&b.context_id));
    Ok(())
}

fn workspace_analysis(
    request: &Request,
    snapshot: &mut Snapshot,
    manifest: &Path,
    workspace: &Path,
    platform: &str,
    result: &mut Analysis,
) -> Result<()> {
    let frozen = snapshot.restore_lock(workspace)?;
    for (name, version) in execution::versions(workspace)? {
        result.analyzer_versions.insert(
            format!("{name}:{}", &snapshot::hash(version.as_bytes())[..12]),
            version,
        );
    }
    let mut args = vec![
        "metadata",
        "--format-version",
        "1",
        "--manifest-path",
        manifest.to_str().context("Non-UTF8 manifest")?,
        "--filter-platform",
        &platform,
    ];
    if frozen {
        args.push("--locked");
    }
    let output = execution::run(execution::cargo(), &args, workspace)?;
    if !output.status.success() {
        let message = String::from_utf8_lossy(&output.stderr);
        if message.contains("cyclic package dependency") {
            crate::graphs::cycle_evidence(snapshot, manifest, workspace, platform, result)?;
        }
        bail!("Cargo metadata failed: {message}");
    }
    let metadata: Metadata =
        serde_json::from_slice(&output.stdout).context("Invalid Cargo metadata JSON")?;
    snapshot.save_lock(&metadata.workspace_root)?;
    let target_dir = snapshot.scratch.join("build");
    if target_dir.exists() {
        fs::remove_dir_all(&target_dir)?;
    }
    let config_dir = snapshot.scratch.join("clippy-config");
    let capture_dir = snapshot.scratch.join("compiler-capture");
    if capture_dir.exists() {
        fs::remove_dir_all(&capture_dir)?;
    }
    fs::create_dir_all(&config_dir)?;
    fs::write(config_dir.join("clippy.toml"), "")?;
    let mut command = Command::new(execution::cargo());
    command
        .current_dir(workspace)
        .args([
            "clippy",
            "--workspace",
            "--all-targets",
            "--locked",
            "--message-format=json",
            "--target",
            platform,
            "--target-dir",
        ])
        .arg(&target_dir)
        .env("RUSTUP_AUTO_INSTALL", "0")
        .env("CARGO_TERM_COLOR", "never")
        .env("CARGO_BUILD_BUILD_DIR", &target_dir)
        .env("RUSTC_WRAPPER", std::env::current_exe()?)
        .env_remove("CODESHIELD_ORIGINAL_RUSTC_WRAPPER")
        .env(compiler::CAPTURE, &capture_dir)
        .env("CODESHIELD_SCRATCH", &snapshot.scratch)
        .env("CLIPPY_CONF_DIR", &config_dir)
        .args([
            "--",
            "--no-deps",
            "--cap-lints=allow",
            "--force-warn",
            "unknown_lints",
            "--force-warn",
            "renamed_and_removed_lints",
        ]);
    for rule in &request.correctness_rules {
        if rule.options != serde_json::json!([]) {
            bail!("Unsupported options for {}", rule.analyzer_id);
        }
        command.arg("--force-warn").arg(&rule.analyzer_id);
    }
    let settings = crate::staging::settings(workspace)?;
    let configured_wrapper = settings
        .get("build")
        .and_then(|build| build.get("rustc-wrapper"))
        .and_then(|value| value.as_str())
        .map(std::ffi::OsString::from);
    if let Some(wrapper) = std::env::var_os("RUSTC_WRAPPER")
        .or_else(|| std::env::var_os("CARGO_BUILD_RUSTC_WRAPPER"))
        .or(configured_wrapper)
        .filter(|s| !s.is_empty())
    {
        command.env("CODESHIELD_ORIGINAL_RUSTC_WRAPPER", wrapper);
    }
    let compiled = command.output().context("Cannot start Cargo Clippy")?;
    let mut messages = Vec::new();
    for line in String::from_utf8(compiled.stdout)?.lines() {
        if !line.starts_with('{') {
            continue;
        }
        let value: serde_json::Value =
            serde_json::from_str(line).context("Malformed Cargo JSON message")?;
        if value.get("reason").is_some() {
            messages.push(serde_json::from_value::<Message>(value)?);
        }
    }
    let completed = compiled.status.success()
        && messages
            .iter()
            .any(|m| m.reason == "build-finished" && m.success == Some(true));
    if completed {
        inputs::build_scripts(snapshot, &metadata, &messages)?;
    }
    let build_failure = if completed {
        None
    } else {
        let diagnostics = messages
            .iter()
            .filter_map(|m| m.message.as_ref())
            .filter(|m| m.level == "error")
            .map(|m| m.message.as_str())
            .collect::<Vec<_>>()
            .join("; ");
        Some(Reason::new(
            "PROJECT_LOAD_FAILED",
            format!(
                "Cargo Clippy did not complete: {diagnostics} {}",
                String::from_utf8_lossy(&compiled.stderr)
            ),
        ))
    };
    let resolve = metadata
        .resolve
        .as_ref()
        .context("Cargo metadata omitted dependency resolution")?;
    let modules = metadata
        .packages
        .iter()
        .filter_map(|p| {
            snapshot::relative(&snapshot.root, &p.manifest_path).map(|path| (p.id.clone(), path))
        })
        .collect::<BTreeMap<_, _>>();
    let graph_key = format!(
        "{}|rust:{platform}",
        snapshot::relative(&snapshot.root, manifest).context("External workspace")?
    );
    let edges = resolve
        .nodes
        .iter()
        .flat_map(|node| {
            node.deps
                .iter()
                .filter(|dep| dep.dep_kinds.iter().any(|kind| kind.kind.is_none()))
                .filter_map(|dep| {
                    Some(Edge {
                        from: modules.get(&node.id)?.clone(),
                        to: modules.get(&dep.pkg)?.clone(),
                        type_only: false,
                    })
                })
        })
        .filter(|edge| edge.from != edge.to)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    result.graph.modules.extend(modules.values().cloned());
    result.graph.edges.extend(edges.clone());
    result.graph.contexts.push(GraphContext {
        context_id: graph_key.clone(),
        edges,
        file_imports: vec![],
        support: vec![],
    });
    let invocations = compiler::read(&capture_dir)?;
    let mut observed = BTreeSet::new();
    let contexts_before = result.contexts.len();
    for invocation in invocations {
        let Some(package) = metadata.packages.iter().find(|p| {
            snapshot::relative(p.manifest_path.parent().unwrap(), &invocation.manifest_dir)
                == Some(String::new())
        }) else {
            continue;
        };
        let input_identity = format!(
            "{}/{}:{}:{}:{}",
            package.name,
            invocation.crate_name,
            invocation.test,
            snapshot::relative(&snapshot.root, &invocation.source)
                .or_else(|| snapshot::relative(&invocation.manifest_dir, &invocation.source))
                .unwrap_or_else(|| snapshot::slash(&invocation.source)),
            snapshot::hash(
                format!("{}\n{}", invocation.cfg.join("\n"), invocation.environment).as_bytes()
            )
        );
        let input_failure = inputs::compiler_inputs(snapshot, &invocation, &input_identity).err();
        let Some(config) = modules.get(&package.id) else {
            if let Some(error) = input_failure {
                result
                    .failures
                    .push(Reason::new("PROJECT_LOAD_FAILED", format!("{error:#}")));
            }
            continue;
        };
        let target = package.targets.iter().find(|target| {
            fs::canonicalize(&target.src_path)
                .ok()
                .is_some_and(|path| path == invocation.source)
        });
        let target = target.context("Compiler source does not match a declared Cargo target")?;
        let role = if invocation.test {
            "test".into()
        } else {
            target.kind.join("+")
        };
        let configuration = snapshot::hash(invocation.cfg.join("\n").as_bytes());
        let context_id = format!(
            "{config}|{graph_key}:{}:{role}:{}",
            target.name,
            &configuration[..12]
        );
        if !observed.insert(context_id.clone()) {
            continue;
        }
        let mut failures = build_failure.iter().cloned().collect::<Vec<_>>();
        if let Some(error) = input_failure {
            failures.push(Reason::new("PROJECT_LOAD_FAILED", format!("{error:#}")));
        }
        let parsed = match sources::collect(&snapshot.root, &invocation) {
            Ok(parsed) => parsed,
            Err(error) => {
                failures.push(Reason::new("UNREADABLE_SOURCE", format!("{error:#}")));
                BTreeMap::new()
            }
        };
        let owned = parsed.keys().cloned().collect::<Vec<_>>();
        let affected = owned.iter().any(|file| request.focus_files.contains(file))
            || !request.changed_config_files.is_empty();
        if !affected {
            continue;
        }
        let mut diagnostics = Vec::new();
        for line in invocation
            .diagnostics
            .lines()
            .filter(|line| line.starts_with('{'))
        {
            let value: serde_json::Value = serde_json::from_str(line)?;
            if value.get("$message_type").and_then(|v| v.as_str()) == Some("diagnostic") {
                diagnostics.push(serde_json::from_value(value)?);
            }
        }
        let diagnostics = collect_diagnostics(
            request,
            snapshot,
            &invocation,
            &diagnostics,
            &parsed,
            &mut failures,
        );
        let classes = crate::cohesion::analyze(&parsed, &mut failures);
        let types = parsed
            .values()
            .filter(|p| !p.file.generated)
            .flat_map(|p| p.types.clone())
            .collect();
        let focus = parsed
            .values()
            .filter(|p| request.focus_files.contains(&p.file.path))
            .map(|p| p.file.clone())
            .collect();
        let production = !invocation.test
            && target
                .kind
                .iter()
                .any(|kind| matches!(kind.as_str(), "lib" | "bin" | "proc-macro"));
        result.contexts.push(Context {
            context_id,
            graph_context_id: graph_key.clone(),
            language: "rust".into(),
            config_path: config.clone(),
            framework: Some(platform.into()),
            module_path: production.then(|| config.clone()),
            owned_files: owned,
            files: focus,
            classes,
            types,
            diagnostics,
            failures,
        });
    }
    if let Some(failure) = build_failure {
        if result.contexts.len() == contexts_before {
            result.failures.push(failure);
        }
    }
    Ok(())
}

fn collect_diagnostics(
    request: &Request,
    snapshot: &Snapshot,
    invocation: &compiler::Invocation,
    messages: &[CompilerDiagnostic],
    parsed: &BTreeMap<String, metrics::Parsed>,
    failures: &mut Vec<Reason>,
) -> Vec<Diagnostic> {
    let selected = request
        .correctness_rules
        .iter()
        .map(|rule| rule.analyzer_id.as_str())
        .collect::<BTreeSet<_>>();
    let mut result = Vec::new();
    let mut seen = BTreeSet::new();
    for diagnostic in messages {
        let Some(code) = &diagnostic.code else {
            continue;
        };
        if matches!(
            code.code.as_str(),
            "E0602" | "unknown_lints" | "renamed_and_removed_lints"
        ) {
            if diagnostic
                .message
                .split('`')
                .any(|name| selected.contains(name))
            {
                failures.push(Reason::new("MISSING_ANALYZER", diagnostic.message.clone()));
            }
            continue;
        }
        if !selected.contains(code.code.as_str()) {
            continue;
        }
        for span in diagnostic.spans.iter().filter(|span| span.is_primary) {
            let mut span = span;
            let file = loop {
                let path = PathBuf::from(&span.file_name);
                let resolved = invocation.resolve_path(&path);
                if let Ok(absolute) = &resolved {
                    if let Some(file) = snapshot::relative(&snapshot.root, absolute) {
                        if parsed.get(&file).is_some_and(|facts| !facts.file.generated) {
                            break Some(file);
                        }
                        if !parsed.contains_key(&file) && span.expansion.is_none() {
                            failures.push(Reason::new(
                                "UNRESOLVED_OWNERSHIP",
                                format!("Cannot attribute {} to authored source {file}", code.code),
                            ));
                        }
                    }
                }
                match &span.expansion {
                    Some(expansion) => span = &expansion.span,
                    None => {
                        if let Err(error) = resolved {
                            failures.push(Reason::new(
                                "UNRESOLVED_OWNERSHIP",
                                format!("Cannot attribute {}: {error:#}", code.code),
                            ));
                        }
                        break None;
                    }
                }
            };
            let Some(file) = file else {
                continue;
            };
            if !seen.insert((
                code.code.clone(),
                file.clone(),
                span.line_start,
                span.column_start,
                diagnostic.message.clone(),
            )) {
                continue;
            }
            let unit_id = parsed
                .get(&file)
                .and_then(|facts| {
                    facts
                        .file
                        .methods
                        .iter()
                        .filter(|m| {
                            m.span.start_line <= span.line_start && m.span.end_line >= span.line_end
                        })
                        .min_by_key(|m| m.span.end_line - m.span.start_line)
                })
                .map(|m| m.unit_id.clone())
                .unwrap_or_default();
            let mut authored_span = Span {
                start_line: span.line_start,
                start_column: span.column_start,
                end_line: span.line_end,
                end_column: span.column_end.saturating_sub(1).max(1),
            };
            if let Some(parsed) = parsed.get(&file) {
                authored_span.convert_to_utf16(&parsed.source);
            }
            result.push(Diagnostic {
                analyzer_id: code.code.clone(),
                file,
                message: diagnostic.message.clone(),
                unit_id,
                span: authored_span,
            });
        }
    }
    result.sort_by_key(|d| {
        (
            d.file.clone(),
            d.span.start_line,
            d.span.start_column,
            d.analyzer_id.clone(),
        )
    });
    result
}
