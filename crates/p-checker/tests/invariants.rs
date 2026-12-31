//! `invariant` declarations in both checking engines: what the search must not skip, what is part
//! of the state, and how often they are evaluated. The evaluation itself is compared with a second
//! evaluator in `p-test-harness`, and each kind of invariant has a model in `Tst/runtime`.

use std::sync::Arc;

use p_checker::explicit::auto::run_mutation_check;
use p_checker::explicit::engine::ExplicitEngine;
use p_checker::{
    BugCategory, BugFindingEngine, CheckConfig, CheckOutcome, CheckReport, ExplicitConfig,
    ExplicitMode, ExplicitOutcome, PropertyReport, PropertyStatus, Strategy, Verdict,
};
use p_ir::{CoreProgram, LowerOptions};
use p_span::SourceMap;
use p_vm::ForeignRegistry;
use p_vm::code::Code;
use p_vm::compile::compile_program;

struct Model {
    core: CoreProgram,
    code: Arc<Code>,
}

fn model(src: &str) -> Model {
    let mut sm = SourceMap::new();
    let fid = sm.add_file("test.p", src);
    let parsed = p_syntax::parse(fid, src);
    assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
    let (program, diags) = p_sema::analyze(&sm, &[parsed.file], false);
    assert!(!diags.has_errors(), "{:?}", diags.diagnostics);
    let (core, diags) = p_ir::lower(&program, &LowerOptions::default());
    assert!(!diags.has_errors(), "{:?}", diags.diagnostics);
    let code = compile_program(&core).expect("the model compiles");
    Model { core, code }
}

impl Model {
    fn search(&self, config: ExplicitConfig) -> ExplicitOutcome {
        let config = ExplicitConfig {
            check_liveness: false,
            ..config
        };
        let registry = Arc::new(ForeignRegistry::new());
        ExplicitEngine::run(&self.core, Arc::clone(&self.code), 0, registry, &config)
    }

    fn random(&self, config: &CheckConfig) -> CheckOutcome {
        BugFindingEngine::check_with_context(
            Arc::clone(&self.code),
            0,
            Arc::new(ForeignRegistry::new()),
            Some(&self.core),
            None,
            config,
            None,
        )
    }
}

fn with_invariants() -> ExplicitConfig {
    ExplicitConfig {
        invariants: true,
        ..ExplicitConfig::default()
    }
}

fn property<'a>(report: &'a CheckReport, name: &str) -> &'a PropertyReport {
    (report.properties.iter())
        .find(|p| p.name == name)
        .unwrap_or_else(|| panic!("no result for {name}: {:?}", report.properties))
}

fn switched_off(outcome: &ExplicitOutcome) -> Vec<&str> {
    (outcome.check.report.reductions_without_effect.iter())
        .map(|r| r.reduction.as_str())
        .collect()
}

/// Two machines that never talk to each other: to a partial-order reduction, all orders of their
/// steps are the same.
const INDEPENDENT: &str = "
    event eGo;
    machine A { var x: int; start state S { on eGo do { x = 1; } } }
    machine B { var y: int; start state S { on eGo do { y = 1; } } }
    machine Main { start state S { entry {
        var a: A; var b: B; a = new A(); b = new B(); send a, eGo; send b, eGo;
    } } }
    test tc [main=Main]: { Main, A, B };
";

#[test]
fn partial_order_reduction_is_switched_off() {
    for invariant in ["a.x >= b.y", "b.y >= a.x"] {
        let model = model(&format!(
            "{INDEPENDENT} invariant order: forall (a: A, b: B) :: {invariant};"
        ));
        let out = model.search(ExplicitConfig {
            enable_dpor: true,
            ..with_invariants()
        });
        let bug = out.check.report.bug.as_ref().expect(invariant);
        assert_eq!(bug.category, BugCategory::InvariantViolation);
        assert_eq!(switched_off(&out), ["dpor"]);
        assert_eq!(out.stats.dpor_pruned_actions, 0);
    }
}

#[test]
fn reductions_stay_on_if_nothing_is_evaluated() {
    let dpor = |invariants| ExplicitConfig {
        enable_dpor: true,
        invariants,
        ..ExplicitConfig::default()
    };
    let without = model(INDEPENDENT).search(dpor(true));
    assert!(switched_off(&without).is_empty());
    assert!(without.stats.dpor_pruned_actions > 0);
    // The model has an invariant, but it is not asked for.
    let with = model(&format!("{INDEPENDENT} invariant yes: true;")).search(dpor(false));
    assert!(with.stats.dpor_pruned_actions > 0);
    assert!(with.check.report.properties.is_empty());
}

const WORKERS: &str = "
    event eGo: int;
    machine W { var x: int; start state S { on eGo do (n: int) { x = n; } } }
    machine Main {
        var all: map[W, int];
        start state S { entry {
            var i: int; var w: W;
            while (i < 3) { w = new W(); all[w] = i; send w, eGo, 1; send w, eGo, 2; i = i + 1; }
        } }
    }
    test tc [main=Main]: { Main, W };
";

#[test]
fn machine_symmetry_needs_an_invariant_that_does_not_order_machines() {
    let scalarset = || ExplicitConfig {
        enable_scalarset: true,
        ..with_invariants()
    };
    let symmetric = "invariant all_small: forall (w: W, v: W) :: w.x + v.x < 5;";
    let ordered = "invariant first: forall (m: Main, w: W) ::
                       w in m.all && keys(m.all)[0] == w ==> w.x < 5;";

    let workers = WORKERS.replace("all[w] = i;", "");
    let symmetric = model(&format!("{workers} {symmetric}"));
    let merged = symmetric.search(scalarset());
    assert_eq!(merged.check.report.verdict, Verdict::Pass);
    assert!(switched_off(&merged).is_empty());
    let full = symmetric.search(with_invariants());
    assert!(merged.stats.states_visited < full.stats.states_visited);

    let out = model(&format!("{WORKERS} {ordered}")).search(scalarset());
    assert_eq!(out.check.report.verdict, Verdict::Pass);
    assert_eq!(switched_off(&out), ["scalarset"]);
}

#[test]
fn the_past_is_part_of_the_state_only_if_an_invariant_asks_for_it() {
    // Whether `N` takes `eMaybe` or halts before, all fields and buffers are the same at the end.
    let base = "
        event eMaybe; event eStop;
        machine N { start state S { ignore eMaybe; on eStop do { raise halt; } } }
        machine A { start state S { entry (n: N) { send n, eMaybe; } } }
        machine B { start state S { entry (n: N) { send n, eStop; } } }
        machine Main { start state S { entry {
            var n: N; n = new N(); new A(n); new B(n);
        } } }
        test tc [main=Main]: { Main, N, A, B };
        ";
    let states = |invariant: &str| {
        let out = model(&format!("{base} {invariant}")).search(with_invariants());
        assert!(out.stats.limits.is_empty());
        (out.stats.states_visited, out.check.report.verdict)
    };
    let (plain, _) = states("");
    assert_eq!(
        states("invariant i: exists (n: N) :: n is S;"),
        (plain, Verdict::Pass)
    );
    assert_eq!(
        states("invariant i: forall (e: eMaybe) :: inflight e ==> e is eMaybe;"),
        (plain, Verdict::Pass)
    );
    let (with_past, verdict) =
        states("invariant i: forall (e: eMaybe) :: received e ==> (exists (n: N) :: e targets n);");
    assert_eq!(verdict, Verdict::Pass);
    assert!(with_past > plain, "{with_past} > {plain}");
    // Both ends are found.
    for wrong in ["received e || inflight e", "!(received e)"] {
        let (_, verdict) = states(&format!("invariant i: forall (e: eMaybe) :: {wrong};"));
        assert_eq!(verdict, Verdict::Bug, "{wrong}");
    }
}

/// Messages that cannot break the invariant are not looked at.
#[test]
fn an_if_hides_a_message_only_if_no_part_can_be_false_or_fail() {
    let verdict = |invariant: &str| {
        let out = model(&format!(
            "event eGo: int;
            machine Main {{
                var ready: bool; var xs: seq[int];
                start state S {{
                    entry {{ send this, eGo, 1; }}
                    on eGo do {{ ready = true; xs = [1]; }}
                }}
            }}
            test tc [main=Main]: {{ Main }};
            invariant i: forall (p: Main, e: eGo) :: {invariant};"
        ))
        .search(with_invariants());
        out.check.report.verdict
    };
    for fine in [
        "if (p.ready) true else e.payload == 1",
        "if (p.ready) p.xs[0] == 1 || true else true",
        "if (e is eGo) true else p.xs[0] == 1",
    ] {
        assert_eq!(verdict(fine), Verdict::Pass, "{fine}");
    }
    for wrong in [
        "if (p.ready) true else e.payload == 2",
        "if (p.ready) e.payload == 2 else true",
        "if (p.ready) true else p.xs[0] == 1 || true",
        "if (p.ready) true else true && p.xs[0] == 1",
        "if (p.xs[0] == 1) true else true",
        "if (!(e is eGo)) true else e.payload == 2",
    ] {
        assert_eq!(verdict(wrong), Verdict::Bug, "{wrong}");
    }
}

#[test]
fn a_message_that_is_sent_forever_leaves_finitely_many_states() {
    let base = "
        event ePing: int;
        machine Main { start state S {
            entry { send this, ePing, 0; }
            on ePing do (n: int) { send this, ePing, 1 - n; }
        } }
        test tc [main=Main]: { Main };
        ";
    let search = |invariant: &str| {
        model(&format!("{base} invariant i: {invariant};")).search(ExplicitConfig {
            max_states: 500,
            ..with_invariants()
        })
    };
    let out = search("forall (e: ePing) :: received e ==> e.payload < 2");
    assert_eq!(out.check.report.verdict, Verdict::Pass);
    assert!(out.stats.exhaustive_completed);
    // To tell equal messages apart, all of them have to be kept.
    let out = search("forall (e: ePing, f: ePing) :: received e && received f && e != f ==> true");
    assert_eq!(out.check.report.verdict, Verdict::Pass);
    let out = search("forall (e: ePing, f: ePing) :: e <~ f ==> e != f");
    assert_eq!(out.check.report.verdict, Verdict::Incomplete);
}

/// One machine sends to itself for a long time, and the invariant compares all pairs of messages.
fn long_run(limit: usize, pairs: &str) -> Model {
    model(&format!(
        "event eTick: int;
         machine Main {{ var last: int; start state S {{
             entry {{ send this, eTick, 0; }}
             on eTick do (n: int) {{ last = n; if (n < 3000) {{ send this, eTick, n + 1; }} }}
         }} }}
         machine Idle {{ start state S {{ }} }}
         invariant pairs: forall (a: eTick, b: eTick) :: a <~ b ==> {pairs};
         invariant small: forall (m: Main) :: m.last <= {limit};
         test tc [main=Main]: {{ Main }};"
    ))
}

#[test]
fn an_expensive_invariant_is_left_out_in_some_states_of_a_long_run() {
    let run = |workers| {
        long_run(3000, "a.payload < b.payload").random(&CheckConfig {
            schedules: 2,
            strategy: Strategy::Random,
            workers,
            invariants: true,
            ..CheckConfig::default()
        })
    };
    let out = run(1);
    let report = &out.report;
    assert_eq!(report.verdict, Verdict::Pass);
    let (pairs, small) = (property(report, "pairs"), property(report, "small"));
    assert_eq!(pairs.status, PropertyStatus::Held);
    assert_eq!((small.evaluations, small.states_left_out), (2 * 3002, 0));
    assert_eq!(pairs.evaluations + pairs.states_left_out, small.evaluations);
    assert!(pairs.evaluations > 100 && pairs.states_left_out > pairs.evaluations);
    assert!(pairs.describe().contains("left out in"));

    let other = run(3);
    let other = property(&other.report, "pairs");
    assert_eq!(
        (other.evaluations, other.states_left_out),
        (pairs.evaluations, pairs.states_left_out)
    );
}

#[test]
fn a_bug_after_a_long_run_is_replayed_and_named() {
    let out = long_run(1500, "a.payload < b.payload").random(&CheckConfig {
        schedules: 1,
        strategy: Strategy::Random,
        invariants: true,
        shrink_bug_trace: false,
        ..CheckConfig::default()
    });
    let bug = out.report.bug.as_ref().expect("the limit is passed");
    assert!(
        bug.message
            .contains("'small' is false for m = Main(0), m.last = 1501"),
        "{}",
        bug.message
    );
    let violated = bug.property.as_ref().expect("the property is named");
    assert_eq!(
        (violated.name.as_str(), violated.kind.as_str()),
        ("small", "invariant")
    );
    assert_eq!(violated.values[1].value, "1501");
    assert!(out.trace.is_some());
}

#[test]
fn an_expensive_invariant_that_is_false_is_replayed_and_shrunk() {
    let out = long_run(3000, "b.payload < 300").random(&CheckConfig {
        schedules: 1,
        strategy: Strategy::Random,
        invariants: true,
        ..CheckConfig::default()
    });
    let bug = out.report.bug.as_ref().expect("the invariant is false");
    assert!(bug.message.contains("'pairs' is false"), "{}", bug.message);
    assert!(bug.original_steps >= 302 && bug.shrunk_steps <= bug.original_steps);
    let pairs = property(&out.report, "pairs");
    assert_eq!(pairs.status, PropertyStatus::Violated);
    assert!(pairs.states_left_out > 0);
}

/// Handlers that are paused nearly all the time, so that a random run has few states between
/// them. `once` is false only between two messages.
const BUSY: &str = "
    event eTick; event eNoise;
    machine N { var x: int; start state S {
        entry { send this, eTick; }
        on eTick do {
            send this, eNoise; send this, eNoise; send this, eNoise;
            x = x + 1;
            send this, eNoise; send this, eNoise; send this, eNoise;
            send this, eTick;
        }
        ignore eNoise;
    } }
    spec Noise observes eNoise { start state S { ignore eNoise; } }
    machine Main { start state S { entry {
        var i: int; while (i < 8) { new N(); i = i + 1; }
    } } }
    test tc [main=Main]: assert Noise in { Main, N };
";

#[test]
fn random_testing_finishes_paused_handlers_and_its_trace_can_be_repeated() {
    let model = model(&format!(
        "{BUSY} invariant once: forall (n: N) :: n.x <= 1;"
    ));
    let config = |strategy, shrink| CheckConfig {
        schedules: 5,
        max_steps: 400,
        strategy,
        invariants: true,
        shrink_bug_trace: shrink,
        ..CheckConfig::default()
    };
    let out = model.random(&config(Strategy::Random, false));
    let bug = out.report.bug.as_ref().expect("the invariant is false");
    assert_eq!(bug.category, BugCategory::InvariantViolation);

    let replay = out.report.replay.as_deref().expect("there is a replay");
    let replay = Strategy::parse(replay).expect("it is a strategy");
    let again = model.random(&config(replay, false));
    let again = again.report.bug.expect("the same bug");
    assert_eq!(
        (&again.message, again.original_steps),
        (&bug.message, bug.original_steps)
    );

    let shrunk = model.random(&config(Strategy::Random, true));
    let shrunk = shrunk.report.bug.expect("the same bug");
    assert!(shrunk.shrunk_steps < bug.original_steps);
    assert!(shrunk.message.contains("'once' is false"));
}

#[test]
fn an_endless_handler_does_not_stop_random_testing() {
    let src = "
        event eGo;
        machine Loop { start state S { on eGo do { while (true) { send this, eGo; } } } }
        machine N { var x: int; start state S { on eGo do { x = 1; } } }
        machine Main { start state S { entry {
            var l: Loop; var n: N; l = new Loop(); n = new N(); send l, eGo; send n, eGo;
        } } }
        invariant zero: forall (n: N) :: n.x == 0;
        test tc [main=Main]: { Main, Loop, N };
    ";
    let out = model(src).random(&CheckConfig {
        schedules: 10,
        max_steps: 300,
        invariants: true,
        ..CheckConfig::default()
    });
    // Once `Loop` has started, no state is between two handlers.
    let zero = property(&out.report, "zero");
    assert!(zero.evaluations > 0);
}

#[test]
fn the_counts_of_both_parts_of_auto_mode_are_added() {
    let src = format!(
        "{BUSY} pure f(): int;
         invariant grows: forall (n: N) :: n.x >= 0;
         invariant off: f() > 0;"
    );
    let out = model(&src).search(ExplicitConfig {
        mode: ExplicitMode::Auto,
        max_states: 300,
        max_depth: 40,
        auto_handoff_schedules: Some(3),
        ..with_invariants()
    });
    assert!(out.stats.handed_off_to_bugfinding);
    let only_search = model(&src).search(ExplicitConfig {
        max_states: 300,
        max_depth: 40,
        ..with_invariants()
    });
    let report = &out.check.report;
    let grows = property(report, "grows");
    assert_eq!(grows.status, PropertyStatus::Held);
    assert!(grows.evaluations > property(&only_search.check.report, "grows").evaluations);
    let off = property(report, "off");
    assert_eq!(off.status, PropertyStatus::NotChecked);
    assert_eq!(
        off.reason.as_deref(),
        Some("it uses `f`, which has no body")
    );
}

#[test]
fn an_invariant_can_catch_a_mutant() {
    let src = "
        event eGo: int;
        machine Main { var x: int; start state S {
            entry { send this, eGo, 1; }
            on eGo do (n: int) { if (n > 1) { x = 1; } }
        } }
        invariant zero: forall (m: Main) :: m.x == 0;
        test tc [main=Main]: { Main };
    ";
    let model = model(src);
    let killed = |invariants| {
        let config = ExplicitConfig {
            invariants,
            ..ExplicitConfig::default()
        };
        let registry = Arc::new(ForeignRegistry::new());
        let code = Arc::clone(&model.code);
        run_mutation_check(&model.core, code, 0, registry, &config, None).killed
    };
    assert_eq!(killed(false), 0);
    assert!(killed(true) > 0);
}
