use p_diag::{Diagnostic, Severity, codes};
use p_ir::{LowerOptions, lower};
use p_lint::{blocking_lints, has_blocking_lints, is_blocking_lint, lint_program};
use p_span::SourceMap;

fn lint_src(src: &str) -> Vec<Diagnostic> {
    lint_src_with_opts(
        src,
        &LowerOptions {
            inline_machine_helpers: false,
            continue_on_error: true,
        },
    )
}

fn lint_src_with_opts(src: &str, opts: &LowerOptions) -> Vec<Diagnostic> {
    let mut sm = SourceMap::new();
    let fid = sm.add_file("lint_test.p", src);
    let parsed = p_syntax::parse(fid, src);
    assert!(
        parsed.errors.is_empty(),
        "unexpected parse errors: {:?}",
        parsed.errors
    );
    let (prog, sdiag) = p_sema::analyze(&sm, &[parsed.file], true);
    assert!(
        !sdiag.has_errors(),
        "unexpected sema errors: {:?}",
        sdiag.diagnostics
    );
    let (core, irdiag) = lower(&prog, opts);
    assert!(
        !irdiag.has_errors(),
        "unexpected IR lowering errors: {:?}",
        irdiag.diagnostics
    );
    lint_program(&core)
}

fn codes_of(diags: &[Diagnostic]) -> Vec<&'static str> {
    diags.iter().filter_map(|d| d.code).collect()
}

#[test]
fn clean_program_has_zero_lints() {
    let src = r#"
event ePing: int;
event ePong: int;

machine Server {
    start state Ready {
        on ePing do (x: int) {
            assert x >= 0;
        }
    }
}

machine Main {
    var srv: Server;

    start state Init {
        entry {
            srv = new Server();
            send srv, ePing, 1;
            goto Done;
        }
    }

    state Done {}
}

spec AlwaysGood observes ePing {
    start cold state Idle {
        on ePing do (x: int) {
            assert x >= 0;
        }
    }
}

scenario SeesPing observes ePing {
    start hot state Waiting {
        on ePing goto Seen;
    }

    cold state Seen {
        ignore ePing;
    }
}
"#;

    let diags = lint_src(src);
    assert!(diags.is_empty(), "expected zero lints, got: {diags:#?}");
    assert!(!has_blocking_lints(&diags));
    assert!(blocking_lints(&diags).is_empty());
}

#[test]
fn w0101_flags_verifiable_foreach_over_set_and_map_only() {
    let src = r#"
event eItem: int;

machine Worker {
    var total: int;

    start state S {
        entry {
            var s: set[int];
            var m: map[int, int];
            var q: seq[int];
            var x: int;

            // Verifiable foreach over set mutating state -> W0101
            foreach (x in s)
                invariant total >= 0;
            {
                total = total + x;
            }

            // Verifiable foreach over map mutating state -> W0101
            foreach (x in m)
                invariant total >= 0;
            {
                total = total + m[x];
            }

            // Verifiable foreach over ordered seq -> OK (no W0101)
            foreach (x in q)
                invariant total >= 0;
            {
                total = total + x;
            }

            // Verifiable foreach over set with read-only body -> OK (no W0101)
            foreach (x in s)
                invariant true;
            {
                assert x >= 0;
            }

            // Non-verifiable foreach over set (no invariant) -> OK (no W0101)
            foreach (x in s) {
                total = total + x;
            }
        }
    }
}
"#;

    let diags = lint_src(src);
    assert_eq!(
        codes_of(&diags),
        vec![codes::W_FOREACH_ORDER_DEP, codes::W_FOREACH_ORDER_DEP],
        "got diagnostics: {diags:#?}"
    );
    assert!(diags.iter().all(|d| d.severity == Severity::Warning));
    assert!(diags.iter().all(|d| !is_blocking_lint(d)));
    assert!(!has_blocking_lints(&diags));
    assert!(blocking_lints(&diags).is_empty());
}

#[test]
fn w0101_deduplicates_inlined_machine_helpers() {
    let src = r#"
machine Worker {
    var acc: int;

    fun accumulate(s: set[int]) {
        var x: int;
        foreach (x in s)
            invariant acc >= 0;
        {
            acc = acc + x;
        }
    }

    start state S {
        entry {
            var a: set[int];
            accumulate(a);
            accumulate(a);
        }
    }
}
"#;

    let diags = lint_src_with_opts(
        src,
        &LowerOptions {
            inline_machine_helpers: true,
            continue_on_error: true,
        },
    );
    assert_eq!(
        codes_of(&diags),
        vec![codes::W_FOREACH_ORDER_DEP],
        "expected deduplicated W0101, got: {diags:#?}"
    );
}

#[test]
fn l0101_detects_dead_states_and_follows_dynamic_and_transitive_gotos() {
    let src = r#"
event eGo;

machine Stepper {
    fun jumpToFinal() {
        goto Final;
    }

    start state Start {
        entry {
            goto ViaDynamic;
        }
    }

    state ViaDynamic {
        on eGo do {
            jumpToFinal();
        }
    }

    state Final {
        entry {
            receive {
                case eGo: {
                    goto ViaReceive;
                }
            }
        }
    }

    state ViaReceive {}

    state Orphan {
        entry {
            goto OrphanChild;
        }
    }

    state OrphanChild {}
}
"#;

    let diags = lint_src(src);
    assert_eq!(
        codes_of(&diags),
        vec![codes::L_DEAD_STATE, codes::L_DEAD_STATE],
        "got diagnostics: {diags:#?}"
    );
    assert!(diags[0].message.contains("Orphan"));
    assert!(diags[1].message.contains("OrphanChild"));
    assert!(has_blocking_lints(&diags));
    assert_eq!(blocking_lints(&diags).len(), 2);
}

#[test]
fn l0102_flags_cold_scenario_start_and_missing_cold_state() {
    let src = r#"
event eStep;

scenario TriviallyCold observes eStep {
    start cold state Init {
        ignore eStep;
    }
}

scenario UnsatisfiableScenario observes eStep {
    start hot state Waiting {
        on eStep goto StillWarm;
    }

    state StillWarm {
        ignore eStep;
    }
}

spec ValidColdStartSpec observes eStep {
    start cold state Init {
        ignore eStep;
    }
}
"#;

    let diags = lint_src(src);
    assert_eq!(
        codes_of(&diags),
        vec![codes::L_COLD_SCENARIO_START, codes::L_COLD_SCENARIO_START],
        "got diagnostics: {diags:#?}"
    );
    assert!(diags[0].message.contains("TriviallyCold"));
    assert!(diags[0].message.contains("trivially cold"));
    assert!(diags[1].message.contains("UnsatisfiableScenario"));
    assert!(diags[1].message.contains("no accepting cold state"));
    assert!(has_blocking_lints(&diags));
}

#[test]
fn l0103_flags_monitor_handlers_outside_observes() {
    let src = r#"
event eObserved;
event eHidden;

spec BadSpec observes eObserved {
    start state S {
        on eObserved do {}
        on eHidden do {}
    }
}

scenario BadScenario observes eObserved {
    start hot state S {
        on eObserved goto Done;
        ignore eHidden;
    }

    cold state Done {
        ignore eObserved;
    }
}
"#;

    let diags = lint_src(src);
    assert_eq!(
        codes_of(&diags),
        vec![codes::L_UNREACHABLE_HANDLER, codes::L_UNREACHABLE_HANDLER],
        "got diagnostics: {diags:#?}"
    );
    assert!(diags[0].message.contains("eHidden"));
    assert!(diags[0].message.contains("BadSpec"));
    assert!(diags[1].message.contains("eHidden"));
    assert!(diags[1].message.contains("BadScenario"));
}

#[test]
fn l0103_flags_never_sent_events_in_closed_program_without_library_false_positives() {
    // 1. Standalone library machine: no Main, no test -> no L0103 false positive.
    let lib_src = r#"
event eReq;

machine LibraryServer {
    start state Ready {
        on eReq do {}
    }
}
"#;
    let lib_diags = lint_src(lib_src);
    assert!(
        lib_diags.is_empty(),
        "standalone library machine should have zero lints, got: {lib_diags:#?}"
    );

    // 2. Explicit `receives` excludes eExtra (and never raised locally) -> L0103.
    //    Meanwhile eLocal IS raised locally -> OK.
    let explicit_recv_src = r#"
event eAllowed;
event eLocal;
event eExtra;

machine StrictServer receives eAllowed; {
    start state Ready {
        entry {
            raise eLocal;
        }
        on eAllowed do {}
        on eLocal do {}
        on eExtra do {}
    }
}
"#;
    let explicit_diags = lint_src(explicit_recv_src);
    assert_eq!(
        codes_of(&explicit_diags),
        vec![codes::L_UNREACHABLE_HANDLER],
        "got diagnostics: {explicit_diags:#?}"
    );
    assert!(explicit_diags[0].message.contains("eExtra"));

    // 3. Closed program with Main: eDead is never sent/announced/raised -> L0103.
    let closed_src = r#"
event ePing;
event eDead;
event eDyn;

machine Worker {
    start state S {
        on ePing do {}
        on eDyn do {}
        on eDead do {}
    }
}

machine Main {
    start state Init {
        entry {
            var w: Worker;
            var ev: event;
            w = new Worker();
            send w, ePing;
            ev = eDyn;
            send w, ev;
        }
    }
}
"#;
    let closed_diags = lint_src(closed_src);
    assert_eq!(
        codes_of(&closed_diags),
        vec![codes::L_UNREACHABLE_HANDLER],
        "got diagnostics: {closed_diags:#?}"
    );
    assert!(closed_diags[0].message.contains("eDead"));
}

#[test]
fn l0103_flags_unreachable_statements_after_goto_raise_return() {
    let src = r#"
event eInternal;

machine Flow {
    var x: int;

    fun retHelper(flag: bool): int {
        if (flag) {
            return 1;
        } else {
            return 2;
        }
        x = 99;
    }

    fun okHelper(flag: bool): int {
        if (flag) {
            return 1;
        }
        return 2;
    }

    start state S1 {
        entry {
            var n: int;
            n = okHelper(true);
            n = retHelper(false);
            goto S2;
            x = n;
        }
    }

    state S2 {
        entry {
            raise eInternal;
            x = 42;
        }
        on eInternal do {}
    }
}
"#;

    let diags = lint_src(src);
    assert_eq!(
        codes_of(&diags),
        vec![
            codes::L_UNREACHABLE_HANDLER,
            codes::L_UNREACHABLE_HANDLER,
            codes::L_UNREACHABLE_HANDLER,
        ],
        "got diagnostics: {diags:#?}"
    );
    assert!(diags.iter().any(|d| d.message.contains("if/else")));
    assert!(diags.iter().any(|d| d.message.contains("goto")));
    assert!(diags.iter().any(|d| d.message.contains("raise")));
}

#[test]
fn l0104_detects_uninitialized_machine_refs_and_allows_initialized_ones() {
    let src = r#"
event ePing;
event eBind: Worker;

interface IWorker() receives ePing;

machine Worker receives ePing; {
    start state Ready {
        on ePing do {}
    }
}

fun globalUninitSend() {
    var gLocal: Worker;
    send gLocal, ePing;
}

machine Sender {
    var uninitField: Worker;
    var uninitIface: IWorker;
    var initField: Worker;
    var recvBoundField: Worker;

    start state Init {
        entry (paramWorker: Worker) {
            var uninitLocal: machine;
            var initLocal: Worker;
            var peer: Worker;
            var peers: set[Worker];

            initField = paramWorker;
            initLocal = new Worker();

            // Valid sends:
            send paramWorker, ePing;
            send initField, ePing;
            send initLocal, ePing;
            send this, eBind, initLocal;
            foreach (peer in peers) {
                send peer, ePing;
            }
            receive {
                case eBind: (w: Worker) {
                    recvBoundField = w;
                }
            }
            send recvBoundField, ePing;
            globalUninitSend();

            // Invalid sends (never initialized):
            send uninitField, ePing;
            send uninitIface, ePing;
            send uninitLocal, ePing;
            send (uninitField as machine), ePing;
        }
    }
}
"#;

    let diags = lint_src(src);
    assert_eq!(
        codes_of(&diags),
        vec![
            codes::L_UNINIT_REF,
            codes::L_UNINIT_REF,
            codes::L_UNINIT_REF,
            codes::L_UNINIT_REF,
            codes::L_UNINIT_REF,
        ],
        "got diagnostics: {diags:#?}"
    );
    assert!(diags[0].message.contains("gLocal"));
    assert!(diags[1].message.contains("uninitField"));
    assert!(diags[2].message.contains("uninitIface"));
    assert!(diags[3].message.contains("uninitLocal"));
    assert!(diags[4].message.contains("uninitField"));
    assert!(has_blocking_lints(&diags));
}

#[test]
fn l0103_detects_dead_receive_cases_in_test_program_and_post_break_in_loop() {
    let src = r#"
event eUsed;
event eUnusedRecv;

machine Worker {
    start state S {
        entry {
            var i: int;
            while (i < 5) {
                if (i == 2) {
                    break;
                }
                i = i + 1;
            }
            // Reachable after loop:
            i = 10;

            while (i > 0) {
                break;
                i = i - 1;
            }

            receive {
                case eUsed: {}
                case eUnusedRecv: {}
            }
        }
    }
}

machine Driver {
    start state Run {
        entry {
            var w: Worker;
            w = new Worker();
            send w, eUsed;
        }
    }
}

test T [main=Driver]: union { Driver }, { Worker };
"#;

    let diags = lint_src(src);
    assert_eq!(
        codes_of(&diags),
        vec![codes::L_UNREACHABLE_HANDLER, codes::L_UNREACHABLE_HANDLER],
        "got diagnostics: {diags:#?}"
    );
    assert!(diags.iter().any(|d| d.message.contains("eUnusedRecv")));
    assert!(diags.iter().any(|d| d.message.contains("break")));
}

#[test]
fn l0101_follows_anonymous_null_transitions_and_detects_dead_spec_states() {
    let src = r#"
event eTick;

machine AutoTransition {
    start state S1 {
        on null goto S2;
    }

    state S2 {}
}

spec MonitorWithDeadState observes eTick {
    start state Alive {
        ignore eTick;
    }

    cold state NeverReached {
        ignore eTick;
    }
}
"#;

    let diags = lint_src(src);
    assert_eq!(
        codes_of(&diags),
        vec![codes::L_DEAD_STATE],
        "got diagnostics: {diags:#?}"
    );
    assert!(diags[0].message.contains("NeverReached"));
    assert!(diags[0].message.contains("MonitorWithDeadState"));
}

#[test]
fn blocking_lints_filters_l_codes_and_excludes_w0101() {
    let src = r#"
machine Mixed {
    var acc: int;

    start state Start {
        entry {
            var s: set[int];
            var x: int;
            foreach (x in s)
                invariant acc >= 0;
            {
                acc = acc + x;
            }
        }
    }

    state Dead {}
}
"#;

    let diags = lint_src(src);
    assert_eq!(
        codes_of(&diags),
        vec![codes::W_FOREACH_ORDER_DEP, codes::L_DEAD_STATE],
        "got diagnostics: {diags:#?}"
    );
    assert!(has_blocking_lints(&diags));
    let blocking = blocking_lints(&diags);
    assert_eq!(blocking.len(), 1);
    assert_eq!(blocking[0].code, Some(codes::L_DEAD_STATE));
}

#[test]
fn lint1_open_impl_and_passive_main_have_no_false_positive_l0103() {
    // 1. `implementation` module containing a machine named `Main` is open (external host sends events).
    let impl_src = r#"
event eExternal;
event eInternal;

machine Main {
    start state Active {
        entry {
            send this, eInternal;
        }
        on eInternal do {}
        on eExternal do {}
    }
}

implementation ServiceImpl: { Main };
"#;
    let impl_diags = lint_src(impl_src);
    assert!(
        impl_diags.is_empty(),
        "open implementation module must not get L0103 false positives: {impl_diags:#?}"
    );

    // 2. Passive library machine merely named `Main` without a closed `test`.
    let passive_main_src = r#"
event eReq;

machine Main {
    start state Ready {
        on eReq do {}
    }
}
"#;
    let passive_diags = lint_src(passive_main_src);
    assert!(
        passive_diags.is_empty(),
        "passive machine named Main without test must not get L0103: {passive_diags:#?}"
    );

    // 3. Machine named `Main` requiring an external constructor payload (not a zero-arg driver).
    let param_main_src = r#"
event eReq;
event eSelf;

machine Main {
    start state Ready {
        entry (cfg: int) {
            send this, eSelf;
        }
        on eSelf do {}
        on eReq do {}
    }
}
"#;
    let param_diags = lint_src(param_main_src);
    assert!(
        param_diags.is_empty(),
        "parameterized Main without test must not get L0103: {param_diags:#?}"
    );
}

#[test]
fn lint2_interprocedural_global_helper_raise_prevents_l0103_false_positive() {
    let src = r#"
event eAllowed;
event eLocal;

fun triggerLeaf() {
    raise eLocal;
}

fun triggerMid() {
    triggerLeaf();
}

machine StrictServer receives eAllowed; {
    start state Ready {
        entry {
            triggerMid();
        }
        on eAllowed do {}
        on eLocal do {}
    }
}
"#;
    let diags = lint_src(src);
    assert!(
        diags.is_empty(),
        "event raised through global helper chain must not trigger L0103: {diags:#?}"
    );
}

#[test]
fn lint3_forward_definite_init_catches_use_before_assign_and_null_default() {
    let src = r#"
event ePing;

machine Worker receives ePing; {
    start state S {
        on ePing do {}
    }
}

machine Sender {
    var nullField: machine;

    start state Init {
        entry (flag: bool) {
            var useBeforeInit: Worker;
            var nulledLocal: machine;
            var defaultLocal: Worker;
            var partialBranch: Worker;
            var completeBranch: Worker;
            var beforeRecv: Worker;

            // 1. Use before initialization -> L0104
            send useBeforeInit, ePing;
            useBeforeInit = new Worker();

            // 2. Assigned null / default -> L0104
            nulledLocal = null;
            send nulledLocal, ePing;

            defaultLocal = default(Worker);
            send defaultLocal, ePing;

            // 3. Field only assigned null -> L0104
            nullField = null;
            send nullField, ePing;

            // 4. Only initialized on one branch -> L0104
            if (flag) {
                partialBranch = new Worker();
            }
            send partialBranch, ePing;

            // 5. Initialized on live branch while other returns -> OK
            if (flag) {
                completeBranch = new Worker();
            } else {
                return;
            }
            send completeBranch, ePing;

            // 6. Outer local initialized before receive and used inside receive case -> OK
            beforeRecv = new Worker();
            receive {
                case ePing: {
                    send beforeRecv, ePing;
                }
            }
        }
    }
}
"#;
    let diags = lint_src(src);
    assert_eq!(
        codes_of(&diags),
        vec![
            codes::L_UNINIT_REF,
            codes::L_UNINIT_REF,
            codes::L_UNINIT_REF,
            codes::L_UNINIT_REF,
            codes::L_UNINIT_REF,
        ],
        "got diagnostics: {diags:#?}"
    );
    assert!(diags[0].message.contains("useBeforeInit"));
    assert!(diags[1].message.contains("nulledLocal"));
    assert!(diags[2].message.contains("defaultLocal"));
    assert!(diags[3].message.contains("nullField"));
    assert!(diags[4].message.contains("partialBranch"));
}

#[test]
fn lint4_flags_unreachable_code_after_assert_false_assume_false_and_terminating_receive() {
    let src = r#"
event eA;
event eB;

machine Flow {
    var x: int;

    fun deadAfterAssert() {
        assert false;
        x = 1;
    }

    fun deadAfterAssume() {
        assume false;
        x = 2;
    }

    start state S1 {
        entry {
            deadAfterAssert();
            deadAfterAssume();
            receive {
                case eA: { return; }
                case eB: { goto S2; }
            }
            x = 3;
        }
    }

    state S2 {}
}
"#;
    let diags = lint_src(src);
    assert_eq!(
        codes_of(&diags),
        vec![
            codes::L_UNREACHABLE_HANDLER,
            codes::L_UNREACHABLE_HANDLER,
            codes::L_UNREACHABLE_HANDLER,
        ],
        "got diagnostics: {diags:#?}"
    );
    assert!(diags.iter().any(|d| d.message.contains("assert false")));
    assert!(diags.iter().any(|d| d.message.contains("assume false")));
    assert!(diags.iter().any(|d| d.message.contains("receive")));
}

#[test]
fn lint5_w0101_triggers_in_verifiable_module_without_inline_loop_invariant() {
    let src = r#"
machine Worker {
    var total: int;

    start state S {
        entry {
            var s: set[int];
            var x: int;
            foreach (x in s) {
                total = total + x;
            }
        }
    }
}

invariant nonneg: forall (w: Worker) :: w.total >= 0;
"#;
    let diags = lint_src(src);
    assert_eq!(
        codes_of(&diags),
        vec![codes::W_FOREACH_ORDER_DEP],
        "expected W0101 in verifiable module without inline loop invariant: {diags:#?}"
    );
}
