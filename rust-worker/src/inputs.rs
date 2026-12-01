use crate::{
    compiler::Invocation,
    snapshot::{self, Snapshot},
};
use anyhow::{Context, Result};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub fn compiler_inputs(
    snapshot: &mut Snapshot,
    invocation: &Invocation,
    identity: &str,
) -> Result<Vec<PathBuf>> {
    snapshot.derived(
        &format!("{identity}/environment"),
        invocation.environment.as_bytes(),
    );
    snapshot.derived(
        &format!("{identity}/cfg"),
        &serde_json::to_vec(&invocation.cfg)?,
    );
    if !invocation.dep_info.is_file() {
        anyhow::bail!(
            "Compiler did not provide dependency information for {}",
            invocation.source.display()
        );
    }
    let text = fs::read_to_string(&invocation.dep_info)?;
    let mut files = Vec::new();
    for path in dependencies(&text) {
        let path = invocation.resolve_path(Path::new(&path))?;
        let name = invocation
            .out_dir
            .as_ref()
            .and_then(|root| snapshot::relative(root, &path))
            .map(|suffix| format!("{identity}/OUT_DIR/{suffix}"))
            .unwrap_or_else(|| {
                format!("{identity}/{}", path.file_name().unwrap().to_string_lossy())
            });
        snapshot.track(&path, &name)?;
        files.push(path);
    }
    Ok(files)
}

pub fn dependencies(text: &str) -> Vec<String> {
    let joined = text.replace("\\\r\n", "").replace("\\\n", "");
    let Some(line) = joined
        .lines()
        .find(|line| !line.starts_with('#') && line.contains(": "))
    else {
        return vec![];
    };
    let (_, values) = line.split_once(": ").unwrap();
    let mut result = Vec::new();
    let mut value = String::new();
    let mut chars = values.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\'
            && chars.peek().is_some_and(|next| {
                matches!(next, ' ' | '#' | ':') || (!cfg!(windows) && *next == '\\')
            })
        {
            value.push(chars.next().unwrap());
        } else if c.is_whitespace() {
            if !value.is_empty() {
                result.push(std::mem::take(&mut value));
            }
        } else {
            value.push(c);
        }
    }
    if !value.is_empty() {
        result.push(value);
    }
    result
}

pub fn declared(snapshot: &mut Snapshot, path: &Path, identity: &str) -> Result<()> {
    if fs::symlink_metadata(path)?.file_type().is_symlink() {
        anyhow::bail!("Cannot enumerate declared symlink input {}", path.display());
    }
    if path.is_dir() {
        let mut children = fs::read_dir(path)?
            .map(|e| e.map(|e| e.path()))
            .collect::<std::io::Result<Vec<_>>>()?;
        children.sort();
        for child in children {
            declared(
                snapshot,
                &child,
                &format!(
                    "{identity}/{}",
                    child.file_name().unwrap().to_string_lossy()
                ),
            )?;
        }
    } else {
        snapshot.track(path, identity)?;
    }
    Ok(())
}

pub fn build_scripts(
    snapshot: &mut Snapshot,
    metadata: &crate::cargo_model::Metadata,
    messages: &[crate::cargo_model::Message],
) -> Result<()> {
    for message in messages
        .iter()
        .filter(|message| message.reason == "build-script-executed")
    {
        let package = metadata
            .packages
            .iter()
            .find(|p| message.package_id.as_ref() == Some(&p.id))
            .context("Unknown build-script package")?;
        let directory = package
            .manifest_path
            .parent()
            .context("Missing package directory")?;
        let identity = snapshot::relative(&snapshot.root, &package.manifest_path)
            .unwrap_or_else(|| package.name.clone());
        let out_dir = message
            .out_dir
            .as_ref()
            .context("Build script omitted output directory")?;
        snapshot.derived(
            &format!("{identity}/build-cfg"),
            &serde_json::to_vec(&message.cfgs)?,
        );
        let parent = out_dir
            .parent()
            .context("Build script omitted output parent")?;
        let legacy = parent.join("output");
        let output = if legacy.is_file() {
            legacy
        } else {
            parent.join("run").join("stdout")
        };
        for line in fs::read_to_string(&output)
            .with_context(|| {
                format!(
                    "Cannot read Cargo build-script declarations {}",
                    output.display()
                )
            })?
            .lines()
        {
            let Some(line) = line
                .strip_prefix("cargo::")
                .or_else(|| line.strip_prefix("cargo:"))
            else {
                continue;
            };
            if let Some(path) = line.strip_prefix("rerun-if-changed=") {
                declared(
                    snapshot,
                    &directory.join(path),
                    &format!("{identity}/build-input/{path}"),
                )?;
            } else if let Some(key) = line.strip_prefix("rerun-if-env-changed=") {
                snapshot.derived(
                    &format!("{identity}/build-env/{key}"),
                    &serde_json::to_vec(&std::env::var(key).ok())?,
                );
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn dep_info_supports_drive_letters_spaces_and_continuations() {
        assert_eq!(
            super::dependencies(
                "C:\\out\\a.d: C:\\source\\a.rs C:\\with\\ space\\b.rs \\\n c.rs\n\nc.rs:\n"
            ),
            vec![r"C:\source\a.rs", r"C:\with space\b.rs", "c.rs"]
        );
    }
}
