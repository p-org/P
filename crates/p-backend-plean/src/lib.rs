#![forbid(unsafe_code)]
//! OS `lake` / `leanchecker` orchestrator for `PLean` deductive verification (Contract 3).
//!
//! Supports both:
//! - **Non-clobbering 3-layer export (`p export --lean`)**: writes **ONLY** `<out_dir>/Protocol.lean`,
//!   preserving user-owned companion files (`Spec.lean`, `Lemmas.lean`, `Steps/*.lean`, `Verify.lean`).
//! - **Deductive verification (`p verify [--auto]`)**: prepares a standalone Lake workspace pinned
//!   to `leanprover/lean4:v4.36.0` and `<plean_root>/.lake/build/bin` (`z3`/`cvc5`), runs bounded
//!   `PVERIFY_JOBS=<jobs> lake build` + `lake env leanchecker`, and parses `.lake/pverify/<Mod>.txt`
//!   verdicts and `-- @p-span` locations into [`VerifyReport`].

pub mod parser;
pub mod runner;
pub mod workspace;

use std::path::PathBuf;

use p_diag::{Diagnostic, Severity, codes};
use p_driver::verify::{VerifyAssumptions, VerifyReport};
use p_driver::{CompileOptions, Host, compile};
use p_plean_emit::{EmitOptions, EmittedLean, emit_protocol_lean};
use p_span::SourceMap;

pub use crate::parser::{
    LeanSpanMarker, ParsedPVerifyOutput, SpanIndex, build_verify_report, is_aside_obligation_name,
    parse_lean_error_diagnostics, parse_pverify_text, parse_span_markers,
};
pub use crate::runner::{
    build_plean_path, resolve_lake_binary, run_prepared_workspace, verify_emitted_lean,
};
pub use crate::workspace::{
    DEFAULT_TSTACK_KB, LEAN_TOOLCHAIN, LakeLibSpec, PreparedWorkspace, export_lean,
    prepare_workspace, render_auto_verify_lean, render_lakefile, sanitize_module_name,
};

/// Options controlling `p export --lean` and `p verify`.
#[derive(Debug, Clone)]
pub struct PLeanBackendOptions {
    pub plean_root: PathBuf,
    pub out_dir: PathBuf,
    pub module_name: Option<String>,
    pub auto_verify: bool,
    pub jobs: usize,
    pub tstack_kb: Option<usize>,
    pub json: bool,
}

impl Default for PLeanBackendOptions {
    fn default() -> Self {
        Self {
            plean_root: PathBuf::from("/home/antigravity/p-org/PLean"),
            out_dir: PathBuf::from("PGenerated/PLean"),
            module_name: None,
            auto_verify: false,
            jobs: 2,
            tstack_kb: Some(DEFAULT_TSTACK_KB),
            json: false,
        }
    }
}

/// Output of compiling a P project and exporting read-only `Protocol.lean`.
#[derive(Debug)]
pub struct ProjectExportOutput {
    pub ok: bool,
    pub module_name: String,
    pub protocol_lean_path: Option<PathBuf>,
    pub emitted: Option<EmittedLean>,
    pub source_map: SourceMap,
    pub diagnostics: Vec<Diagnostic>,
}

/// Returns the default `PLean` verification assumptions (`unbounded_Z`, `fifo`).
pub fn default_assumptions() -> VerifyAssumptions {
    VerifyAssumptions::default()
}

/// Constructs an empty [`VerifyReport`] for `module`.
pub fn empty_report(module: impl Into<String>) -> VerifyReport {
    VerifyReport::new(module)
}

/// Compiles a P project through `host`, emits read-only `Protocol.lean` via `p-plean-emit`,
/// and writes **ONLY** `<out_dir>/Protocol.lean` (never clobbering companion proof files).
pub fn export_project_to_lean(
    host: &dyn Host,
    compile_opts: &CompileOptions,
    backend_opts: &PLeanBackendOptions,
) -> ProjectExportOutput {
    let mut eff_compile = compile_opts.clone();
    eff_compile.inline_helpers = true;

    let compiled = compile(host, &eff_compile);
    let module_name = resolve_module_name(
        backend_opts.module_name.as_deref(),
        compile_opts.project_name.as_deref(),
        compiled.project.as_ref().map(|p| p.name.as_str()),
    );

    let mut diagnostics = compiled.diagnostics;
    let Some(core_ir) = compiled.core_ir else {
        return ProjectExportOutput {
            ok: false,
            module_name,
            protocol_lean_path: None,
            emitted: None,
            source_map: compiled.source_map,
            diagnostics,
        };
    };

    if !compiled.ok {
        return ProjectExportOutput {
            ok: false,
            module_name,
            protocol_lean_path: None,
            emitted: None,
            source_map: compiled.source_map,
            diagnostics,
        };
    }

    let emit_opts = EmitOptions {
        module_name: module_name.clone(),
        emit_span_markers: true,
        auto_machine_kind_invariants: true,
    };
    let emitted = emit_protocol_lean(&compiled.source_map, &core_ir, &emit_opts);
    diagnostics.extend(emitted.diagnostics.clone());

    if diagnostics.iter().any(|d| d.severity == Severity::Error) {
        return ProjectExportOutput {
            ok: false,
            module_name,
            protocol_lean_path: None,
            emitted: Some(emitted),
            source_map: compiled.source_map,
            diagnostics,
        };
    }

    match export_lean(&emitted, &backend_opts.out_dir) {
        Ok(path) => ProjectExportOutput {
            ok: true,
            module_name,
            protocol_lean_path: Some(path),
            emitted: Some(emitted),
            source_map: compiled.source_map,
            diagnostics,
        },
        Err(err) => {
            diagnostics.push(Diagnostic::bare_error(err).with_code(codes::V_TOOLCHAIN_ERROR));
            ProjectExportOutput {
                ok: false,
                module_name,
                protocol_lean_path: None,
                emitted: Some(emitted),
                source_map: compiled.source_map,
                diagnostics,
            }
        }
    }
}

/// Compiles a P project through `host`, emits read-only `Protocol.lean`, prepares the standalone
/// Lake workspace (`--auto` or companion `Verify.lean`), runs bounded `lake build` +
/// `lake env leanchecker`, and returns a structured [`VerifyReport`].
pub fn verify_p_project(
    host: &dyn Host,
    compile_opts: &CompileOptions,
    backend_opts: &PLeanBackendOptions,
) -> VerifyReport {
    let mut eff_compile = compile_opts.clone();
    eff_compile.inline_helpers = true;

    let compiled = compile(host, &eff_compile);
    let module_name = resolve_module_name(
        backend_opts.module_name.as_deref(),
        compile_opts.project_name.as_deref(),
        compiled.project.as_ref().map(|p| p.name.as_str()),
    );

    let mode = if backend_opts.auto_verify {
        "auto".to_string()
    } else {
        "companion".to_string()
    };

    let mut all_diags = compiled.diagnostics;
    let Some(core_ir) = compiled.core_ir else {
        let mut report = VerifyReport::new(module_name);
        report.mode = mode;
        report.diagnostics = all_diags
            .iter()
            .map(|d| d.to_json(&compiled.source_map))
            .collect();
        return report;
    };

    if !compiled.ok {
        let mut report = VerifyReport::new(module_name);
        report.mode = mode;
        report.diagnostics = all_diags
            .iter()
            .map(|d| d.to_json(&compiled.source_map))
            .collect();
        return report;
    }

    let emit_opts = EmitOptions {
        module_name: module_name.clone(),
        emit_span_markers: true,
        auto_machine_kind_invariants: true,
    };
    let emitted = emit_protocol_lean(&compiled.source_map, &core_ir, &emit_opts);
    all_diags.extend(emitted.diagnostics.clone());

    if all_diags.iter().any(|d| d.severity == Severity::Error) {
        let mut report = VerifyReport::new(module_name);
        report.mode = mode;
        report.diagnostics = all_diags
            .iter()
            .map(|d| d.to_json(&compiled.source_map))
            .collect();
        return report;
    }

    let mut report = verify_emitted_lean(&emitted, backend_opts);
    // Preserve any non-error compile/emit warnings in the final report.
    let mut prefix_diags: Vec<_> = all_diags
        .iter()
        .map(|d| d.to_json(&compiled.source_map))
        .collect();
    prefix_diags.extend(report.diagnostics);
    report.diagnostics = prefix_diags;
    report
}

fn resolve_module_name(
    backend_override: Option<&str>,
    compile_project_name: Option<&str>,
    resolved_project_name: Option<&str>,
) -> String {
    let raw = backend_override
        .filter(|s| !s.trim().is_empty())
        .or_else(|| compile_project_name.filter(|s| !s.trim().is_empty()))
        .or_else(|| resolved_project_name.filter(|s| !s.trim().is_empty()))
        .unwrap_or("Protocol");
    sanitize_module_name(raw)
}
