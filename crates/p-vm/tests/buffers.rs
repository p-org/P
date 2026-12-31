//! The three buffer kinds (SEMANTICS 3): what a machine can take next, which states are equal, and
//! what replay and the state codec accept.

use std::collections::{BTreeSet, VecDeque};
use std::sync::Arc;

use p_ir::LowerOptions;
use p_span::SourceMap;
use p_vm::code::Code;
use p_vm::codec::{decode_canonical, encode_state_key};
use p_vm::compile::compile_program;
use p_vm::runtime::{Runtime, RuntimeConfig};
use p_vm::{BufferKind, ForeignRegistry, MachineInstanceId, StepAction, Value, VmError, VmStepper};

use BufferKind::{Bag, PerSender, Queue};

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

fn runtime_with(code: &Arc<Code>, config: RuntimeConfig) -> Runtime {
    Runtime::new_with_config(
        Arc::clone(code),
        0,
        Arc::new(ForeignRegistry::new()),
        config,
    )
    .unwrap()
}

fn runtime(code: &Arc<Code>, default_buffer: BufferKind) -> Runtime {
    runtime_with(
        code,
        RuntimeConfig {
            default_buffer,
            ..RuntimeConfig::default()
        },
    )
}

/// What an exhaustive search over a small model found.
struct Explored {
    states: usize,
    bugs: Vec<(String, Vec<StepAction>)>,
    /// The field `log` of the machine `R` in each final state.
    logs: BTreeSet<Vec<i64>>,
}

fn log_of(rt: &Runtime) -> Option<Vec<i64>> {
    let machine = rt
        .machines()
        .iter()
        .find(|m| rt.code().machines[m.machine_id as usize].name == "R")?;
    let Some(Value::Seq(items)) = machine.fields.first() else {
        return None;
    };
    items
        .iter()
        .map(|v| match v {
            Value::Int(n) => Some(*n),
            _ => None,
        })
        .collect()
}

/// Runs every sequence of actions, without any reduction.
fn explore(code: &Arc<Code>, default_buffer: BufferKind) -> Explored {
    let start = runtime(code, default_buffer);
    let mut seen = BTreeSet::from([encode_state_key(&start, false)]);
    let mut todo = VecDeque::from([(start, Vec::new())]);
    let mut out = Explored {
        states: 0,
        bugs: Vec::new(),
        logs: BTreeSet::new(),
    };
    while let Some((rt, trace)) = todo.pop_front() {
        out.states += 1;
        assert!(out.states < 50_000, "the model is too large for this test");
        let actions = rt.enabled_actions();
        if actions.is_empty() {
            out.logs.extend(log_of(&rt));
        }
        for action in actions {
            let mut next = rt.clone();
            let mut trace = trace.clone();
            trace.push(action);
            match next.step(action) {
                Err(e) => out.bugs.push((format!("{e:?}"), trace)),
                Ok(_) if seen.insert(encode_state_key(&next, false)) => {
                    todo.push_back((next, trace));
                }
                Ok(_) => {}
            }
        }
    }
    out
}

fn run(rt: &mut Runtime, actor: u32) {
    rt.step(StepAction::RunActor(MachineInstanceId(actor)))
        .unwrap();
}

/// Runs `actor` until it has nothing left to do.
fn drain(rt: &mut Runtime, actor: u32) {
    let action = StepAction::RunActor(MachineInstanceId(actor));
    while rt.enabled_actions().contains(&action) {
        rt.step(action).unwrap();
    }
}

fn deliver(actor: u32, queue_index: usize) -> StepAction {
    StepAction::Deliver {
        actor: MachineInstanceId(actor),
        queue_index,
    }
}

/// `A` sends 1 and 2 to `R` and then tells `B` to send 3 to `R`.
fn relay(annotation: &str) -> Arc<Code> {
    compile_src(&format!(
        r#"
        event eNum: int;
        event eGo: machine;
        machine R {annotation} {{
            var log: seq[int];
            start state S {{
                on eNum do (n: int) {{ log += (sizeof(log), n); }}
            }}
        }}
        machine A {{
            start state S {{
                entry (peer: (r: machine, b: machine)) {{
                    send peer.r, eNum, 1;
                    send peer.r, eNum, 2;
                    send peer.b, eGo, peer.r;
                }}
            }}
        }}
        machine B {{
            start state S {{
                on eGo do (r: machine) {{ send r, eNum, 3; }}
            }}
        }}
        machine Main {{
            start state Init {{
                entry {{
                    var r: machine;
                    var b: machine;
                    r = new R();
                    b = new B();
                    new A((r = r, b = b));
                }}
            }}
        }}
        "#
    ))
}

fn orders(kind: BufferKind) -> BTreeSet<Vec<i64>> {
    let all: &[&[i64]] = match kind {
        Queue => &[&[1, 2, 3]],
        PerSender => &[&[1, 2, 3], &[1, 3, 2], &[3, 1, 2]],
        Bag => &[
            &[1, 2, 3],
            &[1, 3, 2],
            &[2, 1, 3],
            &[2, 3, 1],
            &[3, 1, 2],
            &[3, 2, 1],
        ],
    };
    all.iter().map(|order| order.to_vec()).collect()
}

#[test]
fn each_kind_allows_exactly_its_orders() {
    for kind in BufferKind::ALL {
        let as_default = explore(&relay(""), kind);
        assert_eq!(as_default.logs, orders(kind), "default {}", kind.name());
        assert!(as_default.bugs.is_empty(), "{:?}", as_default.bugs);
        // An annotation on the receiver counts, whatever the default is.
        let code = relay(&format!("[buffer = {}]", kind.name()));
        for default in BufferKind::ALL {
            let declared = explore(&code, default);
            assert_eq!(
                declared.logs,
                orders(kind),
                "declared {}, default {}",
                kind.name(),
                default.name()
            );
        }
    }
}

#[test]
fn code_knows_the_kind_of_every_machine() {
    let code = relay("[buffer = perSender]");
    let id = |name: &str| code.machines.iter().find(|m| m.name == name).unwrap().id;
    assert_eq!(code.buffer_of(id("R"), Queue), PerSender);
    assert_eq!(code.buffer_of(id("A"), Queue), Queue);
    assert_eq!(code.buffer_of(id("A"), Bag), Bag);
    assert_eq!(code.unordered_machines(0, Queue), ["R"]);
    assert_eq!(code.unordered_machines(0, Bag).len(), 4);
    assert!(code.unordered_machines(7, Bag).is_empty());
    let queues = relay("[buffer = queue]");
    assert!(!queues.unordered_machines(0, Bag).contains(&"R"));
    assert!(queues.unordered_machines(0, Queue).is_empty());
}

/// Two senders that both reach `Sink`, which is `$KIND`.
const TWO_SENDERS: &str = r#"
    event eNum: int;
    event eText: string;
    machine Sink {
        start state S { ignore eNum, eText; }
    }
    machine Sender {
        start state S {
            entry (arg: (s: machine, n: int, twice: bool)) {
                send arg.s, eNum, arg.n;
                if (arg.twice) { send arg.s, eText, format("t{0}", arg.n); }
            }
        }
    }
    machine Main {
        start state Init {
            entry {
                var s: machine;
                s = new Sink();
                new Sender((s = s, n = 200, twice = true));
                new Sender((s = s, n = 100, twice = false));
            }
        }
    }
"#;

#[test]
fn states_that_differ_only_in_an_order_nobody_sees_are_equal() {
    let code = compile_src(TWO_SENDERS);
    for kind in BufferKind::ALL {
        let mut base = runtime(&code, kind);
        drain(&mut base, 0);
        run(&mut base, 1);
        let mut one = base.clone();
        drain(&mut one, 2);
        let mut a = one.clone();
        drain(&mut a, 3);
        let mut b = base.clone();
        drain(&mut b, 3);
        assert_ne!(a.state_hash_u128(), b.state_hash_u128());
        drain(&mut b, 2);
        let same = kind != Queue;
        assert_eq!(
            a.state_hash_u128() == b.state_hash_u128(),
            same,
            "{}",
            kind.name()
        );
        assert_eq!(
            encode_state_key(&a, true) == encode_state_key(&b, true),
            same
        );
        assert_eq!(a.machines()[1].queue == b.machines()[1].queue, same);
        // The number of messages always counts.
        assert_ne!(encode_state_key(&a, true), encode_state_key(&one, true));

        // Nothing is lost, and the actions are the same after encoding and decoding.
        let registry = Arc::new(ForeignRegistry::new());
        let mut copy =
            decode_canonical(Arc::clone(&code), registry, &a.encode_canonical()).unwrap();
        assert_eq!(copy.enabled_actions(), a.enabled_actions());
        assert_eq!(copy.state_hash_u128(), a.state_hash_u128());
        assert_eq!(copy.encode_canonical(), a.encode_canonical());
    }
}

#[test]
fn a_per_sender_buffer_remembers_the_order_of_one_sender() {
    let src = |first: &str, second: &str| {
        compile_src(&format!(
            "event eA; event eB;
             machine Sink {{ start state S {{ ignore eA, eB; }} }}
             machine Main {{ start state Init {{ entry {{
                 var s: machine; s = new Sink(); send s, {first}; send s, {second};
             }} }} }}"
        ))
    };
    let queues = |kind: BufferKind| {
        let mut ab = runtime(&src("eA", "eB"), kind);
        drain(&mut ab, 0);
        let mut ba = runtime(&src("eB", "eA"), kind);
        drain(&mut ba, 0);
        ab.machines()[1].queue == ba.machines()[1].queue
    };
    assert!(!queues(Queue));
    assert!(!queues(PerSender));
    assert!(queues(Bag));
}

#[test]
fn equal_messages_are_offered_once() {
    let code = compile_src(
        "event eNum: int;
         machine Sink { start state S { ignore eNum; } }
         machine Main { start state Init { entry {
             var s: machine; s = new Sink();
             send s, eNum, 1; send s, eNum, 1; send s, eNum, 2;
         } } }",
    );
    let choices = |kind| {
        let mut rt = runtime(&code, kind);
        drain(&mut rt, 0);
        run(&mut rt, 1);
        rt.enabled_actions()
    };
    assert_eq!(choices(Bag), [deliver(1, 0), deliver(1, 2)]);
    assert_eq!(choices(PerSender), [deliver(1, 0)]);
    assert_eq!(choices(Queue), [StepAction::RunActor(MachineInstanceId(1))]);
}

#[test]
fn a_deferred_message_stays_and_does_not_block_others() {
    let code = compile_src(
        "event eFirst; event eSecond;
         machine R {
             var log: seq[int];
             start state WaitFirst {
                 defer eSecond;
                 on eFirst do { log += (sizeof(log), 1); goto WaitSecond; }
             }
             state WaitSecond { on eSecond do { log += (sizeof(log), 2); } }
         }
         machine Main { start state Init { entry {
             var r: machine; r = new R(); send r, eSecond; send r, eFirst;
         } } }",
    );
    for kind in BufferKind::ALL {
        let found = explore(&code, kind);
        assert!(found.bugs.is_empty(), "{}: {:?}", kind.name(), found.bugs);
        assert_eq!(found.logs, BTreeSet::from([vec![1, 2]]), "{}", kind.name());
    }
    let mut rt = runtime(&code, PerSender);
    drain(&mut rt, 0);
    run(&mut rt, 1);
    // `eSecond`, which was sent first, is deferred.
    assert_eq!(rt.enabled_actions(), [deliver(1, 1)]);
    assert!(rt.step(deliver(1, 0)).is_err());
    rt.step(deliver(1, 1)).unwrap();
    assert_eq!(rt.enabled_actions(), [deliver(1, 0)]);
}

#[test]
fn receive_takes_what_the_kind_allows() {
    let code = compile_src(
        "event eOne; event eTwo; event eOther;
         machine R {
             var log: seq[int];
             start state S {
                 ignore eOne, eTwo, eOther;
                 entry {
                     receive {
                         case eOne: { log += (sizeof(log), 1); }
                         case eTwo: { log += (sizeof(log), 2); }
                     }
                 }
             }
         }
         machine Main { start state Init { entry {
             var r: machine; r = new R();
             send r, eOther; send r, eOne; send r, eTwo;
         } } }",
    );
    let logs = |kind| explore(&code, kind).logs;
    assert_eq!(logs(Queue), BTreeSet::from([vec![1]]));
    assert_eq!(logs(PerSender), BTreeSet::from([vec![1]]));
    assert_eq!(logs(Bag), BTreeSet::from([vec![1], vec![2]]));

    // The other message stays in the buffer until the machine is idle again.
    let mut rt = runtime(&code, Bag);
    drain(&mut rt, 0);
    run(&mut rt, 1);
    let offered = rt.enabled_actions();
    assert_eq!(offered.len(), 2, "{offered:?}");
    let events: Vec<u32> = rt.machines()[1].queue.iter().map(|m| m.event_id).collect();
    let other = (0..3)
        .find(|&i| !offered.contains(&deliver(1, i)))
        .expect("one message is not offered");
    assert!(rt.step(deliver(1, other)).is_err());
    assert_eq!(
        rt.machines()[1]
            .queue
            .iter()
            .map(|m| m.event_id)
            .collect::<Vec<_>>(),
        events,
        "a refused step must leave the state as it was"
    );
    assert_eq!(rt.enabled_actions(), offered);
}

#[test]
fn halt_overtakes_only_where_messages_can() {
    // `Main` sends 1 and then `halt`.
    let code = compile_src(
        "event eNum: int;
         machine R {
             var log: seq[int];
             start state S { on eNum do (n: int) { log += (sizeof(log), n); } }
         }
         machine Main { start state Init { entry {
             var r: machine; r = new R(); send r, eNum, 1; send r, halt;
         } } }",
    );
    let logs = |kind| explore(&code, kind).logs;
    assert_eq!(logs(Queue), BTreeSet::from([vec![1]]));
    assert_eq!(logs(PerSender), BTreeSet::from([vec![1]]));
    assert_eq!(logs(Bag), BTreeSet::from([vec![], vec![1]]));
}

#[test]
fn a_step_that_the_buffer_does_not_allow_is_refused() {
    let code = compile_src(TWO_SENDERS);
    for kind in BufferKind::ALL {
        let mut rt = runtime(&code, kind);
        drain(&mut rt, 0);
        drain(&mut rt, 2);
        // The sink has not entered its start state.
        assert!(rt.step(deliver(1, 0)).is_err());
        run(&mut rt, 1);
        let before = encode_state_key(&rt, false);
        let refused: &[StepAction] = match kind {
            Queue => &[deliver(1, 0), deliver(1, 1), deliver(1, 9)],
            PerSender => &[
                deliver(1, 1),
                deliver(1, 9),
                StepAction::RunActor(MachineInstanceId(1)),
            ],
            Bag => &[
                deliver(1, 9),
                StepAction::RunActor(MachineInstanceId(1)),
                deliver(8, 0),
            ],
        };
        for &action in refused {
            assert!(
                matches!(rt.step(action), Err(VmError::InvalidOperation(_))),
                "{} must refuse {action:?}",
                kind.name()
            );
            assert_eq!(encode_state_key(&rt, false), before);
        }
        let allowed = rt.enabled_actions()[0];
        rt.step(allowed).unwrap();
    }
}

#[test]
fn handlers_pause_only_before_sends_whose_place_matters() {
    // Whether `Main` stops between its two sends to `R`.
    let pauses = |annotation: &str, idle: &str, max_queue_size: Option<usize>| {
        let code = compile_src(&format!(
            "event eNum: int;
             machine R {annotation} {{
                 start state S {{ {idle} on eNum do (n: int) {{ }} }}
             }}
             machine Main {{ start state Init {{ entry {{
                 var r: machine; r = new R(); send r, eNum, 1; send r, eNum, 2;
             }} }} }}"
        ));
        let mut rt = runtime_with(
            &code,
            RuntimeConfig {
                max_queue_size,
                ..RuntimeConfig::default()
            },
        );
        // Until something is in the buffer of `R`.
        while rt.machines().len() < 2 || rt.machines()[1].queue.is_empty() {
            run(&mut rt, 0);
        }
        rt.machines()[1].queue.len() < 2
    };
    assert!(pauses("", "", None));
    assert!(pauses("[buffer = queue]", "", None));
    for annotation in ["[buffer = perSender]", "[buffer = bag]"] {
        assert!(!pauses(annotation, "", None), "{annotation}");
        // A machine that sees an empty or a full buffer sees when a message arrives.
        assert!(pauses(annotation, "on null do { }", None), "{annotation}");
        assert!(pauses(annotation, "", Some(5)), "{annotation}");
    }
}

#[test]
fn a_reordering_bug_is_found_and_its_trace_replays() {
    let code = compile_src(
        r#"
        event eFirst; event eSecond;
        machine R {
            var first: bool;
            start state S {
                on eFirst do { first = true; }
                on eSecond do { assert first, "eSecond came first"; }
            }
        }
        machine Main { start state Init { entry {
            var r: machine; r = new R(); send r, eFirst; send r, eSecond;
        } } }
        "#,
    );
    assert!(explore(&code, Queue).bugs.is_empty());
    assert!(explore(&code, PerSender).bugs.is_empty());
    let found = explore(&code, Bag);
    let (message, trace) = &found.bugs[0];
    assert!(message.contains("eSecond came first"), "{message}");
    let mut rt = runtime(&code, Bag);
    let (last, before) = trace.split_last().unwrap();
    for &action in before {
        rt.step(action).unwrap();
    }
    assert!(matches!(
        rt.step(*last),
        Err(VmError::AssertionFailed { .. })
    ));
}

#[test]
fn state_key_ignores_step_count_and_interning_order() {
    // Path 0 makes "beta" before "alpha" and takes an extra step; path 1 does it the other way.
    let code = compile_src(
        r#"
        event eNoop;
        machine Main {
            var s: set[string];
            start state S {
                entry {
                    if (choose()) {
                        s += (format("be{0}", "ta"));
                        s += (format("alp{0}", "ha"));
                        send this, eNoop;
                    } else {
                        s += (format("alp{0}", "ha"));
                        s += (format("be{0}", "ta"));
                    }
                }
                ignore eNoop;
            }
        }
        "#,
    );
    let run_branch = |choice: usize| -> Runtime {
        let mut rt = runtime(&code, Queue);
        run(&mut rt, 0);
        rt.step(StepAction::Choose {
            actor: MachineInstanceId(0),
            choice,
        })
        .unwrap();
        while let Some(action) = rt.enabled_actions().first().copied() {
            rt.step(action).unwrap();
        }
        rt
    };
    let mut a = run_branch(0);
    let mut b = run_branch(1);
    assert_ne!(a.step_count(), b.step_count());
    assert_eq!(a.state_hash_u128(), b.state_hash_u128());
    assert_eq!(encode_state_key(&a, true), encode_state_key(&b, true));
}

#[test]
fn bags_order_strings_by_text_not_by_when_they_were_made() {
    // `Main` makes "beta" before "alpha" or after it, so the strings get different ids.
    let src = |first: &str, second: &str| {
        compile_src(&format!(
            r#"
            event eText: string;
            machine Sink {{ start state S {{ ignore eText; }} }}
            machine Main {{
                start state Init {{ entry {{
                    var s: machine;
                    s = new Sink();
                    send s, eText, format("{first}{{0}}", "a");
                    send s, eText, format("{second}{{0}}", "a");
                }} }}
            }}
            "#
        ))
    };
    let texts = |code: Arc<Code>| -> Vec<String> {
        let mut rt = runtime(&code, Bag);
        drain(&mut rt, 0);
        rt.machines()[1]
            .queue
            .iter()
            .map(|m| match &m.payload {
                Value::Str(id) => rt.strings().get(*id).to_string(),
                other => panic!("{other:?}"),
            })
            .collect()
    };
    assert_eq!(texts(src("bet", "alph")), ["alpha", "beta"]);
    assert_eq!(texts(src("alph", "bet")), ["alpha", "beta"]);
}
