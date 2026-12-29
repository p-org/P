#![forbid(unsafe_code)]
//! LSP 3.17 JSON-RPC 2.0 language server for P 4.0 (`p lsp`).
//!
//! Powered directly by `p-sema::SemanticIndex`, `p-lint`, and `p-syntax::fmt` with zero
//! mutations to `p-sema` internals.

use std::io::{BufRead, Write};

/// Runs the LSP 3.17 JSON-RPC stdio loop over arbitrary `BufRead` / `Write` streams
/// (stub to be implemented by Specialist `W4-A`).
pub fn run_stdio_server<R: BufRead, W: Write>(_reader: R, _writer: W) -> Result<(), String> {
    Ok(())
}
