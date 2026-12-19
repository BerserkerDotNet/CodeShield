use crate::{
    cargo_model::Metadata,
    execution,
    protocol::*,
    snapshot::{self, Snapshot},
};
use anyhow::{Context, Result};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

pub fn cycle_evidence(
    snapshot: &Snapshot,
    manifest: &Path,
    workspace: &Path,
    platform: &str,
    result: &mut Analysis,
) -> Result<()> {
    let output = execution::run(
        execution::cargo(),
        &[
            "metadata",
            "--no-deps",
            "--format-version",
            "1",
            "--manifest-path",
            manifest.to_str().context("Non-UTF8 manifest")?,
        ],
        workspace,
    )?;
    if !output.status.success() {
        anyhow::bail!(
            "Cannot resolve manifests for cycle evidence: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let metadata: Metadata = serde_json::from_slice(&output.stdout)?;
    let output = execution::run(
        execution::rustc(workspace)?,
        &["--print", "cfg", "--target", platform],
        workspace,
    )?;
    if !output.status.success() {
        anyhow::bail!("Cannot resolve target predicates for cycle evidence");
    }
    let cfg = String::from_utf8(output.stdout)?
        .lines()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let configuration = crate::cfg::Configuration::new(&cfg);
    let modules = metadata
        .packages
        .iter()
        .filter_map(|p| {
            snapshot::relative(&snapshot.root, &p.manifest_path).map(|path| (p.id.clone(), path))
        })
        .collect::<BTreeMap<_, _>>();
    let mut edges = BTreeSet::new();
    for package in &metadata.packages {
        let Some(from) = modules.get(&package.id) else {
            continue;
        };
        let mut enabled = BTreeSet::new();
        let mut pending = vec!["default".to_string()];
        while let Some(feature) = pending.pop() {
            if enabled.insert(feature.clone()) {
                if let Some(children) = package.features.get(&feature) {
                    pending.extend(children.clone());
                }
            }
        }
        for dependency in &package.dependencies {
            if dependency.kind.is_some() {
                continue;
            }
            let name = dependency.rename.as_ref().unwrap_or(&dependency.name);
            if dependency.optional
                && !enabled.contains(name)
                && !enabled.contains(&format!("dep:{name}"))
            {
                continue;
            }
            if let Some(target) = &dependency.target {
                let active = if let Some(predicate) = target
                    .strip_prefix("cfg(")
                    .and_then(|s| s.strip_suffix(')'))
                {
                    configuration.predicate(predicate)?
                } else {
                    target == platform
                };
                if !active {
                    continue;
                }
            }
            let Some(to) = dependency
                .path
                .as_ref()
                .and_then(|path| snapshot::relative(&snapshot.root, &path.join("Cargo.toml")))
            else {
                continue;
            };
            if modules.values().any(|module| module == &to) {
                edges.insert(Edge {
                    from: from.clone(),
                    to,
                    type_only: false,
                });
            }
        }
    }
    let edges = edges.into_iter().collect::<Vec<_>>();
    result.graph.modules.extend(modules.into_values());
    result.graph.edges.extend(edges.clone());
    result.graph.contexts.push(GraphContext {
        context_id: format!(
            "{}|rust:{platform}",
            snapshot::relative(&snapshot.root, manifest).unwrap()
        ),
        edges,
        file_imports: vec![],
        support: vec![],
    });
    Ok(())
}
