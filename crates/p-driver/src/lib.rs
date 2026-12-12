#![forbid(unsafe_code)]
//! Host-abstracted command driver and versioned JSON output for P 4.0.

use p_diag::{Diagnostic, JsonDiagnostic};
use p_project::ProjectManifest;
use p_sema::Program;
use p_span::SourceMap;
use serde::Serialize;

pub const JSON_SCHEMA_VERSION: u32 = 1;

/// Abstraction over console, filesystem, and environment so core commands run in native,
/// in-memory test, LSP, and `wasm32` hosts unchanged.
pub trait Host {
    fn read_to_string(&self, path: &str) -> Result<String, String>;
    fn write_stdout(&mut self, text: &str);
    fn write_stderr(&mut self, text: &str);
}

#[derive(Debug, Serialize)]
pub struct CompileReport {
    pub schema_version: u32,
    pub ok: bool,
    pub diagnostics: Vec<JsonDiagnostic>,
}

/// Renders diagnostics into a versioned JSON report.
pub fn build_compile_report(sm: &SourceMap, diagnostics: &[Diagnostic]) -> CompileReport {
    let ok = diagnostics
        .iter()
        .all(|d| d.severity != p_diag::Severity::Error);
    CompileReport {
        schema_version: JSON_SCHEMA_VERSION,
        ok,
        diagnostics: diagnostics.iter().map(|d| d.to_json(sm)).collect(),
    }
}

/// Serializes a [`CompileReport`] to JSON.
pub fn compile_report_json(sm: &SourceMap, diagnostics: &[Diagnostic]) -> String {
    serde_json::to_string_pretty(&build_compile_report(sm, diagnostics))
        .expect("CompileReport serialization cannot fail")
}

/// Placeholder pipeline hook linking `p-project` and `p-sema` (expanded in Phase 1).
pub fn analyze_manifest(
    sm: &SourceMap,
    _manifest: &ProjectManifest,
    continue_on_error: bool,
) -> (Program, p_diag::DiagnosticBag) {
    p_sema::analyze(sm, &[], continue_on_error)
}

/// Entrypoint invoked by `p-cli` (Phase 1 CLI commands will expand here).
pub fn run_cli<I: IntoIterator<Item = String>>(args: I) -> i32 {
    let args: Vec<String> = args.into_iter().collect();
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!(
            "p {} (Rust P 4.0 clean-room rewrite — Phase 0)",
            env!("CARGO_PKG_VERSION")
        );
        return 0;
    }
    println!(
        "p {} — P 4.0 Rust toolchain (Phase 0 scaffold; see Docs/p4-rust/IMPLEMENTATION_PLAN.md)",
        env!("CARGO_PKG_VERSION")
    );
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_versioned_json_compile_report() {
        let mut sm = SourceMap::new();
        let fid = sm.add_file("a.p", "event eA;");
        let diag = Diagnostic::error(p_span::Span::new(fid, 6, 8), "duplicate event 'eA'")
            .with_code("E0101")
            .with_help("rename one of the declarations");
        let json = compile_report_json(&sm, &[diag]);
        let val: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(val["schema_version"], 1);
        assert_eq!(val["ok"], false);
        assert_eq!(val["diagnostics"][0]["code"], "E0101");
        assert_eq!(val["diagnostics"][0]["span"]["line"], 1);
        assert_eq!(val["diagnostics"][0]["span"]["col"], 7);
    }
}
