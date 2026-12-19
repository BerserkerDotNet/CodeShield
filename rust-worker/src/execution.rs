use anyhow::{bail, Context, Result};
use std::{
    collections::BTreeMap,
    path::Path,
    process::{Command, Output},
};

pub fn cargo() -> std::ffi::OsString {
    std::env::var_os("CODESHIELD_CARGO").unwrap_or_else(|| "cargo".into())
}
pub fn rustc(directory: &Path) -> Result<std::ffi::OsString> {
    if let Some(compiler) = std::env::var_os("RUSTC").filter(|value| !value.is_empty()) {
        return Ok(compiler);
    }
    let settings = crate::staging::settings(directory)?;
    if let Some(compiler) = settings
        .get("build")
        .and_then(|build| build.get("rustc"))
        .and_then(|value| value.as_str())
    {
        return Ok(compiler.into());
    }
    let cargo = std::path::PathBuf::from(cargo());
    if let Some(parent) = cargo.parent() {
        let candidate = parent.join(if cfg!(windows) { "rustc.exe" } else { "rustc" });
        if candidate.is_file() {
            return Ok(candidate.into_os_string());
        }
    }
    Ok("rustc".into())
}

pub fn run(
    program: impl AsRef<std::ffi::OsStr>,
    arguments: &[&str],
    directory: &Path,
) -> Result<Output> {
    Command::new(program)
        .args(arguments)
        .current_dir(directory)
        .env("RUSTUP_AUTO_INSTALL", "0")
        .env("CARGO_TERM_COLOR", "never")
        .output()
        .with_context(|| {
            format!(
                "Cannot start {} in {}",
                arguments.join(" "),
                directory.display()
            )
        })
}

pub fn versions(directory: &Path) -> Result<BTreeMap<String, String>> {
    let mut result = BTreeMap::new();
    result.insert("rustWorker".into(), env!("CARGO_PKG_VERSION").into());
    result.insert("rustWorkerProtocol".into(), "1".into());
    let os = match std::env::consts::OS {
        "windows" => "win",
        "macos" => "osx",
        other => other,
    };
    let arch = match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        other => other,
    };
    result.insert("rustWorkerRuntime".into(), format!("{os}-{arch}"));
    let lock: toml::Value = toml::from_str(include_str!("../Cargo.lock"))?;
    for package in lock
        .get("package")
        .and_then(|v| v.as_array())
        .context("Invalid helper lockfile")?
    {
        if let Some(name @ ("syn" | "ra-ap-rustc_lexer")) =
            package.get("name").and_then(|v| v.as_str())
        {
            let version = package["version"]
                .as_str()
                .context("Missing parser version")?;
            if name != "syn" || version.starts_with("2.") {
                result.insert(name.into(), version.into());
            }
        }
    }
    for (name, args) in [
        ("cargo", vec!["--version"]),
        ("clippy", vec!["clippy", "--version"]),
    ] {
        let output = run(cargo(), &args, directory)?;
        if !output.status.success() {
            bail!("{}", String::from_utf8_lossy(&output.stderr));
        }
        result.insert(name.into(), String::from_utf8(output.stdout)?.trim().into());
    }
    let output = run(rustc(directory)?, &["--version"], directory)?;
    if !output.status.success() {
        bail!("{}", String::from_utf8_lossy(&output.stderr));
    }
    let version = String::from_utf8(output.stdout)?;
    let release = version
        .split_whitespace()
        .nth(1)
        .context("Cannot read rustc version")?;
    let minor = release
        .split('.')
        .nth(1)
        .and_then(|v| v.parse::<u32>().ok())
        .context("Cannot read rustc minor version")?;
    if !release.starts_with("1.") || minor < 85 {
        bail!("Rust 1.85 or newer is required, found {release}");
    }
    result.insert("rustc".into(), version.trim().into());
    Ok(result)
}

pub fn host(directory: &Path) -> Result<String> {
    let output = run(rustc(directory)?, &["-vV"], directory)?;
    if !output.status.success() {
        bail!("{}", String::from_utf8_lossy(&output.stderr));
    }
    String::from_utf8(output.stdout)?
        .lines()
        .find_map(|line| line.strip_prefix("host: ").map(str::to_owned))
        .context("rustc did not report its host target")
}
