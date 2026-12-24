//! `cargo xtask`: command line of the repository automation.
//!
//! Responsibilities: parse `trace [--check]`, locate the repository and report
//! errors through the exit status.
//!
//! Does not own: the generator, which is the `xtask` library.
//!
//! Dependencies: the `xtask` library.
//!
//! Constraints: must run from a build of this checkout, because the repository
//! root is fixed at compile time.

#![forbid(unsafe_code)]

use std::path::Path;
use std::process::ExitCode;

use xtask::{OUTPUT, TraceError, check, generate};

/// Exit status 0 on success, 1 for invalid or stale input or bad arguments.
fn main() -> ExitCode {
    // This crate is at `<root>/crates/xtask`.
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["trace"] => write(&root),
        ["trace", "--check"] => check(&root).map_err(|e| e.to_string()),
        _ => Err("usage: cargo xtask trace [--check]".to_owned()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

/// Generates the matrix and replaces [`OUTPUT`] under `root`.
///
/// Fails if generation fails or the file cannot be written.
fn write(root: &Path) -> Result<(), String> {
    let matrix = generate(root).map_err(|e: TraceError| e.to_string())?;
    std::fs::write(root.join(OUTPUT), matrix).map_err(|e| format!("{OUTPUT}: {e}"))
}
