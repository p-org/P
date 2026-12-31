//! The setup of a test: no other machine runs before it ends (SEMANTICS 2.1a).

use std::sync::Arc;

use p_ir::{LowerOptions, lower};
use p_span::SourceMap;
use p_vm::codec::{decode_canonical, encode_canonical, encode_state_key};
use p_vm::compile::compile_program;
use p_vm::hash::{hash_full, incremental_state_hash};
use p_vm::runtime::{Runtime, RuntimeConfig};
use p_vm::{BufferKind, ForeignRegistry, MachineInstanceId, StepAction, VmError, VmStepper};

const WORKER: &str = "event e; event seen;
    machine Worker { start state S { entry { announce seen; } ignore e; } }";
const MAIN: MachineInstanceId = MachineInstanceId(0);
const FIRST: MachineInstanceId = MachineInstanceId(1);

/// The program whose main machine has this entry code.
fn start(entry: &str) -> Runtime {
    start_with(
        &format!("entry {{ {entry} }} ignore e;"),
        RuntimeConfig::default(),
    )
}

fn start_with(state: &str, config: RuntimeConfig) -> Runtime {
    start_program(
        &format!(
            "{WORKER} machine Main {{ var w: machine; fun flip() {{ if ($) {{ }} }}
           fun maybe() {{ if ($) {{ announce seen; }} }}
           start state S {{ {state} }} state T {{ entry {{ new Worker(); if ($) {{ }} }} }} }}
         test tc [main=Main]: {{ Main, Worker }};"
        ),
        config,
    )
}

fn start_program(src: &str, config: RuntimeConfig) -> Runtime {
    let mut sm = SourceMap::new();
    let fid = sm.add_file("setup.p", src);
    let parsed = p_syntax::parse(fid, src);
    assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
    let (prog, diag) = p_sema::analyze(&sm, &[parsed.file], true);
    assert!(!diag.has_errors(), "{:?}", diag.diagnostics);
    let (core, diag) = lower(&prog, &LowerOptions::default());
    assert!(!diag.has_errors(), "{:?}", diag.diagnostics);
    let code = compile_program(&core).expect("compiles");
    let registry = Arc::new(ForeignRegistry::new());
    Runtime::new_with_config(code, 0, registry, config).expect("starts")
}

fn actors(rt: &Runtime) -> Vec<MachineInstanceId> {
    let mut actors: Vec<_> = rt.enabled_actions().iter().map(|a| a.actor()).collect();
    actors.dedup();
    actors
}

fn run_main(rt: &mut Runtime) {
    let action = rt.enabled_actions()[0];
    assert_eq!(action.actor(), MAIN);
    rt.step(action).expect("the main machine goes on");
}

#[test]
fn others_wait_while_the_setup_pauses_at_choices() {
    let mut rt = start("new Worker(); if ($) { new Worker(); } if ($$) { }");
    assert!(rt.in_setup());
    run_main(&mut rt);
    assert_eq!((rt.machines().len(), actors(&rt)), (2, vec![MAIN]));
    assert_eq!(rt.held_back_by_setup().collect::<Vec<_>>(), [FIRST]);
    rt.step(StepAction::Choose {
        actor: MAIN,
        choice: 1,
    })
    .unwrap();
    assert_eq!((rt.machines().len(), actors(&rt)), (3, vec![MAIN]));
    run_main(&mut rt);
    assert!(!rt.in_setup());
    assert_eq!(actors(&rt), [FIRST, MachineInstanceId(2)]);
    assert_eq!(rt.held_back_by_setup().count(), 0);
}

#[test]
fn a_machine_that_waits_for_the_setup_cannot_be_stepped() {
    let mut rt = start("new Worker(); if ($) { }");
    run_main(&mut rt);
    let err = rt.step(StepAction::RunActor(FIRST)).unwrap_err();
    assert!(
        matches!(&err, VmError::InvalidOperation(m) if m.contains("before the setup")),
        "{err:?}"
    );
}

#[test]
fn the_setup_ends_at_each_of_its_ends() {
    // The choice in front shows that the end is reached, and not skipped.
    for (what, entry) in [
        ("send", "send w, e; if ($) { }"),
        ("send all", "send all [w], e; if ($) { }"),
        ("announce", "announce seen; if ($) { }"),
        ("receive", "receive { case e: { } }"),
        ("end of the entry code", ""),
        ("halt", "raise halt;"),
    ] {
        let mut rt = start(&format!("w = new Worker(); if ($) {{ }} {entry}"));
        run_main(&mut rt);
        assert_eq!(actors(&rt), [MAIN], "{what}");
        run_main(&mut rt);
        assert!(!rt.in_setup(), "{what}");
        assert!(actors(&rt).contains(&FIRST), "{what}");
    }
}

#[test]
fn a_first_send_after_a_choice_still_lets_others_run_before_it() {
    // The worker could have sent to Main's queue before Main does, so Main pauses.
    let mut rt = start("w = new Worker(); if ($) { } send this, e;");
    run_main(&mut rt);
    run_main(&mut rt);
    assert!(!rt.in_setup());
    assert!(rt.is_mid_handler(MAIN));
    assert!(rt.machines()[0].queue.is_empty());
    assert_eq!(actors(&rt), [MAIN, FIRST]);
}

#[test]
fn a_send_that_needs_no_pause_ends_the_setup() {
    // Without a queue no pause is needed before an unobserved send. The choice after it is not
    // setup.
    for default_buffer in [BufferKind::Bag, BufferKind::PerSender] {
        let config = RuntimeConfig {
            default_buffer,
            ..RuntimeConfig::default()
        };
        let mut rt = start_with(
            "entry { w = new Worker(); send w, e; if ($) { } } ignore e;",
            config,
        );
        run_main(&mut rt);
        assert!(!rt.in_setup());
        assert_eq!(rt.machines()[1].queue.len(), 1, "{default_buffer:?}");
        assert_eq!(actors(&rt), [MAIN, FIRST]);
    }
}

#[test]
fn a_send_all_ends_the_setup_at_its_first_send() {
    // Nobody runs before the choice of the first target, although others run before the second.
    let mut rt = start("send all {new Worker(), new Worker()}, e; if ($) { }");
    run_main(&mut rt);
    assert_eq!((rt.in_setup(), rt.enabled_actions().len()), (true, 2));
    let second_first = StepAction::Choose {
        actor: MAIN,
        choice: 1,
    };
    assert_eq!(actors(&rt), [MAIN]);
    rt.step(second_first).unwrap();
    assert!(!rt.in_setup());
    assert_eq!(actors(&rt), [MAIN, FIRST, MachineInstanceId(2)]);
    run_main(&mut rt);
    let waiting: Vec<usize> = rt.machines().iter().map(|m| m.queue.len()).collect();
    assert_eq!(waiting, [0, 0, 1]);

    for nobody in ["[]", "{}", "default(set[Worker])"] {
        let mut rt = start(&format!("new Worker(); send all {nobody}, e; if ($) {{ }}"));
        run_main(&mut rt);
        assert_eq!((rt.in_setup(), actors(&rt)), (true, vec![MAIN]), "{nobody}");
        run_main(&mut rt);
        assert!(!rt.in_setup(), "{nobody}");
    }
}

#[test]
fn no_action_starts_in_the_setup() {
    let src = "event tick;
        machine Worker(n: int) { start state S { action w when n > 0 { print \"w\"; } } }
        machine Main(n: int) {
            var on_: bool;
            start state S {
                entry { on_ = true; new Worker(n); if ($) { new Worker(n); } goto T; }
                action early when on_ { print \"early\"; }
            }
            state T {
                entry { if ($) { } }
                action late when on_ { send this, tick; send this, tick; }
                on tick do { on_ = false; }
            }
        }
        test T { system { Main, Worker }; main Main(1); }";
    let mut rt = start_program(src, RuntimeConfig::default());
    run_main(&mut rt);
    for choice in [1, 0] {
        assert!(rt.in_setup());
        // `on_` is true and Main could fire, if it were ready.
        assert_eq!(rt.enabled_actions().len(), 2);
        assert_eq!(actors(&rt), [MAIN]);
        let act = StepAction::Act {
            actor: MAIN,
            index: 0,
        };
        assert!(rt.clone().step(act).is_err());
        rt.step(StepAction::Choose {
            actor: MAIN,
            choice,
        })
        .unwrap();
    }
    // The entry code of `T` belongs to the same step, so only the action of `T` is possible now.
    assert!(!rt.in_setup());
    let act = StepAction::Act {
        actor: MAIN,
        index: 0,
    };
    let entries = [FIRST, MachineInstanceId(2)].map(StepAction::RunActor);
    assert_eq!(rt.enabled_actions(), [&[act][..], &entries[..]].concat());
    // An action that waits before its second `send` has not finished, so the setup does not come back.
    rt.step(act).unwrap();
    assert!(!rt.in_setup() && rt.is_mid_handler(MAIN));
    rt.step(entries[0]).unwrap();
    assert!(rt.enabled_actions().contains(&StepAction::Act {
        actor: FIRST,
        index: 0
    }));
}

#[test]
fn code_reached_by_goto_and_raise_is_setup() {
    for state in [
        "entry { goto T; }",
        "entry { raise e; } on e goto T;",
        "entry { raise e; } on e do { new Worker(); if ($) { } }",
    ] {
        let mut rt = start_with(state, RuntimeConfig::default());
        run_main(&mut rt);
        assert!(rt.in_setup(), "{state}");
        assert_eq!(
            (rt.machines().len(), actors(&rt)),
            (2, vec![MAIN]),
            "{state}"
        );
    }
}

#[test]
fn entry_code_that_is_a_step_of_its_own_ends_the_setup() {
    let mut rt = start("w = new Worker(); goto S;");
    run_main(&mut rt);
    assert!(!rt.in_setup());
    assert_eq!(actors(&rt), [MAIN, FIRST]);
}

#[test]
fn a_false_assume_waits_for_the_machines_created_before_it() {
    for entry in [
        "w = new Worker(); assume false;",
        "w = new Worker(); if ($) { } assume false;",
    ] {
        let mut rt = start(entry);
        while rt.in_setup() {
            run_main(&mut rt);
        }
        assert_eq!(actors(&rt), [MAIN, FIRST], "{entry}");
        rt.step(StepAction::RunActor(FIRST))
            .expect("the worker runs");
        let err = rt.step(StepAction::RunActor(MAIN)).unwrap_err();
        assert!(Runtime::is_assumption_failure(&err), "{entry}: {err:?}");
    }
    // With nobody to wait for, the run ends at once, and a true `assume` ends nothing.
    let mut rt = start("assume false;");
    let err = rt.step(StepAction::RunActor(MAIN)).unwrap_err();
    assert!(Runtime::is_assumption_failure(&err), "{err:?}");
    let mut rt = start("w = new Worker(); assume true; if ($) { }");
    run_main(&mut rt);
    assert!(rt.in_setup());
}

#[test]
fn state_keys_and_snapshots_include_the_setup() {
    // Both runs stop at the choice in `flip` and look the same there, but only after the
    // announcement in `maybe` may the worker run.
    let stopped = |announces: usize| {
        let mut rt = start("w = new Worker(); maybe(); flip();");
        run_main(&mut rt);
        rt.step(StepAction::Choose {
            actor: MAIN,
            choice: announces,
        })
        .unwrap();
        rt
    };
    let (mut setup, mut after) = (stopped(0), stopped(1));
    assert_eq!(setup.machines()[0].stage, after.machines()[0].stage);
    assert_eq!(
        (actors(&setup), actors(&after)),
        (vec![MAIN], vec![MAIN, FIRST])
    );
    assert_ne!(
        encode_state_key(&setup, true),
        encode_state_key(&after, true)
    );
    assert_ne!(hash_full(&setup), hash_full(&after));
    for rt in [&mut setup, &mut after] {
        assert_eq!(incremental_state_hash(rt), hash_full(rt));
        let copy = decode_canonical(
            Arc::clone(rt.code()),
            Arc::clone(rt.registry()),
            &encode_canonical(rt),
        )
        .expect("decodes");
        assert_eq!(copy.in_setup(), rt.in_setup());
        assert_eq!(copy.enabled_actions(), rt.enabled_actions());
        assert_eq!(hash_full(&copy), hash_full(rt));
    }
    // The hash also follows the end of the setup, not only the machines.
    let before = incremental_state_hash(&mut setup);
    run_main(&mut setup);
    assert_ne!(incremental_state_hash(&mut setup), before);
    assert_eq!(incremental_state_hash(&mut setup), hash_full(&setup));
}

const DEFINITIONS: &str = "event eGo; const top: int; pure who(m: machine): string;
    machine Worker { start state S { on eGo do {
        assert top == 3 && who(this) == \"the worker\", format(\"{0} {1}\", top, who(this));
    } } }
    machine Driver {
        fun name(m: machine) { define who(x) = if (x == m) \"the worker\" else \"another\"; }
        fun number(n: int) { define top = n; }
        start state S { entry {
            var w = new Worker();
            if ($) {
                if ($) { number(3); name(w); } else { name(w); number(3); }
            } else {
                if ($) { number(4); name(w); } else { number(3); name(this); }
            }
            send w, eGo;
        } } }
    test tc { system { Driver, Worker }; main Driver; }";

/// Runs the driver of [`DEFINITIONS`] with these choices.
fn defined(choices: [usize; 2]) -> Runtime {
    let mut rt = start_program(DEFINITIONS, RuntimeConfig::default());
    run_main(&mut rt);
    for choice in choices {
        rt.step(StepAction::Choose {
            actor: MAIN,
            choice,
        })
        .unwrap();
    }
    assert!(!rt.in_setup());
    while actors(&rt).contains(&MAIN) {
        run_main(&mut rt);
    }
    rt
}

#[test]
fn what_the_driver_defined_is_part_of_the_state() {
    let mut runs = [[1, 1], [1, 0], [0, 1], [0, 0]].map(defined);
    for rt in &mut runs {
        assert_eq!(incremental_state_hash(rt), hash_full(rt));
    }
    let [first, other_order, other_value, other_machine] = &runs;
    assert_eq!(hash_full(first), hash_full(other_order));
    assert_eq!(
        encode_state_key(first, false),
        encode_state_key(other_order, false)
    );
    for other in [other_value, other_machine] {
        assert_ne!(hash_full(first), hash_full(other));
        assert_ne!(
            encode_state_key(first, false),
            encode_state_key(other, false)
        );
    }
}

#[test]
fn a_saved_run_keeps_its_definitions() {
    for (choices, fails) in [
        ([1, 1], None),
        ([1, 0], None),
        ([0, 1], Some("4 the worker")),
        ([0, 0], Some("3 another")),
    ] {
        let mut rt = defined(choices);
        let bytes = encode_canonical(&rt);
        let registry = Arc::new(ForeignRegistry::new());
        let mut copy = decode_canonical(Arc::clone(rt.code()), registry, &bytes).unwrap();
        assert_eq!(encode_canonical(&copy), bytes);
        assert_eq!(hash_full(&copy), hash_full(&rt));
        for rt in [&mut rt, &mut copy] {
            let result = loop {
                let Some(&action) = rt.enabled_actions().last() else {
                    break Ok(());
                };
                if let Err(error) = rt.step(action) {
                    break Err(format!("{error:?}"));
                }
            };
            match fails {
                None => assert_eq!(result, Ok(())),
                Some(text) => {
                    let error = result.expect_err("the worker finds the wrong definition");
                    assert!(error.contains(text), "{error}");
                }
            }
        }
    }
}
