#![forbid(unsafe_code)]
//! Compares the evaluation of invariants with a second, simple evaluator on random models.
//!
//! `P4_FUZZ_CASES` sets the number of models, as in `structured_differential`.

use std::collections::BTreeSet;
use std::sync::Arc;

use p_checker::explicit::engine::ExplicitEngine;
use p_checker::explicit::{ExplicitConfig, ExplicitMode};
use p_checker::{BugCategory, PropertyStatus, Verdict};
use p_ir::CoreProgram;
use p_ir::p_sema::ReachableId;
use p_ir::p_sema::hir::HirReachable;
use p_test_harness::generator::{SplitMix64, fuzz_case_counts};
use p_test_harness::property_generator::{
    F, Messages, ModelSize, Oracle, Truth, equal_ones_before, generate_formula, generate_model,
    is_between_handlers, place_definitions,
};
use p_test_harness::runner::compile_in_mem;
use p_vm::code::Code;
use p_vm::codec::{decode_canonical, encode_canonical};
use p_vm::compile::compile_program;
use p_vm::property::{Properties, PropertyWatch, Violation};
use p_vm::replay::TraceRecorder;
use p_vm::runtime::{Runtime, RuntimeConfig};
use p_vm::{ForeignRegistry, StepAction, VmError, VmStepper};

struct Case {
    source: String,
    formulas: Vec<F>,
    core: CoreProgram,
    code: Arc<Code>,
}

fn case(rng: &mut SplitMix64, size: ModelSize, formulas: usize) -> Case {
    let source = generate_model(rng, size);
    case_of(place_definitions(rng, &source), rng, formulas)
}

fn case_of(mut source: String, rng: &mut SplitMix64, formulas: usize) -> Case {
    let formulas: Vec<F> = (0..formulas).map(|_| generate_formula(rng)).collect();
    for (i, f) in formulas.iter().enumerate() {
        source.push_str(&format!("invariant inv{i}: {};\n", f.source()));
    }
    let compiled = compile_in_mem("random_invariants.p", &source, false, false);
    let errors: Vec<&String> = compiled.diagnostics.iter().map(|d| &d.message).collect();
    let core = (compiled.core_ir).unwrap_or_else(|| panic!("{errors:#?}\n{source}"));
    let code = compile_program(&core).unwrap_or_else(|e| panic!("{e:?}\n{source}"));
    Case {
        source,
        formulas,
        core,
        code,
    }
}

impl Case {
    /// The program with one invariant only.
    fn only(&self, i: usize) -> CoreProgram {
        let mut core = self.core.clone();
        let name = format!("inv{i}");
        core.verif.invariants.retain(|inv| inv.name == name);
        assert_eq!(core.verif.invariants.len(), 1);
        core
    }

    /// The model with one formula, as a `reachable`.
    fn only_to_reach(&self, i: usize) -> CoreProgram {
        let mut core = self.only(i);
        let formula = core.verif.invariants.remove(0);
        core.verif.reachables = vec![HirReachable {
            test: None,
            id: ReachableId(0),
            name: formula.name,
            body: formula.body,
            span: formula.span,
        }];
        core
    }
}

fn start(code: &Arc<Code>, watch: Arc<PropertyWatch>) -> Runtime {
    let config = RuntimeConfig {
        properties: Some(watch),
        ..RuntimeConfig::default()
    };
    Runtime::new_with_observers(
        Arc::clone(code),
        0,
        Arc::new(ForeignRegistry::new()),
        config,
        Some(TraceRecorder::new("tc")),
        None,
    )
    .expect("the setup has no errors")
}

/// A step that may break an invariant, but does nothing else wrong.
fn step(rt: &mut Runtime, action: StepAction, source: &str) -> Option<Box<Violation>> {
    match rt.step(action) {
        Ok(_) => None,
        Err(VmError::PropertyViolated(violation)) => Some(violation),
        Err(other) => panic!("the model fails: {other:?}\n{source}"),
    }
}

#[derive(Default)]
struct Seen {
    held: usize,
    violated: usize,
    failed: usize,
    given_up: usize,
    not_checked: usize,
    formulas: usize,
}

#[test]
fn every_state_of_random_runs_has_the_same_verdicts() {
    let mut seen = Seen::default();
    for seed in 0..fuzz_case_counts().0 as u64 {
        let mut rng = SplitMix64::new(0x1f_0000 + seed);
        let size = ModelSize { nodes: 3, fuel: 3 };
        let case = case(&mut rng, size, 25);
        for i in 0..case.formulas.len() {
            seen.formulas += 1;
            compare_on_one_run(&case, i, &mut rng, &mut seen);
        }
    }
    println!(
        "{} formulas ({} not checked): held {}, false {}, failed {}, given up {}",
        seen.formulas, seen.not_checked, seen.held, seen.violated, seen.failed, seen.given_up
    );
    let decided = seen.held + seen.violated + seen.failed;
    assert!(
        seen.not_checked * 10 < seen.formulas,
        "too many not checked"
    );
    assert!(seen.given_up * 5 < decided, "too many given up");
    assert!(seen.violated * 5 > decided && seen.failed * 50 > decided);
}

fn compare_on_one_run(case: &Case, i: usize, rng: &mut SplitMix64, seen: &mut Seen) {
    let f = &case.formulas[i];
    let properties = Properties::compile(&case.only(i), &case.code, 0);
    if !properties.unchecked().is_empty() {
        seen.not_checked += 1;
        return;
    }
    let watch = PropertyWatch::new(Arc::new(properties));
    let mut rt = start(&case.code, Arc::clone(&watch));
    let mut messages = Messages::default();
    for at in 0..60 {
        let enabled = rt.enabled_actions();
        if enabled.is_empty() {
            break;
        }
        let before = watch.counts(0);
        let action = enabled[rng.gen_range(enabled.len())];
        let equal = equal_ones_before(&rt, action);
        let violation = step(&mut rt, action, &case.source);
        let after = watch.counts(0);
        messages.add(rt.take_trace().unwrap().events(), equal);
        rt.attach_trace(TraceRecorder::new("tc"));

        let looked = after.evaluated + after.left_out - before.evaluated - before.left_out;
        let evaluated = is_between_handlers(&rt);
        assert_eq!(looked, u64::from(evaluated), "step {at}");
        if evaluated {
            let found = match &violation {
                None => Truth::True,
                Some(v) if v.failure.is_some() => Truth::Error,
                Some(_) => Truth::False,
            };
            let expected = Oracle::new(&rt, &messages).evaluate(f);
            match expected {
                Truth::True => seen.held += 1,
                Truth::False => seen.violated += 1,
                Truth::Error => seen.failed += 1,
                Truth::Unknown => {
                    seen.given_up += 1;
                    continue;
                }
            }
            assert_eq!(
                found,
                expected,
                "step {at}\n{}\n{}\n{:?}\n{messages:#?}",
                case.source,
                f.source(),
                violation.map(|v| v.message()),
            );
        }
        // What is remembered about the past has to survive being stored.
        if rng.gen_bool(1, 8) {
            let bytes = encode_canonical(&rt);
            rt = decode_canonical(
                Arc::clone(&case.code),
                Arc::new(ForeignRegistry::new()),
                &bytes,
            )
            .expect("a stored state can be read")
            .with_properties(Some(Arc::clone(&watch)));
            rt.attach_trace(TraceRecorder::new("tc"));
        }
    }
}

/// All runs of small models, without any reduction, against each search.
#[test]
fn exhaustive_search_finds_exactly_the_false_invariants() {
    let (mut models, mut skipped, mut violated, mut held) = (0, 0, 0, 0);
    let (mut reached, mut not_reached) = (0, 0);
    for seed in 0..fuzz_case_counts().0 as u64 / 2 {
        let mut rng = SplitMix64::new(0x2f_0000 + seed);
        let size = ModelSize { nodes: 2, fuel: 1 };
        let case = case(&mut rng, size, 12);
        let Some(found) = explore(&case) else {
            skipped += 1;
            continue;
        };
        models += 1;
        for i in 0..case.formulas.len() {
            if found.unknown.contains(&i) {
                continue;
            }
            for (mode, scalarset, symmetry) in [
                (ExplicitMode::Dfs, false, false),
                (ExplicitMode::Bfs, false, false),
                (ExplicitMode::Dfs, true, false),
                (ExplicitMode::Dfs, false, true),
            ] {
                let config = ExplicitConfig {
                    mode,
                    invariants: true,
                    enable_scalarset: scalarset,
                    enable_symmetry: symmetry,
                    enable_dpor: true,
                    check_liveness: false,
                    shrink_bug_trace: false,
                    ..ExplicitConfig::default()
                };
                let core = case.only(i);
                let registry = Arc::new(ForeignRegistry::new());
                let out = ExplicitEngine::run(&core, Arc::clone(&case.code), 0, registry, &config);
                let report = out.check.report;
                if report.verdict == Verdict::InvariantsNotChecked {
                    break;
                }
                let bug = report.bug.as_ref().map(|bug| bug.category);
                let expected =
                    (found.wrong.contains(&i)).then_some(BugCategory::InvariantViolation);
                assert_eq!(
                    bug,
                    expected,
                    "{mode:?}, scalarset {scalarset}, symmetry {symmetry}, {:?}\n{}\n{}",
                    report.verdict,
                    case.source,
                    case.formulas[i].source(),
                );
                *(if expected.is_some() {
                    &mut violated
                } else {
                    &mut held
                }) += 1;

                // Once is enough: the evaluation is the same as for an invariant.
                if !scalarset {
                    continue;
                }
                let core = case.only_to_reach(i);
                let registry = Arc::new(ForeignRegistry::new());
                let out = ExplicitEngine::run(&core, Arc::clone(&case.code), 0, registry, &config);
                let report = out.check.report;
                let (status, verdict) = if found.right.contains(&i) {
                    reached += 1;
                    (PropertyStatus::Reached, Verdict::Pass)
                } else {
                    not_reached += 1;
                    (PropertyStatus::NotReached, Verdict::NotReached)
                };
                assert_eq!(
                    (report.properties[0].status, report.verdict),
                    (status, verdict),
                    "{mode:?}, scalarset {scalarset}, symmetry {symmetry}\n{}\n{}",
                    case.source,
                    case.formulas[i].source(),
                );
            }
        }
    }
    println!("{models} models ({skipped} too large): {violated} found, {held} held");
    println!("as `reachable`: {reached} reached, {not_reached} not");
    assert!(models * 4 > skipped, "too few models are small enough");
    assert!(violated * 5 > held && held * 5 > violated);
    assert!(reached > 20 && not_reached > 20);
}

/// A name means the same whether its declaration, the test or the driver says what it is.
#[test]
fn it_does_not_matter_where_something_is_defined() {
    let (mut models, mut states, mut violated) = (0, 0, 0);
    for seed in 0..fuzz_case_counts().0 as u64 {
        let size = ModelSize { nodes: 2, fuel: 1 };
        let mut rng = SplitMix64::new(0x3f_0000 + seed);
        let model = generate_model(&mut rng, size);
        let run = |source: String| {
            let mut formulas = SplitMix64::new(0x4f_0000 + seed);
            let case = case_of(source, &mut formulas, 1);
            let search = |mode, scalarset, dpor| {
                let config = ExplicitConfig {
                    mode,
                    invariants: true,
                    enable_scalarset: scalarset,
                    enable_symmetry: scalarset,
                    enable_dpor: dpor,
                    max_states: 20_000,
                    shrink_bug_trace: false,
                    ..ExplicitConfig::default()
                };
                let (registry, code) = (Arc::new(ForeignRegistry::new()), Arc::clone(&case.code));
                let out = ExplicitEngine::run(&case.core, code, 0, registry, &config);
                let report = out.check.report;
                let properties: Vec<_> = (report.properties.into_iter())
                    .map(|p| (p.name, p.status))
                    .collect();
                // The message has the value of a constant if the declaration does not show it.
                let bug = (report.bug).map(|b| {
                    (
                        b.category,
                        b.message.replace(", RAISED = (n = 2, up = 3)", ""),
                    )
                });
                let counts = (
                    out.stats.states_visited,
                    out.stats.transitions_explored,
                    out.stats.final_states,
                );
                (report.verdict, bug, properties, counts)
            };
            let found = [
                search(ExplicitMode::Bfs, false, false),
                search(ExplicitMode::Dfs, true, true),
            ];
            (found, case.source)
        };
        let (expected, _) = run(model.clone());
        for _ in 0..3 {
            let (found, source) = run(place_definitions(&mut rng, &model));
            assert_eq!(found, expected, "{source}");
        }
        models += 1;
        states += expected[0].3.0;
        violated += usize::from(expected[0].1.is_some());
    }
    println!("{models} models, {states} states, {violated} with a false invariant");
    assert!(violated * 10 > models && violated < models);
}

/// What all runs of a model together say about its formulas.
#[derive(Default)]
struct Found {
    /// False, or without a value, in some state.
    wrong: BTreeSet<usize>,
    /// True in some state, for one choice of the instances of the specs.
    right: BTreeSet<usize>,
    /// The evaluator could not decide, or it takes too long.
    unknown: BTreeSet<usize>,
}

/// Follows every run, without noticing when two of them meet. `None` if there are too many.
fn explore(case: &Case) -> Option<Found> {
    // Nothing is evaluated, but all orders of the messages are tried.
    let nothing = Properties::compile(&case.core, &case.code, 0).only(|_| false);
    let root = start(&case.code, PropertyWatch::new(Arc::new(nothing)));
    let mut found = Found::default();
    let mut tried = vec![0; case.formulas.len()];
    let mut open = vec![(root, Messages::default())];
    let mut steps = 0;
    while let Some((rt, messages)) = open.pop() {
        for action in rt.enabled_actions() {
            steps += 1;
            if steps > 3_000 {
                return None;
            }
            let (mut next, mut messages) = (rt.clone(), messages.clone());
            let equal = equal_ones_before(&next, action);
            assert!(step(&mut next, action, &case.source).is_none());
            messages.add(next.take_trace().unwrap().events(), equal);
            next.attach_trace(TraceRecorder::new("tc"));
            if is_between_handlers(&next) {
                let mut oracle = Oracle::new(&next, &messages);
                for (i, f) in case.formulas.iter().enumerate() {
                    let decided = found.wrong.contains(&i) && found.right.contains(&i);
                    if decided || found.unknown.contains(&i) {
                        continue;
                    }
                    let (all, some) = oracle.evaluate_both_ways(f);
                    if some {
                        found.right.insert(i);
                    }
                    match all {
                        Truth::True => false,
                        Truth::False | Truth::Error => found.wrong.insert(i),
                        Truth::Unknown => found.unknown.insert(i),
                    };
                    tried[i] += oracle.tried();
                    if tried[i] > 500_000 {
                        found.unknown.insert(i);
                    }
                }
            }
            open.push((next, messages));
        }
    }
    Some(found)
}
