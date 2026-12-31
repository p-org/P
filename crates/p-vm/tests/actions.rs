//! Actions (SEMANTICS 4): when one is possible, when a run may end, and what fairness counts.

use std::sync::Arc;

use p_ir::LowerOptions;
use p_span::SourceMap;
use p_vm::code::Code;
use p_vm::codec::{decode_canonical, encode_canonical, encode_state_key};
use p_vm::compile::compile_program;
use p_vm::replay::{CoverageTracker, TraceEventKind, TraceRecorder};
use p_vm::runtime::{Runtime, RuntimeConfig};
use p_vm::{
    BufferKind, FairStep, ForeignRegistry, MachineInstanceId, StepAction, VmError, VmStepper,
};

fn compile_src(src: &str) -> Arc<Code> {
    let mut sm = SourceMap::new();
    let fid = sm.add_file("test.p", src);
    let parsed = p_syntax::parse(fid, src);
    assert!(parsed.errors.is_empty(), "syntax: {:?}", parsed.errors);
    let (program, sema) = p_sema::analyze(&sm, &[parsed.file], false);
    assert!(!sema.has_errors(), "types: {:?}", sema.diagnostics);
    let (core, ir) = p_ir::lower(&program, &LowerOptions::default());
    assert!(!ir.has_errors(), "lowering: {:?}", ir.diagnostics);
    compile_program(&core).expect("bytecode compilation failed")
}

fn runtime_with(code: &Arc<Code>, default_buffer: BufferKind) -> Runtime {
    let config = RuntimeConfig {
        default_buffer,
        ..RuntimeConfig::default()
    };
    let registry = Arc::new(ForeignRegistry::new());
    Runtime::new_with_config(Arc::clone(code), 0, registry, config).unwrap()
}

fn runtime(code: &Arc<Code>) -> Runtime {
    runtime_with(code, BufferKind::Queue)
}

fn run(actor: u32) -> StepAction {
    StepAction::RunActor(MachineInstanceId(actor))
}

fn act(actor: u32, index: usize) -> StepAction {
    StepAction::Act {
        actor: MachineInstanceId(actor),
        index,
    }
}

/// The names of the actions that are possible now, as `State.action`.
fn possible(rt: &Runtime) -> Vec<String> {
    (rt.enabled_actions().into_iter())
        .filter_map(|step| rt.action_code(step))
        .map(|(state, action)| format!("{}.{}", state.name, action.name))
        .collect()
}

/// Takes `step`, which must be one of the possible steps.
fn take(rt: &mut Runtime, step: StepAction) {
    let enabled = rt.enabled_actions();
    assert!(enabled.contains(&step), "{step:?} is not in {enabled:?}");
    rt.step(step).unwrap();
}

#[test]
fn an_action_is_possible_only_in_its_state_while_the_machine_is_ready() {
    let code = compile_src(
        r#"
        event eGo; event eBack;
        machine Main {
            var n: int;
            start state A {
                entry { n = 1; }
                action pause when n == 1 { n = 2; send this, eGo; n = 3; }
                action wait when n == 3 { receive { case eBack: { n = 4; } } }
                fair action leave when n >= 3 { goto B; }
                on eGo do { send this, eBack; }
                ignore eBack;
            }
            state B {
                action stop { raise halt; }
                action never when false {}
                ignore eGo, eBack;
            }
        }
        "#,
    );
    let mut rt = runtime(&code);
    // The entry code has not run yet.
    assert_eq!(rt.enabled_actions(), [run(0)]);
    take(&mut rt, run(0));
    assert_eq!(rt.enabled_actions(), [act(0, 0)]);
    assert_eq!(possible(&rt), ["A.pause"]);

    // `pause` may let others run at its `send`, although the condition of `leave` is evaluated only
    // when it has ended.
    take(&mut rt, act(0, 0));
    while rt.is_mid_handler(MachineInstanceId(0)) {
        assert_eq!(possible(&rt), [""; 0]);
        take(&mut rt, run(0));
    }
    assert_eq!(rt.enabled_actions(), [run(0), act(0, 1), act(0, 2)]);
    assert_eq!(possible(&rt), ["A.wait", "A.leave"]);

    // No action while the machine waits in `receive`.
    let mut waiting = rt.clone();
    take(&mut waiting, act(0, 1));
    assert_eq!(waiting.enabled_actions(), []);

    // The indices belong to the state that the machine is in now.
    take(&mut rt, act(0, 2));
    assert_eq!(possible(&rt), ["B.stop"]);
    take(&mut rt, act(0, 0));
    assert_eq!(rt.enabled_actions(), []);
    assert!(rt.machines()[0].halted);
}

#[test]
fn an_impossible_action_is_refused_and_changes_nothing() {
    let code = compile_src(
        r#"
        event eGo;
        machine Main {
            var n: int;
            start state S {
                entry { n = 0; }
                action first when n == 0 { n = 1; }
                action second when n == 1 { n = 2; }
            }
        }
        "#,
    );
    let mut rt = runtime(&code);
    let refuses = |rt: &mut Runtime, step: StepAction| {
        let before = encode_state_key(rt, true);
        let err = rt.step(step).unwrap_err();
        let VmError::InvalidOperation(message) = &err else {
            panic!("{err:?}");
        };
        assert!(message.contains("cannot start action"), "{message}");
        assert_eq!(encode_state_key(rt, true), before);
    };
    refuses(&mut rt, act(0, 0)); // the entry code comes first
    take(&mut rt, run(0));
    refuses(&mut rt, act(0, 1)); // its condition is false
    refuses(&mut rt, act(0, 2)); // there are only two
    refuses(&mut rt, act(7, 0)); // there is no such machine
    take(&mut rt, act(0, 0));
    refuses(&mut rt, act(0, 0));
    take(&mut rt, act(0, 1));
    assert_eq!(rt.enabled_actions(), []);
}

/// A machine whose state has the given `items` and which has just run its `entry` code.
fn after_entry(items: &str, entry: &str, buffer: BufferKind) -> Runtime {
    let code = compile_src(&format!(
        "event eGo; event eNever;
         machine Main {{ start state S {{ entry {{ {entry} }} {items} }} state T {{}} }}"
    ));
    let mut rt = runtime_with(&code, buffer);
    take(&mut rt, run(0));
    while rt.is_mid_handler(MachineInstanceId(0)) {
        take(&mut rt, run(0));
    }
    rt
}

#[test]
fn a_run_may_end_when_only_plain_actions_are_left() {
    let may_end = |items: &str, entry: &str| {
        let ends: Vec<bool> = BufferKind::ALL
            .iter()
            .map(|&buffer| {
                let rt = after_entry(items, entry, buffer);
                rt.may_end(&rt.enabled_actions())
            })
            .collect();
        assert!(ends.iter().all(|&e| e == ends[0]), "{ends:?}");
        ends[0]
    };
    assert!(may_end("", ""));
    assert!(may_end("action a {}", ""));
    assert!(may_end("action a {} action b {}", ""));
    assert!(may_end("action a {} fair action b when false {}", ""));
    assert!(!may_end("action a {} fair action b {}", ""));
    assert!(!may_end("fair action b {}", ""));
    // A message, or `on null`, has to be handled.
    assert!(!may_end("action a {} on eGo do {}", "send this, eGo;"));
    assert!(!may_end("action a {} on null goto T;", ""));
    // A deferred message waits, and nothing has to happen.
    assert!(may_end("action a {} defer eGo;", "send this, eGo;"));
}

#[test]
fn a_machine_that_waits_is_stuck_if_only_plain_actions_of_others_are_left() {
    let source = |fair: &str| {
        compile_src(&format!(
            "event eGo;
             machine Main {{ start state S {{ entry {{ new Other(this); receive {{ case eGo: {{}} }} }} }} }}
             machine Other {{
                 var waiting: machine;
                 start state S {{
                     entry (m: machine) {{ waiting = m; }}
                     {fair} action help {{ send waiting, eGo; }}
                 }}
             }}"
        ))
    };
    for (fair, stuck) in [("", true), ("fair", false)] {
        let mut rt = runtime(&source(fair));
        for actor in [0, 1] {
            while rt.enabled_actions().contains(&run(actor)) {
                take(&mut rt, run(actor));
            }
        }
        assert_eq!(rt.enabled_actions(), [act(1, 0)]);
        assert_eq!(rt.is_deadlocked(), stuck, "{fair}");
        // The run can still go on, and then nobody is stuck.
        take(&mut rt, act(1, 0));
        assert!(!rt.is_deadlocked());
    }
}

#[test]
fn fairness_counts_each_message_fair_action_and_on_null() {
    let steps = |items: &str, entry: &str, buffer: BufferKind| -> Vec<Option<FairStep>> {
        let rt = after_entry(items, entry, buffer);
        (rt.enabled_actions().into_iter())
            .map(|step| rt.fair_step(step))
            .collect()
    };
    let action = |index| Some(FairStep::Action { state: 0, index });
    for buffer in BufferKind::ALL {
        assert_eq!(
            steps("action a {} fair action b {} fair action c {}", "", buffer),
            [None, action(1), action(2)]
        );
        assert_eq!(
            steps("on null goto T; action a {}", "", buffer),
            [Some(FairStep::Null { state: 0 }), None]
        );
        let found = steps("on eGo do {} action a {}", "send this, eGo;", buffer);
        let [Some(message @ FairStep::Message(_)), None] = &found[..] else {
            panic!("{buffer:?}: {found:?}");
        };
        // A message must be taken if that is possible again and again, the others only if they stay
        // possible.
        assert!(message.is_strong());
    }
    assert!(!action(1).unwrap().is_strong());
    assert!(!FairStep::Null { state: 0 }.is_strong());
    // Without actions, a machine with a queue has only one step at a time.
    assert_eq!(
        steps("on eGo do {}", "send this, eGo;", BufferKind::Queue),
        [None]
    );
}

#[test]
fn possible_actions_survive_a_snapshot_and_are_not_part_of_the_state() {
    let code = compile_src(
        r#"
        event eTick: int;
        machine Main {
            var n: int;
            start state S {
                entry { n = choose(3); }
                action up when n < 3 { n = n + 1; send this, eTick, n; }
                fair action down when n > 0 { n = n - 1; if (n == 1) { goto T; } }
                on eTick do (k: int) { if ($) { n = k; } }
            }
            state T {
                action back when n > 0 { goto S; }
                on eTick do (k: int) { n = 0; }
            }
        }
        "#,
    );
    let registry = Arc::new(ForeignRegistry::new());
    let mut seen_states = std::collections::HashMap::new();
    let mut with_actions = 0;
    for seed in 0..40usize {
        let mut rt = runtime(&code);
        for i in 0..60 {
            let bytes = encode_canonical(&rt);
            let copy = decode_canonical(Arc::clone(&code), Arc::clone(&registry), &bytes).unwrap();
            assert_eq!(encode_canonical(&copy), bytes);
            assert_eq!(copy.enabled_actions(), rt.enabled_actions());
            assert_eq!(possible(&copy), possible(&rt));
            with_actions += usize::from(!possible(&rt).is_empty());
            // Two equal states offer the same steps, however they were reached.
            let steps = rt.enabled_actions();
            let known = seen_states
                .entry(encode_state_key(&rt, true))
                .or_insert_with(|| steps.clone());
            assert_eq!(*known, steps);
            if steps.is_empty() {
                break;
            }
            let step = steps[(seed * 7 + i * i + i * seed) % steps.len()];
            rt.step(step).unwrap();
        }
    }
    assert!(with_actions > 500, "{with_actions}");
    assert!(seen_states.len() > 30, "{}", seen_states.len());

    // A snapshot with an action that the state does not have is refused. The snapshot of a ready
    // machine ends its stage with the number of possible actions and their indices.
    let mut rt = after_entry("action a {} action b {}", "", BufferKind::Queue);
    let bytes = encode_canonical(&rt);
    let code = Arc::clone(rt.code());
    let refused = (0..bytes.len())
        .filter(|&i| {
            let mut changed = bytes.clone();
            changed[i] = changed[i].wrapping_add(9);
            decode_canonical(Arc::clone(&code), Arc::clone(&registry), &changed)
                .is_err_and(|e| e.contains("invalid action"))
        })
        .count();
    assert!(refused >= 2, "{refused}");
    take(&mut rt, act(0, 1));
}

#[test]
fn a_condition_that_fails_ends_the_step_that_made_the_machine_ready() {
    let code = compile_src(
        r#"
        event eGo;
        machine Main {
            var items: seq[int];
            start state S {
                entry { items += (0, 1); announce eGo; }
                action take when items[0] == 1 { items -= (0); announce eGo; }
            }
        }
        "#,
    );
    let mut rt = runtime(&code);
    while rt.enabled_actions().contains(&run(0)) {
        rt.step(run(0)).unwrap();
    }
    let mut err = rt.step(act(0, 0));
    while err.is_ok() {
        err = rt.step(run(0));
    }
    let err = format!("{:?}", err.unwrap_err());
    assert!(err.contains("ndex"), "{err}");
}

#[test]
fn traces_and_coverage_name_the_actions() {
    let code = compile_src(
        r#"
        machine Main {
            var n: int;
            start state S {
                action up when n < 2 { n = n + 1; }
                action leave when n == 2 { goto T; }
                action never when n > 5 {}
            }
            state T {
                action up {}
            }
        }
        "#,
    );
    let mut rt = Runtime::new_with_observers(
        Arc::clone(&code),
        0,
        Arc::new(ForeignRegistry::new()),
        RuntimeConfig::default(),
        Some(TraceRecorder::new("test".to_string())),
        Some(CoverageTracker::default()),
    )
    .unwrap();
    for _ in 0..4 {
        let step = *rt.enabled_actions().last().unwrap();
        rt.step(step).unwrap();
    }
    assert_eq!(possible(&rt), ["T.up"]);
    let names: Vec<String> = (rt.trace().unwrap().events().iter())
        .filter_map(|event| match &event.kind {
            TraceEventKind::Act {
                machine_name,
                state_name,
                action_name,
                ..
            } => Some(format!("{machine_name}.{state_name}.{action_name}")),
            _ => None,
        })
        .collect();
    assert_eq!(names, ["Main.S.up", "Main.S.up", "Main.S.leave"]);

    let tracker = rt.take_coverage().unwrap();
    let coverage = tracker.snapshot();
    let uncovered = coverage.uncovered_handlers(&code);
    assert_eq!(uncovered, ["Main.S.action never", "Main.T.action up"]);
    let mut all = CoverageTracker::default();
    all.record_action(0, 0, 2);
    all.merge(&tracker);
    let all = all.snapshot().uncovered_handlers(&code);
    assert_eq!(all, ["Main.T.action up"]);
}
