//! Pure static `p-lint` integration for `p-checker`.

use p_diag::{Diagnostic, JsonDiagnostic};
use p_ir::CoreProgram;
use p_span::SourceMap;

/// Result of running static model-quality lints before or alongside checking.
#[derive(Debug, Clone, Default)]
pub struct LintOutcome {
    pub diagnostics: Vec<Diagnostic>,
    pub json_diagnostics: Vec<JsonDiagnostic>,
    pub has_blocking: bool,
}

/// Runs `p_lint::lint_program(core)` and converts diagnostics into Contract 2 `JsonDiagnostic`s.
pub fn run_lints(core: &CoreProgram, sm: Option<&SourceMap>) -> LintOutcome {
    let diagnostics = p_lint::lint_program(core);
    let has_blocking = p_lint::has_blocking_lints(&diagnostics);
    let empty_sm = SourceMap::new();
    let map_ref = sm.unwrap_or(&empty_sm);
    let json_diagnostics = diagnostics.iter().map(|d| d.to_json(map_ref)).collect();
    LintOutcome {
        diagnostics,
        json_diagnostics,
        has_blocking,
    }
}
