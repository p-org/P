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
        ],
        "got diagnostics: {diags:#?}"
    );
    assert!(diags[0].message.contains("gLocal"));
    assert!(diags[1].message.contains("uninitField"));
    assert!(diags[2].message.contains("uninitIface"));
    assert!(diags[3].message.contains("uninitLocal"));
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

/// The text that a warning points at, and what it says there.
fn labels<'a>(src: &'a str, d: &'a Diagnostic) -> Vec<(&'a str, &'a str)> {
    let text = |s: p_span::Span| &src[s.start as usize..s.end as usize];
    (d.labels.iter())
        .map(|l| (text(l.span), l.message.as_deref().unwrap_or("")))
        .collect()
}

#[test]
fn l0104_says_how_the_machine_gets_there_and_what_to_do() {
    let src = r#"
event eGo;
event eSet: machine;
machine Main {
    var other: machine;
    var late: machine;
    start state Init {
        entry {
            if ($) { goto Next; }
            if ($) { raise eGo; }
            other = this;
            late = this;
            send this, eGo;
            goto Next;
        }
        on eGo do { send late, eGo; }
    }
    state Next {
        entry {
            send other, eGo;
            if ($) { send this, eGo; }
        }
        on eGo do {
            send other, eGo;
            send other, eGo;
        }
        exit { send other, eGo; }
        on eSet goto Last with (m: machine) { send other, eSet, other; }
    }
    state Last {
        entry { var m: Main; send this, eSet, other; send m, eGo; }
        ignore eGo, eSet;
    }
}
spec S observes eSet {
    var last: machine;
    on eSet do (m: machine) { assert m != last; last = m; }
}
"#;
    let diags = lint_src(src);
    let help: Vec<&str> = diags.iter().map(|d| d.help.as_deref().unwrap()).collect();
    let labels: Vec<_> = diags.iter().map(|d| labels(src, d)).collect();
    assert_eq!(
        labels,
        [
            vec![
                ("late", ""),
                ("late", "declared here"),
                (
                    "raise eGo;",
                    "this runs a handler before 'late' has a value"
                ),
            ],
            // Not more than three of the other places.
            vec![
                ("other", ""),
                ("other", "declared here"),
                (
                    "goto Next;",
                    "this goes to 'Next' before 'other' has a value"
                ),
                ("other", "also read here"),
                ("other", "also read here"),
                ("other", "also read here"),
            ],
            vec![("m", ""), ("m", "declared here")],
            vec![("last", ""), ("last", "declared here")],
        ]
    );
    let field = "assign it on every way that leads here, or make it a parameter of 'Main'; if it \
                 can be without a value, its type is `option[machine]`";
    assert_eq!(
        help,
        [
            field,
            field,
            "give it a value where it is declared; if it can be without a value, its type is \
             `option[Main]`",
            "assign it on every way that leads here; if it can be without a value, its type is \
             `option[machine]`",
        ]
    );
}

/// The variables of a machine with these declarations that may have no value where it reads them,
/// each with the number of places.
fn unassigned(declarations: &str) -> Vec<(String, usize)> {
    let src = format!(
        "event eGo;
        event eSet: machine;
        event eNever;
        machine Main {{
            var a: machine;
            var b: machine;
            {declarations}
        }}
        machine Sender {{ start state S {{ entry {{ var m: Main; m = new Main(); send m, eSet, this; }} }} }}"
    );
    let diags = lint_src(&src);
    let of_rule = diags.iter().filter(|d| d.code == Some(codes::L_UNINIT_REF));
    let places = |d: &Diagnostic| {
        let more = d
            .labels
            .iter()
            .filter(|l| l.message.as_deref() == Some("also read here"));
        1 + more.count()
    };
    let name = |d: &Diagnostic| d.message.split('\'').nth(1).unwrap().to_string();
    of_rule.map(|d| (name(d), places(d))).collect()
}

/// The same for code that runs at the start of the machine.
fn unassigned_in_entry(code: &str, functions: &str) -> Vec<(String, usize)> {
    unassigned(&format!(
        "{functions}
        start state S {{ entry {{ {code} }} ignore eGo, eSet; }}"
    ))
}

const NOTHING: [(String, usize); 0] = [];

fn a_in(places: usize) -> [(String, usize); 1] {
    [("a".to_string(), places)]
}

#[test]
fn l0104_follows_statements() {
    for (code, expected) in [
        // Loops.
        (
            "while ($) { if ($) { continue; } a = this; send a, eGo; }",
            0,
        ),
        (
            "while ($) { if ($) { continue; } else { a = this; } send a, eGo; }",
            0,
        ),
        (
            "while (true) { if ($) { a = this; break; } } send a, eGo;",
            0,
        ),
        (
            "while (true) { if ($) { break; } a = this; } send a, eGo;",
            1,
        ),
        ("while ($) { while (true) { break; } send a, eGo; }", 1),
        ("while ($) { a = this; } send a, eGo;", 1),
        ("for (x in [this]) { a = x; } send a, eGo;", 1),
        ("while (true) { } send a, eGo;", 0),
        // Ends.
        (
            "if ($) { assert false; } else { a = this; } send a, eGo;",
            0,
        ),
        ("if ($) { assert $; } else { a = this; } send a, eGo;", 1),
        ("if ($) { return; } else { a = this; } send a, eGo;", 0),
        ("if ($) { raise halt; } a = this; send a, eGo;", 0),
        // A place after a read says nothing new, unless there is a way around that read.
        ("send a, eGo; send a, eGo;", 1),
        ("if ($) { send a, eGo; } send a, eGo;", 2),
        ("assert $, f\"{a}\"; send a, eGo;", 2),
        ("a = this; a = default(machine); send a, eGo;", 1),
    ] {
        let found = unassigned_in_entry(code, "");
        match expected {
            0 => assert_eq!(found, NOTHING, "{code}"),
            n => assert_eq!(found, a_in(n), "{code}"),
        }
    }
}

#[test]
fn l0104_follows_expressions() {
    for (code, expected) in [
        ("var n = if ($) fill() else other(); send a, eGo;", 1),
        ("var n = if ($) fill() else fill(); send a, eGo;", 0),
        ("var n = $ && fill() == 1; send a, eGo;", 1),
        ("var n = fill() == 1 && $; send a, eGo;", 0),
        ("var n = forall (x in [a]) :: x == this;", 1),
        ("var n = {i for i in 0 ..< [a].size()};", 1),
        ("var n = {i for i in [a].size() ..< 9};", 1),
        (
            "var n = exists (i in 0 ..< 3) :: a == this; send a, eGo;",
            2,
        ),
        ("var n = [a for i in 0 ..< 3 if a == this];", 1),
        ("var n: map[machine, int]; n[a] = 1;", 1),
        ("var n: map[machine, int]; n.insertNew(a, 1);", 1),
        ("var n: seq[machine]; n.append(a);", 1),
        ("var n = (a, 1);", 1),
    ] {
        let functions = "fun fill(): int { a = this; return 1; }
            fun other(): int { b = this; return 2; }";
        let found = unassigned_in_entry(code, functions);
        match expected {
            0 => assert_eq!(found, NOTHING, "{code}"),
            n => assert_eq!(found, a_in(n), "{code}"),
        }
    }
}

#[test]
fn l0104_follows_calls() {
    let states = "start state S { entry { CODE } ignore eGo, eSet; }
        state Next { entry { send a, eGo; } ignore eGo, eSet; }
        fun leave() { goto Next; }
        fun read() { send a, eGo; }
        fun mayLeave() { if ($) { leave(); } a = this; }";
    for (code, expected) in [
        ("leave();", 1),
        ("a = this; leave();", 0),
        ("if ($) { a = this; leave(); } else { leave(); }", 1),
        ("if ($) { leave(); } else { a = this; leave(); }", 1),
        ("mayLeave(); send a, eGo;", 1),
        ("a = this; mayLeave();", 0),
        // Only the first of two places on the same way.
        ("send a, eGo; read();", 1),
        ("read(); send a, eGo;", 1),
        ("if ($) { read(); } send a, eGo;", 2),
    ] {
        let found = unassigned(&states.replace("CODE", code));
        match expected {
            0 => assert_eq!(found, NOTHING, "{code}"),
            n => assert_eq!(found, a_in(n), "{code}"),
        }
    }
    // Each call has its own `m`.
    let recursive = "fun f(n: int) {
            var m: machine;
            if (n > 0) { f(n - 1); send m, eGo; }
            m = this;
        }";
    let found = unassigned_in_entry("f(2);", recursive);
    assert_eq!(found, [("m".to_string(), 1)]);
}

#[test]
fn l0104_follows_states() {
    let next = "state Next { entry { send a, eGo; } ignore eGo, eSet; }";
    for (states, expected) in [
        // One of two ways assigns it, in either order.
        (
            "start state S { on eGo goto Next with { a = this; } on eSet goto Next; }",
            1,
        ),
        (
            "start state S { on eGo goto Next; on eSet goto Next with { a = this; } }",
            1,
        ),
        (
            "start state S { on eGo goto Next with { a = this; } on eSet goto Next with { a = this; } }",
            0,
        ),
        (
            "start state S { on eGo goto Next; on eSet goto Next; exit { a = this; } }",
            0,
        ),
        (
            "start state S { on eGo goto Next; on eSet do { a = this; goto Next; } }",
            1,
        ),
        // What a state does before it takes a message.
        (
            "start state S { entry { raise eGo; } on eGo do { } on eSet goto Next; }",
            1,
        ),
        (
            "start state S { entry { raise eGo; } ignore eGo; on eSet goto Next; }",
            1,
        ),
        (
            "start state S { entry { a = this; } defer eGo; on eSet goto Next; }",
            0,
        ),
        (
            "start state S { entry { a = this; raise eGo; } on eGo goto Next; on eSet goto Next; }",
            0,
        ),
        (
            "start state S { entry { raise eGo; } on eGo do { } on eNever goto Next; ignore eSet; }",
            0,
        ),
        // Actions.
        (
            "start state S { action pick when true { a = this; } on eGo goto Next; ignore eSet; }",
            1,
        ),
        (
            "start state S { action pick when true { a = this; goto Next; } ignore eGo, eSet; }",
            0,
        ),
        (
            "start state S { action pick when true { goto Next; } ignore eGo, eSet; }",
            1,
        ),
        // Nothing leads to `Next`.
        ("start state S { ignore eGo, eSet; }", 0),
        (
            "start state S { on eGo goto S; on eNever goto Next; ignore eSet; }",
            0,
        ),
    ] {
        let found = unassigned(&format!("{states} {next}"));
        match expected {
            0 => assert_eq!(found, NOTHING, "{states}"),
            n => assert_eq!(found, a_in(n), "{states}"),
        }
    }
}

#[test]
fn l0104_needs_a_value_on_every_way() {
    let each = "start state S {
            on eGo goto Next with { a = this; }
            on eSet goto Next with { b = this; }
        }
        state Next { entry { send a, eGo; send b, eGo; } ignore eGo, eSet; }";
    let both = [("a".to_string(), 1), ("b".to_string(), 1)];
    assert_eq!(unassigned(each), both);
}

#[test]
fn l0104_knows_which_types_have_a_value() {
    for (ty, has_value) in [
        ("machine", false),
        ("Main", false),
        ("event", false),
        ("any", false),
        ("(int, machine)", false),
        ("(n: int, m: machine)", false),
        ("option[machine]", true),
        ("(int, option[Main])", true),
        ("seq[machine]", true),
        ("set[event]", true),
        ("map[int, any]", true),
        ("int", true),
        ("bool", true),
        ("string", true),
        ("float", true),
        ("(n: int, b: bool)", true),
    ] {
        let found = unassigned(&format!(
            "var x: {ty}; start state S {{ entry {{ print f\"{{x}}\"; }} ignore eGo, eSet; }}"
        ));
        let names: Vec<_> = found.iter().map(|(name, _)| name.as_str()).collect();
        let expected: &[&str] = if has_value { &[] } else { &["x"] };
        assert_eq!(names, expected, "{ty}");
    }
}

#[test]
fn l0104_leaves_out_what_may_be_null() {
    let read = "if (a == null) { b = this; } else { send a, eGo; }";
    assert_eq!(unassigned_in_entry(read, ""), NOTHING);
    let read = "if (null != a) { send a, eGo; }";
    assert_eq!(unassigned_in_entry(read, ""), NOTHING);
    let read = "if (b == null) { a = this; } send a, eGo;";
    assert_eq!(unassigned_in_entry(read, ""), a_in(1));

    // Only this condition says what `peer` is.
    let given = |entry: &str| {
        let src = format!(
            "event eGo;
            machine Main {{
                var peer: machine;
                start state S {{ entry {{ send peer, eGo; {entry} }} ignore eGo; }}
            }}
            init-condition forall (m: Main) :: m.peer == m;"
        );
        lint_src(&src).len()
    };
    assert_eq!(given(""), 0);
    assert_eq!(given("peer = this;"), 1);
}

#[test]
fn l0104_names_the_last_jump_without_a_value() {
    let way = |states: &str| {
        let src = format!(
            "event eGo;
            event eSet: machine;
            machine Main {{ var a: machine; {states} }}
            machine Sender {{ start state S {{ entry {{ send new Main(), eSet, this; }} }} }}"
        );
        let diags = lint_src(&src);
        assert_eq!(diags.len(), 1, "{states}");
        let labels = labels(&src, &diags[0]).into_iter();
        let of_jump = |(_, text): &(&str, &str)| text.starts_with("this ");
        let jumps: Vec<_> = labels
            .filter(of_jump)
            .map(|(at, _)| at.to_string())
            .collect();
        jumps
    };
    let next = "state Next { on eGo do { send a, eGo; } ignore eSet; }";
    // The other way there assigns it.
    let states = "start state S { on eGo goto Next with { a = this; } on eSet goto Next; }";
    assert_eq!(way(&format!("{states} {next}")), ["on eSet goto Next;"]);
    let states = "start state S { on eGo goto Next; on eSet goto Next with { a = this; } }";
    assert_eq!(way(&format!("{states} {next}")), ["on eGo goto Next;"]);
    let states = "start state S { ignore eSet; entry { if ($) { goto Mid; } a = this; } }
        state Mid { ignore eGo; on eSet goto Next; }";
    assert_eq!(way(&format!("{states} {next}")), ["on eSet goto Next;"]);
    // No jump is needed.
    let states = "start state S { entry { send a, eGo; } on eGo goto Next; ignore eSet; }
        state Next { on eGo goto S; ignore eSet; }";
    assert_eq!(way(states), [""; 0]);
}

#[test]
fn l0104_follows_events() {
    for (states, expected) in [
        (
            "start state S { on idle do { send a, eGo; } ignore eGo, eSet; }",
            1,
        ),
        // Nobody sends it, and the machine does not raise it.
        (
            "start state S { on eNever do { send a, eGo; } ignore eGo, eSet; }",
            0,
        ),
        (
            "start state S { entry { raise eNever; } on eNever do { send a, eGo; } ignore eGo, eSet; }",
            1,
        ),
        (
            "start state S { defer eSet; ignore eGo; entry { send this, eGo; } }
          state T { entry { send a, eGo; } }",
            0,
        ),
        (
            "start state S { entry { receive {
                case eSet: (m: machine) { a = m; }
                case eGo: { send a, eGo; }
            } } ignore eGo, eSet; }",
            1,
        ),
        (
            "start state S { entry { receive {
                case eSet: (m: machine) { a = m; }
                case eGo: { a = this; }
            } send a, eGo; } ignore eGo, eSet; }",
            0,
        ),
    ] {
        let found = unassigned(states);
        match expected {
            0 => assert_eq!(found, NOTHING, "{states}"),
            n => assert_eq!(found, a_in(n), "{states}"),
        }
    }
    // Any event can be behind a variable.
    let raised = "start state S {
            entry { var e: event; e = eGo; raise e; }
            on eNever do { send a, eGo; }
            ignore eGo, eSet;
        }";
    assert_eq!(unassigned(raised), a_in(1));
    let first = "var first: event = eGo;
        start state S { entry { send this, first; } ignore eGo, eSet; }";
    assert_eq!(unassigned(first), NOTHING);

    let spec = |observed: &str| {
        let src = format!(
            "event eGo: machine;
            event eOther: machine;
            machine Main {{ start state S {{ entry {{ announce eGo, this; announce eOther, this; }} }} }}
            spec P observes {observed} {{
                var last: machine;
                start state S {{
                    on eGo do (m: machine) {{ }}
                    on eOther do (m: machine) {{ assert last != m; }}
                }}
            }}"
        );
        let diags = lint_src(&src);
        (diags.iter()).any(|d| d.code == Some(codes::L_UNINIT_REF))
    };
    assert!(spec("eGo, eOther"));
    // The spec never sees `eOther`.
    assert!(!spec("eGo"));
}

#[test]
fn l0104_follows_functions_that_call_each_other() {
    let unassigned = |code: &str| {
        let reads = "down(3); send a, eGo; send b, eGo;";
        let found = unassigned_in_entry(reads, code).into_iter();
        found.map(|(name, _)| name).collect::<Vec<_>>()
    };
    let both = "fun down(n: int) { a = this; if (n > 0) { up(n); } else { b = this; } }
                fun up(n: int) { b = this; down(n - 1); }";
    assert_eq!(unassigned(both), [""; 0]);
    let only_a = "fun down(n: int) { if (n > 0) { up(n); return; } a = this; }
                  fun up(n: int) { if ($) { b = this; } down(n - 1); }";
    assert_eq!(unassigned(only_a), ["b"]);
    // It never returns, so nothing after it runs.
    let endless = "fun down(n: int) { up(n); }
                   fun up(n: int) { down(n); }";
    assert_eq!(unassigned(endless), [""; 0]);
    let reads = "fun down(n: int) { if ($) { up(n); } a = this; b = this; }
                 fun up(n: int) { send b, eGo; down(n); }";
    assert_eq!(unassigned(reads), ["b"]);
}
