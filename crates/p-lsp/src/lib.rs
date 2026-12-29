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
    srv.run(reader, writer)?;
    Ok(srv.exit_code())
}
