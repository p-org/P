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

use p_diag::{Diagnostic, DiagnosticBag};
use p_span::SourceMap;
use p_syntax::ast::ProgramFile;

pub(crate) fn with_did_you_mean<'a>(
    diag: Diagnostic,
    query: &str,
    candidates: impl IntoIterator<Item = &'a str>,
) -> Diagnostic {
    let mut cands: Vec<&'a str> = candidates.into_iter().collect();
    cands.sort_unstable();
    cands.dedup();
    if let Some(suggestion) = p_syntax::did_you_mean(query, cands) {
        diag.with_help(format!("did you mean '{suggestion}'?"))
    } else {
        diag
    }
}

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

    #[test]
    fn emits_did_you_mean_help_on_undefined_symbols() {
        let src = r#"
type tRequest = int;
event eWrite: int;
machine Server {
    var count: int;
    fun helper() {}
    start state Ready {
        entry {
            var r: tReqeust;
            count = coumt + 1;
            helpre();
            goto Reayd;
        }
        on eWirte do {}
    }
}
"#;
        let mut sm = SourceMap::new();
        let fid = sm.add_file("typo.p", src);
        let parsed = p_syntax::parse(fid, src);
        assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
        let (_prog, diag) = analyze(&sm, &[parsed.file], true);
        let helps: Vec<&str> = diag
            .diagnostics
            .iter()
            .filter_map(|d| d.help.as_deref())
            .collect();
        assert!(
            helps.iter().any(|h| h.contains("tRequest")),
            "expected tRequest suggestion in {helps:?}"
        );
        assert!(
            helps.iter().any(|h| h.contains("count")),
            "expected count suggestion in {helps:?}"
        );
        assert!(
            helps.iter().any(|h| h.contains("helper")),
            "expected helper suggestion in {helps:?}"
        );
        assert!(
            helps.iter().any(|h| h.contains("Ready")),
            "expected Ready suggestion in {helps:?}"
        );
        assert!(
            helps.iter().any(|h| h.contains("eWrite")),
            "expected eWrite suggestion in {helps:?}"
        );
    }

    #[test]
    fn validates_proof_names_records_verif_index_and_enforces_ghost_holes() {
        // 1. Valid verification program records SymbolRef::Invariant and SymbolRef::Group
        //    and allows machine-method foreign requires/ensures referencing fields/this.
        let valid_src = r#"
machine Node {
    var val: int;
    fun Pick(x: int) return (r: int);
        requires x >= val;
        ensures r >= this.val;
    start state S {}
}
invariant top_inv: forall (n: Node) :: n.val >= 0;
Lemma helpers {
    invariant nonneg: forall (n: Node) :: n.val >= 0;
}
Proof P {
    prove top_inv using helpers_nonneg;
    prove helpers;
}
"#;
        let mut sm = SourceMap::new();
        let fid = sm.add_file("verif_ok.p", valid_src);
        let parsed = p_syntax::parse(fid, valid_src);
        assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
        let (prog, diag) = analyze(&sm, &[parsed.file], true);
        assert!(
            !diag.has_errors(),
            "unexpected errors: {:?}",
            diag.diagnostics
        );
        assert!(
            prog.index
                .definition_of(SymbolRef::Invariant(InvariantId(0)))
                .is_some()
        );
        assert!(
            prog.index
                .definition_of(SymbolRef::Invariant(InvariantId(1)))
                .is_some()
        );
        assert!(
            prog.index
                .definition_of(SymbolRef::Group(GroupId(0)))
                .is_some()
        );

        // 2. Unknown target/premise/exclude in Proof emits E0454 with did_you_mean.
        let bad_proof_src = r#"
invariant safety_inv: true;
Proof Bad {
    prove safety_niv using unknown_prem except missing_exc;
}
"#;
        let fid2 = sm.add_file("bad_proof.p", bad_proof_src);
        let parsed2 = p_syntax::parse(fid2, bad_proof_src);
        assert!(parsed2.errors.is_empty(), "{:?}", parsed2.errors);
        let (_prog2, diag2) = analyze(&sm, &[parsed2.file], true);
        let proof_errs: Vec<_> = diag2
            .diagnostics
            .iter()
            .filter(|d| d.code == Some(p_diag::codes::E_PROOF_ERROR))
            .collect();
        assert_eq!(
            proof_errs.len(),
            3,
            "expected 3 E0454 errors: {proof_errs:?}"
        );
        assert!(
            proof_errs[0]
                .help
                .as_deref()
                .is_some_and(|h| h.contains("safety_inv")),
            "expected did_you_mean safety_inv, got {:?}",
            proof_errs[0].help
        );

        // 3. Ghost isolation holes: Insert/Add/Remove lvalue index reads ghost var, and raise eGhost.
        let ghost_src = r#"
ghost event eGhost;
machine M {
    ghost var gIdx: int;
    var nestedSeq: map[int, seq[int]];
    var nestedSet: map[int, set[int]];
    start state S {
        entry {
            nestedSeq[gIdx] += (0, 1);
            nestedSet[gIdx] += (1);
            nestedSet[gIdx] -= 1;
            raise eGhost;
        }
    }
}
"#;
        let fid3 = sm.add_file("ghost_holes.p", ghost_src);
        let parsed3 = p_syntax::parse(fid3, ghost_src);
        assert!(parsed3.errors.is_empty(), "{:?}", parsed3.errors);
        let (_prog3, diag3) = analyze(&sm, &[parsed3.file], true);
        let ghost_errs: Vec<_> = diag3
            .diagnostics
            .iter()
            .filter(|d| d.code == Some(p_diag::codes::E_GHOST_ISOLATION))
            .collect();
        assert_eq!(
            ghost_errs.len(),
            4,
            "expected 4 E_GHOST_ISOLATION errors (insert/add/remove lvalue index + raise eGhost), got: {:?}",
            diag3.diagnostics
        );
    }
}
