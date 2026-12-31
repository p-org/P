#![forbid(unsafe_code)]
//! LSP 3.17 JSON-RPC 2.0 language server for P 4.0 (`p lsp`).
//!
//! Powered directly by `p-sema::SemanticIndex`, `p-lint`, and `p-syntax::fmt` with zero
//! mutations to `p-sema` internals.

pub mod analysis;
pub mod features;
pub mod protocol;
pub mod server;

use std::io::{BufRead, Write};
use std::path::PathBuf;

pub use server::LspServer;

/// Runs the LSP 3.17 JSON-RPC 2.0 stdio loop over arbitrary `BufRead` / `Write` streams.
pub fn run_stdio_server<R: BufRead, W: Write>(reader: R, writer: W) -> Result<(), String> {
    let mut srv = LspServer::new();
    srv.run(reader, writer)
}

/// Runs the LSP 3.17 JSON-RPC 2.0 stdio loop and returns the LSP §3.1.2 exit status
/// (`0` if `shutdown` preceded `exit`, `1` if `exit` arrived without prior `shutdown`).
pub fn run_stdio_server_with_exit_code<R: BufRead, W: Write>(
    reader: R,
    writer: W,
) -> Result<i32, String> {
    let mut srv = LspServer::new();
    srv.workspace.library_folder = library_folder();
    srv.run(reader, writer)?;
    Ok(srv.exit_code())
}

/// `~/.cache/p4/std-4.0.0`, or the same in `$XDG_CACHE_HOME`.
fn library_folder() -> Option<PathBuf> {
    let folder = |name: &str| std::env::var_os(name).filter(|folder| !folder.is_empty());
    let cache = (folder("XDG_CACHE_HOME").map(PathBuf::from))
        .or_else(|| Some(PathBuf::from(folder("HOME")?).join(".cache")))?;
    let name = concat!("std-", env!("CARGO_PKG_VERSION"));
    Some(cache.join("p4").join(name))
}
