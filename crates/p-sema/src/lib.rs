#![forbid(unsafe_code)]
//! Arena-indexed typed HIR and multi-error semantic analyzer for P (Phase 1 implementation pending).

use p_diag::DiagnosticBag;
use p_span::SourceMap;
use p_syntax::ast::ProgramFile;
use rustc_hash::FxHashMap;
use smol_str::SmolStr;

/// Placeholder typed HIR container for Phase 1 semantic analysis.
#[derive(Debug, Default)]
pub struct Program {
    pub files: usize,
    pub symbols: FxHashMap<SmolStr, u32>,
}

/// Runs semantic analysis over parsed files (Phase 1 stub).
pub fn analyze(
    _sm: &SourceMap,
    files: &[ProgramFile],
    continue_on_error: bool,
) -> (Program, DiagnosticBag) {
    let bag = DiagnosticBag::new(continue_on_error);
    (
        Program {
            files: files.len(),
            symbols: FxHashMap::default(),
        },
        bag,
    )
}
