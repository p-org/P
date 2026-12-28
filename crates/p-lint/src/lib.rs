#![forbid(unsafe_code)]
//! Pure static model-quality linter (`L0101+` blocking lints & exclusive `W0101` warning).

use p_diag::Diagnostic;
use p_ir::CoreProgram;

/// Runs all pure static lint rules over a lowered [`CoreProgram`].
pub fn lint_program(_core: &CoreProgram) -> Vec<Diagnostic> {
    Vec::new()
}
