use crate::{
    protocol::Request,
    snapshot::{self, Snapshot},
};
use anyhow::{Context, Result};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

pub fn prepare(snapshot: &mut Snapshot, request: &Request) -> Result<()> {
    if let Some(path) = snapshot
        .workspace
        .ancestors()
        .skip(1)
        .find_map(|directory| {
            ["rust-toolchain", "rust-toolchain.toml"]
                .into_iter()
                .map(|name| directory.join(name))
                .find(|path| path.is_file())
        })
    {
        snapshot.external(&path)?;
        fs::copy(&path, snapshot.scratch.join(path.file_name().unwrap()))?;
    }
    let external = snapshot.scratch.join("external");
    if external.exists() {
        fs::remove_dir_all(&external)?;
    }
    let mut visited = BTreeSet::new();
    for file in request
        .snapshot_files
        .iter()
        .filter(|file| file.ends_with("Cargo.toml"))
    {
        rewrite_manifest(
            snapshot,
            &snapshot.original.join(file),
            &snapshot.root.join(file),
            &mut visited,
        )?;
    }
    let mut inherited = toml::Value::Table(Default::default());
    let mut ancestors = snapshot
        .workspace
        .ancestors()
        .skip(1)
        .map(Path::to_path_buf)
        .collect::<Vec<_>>();
    ancestors.reverse();
    for ancestor in ancestors {
        if let Some(path) = config(&ancestor) {
            snapshot.external(&path)?;
            let mut value: toml::Value = toml::from_str(&fs::read_to_string(&path)?)?;
            absolute_settings(&mut value, &ancestor);
            merge(&mut inherited, value);
        }
    }
    if inherited.as_table().is_some_and(|table| !table.is_empty()) {
        let path = snapshot.scratch.join(".cargo").join("config.toml");
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(&path, toml::to_string(&inherited)?)?;
    }
    let home = std::env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
                .map(|home| PathBuf::from(home).join(".cargo"))
        });
    if let Some(home) = home {
        for name in ["config", "config.toml"] {
            let path = home.join(name);
            if path.is_file() {
                snapshot.external(&path)?;
            }
        }
    }
    Ok(())
}

pub fn config(directory: &Path) -> Option<PathBuf> {
    ["config", "config.toml"]
        .into_iter()
        .map(|name| directory.join(".cargo").join(name))
        .find(|path| path.is_file())
}
pub fn targets(directory: &Path) -> Result<Vec<String>> {
    if let Ok(target) = std::env::var("CARGO_BUILD_TARGET") {
        return Ok(vec![target]);
    }
    let value = settings(directory)?;
    if let Some(target) = value.get("build").and_then(|b| b.get("target")) {
        if let Some(target) = target.as_str() {
            return Ok(vec![target.into()]);
        }
        if let Some(targets) = target.as_array() {
            return targets
                .iter()
                .map(|t| {
                    t.as_str()
                        .map(str::to_owned)
                        .context("Cargo build.target must be a string or string array")
                })
                .collect();
        }

        anyhow::bail!("Cargo build.target must be a string or string array");
    }
    Ok(vec![crate::execution::host(directory)?])
}

pub fn settings(directory: &Path) -> Result<toml::Value> {
    let mut paths = directory.ancestors().filter_map(config).collect::<Vec<_>>();
    let home = std::env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
                .map(|path| PathBuf::from(path).join(".cargo"))
        });
    if let Some(home) = home {
        if let Some(path) = ["config", "config.toml"]
            .into_iter()
            .map(|name| home.join(name))
            .find(|path| path.is_file())
        {
            if !paths.contains(&path) {
                paths.push(path);
            }
        }
    }
    let mut result = toml::Value::Table(Default::default());
    for path in paths.into_iter().rev() {
        let mut value: toml::Value = toml::from_str(&fs::read_to_string(&path)?)?;
        absolute_settings(
            &mut value,
            path.parent()
                .and_then(Path::parent)
                .context("Cargo config has no parent")?,
        );
        merge(&mut result, value);
    }
    Ok(result)
}

fn rewrite_manifest(
    snapshot: &mut Snapshot,
    original: &Path,
    staged: &Path,
    visited: &mut BTreeSet<PathBuf>,
) -> Result<()> {
    let original = fs::canonicalize(original)?;
    if !visited.insert(original.clone()) {
        return Ok(());
    }
    let text = fs::read_to_string(staged)?;
    let mut value: toml::Value = toml::from_str(&text)?;
    rewrite_tables(
        snapshot,
        &mut value,
        original.parent().unwrap(),
        staged.parent().unwrap(),
        visited,
    )?;
    let rewritten = toml::to_string(&value)?;
    let before: toml::Value = toml::from_str(&text)?;
    if before != value {
        fs::write(staged, &rewritten)?;
        snapshot.rewritten.insert(staged.into());
        snapshot.track(
            staged,
            &format!(
                "manifest:{}",
                snapshot::relative(&snapshot.root, staged)
                    .unwrap_or_else(|| snapshot::hash(original.to_string_lossy().as_bytes()))
            ),
        )?;
    }
    Ok(())
}

fn rewrite_tables(
    snapshot: &mut Snapshot,
    value: &mut toml::Value,
    original: &Path,
    staged: &Path,
    visited: &mut BTreeSet<PathBuf>,
) -> Result<()> {
    let Some(table) = value.as_table_mut() else {
        return Ok(());
    };
    for (key, value) in table {
        if matches!(
            key.as_str(),
            "dependencies" | "dev-dependencies" | "build-dependencies" | "patch" | "replace"
        ) {
            rewrite_dependencies(snapshot, value, original, staged, visited)?;
        } else {
            rewrite_tables(snapshot, value, original, staged, visited)?;
        }
    }
    Ok(())
}
fn rewrite_dependencies(
    snapshot: &mut Snapshot,
    value: &mut toml::Value,
    original: &Path,
    staged: &Path,
    visited: &mut BTreeSet<PathBuf>,
) -> Result<()> {
    let Some(table) = value.as_table_mut() else {
        return Ok(());
    };
    if let Some(path) = table.get_mut("path") {
        let declared = path.as_str().context("Dependency path is not a string")?;
        let mut candidate = normalize(&original.join(declared));
        if snapshot::relative(&snapshot.original, &candidate).is_none() {
            if let Some(relative) = snapshot::relative(&snapshot.workspace, &candidate) {
                candidate = snapshot.original.join(relative);
            } else if let Some(relative) = snapshot::relative(&snapshot.original, original) {
                candidate = normalize(&snapshot.workspace.join(relative).join(declared));
            }
        }
        let dependency = fs::canonicalize(&candidate)
            .with_context(|| format!("Cannot resolve path dependency {}", candidate.display()))?;
        let destination =
            if let Some(relative) = snapshot::relative(&snapshot.original, &dependency) {
                snapshot.root.join(relative)
            } else {
                let destination = snapshot
                    .scratch
                    .join("external")
                    .join(snapshot::hash(dependency.to_string_lossy().as_bytes()));
                if !destination.exists() {
                    snapshot
                        .external_roots
                        .push((destination.clone(), dependency.clone()));
                    copy_tree(snapshot, &dependency, &destination)?;
                }
                destination
            };
        let expected = staged.join(path.as_str().unwrap());
        if fs::canonicalize(&expected).ok() != fs::canonicalize(&destination).ok() {
            *path = toml::Value::String(snapshot::slash(&destination));
        }
        rewrite_manifest(
            snapshot,
            &dependency.join("Cargo.toml"),
            &destination.join("Cargo.toml"),
            visited,
        )?;
    } else {
        for (_, child) in table.iter_mut() {
            rewrite_dependencies(snapshot, child, original, staged, visited)?;
        }
    }
    Ok(())
}
fn normalize(path: &Path) -> PathBuf {
    let mut result = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::ParentDir => {
                result.pop();
            }
            std::path::Component::CurDir => {}
            other => result.push(other.as_os_str()),
        }
    }
    result
}

fn copy_tree(snapshot: &mut Snapshot, original: &Path, staged: &Path) -> Result<()> {
    fs::create_dir_all(staged)?;
    for entry in fs::read_dir(original)? {
        let entry = entry?;
        let source = entry.path();
        if entry.file_name() == ".git" || source.join(".rustc_info.json").is_file() {
            continue;
        }
        let destination = staged.join(entry.file_name());
        if entry.file_type()?.is_symlink() {
            anyhow::bail!(
                "External dependency symlink needs explicit resolution: {}",
                source.display()
            );
        }
        if source.is_dir() {
            copy_tree(snapshot, &source, &destination)?;
        } else {
            let bytes = fs::read(&source)?;
            fs::write(&destination, bytes)?;
            snapshot.track(&destination, "external dependency")?;
        }
    }
    Ok(())
}
fn merge(base: &mut toml::Value, overlay: toml::Value) {
    match (base, overlay) {
        (toml::Value::Table(base), toml::Value::Table(overlay)) => {
            for (key, value) in overlay {
                if let Some(previous) = base.get_mut(&key) {
                    merge(previous, value);
                } else {
                    base.insert(key, value);
                }
            }
        }
        (toml::Value::Array(base), toml::Value::Array(overlay)) => base.extend(overlay),
        (base, overlay) => *base = overlay,
    }
}
fn absolute_settings(value: &mut toml::Value, directory: &Path) {
    if let Some(table) = value.as_table_mut() {
        if table.get("relative").and_then(toml::Value::as_bool) == Some(true) {
            if let Some(toml::Value::String(value)) = table.get_mut("value") {
                *value = snapshot::slash(&directory.join(&*value));
            }
        }
        for (key, value) in table {
            if key == "target" {
                let values = match value {
                    toml::Value::Array(values) => values.iter_mut().collect::<Vec<_>>(),
                    _ => vec![&mut *value],
                };
                for value in values {
                    if let toml::Value::String(path) = value {
                        if path.ends_with(".json") {
                            *path = snapshot::slash(&directory.join(&*path));
                        }
                    }
                }
            }
            if matches!(
                key.as_str(),
                "directory"
                    | "local-registry"
                    | "rustc"
                    | "rustc-wrapper"
                    | "rustc-workspace-wrapper"
                    | "linker"
            ) {
                if let Some(path) = value
                    .as_str()
                    .filter(|s| s.contains('/') || s.contains('\\'))
                {
                    *value = toml::Value::String(snapshot::slash(&directory.join(path)));
                }
            } else {
                absolute_settings(value, directory);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stages_full_inventory_and_external_dependencies_without_editing_original_manifests() {
        let temporary = tempfile::tempdir().unwrap();
        let repository = temporary.path().join("repo");
        let external = temporary.path().join("dependency");
        fs::create_dir_all(repository.join("src")).unwrap();
        fs::create_dir_all(external.join("src")).unwrap();
        let manifest =
            "[package]\nname='app'\nversion='0.1.0'\n[dependencies]\ndep={path='../dependency'}\n";
        fs::write(repository.join("Cargo.toml"), manifest).unwrap();
        fs::write(repository.join("src/lib.rs"), "pub fn f() {}").unwrap();
        fs::write(repository.join("asset.txt"), "asset").unwrap();
        fs::write(
            external.join("Cargo.toml"),
            "[package]\nname='dep'\nversion='0.1.0'\n",
        )
        .unwrap();
        fs::write(external.join("src/lib.rs"), "pub fn dependency() {}").unwrap();
        let request: Request = serde_json::from_value(serde_json::json!({
            "protocol": 1, "command": "analyze", "root": repository,
            "scratchRoot": temporary.path().join("scratch"),
            "snapshotFiles": ["Cargo.toml", "src/lib.rs", "asset.txt"]
        }))
        .unwrap();
        let snapshot = Snapshot::create(&request).unwrap();
        assert_eq!(
            fs::read_to_string(repository.join("Cargo.toml")).unwrap(),
            manifest
        );
        assert_eq!(
            fs::read_to_string(snapshot.root.join("asset.txt")).unwrap(),
            "asset"
        );
        assert!(snapshot.external_roots[0].0.join("src/lib.rs").exists());
        assert!(snapshot
            .inputs
            .values()
            .any(|i| i.scope == "external" && i.path.ends_with("lib.rs")));
        assert!(snapshot.inputs.values().any(|i| i.scope == "derived"));
    }

    #[test]
    fn baseline_inherits_original_parent_configuration_and_toolchain() {
        let temporary = tempfile::tempdir().unwrap();
        let owner = temporary.path().join("owner");
        let workspace = owner.join("repo");
        let baseline = temporary.path().join("baseline");
        fs::create_dir_all(owner.join(".cargo")).unwrap();
        fs::create_dir_all(&workspace).unwrap();
        fs::create_dir_all(&baseline).unwrap();
        fs::write(
            owner.join(".cargo/config.toml"),
            "[build]\ntarget='custom.json'\n[env]\nINPUT={value='resources',relative=true}\n",
        )
        .unwrap();
        fs::write(owner.join("rust-toolchain"), "1.85.0\n").unwrap();
        let request: Request = serde_json::from_value(serde_json::json!({
            "protocol": 1, "command": "analyze", "root": baseline, "workspaceRoot": workspace,
            "scratchRoot": temporary.path().join("scratch"), "isBaseline": true
        }))
        .unwrap();
        let snapshot = Snapshot::create(&request).unwrap();
        let config = settings(&snapshot.root).unwrap();
        assert_eq!(
            config["env"]["INPUT"]["value"].as_str(),
            Some(snapshot::slash(&owner.join("resources")).as_str())
        );
        assert_eq!(
            config["build"]["target"].as_str(),
            Some(snapshot::slash(&owner.join("custom.json")).as_str())
        );
        assert_eq!(
            fs::read_to_string(snapshot.scratch.join("rust-toolchain")).unwrap(),
            "1.85.0\n"
        );
        assert!(snapshot
            .inputs
            .values()
            .any(|input| input.scope == "external" && input.path.ends_with("config.toml")));
    }
}
