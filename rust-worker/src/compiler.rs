use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    ffi::OsString,
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
};

pub const CAPTURE: &str = "CODESHIELD_COMPILER_CAPTURE";

#[derive(Deserialize, Serialize)]
pub struct Invocation {
    pub manifest_dir: PathBuf,
    pub working_directory: PathBuf,
    pub source: PathBuf,
    pub crate_name: String,
    pub test: bool,
    pub cfg: Vec<String>,
    pub diagnostics: String,
    pub environment: String,
    pub dep_info: PathBuf,
    pub out_dir: Option<PathBuf>,
}

impl Invocation {
    pub fn resolve_path(&self, path: &Path) -> Result<PathBuf> {
        let path = self.working_directory.join(path);
        fs::canonicalize(&path)
            .with_context(|| format!("Compiler input disappeared: {}", path.display()))
    }
}

pub fn wrap(arguments: &[OsString], directory: &Path) -> Result<i32> {
    let program = arguments.first().context("Missing compiler command")?;
    let args = &arguments[1..];
    let original = std::env::var_os("CODESHIELD_ORIGINAL_RUSTC_WRAPPER");
    let mut command = Command::new(original.as_ref().unwrap_or(program));
    if original.is_some() {
        command.arg(program);
    }
    let output = command
        .args(args)
        .output()
        .context("Cannot start wrapped Rust compiler")?;
    std::io::stdout().write_all(&output.stdout)?;
    std::io::stderr().write_all(&output.stderr)?;
    let strings = args
        .iter()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    if let (Some(manifest_dir), Some(name), Some(source)) = (
        std::env::var_os("CARGO_MANIFEST_DIR"),
        value(&strings, "--crate-name"),
        strings
            .iter()
            .find(|arg| arg.ends_with(".rs") && Path::new(arg).is_file()),
    ) {
        let source = fs::canonicalize(source)?;
        let compiler = strings
            .first()
            .filter(|arg| {
                Path::new(arg)
                    .file_stem()
                    .is_some_and(|stem| stem == "rustc")
            })
            .map(OsString::from)
            .unwrap_or_else(|| program.clone());
        let mut query = Command::new(compiler);
        query.args(["--print", "cfg"]);
        for flag in ["--cfg", "--target", "-C"] {
            for pair in strings.windows(2).filter(|pair| pair[0] == flag) {
                query.args(pair);
            }
        }
        let test = strings.iter().any(|arg| arg == "--test");
        if test {
            query.arg("--test");
        }
        let cfg = query.output().context("Cannot determine compiler cfg")?;
        if !cfg.status.success() {
            anyhow::bail!(
                "Cannot determine compiler cfg: {}",
                String::from_utf8_lossy(&cfg.stderr)
            );
        }
        let scratch = std::env::var("CODESHIELD_SCRATCH")?;
        let out_dir = std::env::var("OUT_DIR").ok();
        let environment = std::env::vars()
            .filter(|(key, _)| !matches!(key.as_str(), "CARGO_MAKEFLAGS"))
            .map(|(key, value)| {
                let value = match &out_dir {
                    Some(directory) => value.replace(directory, "<OUT_DIR>"),
                    None => value,
                };
                (
                    key,
                    value
                        .replace(&scratch, "<scratch>")
                        .replace(&scratch.replace('\\', "/"), "<scratch>"),
                )
            })
            .collect::<std::collections::BTreeMap<_, _>>();
        let extra = strings
            .windows(2)
            .find(|pair| pair[0] == "-C" && pair[1].starts_with("extra-filename="))
            .map(|pair| &pair[1]["extra-filename=".len()..])
            .unwrap_or("");
        let dep_info = PathBuf::from(
            value(&strings, "--out-dir").context("Compiler omitted output directory")?,
        )
        .join(format!("{name}{extra}.d"));
        let invocation = Invocation {
            manifest_dir: PathBuf::from(manifest_dir),
            working_directory: std::env::current_dir()?,
            source,
            crate_name: name.into(),
            test,
            cfg: String::from_utf8(cfg.stdout)?
                .lines()
                .map(str::to_owned)
                .collect(),
            diagnostics: String::from_utf8(output.stderr.clone())?,
            environment: crate::snapshot::hash(&serde_json::to_vec(&environment)?),
            dep_info,
            out_dir: out_dir.map(PathBuf::from),
        };
        fs::create_dir_all(directory)?;
        fs::write(
            directory.join(format!("{}.json", std::process::id())),
            serde_json::to_vec(&invocation)?,
        )?;
    }
    Ok(output.status.code().unwrap_or(1))
}

fn value<'a>(args: &'a [String], key: &str) -> Option<&'a str> {
    args.windows(2)
        .find(|pair| pair[0] == key)
        .map(|pair| pair[1].as_str())
}

pub fn read(directory: &Path) -> Result<Vec<Invocation>> {
    let mut result = Vec::new();
    if !directory.exists() {
        return Ok(result);
    }
    for entry in fs::read_dir(directory)? {
        result.push(serde_json::from_slice(&fs::read(entry?.path())?)?);
    }
    result.sort_by(|a, b| {
        (&a.manifest_dir, &a.source, a.test).cmp(&(&b.manifest_dir, &b.source, b.test))
    });
    Ok(result)
}
