#![forbid(unsafe_code)]
//! Arena-indexed typed HIR, `SemanticIndex`, and P 3.0+ multi-error semantic analyzer.

pub mod assigned;
pub mod check;
mod conditions;
pub mod constants;
mod definitions;
mod desugar;
pub mod effects;
mod enum_values;
pub mod env;
pub mod hir;
pub mod index;
pub mod literals;
mod methods;
pub mod module_algebra;
mod options;
pub mod param;
pub mod projects;
mod queries;
mod send;
mod slips;
mod switch;
mod test_block;
mod test_system;
pub mod ty;
mod values;
pub mod verif;

use p_diag::{Diagnostic, DiagnosticBag, Severity};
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
    AxiomId, ConstId, ConstVal, EVENT_HALT, EVENT_NULL, EnumElemId, EnumId, EventId, EventSetId,
    ForeignTypeId, FunId, GroupId, ImplId, InitId, InterfaceId, InvariantId, MachineId, ModuleId,
    ModuleInfo, Program, ProofId, PureId, ReachableId, SpecGroupId, StateId, TestId, TypeDefId,
    VarId,
};
pub use crate::index::{SemanticIndex, SymbolRef};
pub use crate::projects::Projects;
pub use crate::ty::{PType, TypeId};
pub use p_syntax::ast::{
    BinOp, BufferKind, CastKind, InvariantGroupKind, MachineKind, QuantKind, TWise, Temperature,
    UnaryOp,
};

/// Runs full 4-pass semantic analysis over parsed P source files.
///
/// - `continue_on_error = true`: P 3.0+ collecting mode (default) with `PType::Error` cascade
///   suppression and per-item isolation.
/// - `continue_on_error = false`: `--strict-errors` (`-se`) mode, aborting on the first error.
pub fn analyze(
    sm: &SourceMap,
    files: &[ProgramFile],
    continue_on_error: bool,
) -> (Program, DiagnosticBag) {
    analyze_projects(sm, files.to_vec(), Projects::default(), continue_on_error)
}

/// Like [`analyze`], for the files of several projects, each with its own names.
pub fn analyze_projects(
    sm: &SourceMap,
    mut files: Vec<ProgramFile>,
    mut projects: Projects,
    continue_on_error: bool,
) -> (Program, DiagnosticBag) {
    let mut diag = DiagnosticBag::new(continue_on_error);
    let entered = projects.enter(&mut files, &mut diag);
    let mut prog = Program {
        files: files.len(),
        projects,
        ..Default::default()
    };
    if entered.is_ok() {
        let _ = run_passes(&files, &mut prog, &mut diag);
    }
    projects::record_imports(&mut prog);
    prog.index.finalize();
    let _ = projects::check_use_of_tests(&prog, &mut diag);
    prog.projects.explain(sm, &mut diag.diagnostics);
    // The users of a project cannot do anything about a warning in it.
    diag.diagnostics.retain(|d| {
        let place = d.primary_span().map(|span| span.file);
        let is_in_other = place.is_some_and(|file| prog.projects.is_of_other_project(file));
        d.severity == Severity::Error || !is_in_other
    });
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

    // Pass 2B for tests: the arguments of the driver and of the specs.
    test_block::check_test_arguments(files, &ast_index, prog, diag)?;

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
    conditions::check_code_without_effects(prog, diag)?;

    // Pass 2D: What each machine can send, and sends that its `sends` list does not allow.
    effects::infer_send_sets(prog, diag)?;
    effects::check_monitor_handlers(prog, diag);
    effects::check_that_targets_take_events(prog, diag)?;

    if diag.has_errors() {
        return Ok(());
    }

    // Pass 3A: Module algebra well-formedness, test & implementation checks.
    module_algebra::check_modules_and_tests(files, &ast_index, prog, diag)?;

    // Pass 3B: Parametric testing (`param`, `assume`, `pairwise`/`twise`).
    param::check_parametric_tests(files, &ast_index, prog, diag)?;

    if !diag.has_errors() {
        prog.unassigned = assigned::unassigned_vars(prog);
    }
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
    fn an_event_that_the_target_never_takes_is_followed_into_a_helper() {
        let src = "event eGo; event eStop;
            machine Server { start state S { on eGo do { } } }
            fun tell(s: Server, what: event) { send s, what; }
            machine Main { start state S { entry {
                var s: Server; s = new Server();
                tell(s, eGo); tell(s, eStop); send s, eStop;
            } } }";
        let mut sm = SourceMap::new();
        let fid = sm.add_file("send.p", src);
        let parsed = p_syntax::parse(fid, src);
        let (_, diag) = analyze(&sm, &[parsed.file], true);
        let labels = |d: &Diagnostic| -> Vec<(&str, String)> {
            let at = |s: p_span::Span| &src[s.start as usize..s.end as usize];
            let labels = d.labels.iter();
            (labels.map(|l| (at(l.span), l.message.clone().unwrap_or_default()))).collect()
        };
        let found: Vec<_> = diag.diagnostics.iter().map(labels).collect();
        let none = String::new;
        let declared = ("Server", "'Server' is declared here".to_string());
        let sent = ("send s, what;", "the event is sent here".to_string());
        assert_eq!(
            found,
            [
                vec![("tell(s, eStop);", none()), declared.clone(), sent],
                vec![("send s, eStop;", none()), declared],
            ]
        );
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
lemma helpers {
    invariant nonneg: forall (n: Node) :: n.val >= 0;
}
proof P {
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
            nestedSeq[gIdx].insert(0, 1);
            nestedSet[gIdx].add(1);
            nestedSet[gIdx].remove(1);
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

    fn analyze_src(src: &str) -> (hir::Program, p_diag::DiagnosticBag) {
        let mut sm = SourceMap::new();
        let fid = sm.add_file("sema_test.p", src);
        let parsed = p_syntax::parse(fid, src);
        assert!(
            parsed.errors.is_empty(),
            "unexpected parse errors: {:?}",
            parsed.errors
        );
        analyze(&sm, &[parsed.file], true)
    }

    fn has_code(diag: &p_diag::DiagnosticBag, code: &str) -> bool {
        diag.diagnostics.iter().any(|d| d.code == Some(code))
    }

    #[test]
    fn sema1_declared_creates_propagates_to_machine_and_monitor_purity() {
        let ok_src = r#"
interface IWorker();
machine Worker { start state S {} }

machine Host {
    fun spawn() creates IWorker;
    start state S {
        entry { spawn(); }
    }
}
"#;
        let (prog, diag) = analyze_src(ok_src);
        assert!(!diag.has_errors(), "{:?}", diag.diagnostics);
        let host_mid = prog.machine_by_name["Host"];
        let iworker_iid = prog.interface_by_name["IWorker"];
        assert!(
            prog.machines[host_mid.0 as usize]
                .creates
                .contains(&iworker_iid),
            "Host.creates must include declared_creates IWorker"
        );
        let spawn_fid = prog.machines[host_mid.0 as usize].fun_by_name["spawn"];
        assert!(prog.funs[spawn_fid.0 as usize].caps.can_create);

        let bad_mon_src = r#"
event eDummy;
interface IWorker();
fun spawnGlobal() creates IWorker;

spec BadMon observes eDummy {
    start state Idle {
        entry { spawnGlobal(); }
    }
}
"#;
        let (_prog2, diag2) = analyze_src(bad_mon_src);
        assert!(
            has_code(&diag2, p_diag::codes::E_SPEC_PURITY),
            "spec calling global fun with `creates IWorker` must fail E_SPEC_PURITY: {:?}",
            diag2.diagnostics
        );
    }

    #[test]
    fn sema2_forbids_goto_and_raise_in_non_void_functions_and_helpers() {
        let direct_src = r#"
event ePing;
machine M {
    fun badGoto(): int {
        goto Done;
    }
    fun badRaise(): int {
        raise ePing;
    }
    start state S {
        on ePing do {}
    }
    state Done {}
}
"#;
        let (_prog, diag) = analyze_src(direct_src);
        let cap_errs = diag
            .diagnostics
            .iter()
            .filter(|d| d.code == Some(p_diag::codes::E_FUN_CAPABILITY))
            .count();
        let ret_errs = diag
            .diagnostics
            .iter()
            .filter(|d| d.code == Some(p_diag::codes::E_INVALID_RETURN))
            .count();
        assert_eq!(
            cap_errs, 2,
            "expected 2 E_FUN_CAPABILITY: {:?}",
            diag.diagnostics
        );
        assert_eq!(
            ret_errs, 2,
            "surely_returns must not accept illegal goto/raise as return: {:?}",
            diag.diagnostics
        );

        let transitive_src = r#"
machine M {
    fun jump() { goto Done; }
    fun caller(): int {
        jump();
        return 1;
    }
    start state S {}
    state Done {}
}
"#;
        let (_prog2, diag2) = analyze_src(transitive_src);
        assert!(
            has_code(&diag2, p_diag::codes::E_FUN_CAPABILITY),
            "transitive goto from non-void fun must fail E_FUN_CAPABILITY: {:?}",
            diag2.diagnostics
        );
    }

    #[test]
    fn sema3_break_in_a_receive_case_needs_a_loop_around_it() {
        let bad_src = r#"
event ePing;
machine M {
    start state S {
        entry {
            receive {
                case ePing {
                    break;
                }
            }
        }
    }
}
"#;
        let (_prog, diag) = analyze_src(bad_src);
        assert!(
            has_code(&diag, p_diag::codes::E_INVALID_LOOP_CTRL),
            "break in a receive case without a loop must fail: {:?}",
            diag.diagnostics
        );

        let ok_src = r#"
event ePing;
machine M {
    start state S {
        entry {
            while (true) {
                receive {
                    case ePing {
                        while (true) {
                            break;
                        }
                        break;
                    }
                }
            }
        }
    }
}
"#;
        let (_prog2, diag2) = analyze_src(ok_src);
        assert!(
            !diag2.has_errors(),
            "break leaves the loop around the receive: {:?}",
            diag2.diagnostics
        );
    }

    #[test]
    fn sema4_rejects_omitted_nullable_payload_arguments() {
        let bad_src = r#"
event eNeedMachine: machine;
machine Worker(m: machine) {
    start state S {
        entry {}
    }
}
machine M {
    start state S {
        entry {
            var w: Worker;
            w = new Worker();
            send this, eNeedMachine;
        }
        on eNeedMachine do (m: machine) {}
    }
}
"#;
        let (_prog, diag) = analyze_src(bad_src);
        let arity_errs = diag
            .diagnostics
            .iter()
            .filter(|d| d.code == Some(p_diag::codes::E_ARITY_MISMATCH))
            .count();
        assert_eq!(
            arity_errs, 2,
            "expected 2 E_ARITY_MISMATCH: {:?}",
            diag.diagnostics
        );

        let ok_src = r#"
event eNeedMachine: machine;
machine Worker(m: machine) {
    start state S {
        entry {}
    }
}
machine M {
    start state S {
        entry {
            var w: Worker;
            w = new Worker(null);
            send this, eNeedMachine, null;
        }
        on eNeedMachine do (m: machine) {}
    }
}
"#;
        let (_prog2, diag2) = analyze_src(ok_src);
        assert!(!diag2.has_errors(), "{:?}", diag2.diagnostics);
    }

    #[test]
    fn sema5_sema6_sema7_sema16_module_algebra_soundness() {
        // SEMA-5: assert monitor observes event not in inner module's sends.
        let sema5_src = r#"
event eSent;
event eNeverSent;
machine M sends eSent; {
    start state S {}
}
spec Mon observes eNeverSent {
    start state I { on eNeverSent do {} }
}
module BadAssert = assert Mon in { M };
"#;
        let (_p5, d5) = analyze_src(sema5_src);
        assert!(
            has_code(&d5, p_diag::codes::E_MODULE_ERROR),
            "SEMA-5 expected E_MODULE_ERROR: {:?}",
            d5.diagnostics
        );

        // SEMA-6: hidee eSecret when exported event has universal (`any`) payload permissions.
        let sema6_src = r#"
event eSecret;
event ePub: any;
machine M receives ePub, eSecret; sends ePub, eSecret; {
    start state S {
        entry { new M(); }
    }
}
module BadHide = hidee eSecret in { M };
"#;
        let (_p6, d6) = analyze_src(sema6_src);
        assert!(
            d6.diagnostics.iter().any(|d| {
                d.code == Some(p_diag::codes::E_HIDDEN_EVENT_CONFLICT)
                    && d.message.contains("payload")
            }),
            "SEMA-6 expected payload permission E_HIDDEN_EVENT_CONFLICT: {:?}",
            d6.diagnostics
        );

        // SEMA-7: compose checks constructor payload permissions against peer's private events.
        let sema7_src = r#"
event eSecret;
event ePub;
interface ILeak(any) receives ePub;
machine M1 receives ePub; sends ePub; {
    start state S {
        entry (x: any) {}
    }
}
machine M2 receives eSecret; sends eSecret; {
    start state S {
        entry { new M2(); }
    }
}
module HiddenM2 = hidee eSecret in { M2 };
module BadCompose = compose { M1 -> ILeak }, HiddenM2;
"#;
        let (_p7, d7) = analyze_src(sema7_src);
        assert!(
            d7.diagnostics.iter().any(|d| {
                d.code == Some(p_diag::codes::E_HIDDEN_EVENT_CONFLICT)
                    && d.message.contains("constructor permissions")
            }),
            "SEMA-7 expected constructor permissions E_HIDDEN_EVENT_CONFLICT: {:?}",
            d7.diagnostics
        );

        // SEMA-16: rename checks payload type equality between old and new interfaces.
        let sema16_src = r#"
event eA;
interface I1(int) receives eA;
interface I2(string) receives eA;
machine M receives eA; {
    start state S {
        entry (x: int) {}
    }
}
module BadRename = rename I1 to I2 in { M -> I1 };
"#;
        let (_p16, d16) = analyze_src(sema16_src);
        assert!(
            has_code(&d16, p_diag::codes::E_RENAME_ERROR),
            "SEMA-16 expected E_RENAME_ERROR: {:?}",
            d16.diagnostics
        );
    }

    #[test]
    fn sema8_ghost_isolation_all_four_leaks_closed() {
        let bad_src = r#"
event eConcrete;
ghost event eGhost;
pure pureAdd(x: int): int = x + 1;
machine M {
    ghost var g: int;
    var ev: event;
    fun impureHelper(): int { return 1; }
    start state S {
        entry {
            ev = eGhost;
            g = impureHelper();
            g = choose(5);
            ghost send this, eConcrete;
            ghost announce eConcrete;
            assert g > impureHelper();
            receive {
                case eGhost {}
            }
        }
        on eGhost do {}
    }
}
"#;
        let (_prog, diag) = analyze_src(bad_src);
        let ghost_errs = diag
            .diagnostics
            .iter()
            .filter(|d| d.code == Some(p_diag::codes::E_GHOST_ISOLATION))
            .count();
        assert!(
            ghost_errs >= 8,
            "expected >= 8 E_GHOST_ISOLATION errors, got {ghost_errs}: {:?}",
            diag.diagnostics
        );

        let ok_src = r#"
ghost event eGhost: int;
pure pureAdd(x: int): int = x + 1;
machine M {
    ghost var g: int;
    start state S {
        entry {
            g = pureAdd(g);
            ghost send this, eGhost, pureAdd(g);
            assert g >= 0 && pureAdd(g) > 0;
        }
    }
}
"#;
        let (_prog2, diag2) = analyze_src(ok_src);
        assert!(!diag2.has_errors(), "{:?}", diag2.diagnostics);
    }

    #[test]
    fn sema9_verif_and_pure_boundaries_and_is_validation() {
        let bad_verif_src = r#"
event eA;
fun impure(): int { return 1; }
machine M {
    start state S {}
}
pure badPure(): bool = $ || choose(2) == 0 || impure() == 1;
invariant badIsInt: forall (x: int) :: x is eA;
invariant badIsTarget: forall (e: event) :: e is NoSuchEvent;
invariant badNew: forall (m: M) :: new M() == m;
"#;
        let (_p1, d1) = analyze_src(bad_verif_src);
        assert!(
            has_code(&d1, p_diag::codes::E_PURE_ERROR),
            "{:?}",
            d1.diagnostics
        );
        let verif_errs = d1
            .diagnostics
            .iter()
            .filter(|d| d.code == Some(p_diag::codes::E_VERIF_TYPE))
            .count();
        assert!(
            verif_errs >= 5,
            "expected >= 5 E_VERIF_TYPE: {:?}",
            d1.diagnostics
        );

        let bad_concrete_src = r#"
event eA;
machine M {
    start state S {
        entry {
            var b: bool;
            var n: int;
            b = inflight eA;
            b = sent eA;
            b = received(eA);
            b = eA is eA;
            b = eA targets this;
            b = forall (x: int) :: x == x;
            n = stateOf(this);
        }
    }
}
"#;
        let (_p2, d2) = analyze_src(bad_concrete_src);
        let verif_errs2 = d2
            .diagnostics
            .iter()
            .filter(|d| d.code == Some(p_diag::codes::E_VERIF_TYPE))
            .count();
        assert_eq!(
            verif_errs2, 7,
            "expected 7 E_VERIF_TYPE: {:?}",
            d2.diagnostics
        );

        // Shadowed user `received(x)` and `stateOf(x)` in concrete code work as normal calls.
        let shadowed_ok_src = r#"
fun received(x: int): bool { return x > 0; }
fun stateOf(x: int): int { return x + 1; }
machine M {
    start state S {
        entry {
            var b: bool;
            var n: int;
            b = received(1);
            n = stateOf(2);
            assume received(1);
        }
    }
}
"#;
        let (_p3, d3) = analyze_src(shadowed_ok_src);
        assert!(!d3.has_errors(), "{:?}", d3.diagnostics);
    }

    #[test]
    fn sema10_halt_allowed_in_event_sets_and_machine_lists() {
        let ok_src = r#"
eventset ES = { halt };
interface I() receives halt;
machine M receives halt; sends halt; {
    start state S {
        entry { new M(); }
        on halt do {}
    }
}
spec Mon observes halt {
    start state I {}
}
module HiddenHalt = hidee halt in { M };
"#;
        let (_p, d) = analyze_src(ok_src);
        assert!(!d.has_errors(), "{:?}", d.diagnostics);

        let bad_null_src = r#"
machine M receives null; {
    start state S {}
}
"#;
        let mut sm = SourceMap::new();
        let fid = sm.add_file("bad_null.p", bad_null_src);
        let parsed = p_syntax::parse(fid, bad_null_src);
        let (_p2, d2) = analyze(&sm, &[parsed.file], true);
        assert!(
            !parsed.errors.is_empty() || d2.has_errors(),
            "null must still be rejected in receives list"
        );
    }

    #[test]
    fn sema11_mutual_induction_and_index_refs() {
        let cycle_src = r#"
invariant inv_a: true;
invariant inv_b: true;
Proof Mutual {
    prove inv_a using inv_b;
    prove inv_b using inv_a;
}
"#;
        let (_p1, d1) = analyze_src(cycle_src);
        assert!(
            !d1.has_errors(),
            "lemmas may use each other: {:?}",
            d1.diagnostics
        );

        let ok_src = r#"
Lemma G {
    invariant a: true;
    invariant b: true;
}
Proof Good {
    prove G.a;
    prove G.b using G except G.b;
}
"#;
        let (p2, d2) = analyze_src(ok_src);
        assert!(!d2.has_errors(), "{:?}", d2.diagnostics);
        assert!(
            !p2.index
                .references_of(SymbolRef::Group(GroupId(0)))
                .is_empty(),
            "expected group references recorded in SemanticIndex"
        );
        assert!(
            !p2.index
                .references_of(SymbolRef::Invariant(InvariantId(0)))
                .is_empty(),
            "expected invariant references recorded in SemanticIndex"
        );
    }

    #[test]
    fn sema12_param_eq_typecheck_empty_assume_and_pairwise_arity() {
        let bad_eq = r#"
const N: int;
machine M { start state S {} }
test T(N_value: int in [1, 2]) where N_value == true {
  system { M };
  main M;
  define N = N_value;
}
"#;
        let (_p1, d1) = analyze_src(bad_eq);
        assert!(
            has_code(&d1, p_diag::codes::E_TYPE_MISMATCH),
            "{:?}",
            d1.diagnostics
        );

        let bad_empty_assume = r#"
machine M { start state S {} }
test T where 1 + 2 {
  system { M };
  main M;
}
"#;
        let (_p2, d2) = analyze_src(bad_empty_assume);
        assert!(
            has_code(&d2, p_diag::codes::E_TYPE_MISMATCH),
            "{:?}",
            d2.diagnostics
        );

        let bad_pairwise = r#"
const N: int;
machine M { start state S {} }
test T(N_value: int in [1, 2]) cover 2 {
  system { M };
  main M;
  define N = N_value;
}
"#;
        let (_p3, d3) = analyze_src(bad_pairwise);
        assert!(
            has_code(&d3, p_diag::codes::E_TWISE_ERROR),
            "{:?}",
            d3.diagnostics
        );
    }

    #[test]
    fn sema13_monitor_start_entry_params_and_ignore_halt() {
        let bad_src = r#"
event eA;
spec BadStartParam observes eA {
    start state I {
        entry (x: int) {}
        ignore halt;
    }
}
"#;
        let (_p, d) = analyze_src(bad_src);
        assert!(
            has_code(&d, p_diag::codes::E_INVALID_HANDLER_SIG),
            "{:?}",
            d.diagnostics
        );
        assert!(
            has_code(&d, p_diag::codes::E_SPEC_PURITY),
            "{:?}",
            d.diagnostics
        );
    }

    #[test]
    fn sema14_global_param_and_event_enum_collisions() {
        let bad_src = r#"
param N: int;
event Foo;
enum E { Foo }
machine M {
    var N: int;
    fun f(N: int) {
        var N: int;
    }
    start state S {}
}
"#;
        let (_p, d) = analyze_src(bad_src);
        let dup_errs = d
            .diagnostics
            .iter()
            .filter(|d| d.code == Some(p_diag::codes::E_DUP_DECL))
            .count();
        assert!(
            dup_errs >= 4,
            "expected >= 4 E_DUP_DECL errors (enum/event + field/param/local vs global param), got {dup_errs}: {:?}",
            d.diagnostics
        );
    }

    #[test]
    fn sema15_i32_min_and_one_way_in_assignability() {
        let ok_src = r#"
machine M {
    start state S {
        entry {
            var x: int;
            var s: seq[any];
            var b: bool;
            x = -2147483648;
            b = x in s;
        }
    }
}
"#;
        let (_p1, d1) = analyze_src(ok_src);
        assert!(!d1.has_errors(), "{:?}", d1.diagnostics);

        let bad_in_src = r#"
machine M {
    start state S {
        entry {
            var a: any;
            var s: seq[int];
            var b: bool;
            b = a in s;
        }
    }
}
"#;
        let (_p2, d2) = analyze_src(bad_in_src);
        assert!(
            has_code(&d2, p_diag::codes::E_TYPE_MISMATCH),
            "a: any in seq[int] must fail one-way assignability: {:?}",
            d2.diagnostics
        );
    }
}
