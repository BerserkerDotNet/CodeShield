mod analyze;
mod cargo_model;
mod cfg;
mod cohesion;
mod compiler;
mod execution;
mod graphs;
mod inputs;
mod metrics;
mod protocol;
mod snapshot;
mod sources;
mod staging;
mod tokens;

use anyhow::{bail, Result};
use std::io::{Read, Write};

fn main() {
    if let Err(error) = run() {
        eprintln!("{error:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let arguments = std::env::args_os().skip(1).collect::<Vec<_>>();
    if !arguments.is_empty() {
        if let Some(directory) = std::env::var_os(compiler::CAPTURE) {
            let code = compiler::wrap(&arguments, std::path::Path::new(&directory))?;
            std::process::exit(code);
        }
        bail!("The helper accepts protocol requests on stdin, not command-line arguments");
    }
    let mut input = String::new();
    std::io::stdin().read_to_string(&mut input)?;
    let request: protocol::Request = serde_json::from_str(input.trim_start_matches('\u{feff}'))?;
    if request.protocol != 1 {
        bail!("Unsupported protocol {}", request.protocol);
    }
    let response = match request.command.as_str() {
        "version" => match execution::versions(&std::env::current_dir()?) {
            Ok(versions) => serde_json::to_value(versions)?,
            Err(error) => {
                eprintln!("Rust, Cargo and Clippy must be installed: {error:#}");
                std::process::exit(3);
            }
        },
        "analyze" => serde_json::to_value(analyze::analyze(&request))?,
        "tokenize" => serde_json::to_value(tokens::tokenize(&request))?,
        other => bail!("Unknown command {other}"),
    };
    serde_json::to_writer(std::io::stdout().lock(), &response)?;
    std::io::stdout().flush()?;
    Ok(())
}
