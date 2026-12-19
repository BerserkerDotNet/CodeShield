use crate::protocol::{Input, Request};
use anyhow::{bail, Context, Result};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    path::{Component, Path, PathBuf},
};

pub fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
pub fn slash(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}
pub fn relative(root: &Path, path: &Path) -> Option<String> {
    let clean = |path: &Path| PathBuf::from(path.to_string_lossy().trim_start_matches(r"\\?\"));
    let root = clean(root);
    let path = clean(path);
    path.strip_prefix(root).ok().map(slash)
}

pub struct Snapshot {
    pub root: PathBuf,
    pub scratch: PathBuf,
    pub original: PathBuf,
    pub workspace: PathBuf,
    pub inputs: BTreeMap<String, Input>,
    pub external_roots: Vec<(PathBuf, PathBuf)>,
    pub rewritten: std::collections::BTreeSet<PathBuf>,
    side: &'static str,
}

impl Snapshot {
    pub fn create(request: &Request) -> Result<Self> {
        let scratch = PathBuf::from(
            request
                .scratch_root
                .as_ref()
                .context("Rust analysis requires an evaluation-scoped scratchRoot")?,
        );
        let root = scratch.join("source");
        fs::create_dir_all(&scratch)?;
        if root.exists() {
            fs::remove_dir_all(&root)?;
        }
        fs::create_dir_all(&root)?;
        let mut snapshot = Self {
            root,
            scratch,
            original: PathBuf::from(&request.root),
            workspace: PathBuf::from(request.workspace_root.as_ref().unwrap_or(&request.root)),
            inputs: BTreeMap::new(),
            external_roots: vec![],
            rewritten: Default::default(),
            side: if request.is_baseline {
                "baseline"
            } else {
                "current"
            },
        };
        for file in &request.snapshot_files {
            if Path::new(file)
                .components()
                .any(|c| !matches!(c, Component::Normal(_)))
            {
                bail!("Invalid snapshot-relative path: {file}");
            }
            let source = snapshot.original.join(file);
            let bytes =
                fs::read(&source).with_context(|| format!("Cannot read snapshot input {file}"))?;
            let destination = snapshot.root.join(file);
            fs::create_dir_all(
                destination
                    .parent()
                    .context("Snapshot file has no parent")?,
            )?;
            fs::write(&destination, &bytes)?;
            snapshot.physical(file, &bytes);
        }
        crate::staging::prepare(&mut snapshot, request)?;
        Ok(snapshot)
    }
    pub fn physical(&mut self, path: &str, bytes: &[u8]) {
        self.inputs.insert(
            format!("repository:{path}"),
            Input {
                scope: "repository".into(),
                path: path.into(),
                sha256: hash(bytes),
            },
        );
    }
    pub fn external(&mut self, path: &Path) -> Result<()> {
        let bytes = fs::read(path)
            .with_context(|| format!("Cannot read external input {}", path.display()))?;
        let path = path.to_string_lossy().into_owned();
        self.inputs.insert(
            format!("external:{path}"),
            Input {
                scope: "external".into(),
                path,
                sha256: hash(&bytes),
            },
        );
        Ok(())
    }
    pub fn derived(&mut self, name: &str, bytes: &[u8]) {
        let path = format!("rust:{}:{name}", self.side);
        self.inputs.insert(
            format!("derived:{path}"),
            Input {
                scope: "derived".into(),
                path,
                sha256: hash(bytes),
            },
        );
    }
    pub fn track(&mut self, path: &Path, name: &str) -> Result<()> {
        let bytes = fs::read(path)
            .with_context(|| format!("Cannot read compiler input {}", path.display()))?;
        if self
            .rewritten
            .iter()
            .any(|rewritten| relative(rewritten, path).is_some_and(|p| p.is_empty()))
        {
            let normalized = String::from_utf8_lossy(&bytes)
                .replace(self.scratch.to_string_lossy().as_ref(), "<scratch>")
                .replace(
                    &self.scratch.to_string_lossy().replace('\\', "/"),
                    "<scratch>",
                );
            self.derived(name, normalized.as_bytes());
        } else if let Some((staged, original)) = self
            .external_roots
            .iter()
            .find(|(staged, _)| relative(staged, path).is_some())
        {
            let path = original
                .join(relative(staged, path).unwrap())
                .to_string_lossy()
                .into_owned();
            self.inputs.insert(
                format!("external:{path}"),
                Input {
                    scope: "external".into(),
                    path,
                    sha256: hash(&bytes),
                },
            );
        } else if let Some(relative) = relative(&self.root, path) {
            if self.original.join(&relative).is_file() {
                self.physical(&relative, &bytes);
            } else {
                self.derived(name, &bytes);
            }
        } else if relative(&self.scratch, path).is_some() {
            match std::str::from_utf8(&bytes) {
                Ok(text) => {
                    let normalized = text
                        .replace(self.scratch.to_string_lossy().as_ref(), "<scratch>")
                        .replace(
                            &self.scratch.to_string_lossy().replace('\\', "/"),
                            "<scratch>",
                        );
                    self.derived(name, normalized.as_bytes());
                }
                Err(_) => self.derived(name, &bytes),
            }
        } else {
            self.external(path)?;
        }

        Ok(())
    }
    pub fn restore_lock(&self, workspace: &Path) -> Result<bool> {
        let name =
            relative(&self.root, workspace).context("Cargo workspace escaped the snapshot")?;
        let saved = self.scratch.join("locks").join(hash(name.as_bytes()));
        if saved.exists() {
            fs::copy(saved, workspace.join("Cargo.lock"))?;
            Ok(true)
        } else {
            Ok(false)
        }
    }
    pub fn save_lock(&mut self, workspace: &Path) -> Result<()> {
        let name =
            relative(&self.root, workspace).context("Cargo workspace escaped the snapshot")?;
        let bytes = fs::read(workspace.join("Cargo.lock"))
            .context("Cargo did not produce an effective lockfile")?;
        let directory = self.scratch.join("locks");
        fs::create_dir_all(&directory)?;
        fs::write(directory.join(hash(name.as_bytes())), &bytes)?;
        self.derived(&format!("{name}/Cargo.lock"), &bytes);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_binary_inputs_keep_their_exact_bytes() {
        let directory = tempfile::tempdir().unwrap();
        let request: Request = serde_json::from_value(serde_json::json!({
            "protocol": 1, "command": "analyze", "root": directory.path(),
            "scratchRoot": directory.path().join("scratch")
        }))
        .unwrap();
        let mut snapshot = Snapshot::create(&request).unwrap();
        let resource = snapshot.scratch.join("binary.dat");
        fs::write(&resource, [0x80]).unwrap();
        snapshot.track(&resource, "resource").unwrap();
        let before = snapshot.inputs["derived:rust:current:resource"]
            .sha256
            .clone();
        fs::write(&resource, [0x81]).unwrap();
        snapshot.track(&resource, "resource").unwrap();
        assert_ne!(
            before,
            snapshot.inputs["derived:rust:current:resource"].sha256
        );
    }
}
