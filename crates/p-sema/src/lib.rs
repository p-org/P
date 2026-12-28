#![forbid(unsafe_code)]
//! Arena-indexed typed HIR, `SemanticIndex`, and P 3.0+ multi-error semantic analyzer.

pub mod check;
pub mod env;
pub mod hir;
pub mod index;
pub mod module_algebra;
pub mod param;
pub mod ty;
pub mod verif;

use p_diag::DiagnosticBag;
use p_span::SourceMap;
use p_syntax::ast::ProgramFile;

pub use crate::hir::{
    AxiomId, ConstVal, EVENT_HALT, EVENT_NULL, EnumElemId, EnumId, EventId, EventSetId,
    ForeignTypeId, FunId, GroupId, ImplId, InitId, InterfaceId, InvariantId, MachineId, ModuleId,
    ModuleInfo, Program, ProofId, PureId, StateId, TestId, TypeDefId, VarId,
};
pub use crate::index::{SemanticIndex, SymbolRef};
pub use crate::ty::{PType, TypeId};
pub use p_syntax::ast::{
    BinOp, CastKind, InvariantGroupKind, MachineKind, QuantKind, TWise, Temperature, UnaryOp,
};

/// Runs full 4-pass semantic analysis over parsed P source files.
///
/// - `continue_on_error = true`: P 3.0+ collecting mode (default) with `PType::Error` cascade
///   suppression and per-item isolation.
/// - `continue_on_error = false`: `--strict-errors` (`-se`) mode, aborting on the first error.
pub fn analyze(
    _sm: &SourceMap,
    files: &[ProgramFile],
    continue_on_error: bool,
) -> (Program, DiagnosticBag) {
    let mut diag = DiagnosticBag::new(continue_on_error);
    let mut prog = Program {
        files: files.len(),
        ..Default::default()
    };

    let _ = run_passes(files, &mut prog, &mut diag);
    prog.index.finalize();
    (prog, diag)
}

fn run_passes(
    files: &[ProgramFile],
    prog: &mut Program,
    diag: &mut DiagnosticBag,
) -> Result<(), p_diag::StrictAbort> {
    // Pass 1: Global & machine declaration collection, typedef cycles, type resolution.
    let ast_index = env::collect_declarations(files, prog, diag)?;

    // Pass 2A: Machine structural validation (start state, handler signatures, payload matching).
    check::validate_machines(prog, diag)?;

    // Pass 2B: Function & handler body type-checking (tolerant collecting mode).
    check::check_function_bodies(files, &ast_index, prog, diag)?;

    // Pass 4 (gathering part): Verification declarations (`pure`, `invariant`, `Lemma`/`Theorem`,
    // `axiom`/`paxiom`, `init-holds`, `Proof`, and `ghost` isolation).
    verif::check_verification_and_ghosts(files, &ast_index, prog, diag)?;

    // Gathering -> Analysis boundary: skip call-graph capability propagation and module algebra
    // when earlier passes already recorded errors (prevents partial-AST noise).
    if diag.has_errors() {
        return Ok(());
    }

    // Pass 2C: Capability propagation & `creates` inference.
    check::check_capabilities_and_creates(prog, diag)?;

    if diag.has_errors() {
        return Ok(());
    }

    // Pass 3A: Module algebra well-formedness, test & implementation checks.
    module_algebra::check_modules_and_tests(files, &ast_index, prog, diag)?;

    // Pass 3B: Parametric testing (`param`, `assume`, `pairwise`/`twise`).
    param::check_parametric_tests(files, &ast_index, prog, diag)?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use p_span::SourceMap;

    #[test]
    fn semantic_index_records_defs_refs_and_types() {
        let src = r#"
event ePing: int;
machine Main {
    var count: int;
    start state S {
        on ePing do (v: int) {
            count = v + 1;
        }
    }
}
"#;
        let mut sm = SourceMap::new();
        let fid = sm.add_file("idx.p", src);
        let parsed = p_syntax::parse(fid, src);
        assert!(parsed.errors.is_empty());
        let (prog, diag) = analyze(&sm, &[parsed.file], true);
        assert!(
            !diag.has_errors(),
            "unexpected errors: {:?}",
            diag.diagnostics
        );

        let count_def = src.find("count: int").unwrap() as u32;
        let count_use = src.find("count = v").unwrap() as u32;
        let (_, def_sym) = prog.index.symbol_at(fid, count_def).expect("def symbol");
        let (_, use_sym) = prog.index.symbol_at(fid, count_use).expect("use symbol");
        assert_eq!(def_sym, use_sym);
        assert!(prog.index.definition_of(def_sym).is_some());
        assert!(!prog.index.references_of(def_sym).is_empty());

        let (_, ty_id) = prog.index.type_at(fid, count_use).expect("type at use");
        assert_eq!(prog.types.get(ty_id), &PType::Int);
    }
}
