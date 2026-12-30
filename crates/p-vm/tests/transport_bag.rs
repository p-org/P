//! Comprehensive tests for opt-in safety-only `UnorderedBag` transport (`p-vm::transport_bag`).

use std::sync::Arc;

use p_ir::LowerOptions;
use p_span::SourceMap;
use p_vm::code::Code;
use p_vm::compile::compile_program;
use p_vm::runtime::Runtime;
use p_vm::transport_bag::{
    BagAction, BagExploreConfig, BagRuntime, TransportMode, bag_canonical_bytes, bag_state_hash,
    explore_bag_safety,
};
use p_vm::{ForeignRegistry, MachineInstanceId, StepAction, VmError, VmStepper};

fn compile_src(src: &str) -> Arc<Code> {
    let mut sm = SourceMap::new();
    let fid = sm.add_file("test.p", src);
    let parsed = p_syntax::parse(fid, src);
    assert!(
        parsed.errors.is_empty(),
        "parse errors: {:?}",
        parsed.errors
    );
    let (program, sema_diag) = p_sema::analyze(&sm, &[parsed.file], false);
    assert!(
        !sema_diag.has_errors(),
        "sema errors: {:?}",
        sema_diag.diagnostics
    );
    let (core, ir_diag) = p_ir::lower(&program, &LowerOptions::default());
    assert!(
        !ir_diag.has_errors(),
        "ir errors: {:?}",
        ir_diag.diagnostics
    );
    compile_program(&core).expect("bytecode compilation failed")
}

// ---------------------------------------------------------------------------
// 1. Reordering bug caught ONLY under `UnorderedBag` (passes under ReceiverFifo)
// ---------------------------------------------------------------------------

#[test]
fn reordering_bug_passes_under_fifo_and_is_caught_under_unordered_bag() {
    let src = r#"
        event eFirst;
        event eSecond;

        machine Receiver {
            var received_first: bool;

            start state Wait {
                on eFirst do {
                    received_first = true;
                }
                on eSecond do {
                    assert received_first, "eSecond arrived before eFirst under unordered bag!";
                }
            }
        }

        machine Sender {
            start state SendBoth {
                entry (r: Receiver) {
                    send r, eFirst;
                    send r, eSecond;
                }
            }
        }

        machine Main {
            start state Init {
                entry {
                    var r: Receiver;
                    r = new Receiver();
                    new Sender(r);
                }
            }
        }
    "#;

    let code = compile_src(src);
    let reg = Arc::new(ForeignRegistry::new());

    // Under ReceiverFifo: single sender sends eFirst then eSecond -> FIFO guarantees order -> PASSES.
    let fifo_report = explore_bag_safety(
        Arc::clone(&code),
        0,
        Arc::clone(&reg),
        &BagExploreConfig {
            mode: TransportMode::ReceiverFifo,
            ..BagExploreConfig::default()
        },
    );
    assert!(
        fifo_report.bug.is_none(),
        "ReceiverFifo should find 0 bugs, got: {:?}",
        fifo_report.bug
    );
    assert!(fifo_report.exhaustive_completed);

    // Under UnorderedBag: eSecond can be delivered before eFirst -> CAUGHT!
    let bag_report = explore_bag_safety(
        Arc::clone(&code),
        0,
        Arc::clone(&reg),
        &BagExploreConfig {
            mode: TransportMode::UnorderedBag,
            ..BagExploreConfig::default()
        },
    );
    let bug = bag_report
        .bug
        .as_ref()
        .expect("UnorderedBag MUST catch reordering assertion failure");
    match &bug.error {
        VmError::AssertionFailed { message, .. } => {
            assert!(
                message.contains("eSecond arrived before eFirst"),
                "unexpected assertion message: {message}"
            );
        }
        other => panic!("expected AssertionFailed, got {other:?}"),
    }

    // Verify the discovered trace deterministically replays on `BagRuntime`.
    let rt = Runtime::new(Arc::clone(&code), 0, Arc::clone(&reg)).unwrap();
    let mut replay = BagRuntime::new(rt, TransportMode::UnorderedBag);
    let mut replay_err = None;
    for &act in &bug.trace {
        if let Err(err) = replay.step(act) {
            replay_err = Some(err);
            break;
        }
    }
    assert!(
        matches!(replay_err, Some(VmError::AssertionFailed { .. })),
        "bag trace replay must reproduce AssertionFailed, got: {replay_err:?}"
    );
}

// ---------------------------------------------------------------------------
// 2. Order-independent (commutative) protocol passes under BOTH transports
// ---------------------------------------------------------------------------

#[test]
fn order_independent_protocol_passes_under_both_fifo_and_unordered_bag() {
    let src = r#"
        event eA: int;
        event eB: int;

        machine Collector {
            var gotA: bool;
            var gotB: bool;
            var count: int;
            var sum: int;

            start state Collecting {
                on eA do (v: int) {
                    assert !gotA, "duplicate eA";
                    gotA = true;
                    count = count + 1;
                    sum = sum + v;
                    if (gotA && gotB) {
                        assert count == 2, "expected count == 2";
                        assert sum == 30, "expected sum == 30";
                    }
                }
                on eB do (v: int) {
                    assert !gotB, "duplicate eB";
                    gotB = true;
                    count = count + 1;
                    sum = sum + v;
                    if (gotA && gotB) {
                        assert count == 2, "expected count == 2";
                        assert sum == 30, "expected sum == 30";
                    }
                }
            }
        }

        machine Main {
            start state Init {
                entry {
                    var c: Collector;
                    c = new Collector();
                    send c, eA, 10;
                    send c, eB, 20;
                }
            }
        }
    "#;

    let code = compile_src(src);
    let reg = Arc::new(ForeignRegistry::new());

    let fifo = explore_bag_safety(
        Arc::clone(&code),
        0,
        Arc::clone(&reg),
        &BagExploreConfig {
            mode: TransportMode::ReceiverFifo,
            ..BagExploreConfig::default()
        },
    );
    assert!(fifo.bug.is_none(), "FIFO failed: {:?}", fifo.bug);
    assert!(fifo.exhaustive_completed);

    let bag = explore_bag_safety(
        Arc::clone(&code),
        0,
        Arc::clone(&reg),
        &BagExploreConfig {
            mode: TransportMode::UnorderedBag,
            ..BagExploreConfig::default()
        },
    );
    assert!(bag.bug.is_none(), "UnorderedBag failed: {:?}", bag.bug);
    assert!(bag.exhaustive_completed);
    // UnorderedBag explores both eA-first and eB-first intermediate states: start, both messages
    // sent, Collector ready, eA taken, eB taken, both taken. (Main does not pause between its two
    // sends, because the order in which messages enter a bag cannot be observed.)
    assert_eq!(bag.states_visited, 6);
}

// ---------------------------------------------------------------------------
// 3. Deferred message respect under `UnorderedBag`
// ---------------------------------------------------------------------------

#[test]
fn defer_still_blocks_reordered_delivery_under_unordered_bag() {
    let src = r#"
        event eFirst;
        event eSecond;

        machine DeferredReceiver {
            var seen_first: bool;

            start state WaitFirst {
                defer eSecond;
                on eFirst goto WaitSecond;
            }

            state WaitSecond {
                entry {
                    seen_first = true;
                }
                on eSecond do {
                    assert seen_first, "eSecond must only be delivered after transitioning out of WaitFirst";
                    goto Done;
                }
            }

            state Done {}
        }

        machine Main {
            start state Init {
                entry {
                    var r: DeferredReceiver;
                    r = new DeferredReceiver();
                    // Send eSecond BEFORE eFirst; WaitFirst defers eSecond so eFirst must still go first!
                    send r, eSecond;
                    send r, eFirst;
                }
            }
        }
    "#;

    let code = compile_src(src);
    let reg = Arc::new(ForeignRegistry::new());

    // Step manually to inspect enabled bag actions when both [eSecond, eFirst] are in inbox.
    let rt = Runtime::new(Arc::clone(&code), 0, Arc::clone(&reg)).unwrap();
    let mut bag_rt = BagRuntime::new(rt, TransportMode::UnorderedBag);
    // Step Main (id 0) through its `new` + `send eSecond` + `send eFirst` yields until Idle.
    while bag_rt
        .enabled_actions()
        .contains(&BagAction::Step(StepAction::RunActor(MachineInstanceId(0))))
    {
        bag_rt
            .step(BagAction::Step(StepAction::RunActor(MachineInstanceId(0))))
            .unwrap();
    }
    // Step DeferredReceiver (id 1) PendingEntry -> enters WaitFirst (Idle).
    bag_rt
        .step(BagAction::Step(StepAction::RunActor(MachineInstanceId(1))))
        .unwrap();

    let enabled = bag_rt.enabled_actions();
    // Queue is [0: eSecond (deferred), 1: eFirst (not deferred)].
    // Only index 1 MUST be enabled!
    assert_eq!(
        enabled,
        vec![BagAction::DeliverInbox {
            actor: MachineInstanceId(1),
            queue_index: 1,
        }],
        "deferred eSecond at index 0 must NOT be enabled under UnorderedBag"
    );

    // Attempting to manually force-deliver deferred index 0 MUST return an error.
    let err = bag_rt.step(BagAction::DeliverInbox {
        actor: MachineInstanceId(1),
        queue_index: 0,
    });
    assert!(err.is_err(), "delivering deferred index must be rejected");

    // Full exploration under UnorderedBag must pass with 0 bugs and reach Done!
    let report = explore_bag_safety(
        Arc::clone(&code),
        0,
        Arc::clone(&reg),
        &BagExploreConfig {
            mode: TransportMode::UnorderedBag,
            ..BagExploreConfig::default()
        },
    );
    assert!(report.bug.is_none(), "unexpected bug: {:?}", report.bug);
    assert!(report.exhaustive_completed);
}

// ---------------------------------------------------------------------------
// 4. `receive` statement reordering under `UnorderedBag`
// ---------------------------------------------------------------------------

#[test]
fn waiting_receive_can_deliver_any_matching_event_under_unordered_bag() {
    let src = r#"
        event eOne;
        event eTwo;

        machine Waiter {
            start state S {
                ignore eOne, eTwo;
                entry {
                    receive {
                        case eOne: {
                            // OK
                        }
                        case eTwo: {
                            assert false, "reordered eTwo matched in receive!";
                        }
                    }
                }
            }
        }

        machine Main {
            start state Init {
                entry {
                    var w: Waiter;
                    w = new Waiter();
                    send w, eOne;
                    send w, eTwo;
                }
            }
        }
    "#;

    let code = compile_src(src);
    let reg = Arc::new(ForeignRegistry::new());

    // Under FIFO: Waiter sees eOne first (even if both are already queued) -> PASSES.
    let fifo = explore_bag_safety(
        Arc::clone(&code),
        0,
        Arc::clone(&reg),
        &BagExploreConfig {
            mode: TransportMode::ReceiverFifo,
            ..BagExploreConfig::default()
        },
    );
    assert!(fifo.bug.is_none(), "FIFO should pass: {:?}", fifo.bug);

    // Under UnorderedBag: Waiter can pick eTwo from the bag -> CAUGHT!
    let bag = explore_bag_safety(
        Arc::clone(&code),
        0,
        Arc::clone(&reg),
        &BagExploreConfig {
            mode: TransportMode::UnorderedBag,
            ..BagExploreConfig::default()
        },
    );
    assert!(
        matches!(
            bag.bug.as_ref().map(|b| &b.error),
            Some(VmError::AssertionFailed { .. })
        ),
        "UnorderedBag must catch reordered eTwo in WaitingReceive, got: {:?}",
        bag.bug
    );
}

// ---------------------------------------------------------------------------
// 5. Bag multiset equivalence: opposite arrival orders -> identical bag hash & bytes
// ---------------------------------------------------------------------------

#[test]
fn bag_multiset_equivalence_collapses_arrival_order_permutations() {
    let src = r#"
        event ePing: int;

        machine Sink {
            start state Wait {
                on ePing do (v: int) {}
            }
        }

        machine Sender1 {
            start state S {
                entry (s: Sink) { send s, ePing, 100; }
            }
        }

        machine Sender2 {
            start state S {
                entry (s: Sink) { send s, ePing, 200; }
            }
        }

        machine Main {
            start state Init {
                entry {
                    var s: Sink;
                    s = new Sink();
                    new Sender1(s);
                    new Sender2(s);
                }
            }
        }
    "#;

    let code = compile_src(src);
    let reg = Arc::new(ForeignRegistry::new());

    // Reach state where Main (0) has spawned Sink (1), Sender1 (2), Sender2 (3), and Sink is Idle.
    let mut base = Runtime::new(Arc::clone(&code), 0, Arc::clone(&reg)).unwrap();
    base.step(StepAction::RunActor(MachineInstanceId(0)))
        .unwrap(); // Main
    base.step(StepAction::RunActor(MachineInstanceId(1)))
        .unwrap(); // Sink enters Wait

    // Path A: Sender1 (2) sends ePing(100), then Sender2 (3) sends ePing(200).
    let mut rt_a = base.clone();
    rt_a.step(StepAction::RunActor(MachineInstanceId(2)))
        .unwrap();
    rt_a.step(StepAction::RunActor(MachineInstanceId(3)))
        .unwrap();

    // Path B: Sender2 (3) sends ePing(200), then Sender1 (2) sends ePing(100).
    let mut rt_b = base.clone();
    rt_b.step(StepAction::RunActor(MachineInstanceId(3)))
        .unwrap();
    rt_b.step(StepAction::RunActor(MachineInstanceId(2)))
        .unwrap();

    // Under FIFO, arrival order differs so standard FIFO hashes MUST differ!
    assert_ne!(
        rt_a.state_hash_u128(),
        rt_b.state_hash_u128(),
        "FIFO hashes must distinguish opposite inbox arrival orders"
    );

    // Under UnorderedBag, both inboxes hold the exact same multiset -> IDENTICAL bag hash & bytes!
    assert_eq!(
        bag_state_hash(&rt_a),
        bag_state_hash(&rt_b),
        "bag_state_hash must collapse opposite arrival orders of the same multiset"
    );
    assert_eq!(
        bag_canonical_bytes(&rt_a),
        bag_canonical_bytes(&rt_b),
        "bag_canonical_bytes must collapse opposite arrival orders of the same multiset"
    );

    // Multiplicity check: state with only 1 message must NOT collide with state having 2 messages.
    let mut rt_one = base.clone();
    rt_one
        .step(StepAction::RunActor(MachineInstanceId(2)))
        .unwrap();
    assert_ne!(bag_state_hash(&rt_one), bag_state_hash(&rt_a));
    assert_ne!(bag_canonical_bytes(&rt_one), bag_canonical_bytes(&rt_a));
}

// ---------------------------------------------------------------------------
// 6. H6: ReceiverFifo `BagRuntime::canonical_state_bytes()` uses state key
//        (step-count and dynamic string-interning-order independent)
// ---------------------------------------------------------------------------

#[test]
fn fifo_bag_runtime_canonical_state_bytes_ignores_step_count_and_interning_order() {
    let src = r#"
        event eSet: string;
        event eNoop;

        machine Main {
            var s: set[string];
            var tag: string;

            start state S {
                entry {
                    var c: bool;
                    c = choose();
                    if (c) {
                        // Path 0: intern "beta" before "alpha", plus an extra no-op self-send step.
                        tag = format("be{0}", "ta");
                        s += (tag);
                        tag = format("alp{0}", "ha");
                        s += (tag);
                        send this, eNoop;
                    } else {
                        // Path 1: intern "alpha" before "beta", no extra step.
                        tag = format("alp{0}", "ha");
                        s += (tag);
                        tag = format("be{0}", "ta");
                        s += (tag);
                    }
                    tag = "done";
                }
                ignore eNoop;
            }
        }
    "#;

    let code = compile_src(src);
    let reg = Arc::new(ForeignRegistry::new());

    let run_branch = |choice: usize| -> BagRuntime {
        let rt = Runtime::new(Arc::clone(&code), 0, Arc::clone(&reg)).unwrap();
        let mut bag_rt = BagRuntime::new(rt, TransportMode::ReceiverFifo);
        // Enter S, suspend at choose()
        bag_rt
            .step(BagAction::Step(StepAction::RunActor(MachineInstanceId(0))))
            .unwrap();
        // Pick branch
        bag_rt
            .step(BagAction::Step(StepAction::Choose {
                actor: MachineInstanceId(0),
                choice,
            }))
            .unwrap();
        // Drain to quiescence
        while let Some(act) = bag_rt.enabled_actions().first().copied() {
            bag_rt.step(act).unwrap();
        }
        bag_rt
    };

    let mut b0 = run_branch(0);
    let mut b1 = run_branch(1);
    assert_ne!(
        b0.runtime().step_count(),
        b1.runtime().step_count(),
        "branches should differ in step_count"
    );
    assert_eq!(
        b0.state_hash_u128(),
        b1.state_hash_u128(),
        "state hashes must match across step-count and string-interning order"
    );
    assert_eq!(
        b0.canonical_state_bytes(),
        b1.canonical_state_bytes(),
        "H6: ReceiverFifo BagRuntime::canonical_state_bytes() must match encode_state_key and ignore step_count / StrId order"
    );
}
