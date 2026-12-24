//! `xtask`: repository automation, currently the traceability matrix.
//!
//! Responsibilities: generate `docs/traceability.md` from the documents in
//! `docs/` and the doc comments under `crates/`, and reject broken links
//! between them.
//!
//! Does not own: the documents it reads, or running the tests it lists.
//!
//! Dependencies: `syn` and `proc-macro2` for parsing Rust; `std` otherwise.
//!
//! Constraints: developer tool; single-threaded, blocking file I/O. The output
//! depends only on file contents, so the staleness check is reliable.

#![forbid(unsafe_code)]

mod comments;
mod docs;
mod matrix;
mod scan;

use std::fmt::Display;
use std::path::Path;

pub use matrix::{OUTPUT, check, generate};
pub use scan::{Tag, TagKind, scan};

/// Why the matrix cannot be generated or is not up to date.
///
/// Owns its message.
///
/// # Thread safety
///
/// `Send` and `Sync`.
#[derive(Debug)]
pub struct TraceError(String);

impl TraceError {
    /// Error at a 1-based `line` of `file`, formatted as `file:line: message`.
    fn at(file: &Path, line: usize, message: impl Display) -> Self {
        Self(format!("{}:{line}: {message}", file.display()))
    }

    /// Error that concerns a whole file or the whole repository.
    fn new(message: impl Display) -> Self {
        Self(message.to_string())
    }
}

impl Display for TraceError {
    /// Writes the message; fails only if the formatter fails.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for TraceError {}
