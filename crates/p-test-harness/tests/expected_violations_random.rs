#![forbid(unsafe_code)]
//! Random models with `expect violation Probe;`: every engine finds the violation exactly if some
//! run shows it, whatever else goes wrong on the way.
//!
//! Which runs show it is decided here by a simple search over all states, which does not use what
//! `p-checker` knows about expectations. `P4_FUZZ_CASES` sets the number of models, as in
//! `structured_differential`.

use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;

use p_checker::bugfinding::{BugFindingEngine, CheckConfig};
use p_checker::{BugCategory, CheckReport, Verdict};
use p_ir::p_sema::Temperature;
use p_test_harness::directives::EngineKind;
use p_test_harness::generator::{
    ALL_EXPLICIT_ENGINES, BAG_EXPLICIT_ENGINES, fuzz_case_counts, generate_multi_actor_protocol,
};
use p_test_harness::runner::{compile_in_mem, run_explicit_engine};
use p_vm::code::Code;
use p_vm::codec::encode_canonical;
use p_vm::compile::compile_program;
use p_vm::runtime::{Runtime, RuntimeConfig};
use p_vm::{BufferKind, ForeignRegistry, VmError, VmStepper};

/// What the added spec does. It needs events that both kinds of models have in some form.
const PROBES: [(&str, &str, &str); 5] = [
    (
        "fails after some orders",
        "observes eWork, eDone { var done: bool; start state S {
           on eWork do { assert !done; } on eDone do { done = true; } } }",
        "observes ePing { var last: int; start state S {
           on ePing do (v: int) { assert v >= last; last = v; } } }",
    ),
    (
        "never fails",
        "observes eWork { var n: int; start state S { on eWork do { n += 1; assert n < 9; } } }",
        "observes ePing { var n: int; start state S { on ePing do { n += 1; assert n < 9; } } }",
    ),
    (
        "is hot at the end of some runs",
        "observes eWork, eDone { start state S { on eDone goto Once; ignore eWork; }
           state Once { on eDone goto Twice; on eWork goto S; }
           hot state Twice { ignore eDone; on eWork goto S; } }",
        "observes ePing { start state S { on ePing do Look; }
           hot state One { on ePing do Look; }
           fun Look(v: int) { if (v == 1) { goto One; } else { goto S; } } }",
    ),
    (
        "has a mistake of its own",
        "observes eWork, eDone { var m: map[int, int]; var done: bool; start state S {
           on eWork do { if (done) { m[1] = m[2]; } } on eDone do { done = true; } } }",
        "observes ePing { var m: map[int, int]; var last: int; start state S {
           on ePing do (v: int) { if (v < last) { m[1] = m[2]; } last = v; } } }",
    ),
    (
        "fails at the first event",
        "observes eWork { start state S { on eWork do { assert false; } } }",
        "observes ePing { start state S { on ePing do { assert false; } } }",
    ),
];

/// The model with the added spec, and a test that expects it to fail. The spec of the model, if it
/// has one, is checked too, before the added one or after it.
fn source(seed: u64, probe: usize) -> String {
    let model = generate_multi_actor_protocol(seed);
    let (_, pool, actors) = PROBES[probe];
    let spec = if model.family == "symmetric_worker_pool" {
        pool
    } else {
        actors
    };
    let (_, test) = (model.source.split_once("test tcGen [main=Main]: ")).expect("one test");
    let machines = test.split_once("{ Main, ").expect("the machines").1;
    let machines = machines.split_once(" }").expect("the end of them").0;
    let own = (test.strip_prefix("assert "))
        .map(|rest| format!("check {};", rest.split_once(' ').expect("a name").0));
    let (before, after) = match seed % 2 {
        0 => (own.unwrap_or_default(), String::new()),
        _ => (String::new(), own.unwrap_or_default()),
    };
    format!(
        "{}\nspec Probe {spec}\ntest tcProbe {{ system {{ {machines} }}; main Main; {before} \
         check Probe; {after} expect violation Probe; }}\n",
        model.source
    )
}

/// What some run of a model shows.
#[derive(Debug, Default)]
struct Shown {
    /// `Probe` fails an `assert`, or is hot at the end.
    expected: bool,
    others: BTreeSet<String>,
    states: usize,
}

fn category(error: &VmError) -> BugCategory {
    match error {
        VmError::UnhandledEvent { .. } => BugCategory::UnhandledEvent,
        _ => BugCategory::AssertionFailure,
    }
}

/// Goes through all states. `None` if there are too many.
fn explore(code: &Arc<Code>, plan: usize, buffer: BufferKind) -> Option<Shown> {
    let config = RuntimeConfig {
        default_buffer: buffer,
        ..RuntimeConfig::default()
    };
    let registry = Arc::new(ForeignRegistry::new());
    let root = Runtime::new_with_observers(Arc::clone(code), plan, registry, config, None, None)
        .expect("the main machine only creates others");
    let probe_of = |rt: &Runtime| {
        let is_probe = |m: u32| code.machines[m as usize].name == "Probe";
        (rt.monitors().iter())
            .find(|m| is_probe(m.machine_id))
            .expect("it is checked")
            .id
    };
    let mut shown = Shown::default();
    let mut seen = HashSet::from([encode_canonical(&root)]);
    let mut open = vec![root];
    while let Some(rt) = open.pop() {
        let actions = rt.enabled_actions();
        if actions.is_empty() {
            let probe = probe_of(&rt);
            for (spec, temperature) in rt.spec_monitor_temperatures() {
                if temperature != Temperature::Hot {
                    continue;
                }
                if spec == probe {
                    shown.expected = true;
                } else {
                    shown
                        .others
                        .insert(format!("{:?}", BugCategory::LivenessViolation));
                }
            }
            if rt.is_deadlocked() {
                shown.others.insert(format!("{:?}", BugCategory::Deadlock));
            }
        }
        for action in actions {
            let mut next = rt.clone();
            match next.step(action) {
                Ok(_) => {
                    if seen.insert(encode_canonical(&next)) {
                        open.push(next);
                    }
                }
                Err(VmError::AssertionFailed { machine, .. }) if machine == probe_of(&next) => {
                    shown.expected = true;
                }
                Err(error) => {
                    shown.others.insert(format!("{:?}", category(&error)));
                }
            }
        }
        if seen.len() > 4_000 {
            return None;
        }
    }
    shown.states = seen.len();
    Some(shown)
}

/// Compares a report with what the runs show. A search that did not see everything may miss
/// something, but nothing that it reports may be wrong.
fn compare(report: &CheckReport, shown: &Shown, saw_everything: bool) -> Result<(), String> {
    let found = report.verdict == Verdict::Bug;
    let is_finished = found || report.verdict == Verdict::ExpectedBugNotFound;
    if !is_finished || report.ok != found {
        return Err(format!("{:?} with ok={}", report.verdict, report.ok));
    }
    if found != shown.expected && (found || saw_everything) {
        return Err(format!("found={found}"));
    }
    let expected = report.expected_violation.as_ref().expect("it expects one");
    let others: BTreeSet<String> = (expected.other_bugs.iter())
        .map(|bug| format!("{:?}", bug.category))
        .collect();
    if let Some(wrong) = others.iter().find(|bug| !shown.others.contains(*bug)) {
        return Err(format!("no run shows {wrong}"));
    }
    if !found && saw_everything && others.is_empty() != shown.others.is_empty() {
        return Err("the other bugs are missing".to_string());
    }
    Ok(())
}

#[test]
fn every_engine_finds_the_expected_violation_if_some_run_shows_it() {
    let (cases, _) = fuzz_case_counts();
    let (mut yes, mut no, mut on_the_way, mut skipped) = (0, 0, 0, 0);
    let mut by_probe = [(0, 0); PROBES.len()];
    for i in 0..cases * 2 {
        let seed = 0x4558_0000_0000_u64 + i as u64;
        let probe = i % PROBES.len();
        let source = source(seed, probe);
        let compiled = compile_in_mem("expected.p", &source, false, false);
        let errors: Vec<&String> = compiled.diagnostics.iter().map(|d| &d.message).collect();
        let core = (compiled.core_ir).unwrap_or_else(|| panic!("{errors:#?}\n{source}"));
        let code = compile_program(&core).unwrap_or_else(|e| panic!("{e:?}\n{source}"));
        let plan = (code.plans.iter().position(|p| p.name == "tcProbe")).expect("the test");

        for buffer in [BufferKind::Queue, BufferKind::Bag] {
            let Some(shown) = explore(&code, plan, buffer) else {
                skipped += 1;
                continue;
            };
            let engines: &[EngineKind] = match buffer {
                BufferKind::Queue => &ALL_EXPLICIT_ENGINES,
                _ => &BAG_EXPLICIT_ENGINES,
            };
            let what = PROBES[probe].0;
            let fail = |engine: &str, why: String, report: &CheckReport| -> ! {
                panic!(
                    "seed {seed}, a spec that {what}, {buffer:?}, {engine}: {why}\n{shown:?}\n\
                     {report:#?}\n{source}"
                )
            };
            for &engine in engines {
                let code = Arc::clone(&code);
                let out = run_explicit_engine(&core, code, plan, engine, buffer, 200, false);
                let report = &out.check.report;
                if let Err(why) = compare(report, &shown, true) {
                    fail(engine.as_str(), why, report);
                }
            }
            let config = CheckConfig {
                schedules: 60,
                default_buffer: buffer,
                seed,
                ..CheckConfig::default()
            };
            let registry = Arc::new(ForeignRegistry::new());
            let code = Arc::clone(&code);
            let out = BugFindingEngine::check_with_context(
                code,
                plan,
                registry,
                Some(&core),
                None,
                &config,
                None,
            );
            if let Err(why) = compare(&out.report, &shown, false) {
                fail("bugfinding", why, &out.report);
            }

            let of_probe = &mut by_probe[probe];
            if shown.expected {
                yes += 1;
                of_probe.0 += 1;
            } else {
                no += 1;
                of_probe.1 += 1;
            }
            on_the_way += usize::from(shown.expected && !shown.others.is_empty());
        }
    }
    println!(
        "{yes} shown, of these {on_the_way} next to another bug; {no} not shown; {skipped} too \
         large; {by_probe:?}"
    );
    assert!(on_the_way > 0 && no > 0, "{yes} {no} {on_the_way}");
    // Each kind of spec does what it says.
    for (i, shows) in [true, false, true, false, true].into_iter().enumerate() {
        let (yes, _) = by_probe[i];
        assert_eq!(yes > 0, shows, "{}: {by_probe:?}", PROBES[i].0);
    }
}
