//! `invariant` declarations in both checking engines: what the search must not skip, what is part
//! of the state, and how often they are evaluated. The evaluation itself is compared with a second
//! evaluator in `p-test-harness`, and each kind of invariant has a model in `Tst/runtime`.

use std::sync::Arc;

use p_checker::explicit::auto::run_mutation_check;
use p_checker::explicit::engine::ExplicitEngine;
use p_checker::explicit::scalarset::{ScalarsetConfig, ScalarsetSymmetry};
use p_checker::{
    BugCategory, BugFindingEngine, CheckConfig, CheckOutcome, CheckReport, ExplicitConfig,
    ExplicitMode, ExplicitOutcome, PropertyReport, PropertyStatus, Strategy, Verdict,
};
use p_ir::{CoreProgram, LowerOptions};
use p_span::SourceMap;
use p_vm::code::Code;
use p_vm::compile::compile_program;
use p_vm::property::{Properties, PropertyWatch};
use p_vm::runtime::{Runtime, RuntimeConfig};
use p_vm::{ForeignRegistry, MachineInstanceId, StepAction, VmError, VmStepper};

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
    test tc { system { Main, A, B }; main Main; }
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

        // Some state has to satisfy the negation, and nothing else is to be evaluated.
        let model = self::model(&format!(
            "{INDEPENDENT} reachable order: exists (a: A, b: B) :: !({invariant});"
        ));
        let out = model.search(ExplicitConfig {
            enable_dpor: true,
            ..with_invariants()
        });
        assert_eq!(out.check.report.verdict, Verdict::Pass, "{invariant}");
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
    test tc { system { Main, W }; main Main; }
";

/// Two states that differ only in which of two equal machines did something in the past.
#[test]
fn machine_symmetry_covers_what_is_remembered() {
    // The lost message has its sender as payload.
    let lost = "
        event eHi: N; event eOver: Sink;
        machine Sink(m: Main) { start state S { entry { send m, eOver, this; raise halt; } ignore eHi; } }
        machine N(sink: Sink) {
            start state S { entry { } on idle do { send sink, eHi, this; } }
        }
        machine Main { start state S {
            entry { new Sink(this); }
            on eOver do (s: Sink) { new N(s); new N(s); }
        } }
        invariant from_n: forall (e: eHi) :: e.payload is N;
        test tc { system { Main, N, Sink }; main Main; }";
    same_for_both_machines(lost, &[0, 1, 0], [2, 3], 1);
    // One of them took a message.
    let taken = "
        event eHi;
        machine N { start state S { entry { } on idle do { send this, eHi; } on eHi do { } } }
        machine Main { start state S { entry { new N(); new N(); } } }
        invariant to_n: forall (e: eHi, n: N) :: received e && e targets n ==> n is S;
        test tc { system { Main, N }; main Main; }";
    same_for_both_machines(taken, &[0], [1, 2], 2);
}

/// Lets the machines of `setup` run, then both `equal` ones. After that, `times` more segments of
/// the first or of the second have to give the same state, up to symmetry.
fn same_for_both_machines(src: &str, setup: &[u32], equal: [u32; 2], times: usize) {
    let model = model(src);
    let properties = Properties::compile(&model.core, &model.code, 0);
    let config = RuntimeConfig {
        properties: Some(PropertyWatch::new(Arc::new(properties))),
        ..RuntimeConfig::default()
    };
    let registry = Arc::new(ForeignRegistry::new());
    let mut rt = Runtime::new_with_config(Arc::clone(&model.code), 0, registry, config).unwrap();
    let run = |rt: &mut Runtime, actor: u32| {
        let action = StepAction::RunActor(MachineInstanceId(actor));
        rt.step(action).unwrap();
        while rt.machines_in_a_segment().next().is_some() {
            rt.step(action).unwrap();
        }
    };
    for actor in setup.iter().chain(&equal) {
        run(&mut rt, *actor);
    }
    let symmetry = ScalarsetSymmetry::analyze(&model.code, 0, &ScalarsetConfig::default());
    let key = |actor: u32, times| {
        let mut rt = rt.clone();
        (0..times).for_each(|_| run(&mut rt, actor));
        symmetry.canonical_state_bytes(&rt)
    };
    assert_eq!(key(equal[0], times), key(equal[1], times), "{src}");
    assert_ne!(key(equal[0], times), key(equal[0], 0), "{src}");
}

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

    // A sequence that is built from the keys has their order. A set does not.
    let sequence = "invariant built: forall (m: Main, w: W) ::
                        w in m.all && [v for v in keys(m.all)][0] == w ==> w.x < 5;";
    let set = "invariant built: forall (m: Main) :: {w for w in keys(m.all)}.size() < 5;";
    let equal_workers = WORKERS.replace("all[w] = i;", "all[w] = 0;");
    for (invariant, expected) in [
        (ordered, &["scalarset"][..]),
        (sequence, &["scalarset"]),
        (set, &[]),
    ] {
        let out = model(&format!("{equal_workers} {invariant}")).search(scalarset());
        assert_eq!(out.check.report.verdict, Verdict::Pass);
        let why = &out.check.report.reductions_without_effect;
        assert_eq!(switched_off(&out), expected, "{invariant}: {why:?}");
    }
}

/// `exists (x in s) :: x == n` leaves some values for `n`. None that matters is left out.
#[test]
fn a_query_limits_a_variable() {
    let report = |variables: &str, body: &str| {
        let model = model(&format!(
            "event eGo: seq[int];
            machine Main {{
                var log: seq[int];
                var ages: map[int, int];
                var table: map[int, set[int]];
                entry {{
                    log = [4, 6];
                    ages = {{1: 70, 2: 80}};
                    table[1] = {{4, 5}};
                    send this, eGo, [];
                }}
                on eGo do (none_) {{ }}
            }}
            invariant i: forall (m: Main, {variables}) :: {body};
            test tc {{ system {{ Main }}; main Main; }}"
        ));
        model.search(with_invariants()).check.report
    };
    // The values of `n` for which the condition holds, which has to be all of them.
    for (condition, values) in [
        ("exists (i in 2 ..< 5) :: i == n", "2, 3, 4"),
        ("exists (x in m.log) :: n == x + 1", "5, 7"),
        ("!(forall (x in m.log) :: x != n)", "4, 6"),
        ("exists (k, v in m.ages) :: v == n", "70, 80"),
        (
            "exists (k, v in m.ages) :: n == k || n == v - k",
            "1, 2, 69, 78",
        ),
        ("exists (k, s in m.table) :: n in s", "4, 5"),
        (
            "exists (k in m.table) :: exists (x in m.table[k]) :: x == n",
            "4, 5",
        ),
        ("n in m.log && forall (x in m.log) :: x <= n", "6"),
        ("n in {x * 2 for x in m.log if x > 4}", "12"),
    ] {
        let of_n = |claim: String| report("n: int", &format!("({condition}) ==> {claim}"));
        let all = of_n(format!("n in {{{values}}}"));
        assert_eq!(all.verdict, Verdict::Pass, "{condition}: {:?}", all.bug);
        for value in values.split(", ") {
            let report = of_n(format!("n != {value}"));
            assert_eq!(report.verdict, Verdict::Bug, "{condition}: {value}");
        }
    }
    // What the query goes through depends on `k`, so `k` has to have its value first.
    for (claim, verdict) in [
        ("n in {4, 5, 6, 7}", Verdict::Pass),
        ("n != 5", Verdict::Bug),
        ("n != 7", Verdict::Bug),
    ] {
        let condition = "(exists (x in [k, k + 1]) :: x == n) && k in m.log";
        let report = report("n: int, k: int", &format!("{condition} ==> {claim}"));
        assert_eq!(report.verdict, verdict, "{claim}: {:?}", report.bug);
    }
    // `m.table[9]` is an error, but the part before it is false for every number.
    let report = report(
        "n: int",
        "n * n < 0 && (exists (x in m.table[9]) :: x == n) ==> false",
    );
    let reason = property(&report, "i").reason.as_deref();
    assert!(
        reason.is_some_and(|r| r.contains("too many values")),
        "{report:?}"
    );
}

/// Whether a message can break the invariant is known without its payload only for some queries:
/// there may be nothing to go through.
#[test]
fn a_query_without_elements_is_false_or_true() {
    let verdict = |body: &str| {
        let model = model(&format!(
            "event eGo: (items: seq[int]);
            machine Main {{
                entry {{ send this, eGo, (items = [],); }}
                on eGo do (none_) {{ }}
            }}
            invariant i: forall (e: eGo) :: {body};
            test tc {{ system {{ Main }}; main Main; }}"
        ));
        model.search(with_invariants()).check.report.verdict
    };
    assert_eq!(verdict("exists (x in e.items) :: true"), Verdict::Bug);
    assert_eq!(verdict("exists (i in 0 ..< 0) :: true"), Verdict::Bug);
    assert_eq!(verdict("!(forall (x in e.items) :: false)"), Verdict::Bug);
    assert_eq!(verdict("forall (x in e.items) :: false"), Verdict::Pass);
    assert_eq!(verdict("!(exists (x in e.items) :: true)"), Verdict::Pass);
}

#[test]
fn the_past_is_part_of_the_state_only_if_an_invariant_asks_for_it() {
    // Whether `N` takes `eMaybe` or halts before, all fields and buffers are the same at the end.
    let base = "
        event eMaybe; event eStop;
        machine N { start state S { ignore eMaybe; on eStop do { raise halt; } } }
        machine A(n: N) { start state S { entry { send n, eMaybe; } } }
        machine B(n: N) { start state S { entry { send n, eStop; } } }
        machine Main { start state S { entry {
            var n: N; n = new N(); new A(n); new B(n);
        } } }
        test tc { system { Main, N, A, B }; main Main; }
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
            test tc {{ system {{ Main }}; main Main; }}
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
        test tc { system { Main }; main Main; }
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
         invariant pairs: forall (a: eTick, b: eTick) :: a before b ==> {pairs};
         invariant small: forall (m: Main) :: m.last <= {limit};
         test tc {{ system {{ Main }}; main Main; }}"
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
fn a_replay_evaluates_the_invariants_in_its_last_state() {
    let model = long_run(3000, "b.payload < 150");
    let properties = Arc::new(Properties::compile(&model.core, &model.code, 0));
    // The model has a single run. This is the step after which the violation is found.
    let found_after = |properties, replay: Option<usize>| {
        let mut config = RuntimeConfig {
            properties: Some(properties),
            ..RuntimeConfig::default()
        };
        if let Some(steps) = replay {
            config = config.for_replay(steps);
        }
        let registry = Arc::new(ForeignRegistry::new());
        let mut rt = Runtime::new_with_config(Arc::clone(&model.code), 0, registry, config)
            .expect("the test starts");
        (1..=replay.unwrap_or(1000)).find(|_| {
            let action = rt.enabled_actions()[0];
            matches!(rt.step(action), Err(VmError::PropertyViolated(_)))
        })
    };
    let first = found_after(PropertyWatch::new(Arc::clone(&properties)), None).unwrap();
    let sampled = found_after(PropertyWatch::sampling(Arc::clone(&properties)), None).unwrap();
    assert!(first < sampled, "{first} {sampled}");
    let sampling = PropertyWatch::sampling(properties);
    assert_eq!(found_after(sampling, Some(first)), Some(first));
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
/// them. The door is open for one step only.
const BUSY: &str = "
    event eTick; event eNoise; event eClose;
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
    machine Door { var open: bool; var ticks: int; start state S {
        entry { send this, eTick; }
        on eTick do {
            ticks = ticks + 1;
            if (ticks < 10) { send this, eTick; } else { send this, eClose; open = true; }
        }
        on eClose do { open = false; }
    } }
    spec Noise observes eNoise { start state S { ignore eNoise; } }
    machine Main { start state S { entry {
        var i: int; while (i < 12) { new N(); i = i + 1; } new Door();
    } } }
    test tc { system { Main, N, Door }; main Main; check Noise; }
";

#[test]
fn random_testing_finishes_paused_handlers_and_its_trace_can_be_repeated() {
    let model = model(&format!(
        "{BUSY} invariant closed: forall (d: Door) :: !d.open;"
    ));
    let config = |strategy, shrink| CheckConfig {
        schedules: 1,
        max_steps: 300,
        strategy,
        invariants: true,
        shrink_bug_trace: shrink,
        ..CheckConfig::default()
    };
    for seed in 1..6 {
        let config = config(Strategy::Random, false);
        let out = model.random(&CheckConfig { seed, ..config });
        assert_eq!(out.report.verdict, Verdict::Bug, "seed {seed}");
    }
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
    assert!(shrunk.message.contains("'closed' is false"));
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
        test tc { system { Main, Loop, N }; main Main; }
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
        Some("it uses `f`, which neither the test nor its driver defines")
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
        test tc { system { Main }; main Main; }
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

#[test]
fn a_reachable_can_catch_a_mutant() {
    let killed = |value: i32| {
        let model = model(&format!(
            "event eGo: int;
             machine Main {{ var x: int; start state S {{
                 entry {{ send this, eGo, 2; }}
                 on eGo do (n: int) {{ if (n > 1) {{ x = 1; }} }}
             }} }}
             reachable done: exists (m: Main) :: m.x == {value};
             test tc {{ system {{ Main }}; main Main; }}"
        ));
        let config = ExplicitConfig {
            invariants: true,
            ..ExplicitConfig::default()
        };
        let registry = Arc::new(ForeignRegistry::new());
        let code = Arc::clone(&model.code);
        let report = run_mutation_check(&model.core, code, 0, registry, &config, None);
        (report.killed, report.total_mutants)
    };
    let (caught, all) = killed(1);
    assert!(caught > 0, "{caught} of {all}");
    // The original does not get there either, so no mutant is to blame.
    assert_eq!(killed(5).0, 0);
}

/// While a bug is shrunk, only the invariant that it breaks is looked at. Otherwise the step of `G`
/// would have to stay, because without it `guarded` is false first.
#[test]
fn shrinking_looks_only_at_the_invariant_of_the_bug() {
    let model = model(
        "event eGo;
         machine G { var up: bool; start state S { on eGo do { up = true; } } }
         machine X { var x: int; start state S { on eGo do { x = 1; } } }
         machine Main { start state S { entry {
             var g: G; var x: X; g = new G(); x = new X(); send g, eGo; send x, eGo;
         } } }
         invariant guarded: forall (g: G, x: X) :: x.x == 1 ==> g.up;
         invariant zero: forall (x: X) :: x.x == 0;
         test tc { system { Main, G, X }; main Main; }",
    );
    let mut seen = 0;
    for seed in 0..20 {
        let bug = |shrink| {
            let out = model.random(&CheckConfig {
                seed,
                schedules: 1,
                strategy: Strategy::Random,
                invariants: true,
                shrink_bug_trace: shrink,
                ..CheckConfig::default()
            });
            out.report.bug.expect("one of them is false")
        };
        let shrunk = bug(true);
        if !shrunk.message.contains("'zero'") {
            continue;
        }
        seen += 1;
        assert!(
            shrunk.shrunk_steps < bug(false).original_steps,
            "seed {seed}"
        );
        let of_g = (shrunk.shrunk_trace_summary.iter())
            .any(|step| step.machine == "G(1)" && step.kind == "dequeue");
        assert!(!of_g, "seed {seed}: {:?}", shrunk.shrunk_trace_summary);
    }
    assert!(seen > 0);
}

/// The message quotes the expression that fails as it could stand in the source.
#[test]
fn a_message_quotes_what_cannot_be_evaluated() {
    let quoted = |value: &str| {
        let model = model(&format!(
            "enum Color {{ RED, GREEN }}
            event eGo;
            machine Main {{
                var log: seq[int]; var ids: set[int]; var ages: map[int, int]; var x: int;
                var pair: (a: int, b: int); var last: option[int]; var name: string; var ok: bool;
                entry {{ send this, eGo; }}
                on eGo do {{ x = 1; }}
            }}
            invariant fails: forall (m: Main) :: [{value}].slice(0, 0).last() == {value};
            test tc {{ system {{ Main }}; main Main; }}"
        ));
        let out = model.search(with_invariants());
        let message = out.check.report.bug.expect("the sequence is empty").message;
        let (_, quoted) = message
            .split_once(": `[")
            .unwrap_or_else(|| panic!("{message}"));
        let end = "].slice(0, 0)` is empty";
        (quoted
            .strip_suffix(end)
            .unwrap_or_else(|| panic!("{message}")))
        .to_string()
    };
    for text in [
        "m.x",
        "(m.x + 1) * 2",
        "m.x + (1 * 2)",
        "-(m.x - 1)",
        "!(m.ok || m.ok)",
        "!m.ok",
        "(m.x < 1) == (m.x > 2)",
        "[m.x, 1].last()",
        "m.log + [1]",
        "(m.log + [1]).slice(0, 1)",
        "m.log.indexOf(2)",
        "m.log.sum()",
        "m.ids.union({1, 2})",
        "m.ids.intersect({1})",
        "m.ids.difference(m.ids)",
        "m.ids.isSubsetOf(m.ages.keys())",
        "3 in m.ids",
        "m.ages.get(1)",
        "m.ages.get(1, 2)",
        "m.ages.get(1).getOr(m.x)",
        "m.last.getOr(0)",
        "{1: m.x}",
        "min(m.x, 3)",
        "max(m.x, 3)",
        "abs(m.x)",
        "m.pair with (b = 2)",
        "(m.pair with (b = 2)) with (a = 1)",
        "(m.pair with (b = 2)).a",
        "(m.log + [1])[0]",
        "(m is Main) && !(m is Main)",
        "(if (m.ok) 1 else m.x)",
        "m.name + \"a\"",
        "GREEN",
        "(forall (i in m.log) :: i > 0)",
        "(exists (i, a in m.ages) :: (i + a) == m.x)",
        "(forall (i in 0 ..< (m.x + 1)) :: i in m.ids)",
        "{i + 1 for i in m.log if i > 0}",
        "[i for i in m.log].sum()",
        "sizeof({a for i, a in m.ages})",
    ] {
        assert_eq!(quoted(text), text);
    }
    // `none` and empty collections have no other text.
    assert_eq!(
        quoted("(if (m.ok) none else m.last)"),
        "(if (m.ok) none else m.last)"
    );
    assert_eq!(quoted("(m.log == [])"), "m.log == []");
    assert_eq!(quoted("(m.ids == {})"), "m.ids == {}");
    assert_eq!(quoted("m.ids.contains(3)"), "3 in m.ids");
    // Calls with several values are calls with two.
    assert_eq!(quoted("min(m.x, 2, 3)"), "min(min(m.x, 2), 3)");
}
