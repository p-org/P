#![forbid(unsafe_code)]
//! Cross-engine differential conformance suite:
//! - Oracle A: live `rustc --edition 2024 -D warnings` `p-vm` <-> `p-rust-emit` step-by-step
//!   lockstep verification for deterministic state machines and `spec`/`scenario` monitors.
//! - Oracle B: 3-way `PObserve` verification (`VmMonitor` workers=1 == `VmMonitor` workers=4 ==
//!   compiled native Rust monitor via `rustc -D warnings`) on passing, violating, hot-at-end,
//!   and multi-partition JSONL event streams.

use p_test_harness::diff_observe::verify_observe_jsonl_differential;
use p_test_harness::diff_rust::{
    LockstepEvent, LockstepVal, verify_machine_lockstep, verify_monitor_lockstep,
};

const MACHINE_SRC: &str = r#"
enum OpMode { ADD, SUB }
event eApply: (op: OpMode, amount: int);
event eSetLimit: int;
event eDeferMe: int;
event eIgnoreMe;
event eEmit: int;
event eUnhandled: int;

machine Accumulator {
    var acc: int;
    var limit: int;
    var stepped: bool;

    start state Idle {
        entry {
            acc = 0;
            limit = 20;
            stepped = false;
        }
        ignore eIgnoreMe;
        defer eDeferMe;

        on eSetLimit do (l: int) {
            limit = l;
            goto Active;
        }

        on eApply do (req: (op: OpMode, amount: int)) {
            if (req.op == ADD) {
                acc = acc + req.amount;
            } else {
                acc = acc - req.amount;
            }
            stepped = true;
            announce eEmit, acc;
            goto Active;
        }
    }

    state Active {
        ignore eIgnoreMe;

        on eDeferMe do (bonus: int) {
            acc = acc + bonus;
            announce eEmit, acc;
        }

        on eApply do (req: (op: OpMode, amount: int)) {
            if (req.op == ADD) {
                acc = acc + req.amount;
            } else {
                acc = acc - req.amount;
            }
            assert acc <= limit, "accumulator exceeded limit";
            announce eEmit, acc;
        }

        on eSetLimit do (l: int) {
            limit = l;
        }
    }
}
"#;

const MONITOR_SRC: &str = r#"
event eReq: (id: int, amount: int);
event eResp: (id: int, ok: bool);
event eAudit: int;
event eNoise;

spec RequestBalance observes eReq, eResp {
    var pendingId: int;
    var totalApproved: int;

    start state Idle {
        on eReq goto Waiting with (r: (id: int, amount: int)) {
            assert r.amount > 0, "non-positive request amount";
            pendingId = r.id;
        }
    }

    hot state Waiting {
        on eResp do (resp: (id: int, ok: bool)) {
            assert resp.id == pendingId, "mismatched response id";
            if (resp.ok) {
                totalApproved = totalApproved + 1;
            }
            goto Idle;
        }
    }
}

scenario ApprovedFlow observes eResp {
    start state WaitingApproval {
        on eResp do (resp: (id: int, ok: bool)) {
            if (resp.ok) {
                goto Approved;
            }
        }
    }

    cold state Approved {
        ignore eResp;
    }
}
"#;

#[test]
fn oracle_a_machine_lockstep_passing_defer_ignore_and_named_tuples() {
    let events = vec![
        LockstepEvent::unit("eIgnoreMe"),
        LockstepEvent::int("eDeferMe", 3),
        LockstepEvent::with_payload(
            "eApply",
            LockstepVal::NamedTuple(vec![
                (
                    "op".to_string(),
                    LockstepVal::Enum {
                        enum_name: "OpMode".to_string(),
                        variant: "ADD".to_string(),
                    },
                ),
                ("amount".to_string(), LockstepVal::Int(5)),
            ]),
        ),
        LockstepEvent::unit("eIgnoreMe"),
        LockstepEvent::with_payload(
            "eApply",
            LockstepVal::NamedTuple(vec![
                (
                    "op".to_string(),
                    LockstepVal::Enum {
                        enum_name: "OpMode".to_string(),
                        variant: "SUB".to_string(),
                    },
                ),
                ("amount".to_string(), LockstepVal::Int(2)),
            ]),
        ),
        LockstepEvent::int("eSetLimit", 30),
        LockstepEvent::with_payload(
            "eApply",
            LockstepVal::NamedTuple(vec![
                (
                    "op".to_string(),
                    LockstepVal::Enum {
                        enum_name: "OpMode".to_string(),
                        variant: "ADD".to_string(),
                    },
                ),
                ("amount".to_string(), LockstepVal::Int(10)),
            ]),
        ),
    ];

    let rep = verify_machine_lockstep("acc_pass", MACHINE_SRC, "Accumulator", &events)
        .expect("passing machine lockstep must match 100%");
    assert_eq!(rep.steps_compared, events.len() + 1);
    assert!(rep.ended_with_error.is_none());
}

#[test]
fn oracle_a_machine_lockstep_assertion_failure_and_unhandled_event() {
    // 1. Mid-stream assertion failure.
    let assert_events = vec![
        LockstepEvent::int("eSetLimit", 10),
        LockstepEvent::with_payload(
            "eApply",
            LockstepVal::NamedTuple(vec![
                (
                    "op".to_string(),
                    LockstepVal::Enum {
                        enum_name: "OpMode".to_string(),
                        variant: "ADD".to_string(),
                    },
                ),
                ("amount".to_string(), LockstepVal::Int(15)),
            ]),
        ),
        LockstepEvent::unit("eIgnoreMe"),
    ];
    let rep_assert =
        verify_machine_lockstep("acc_assert", MACHINE_SRC, "Accumulator", &assert_events)
            .expect("assertion failure machine lockstep must match 100%");
    assert_eq!(
        rep_assert.ended_with_error.as_deref(),
        Some("AssertionFailed: accumulator exceeded limit")
    );

    // 2. Mid-stream unhandled event.
    let unhandled_events = vec![
        LockstepEvent::int("eSetLimit", 10),
        LockstepEvent::int("eUnhandled", 42),
    ];
    let rep_unhandled = verify_machine_lockstep(
        "acc_unhandled",
        MACHINE_SRC,
        "Accumulator",
        &unhandled_events,
    )
    .expect("unhandled event machine lockstep must match 100%");
    assert_eq!(
        rep_unhandled.ended_with_error.as_deref(),
        Some("UnhandledEvent")
    );
}

#[test]
fn oracle_a_monitor_three_way_lockstep_passing_and_violating() {
    let pass_events = vec![
        LockstepEvent::with_payload(
            "eReq",
            LockstepVal::NamedTuple(vec![
                ("id".to_string(), LockstepVal::Int(1)),
                ("amount".to_string(), LockstepVal::Int(50)),
            ]),
        ),
        LockstepEvent::with_payload(
            "eResp",
            LockstepVal::NamedTuple(vec![
                ("id".to_string(), LockstepVal::Int(1)),
                ("ok".to_string(), LockstepVal::Bool(true)),
            ]),
        ),
        LockstepEvent::with_payload(
            "eReq",
            LockstepVal::NamedTuple(vec![
                ("id".to_string(), LockstepVal::Int(2)),
                ("amount".to_string(), LockstepVal::Int(10)),
            ]),
        ),
        LockstepEvent::with_payload(
            "eResp",
            LockstepVal::NamedTuple(vec![
                ("id".to_string(), LockstepVal::Int(2)),
                ("ok".to_string(), LockstepVal::Bool(false)),
            ]),
        ),
    ];
    let rep_pass = verify_monitor_lockstep("mon_pass", MONITOR_SRC, "RequestBalance", &pass_events)
        .expect("passing monitor 3-way lockstep must match");
    assert_eq!(rep_pass.steps_compared, pass_events.len() + 1);
    assert!(rep_pass.ended_with_error.is_none());

    // Mismatched response id triggers assertion failure in lockstep across all 3 backends.
    let fail_events = vec![
        LockstepEvent::with_payload(
            "eReq",
            LockstepVal::NamedTuple(vec![
                ("id".to_string(), LockstepVal::Int(7)),
                ("amount".to_string(), LockstepVal::Int(25)),
            ]),
        ),
        LockstepEvent::with_payload(
            "eResp",
            LockstepVal::NamedTuple(vec![
                ("id".to_string(), LockstepVal::Int(99)),
                ("ok".to_string(), LockstepVal::Bool(true)),
            ]),
        ),
    ];
    let rep_fail = verify_monitor_lockstep("mon_fail", MONITOR_SRC, "RequestBalance", &fail_events)
        .expect("violating monitor 3-way lockstep must match");
    assert_eq!(
        rep_fail.ended_with_error.as_deref(),
        Some("AssertionFailed")
    );
}

#[test]
fn oracle_b_pobserve_multi_partition_passing_and_violating_jsonl() {
    // 1. Passing multi-partition JSONL stream across 4 keys + unobserved noise events.
    let pass_jsonl = r#"
{"timestamp_ns": 1000, "seq": 1, "key": "acct-A", "event": "eReq", "payload": {"id": 1, "amount": 100}}
{"timestamp_ns": 2000, "seq": 2, "key": "acct-B", "event": "eReq", "payload": {"id": 10, "amount": 50}}
{"timestamp_ns": 3000, "seq": 3, "key": "acct-C", "event": "eNoise", "payload": null}
{"timestamp_ns": 4000, "seq": 4, "key": "acct-D", "event": "eReq", "payload": {"id": 20, "amount": 75}}
{"timestamp_ns": 5000, "seq": 5, "key": "acct-A", "event": "eResp", "payload": {"id": 1, "ok": true}}
{"timestamp_ns": 6000, "seq": 6, "key": "acct-B", "event": "eResp", "payload": {"id": 10, "ok": false}}
{"timestamp_ns": 7000, "seq": 7, "key": "acct-D", "event": "eResp", "payload": {"id": 20, "ok": true}}
{"timestamp_ns": 8000, "seq": 8, "key": "acct-C", "event": "eReq", "payload": {"id": 30, "amount": 10}}
{"timestamp_ns": 9000, "seq": 9, "key": "acct-C", "event": "eResp", "payload": {"id": 30, "ok": true}}
"#;

    let pass_rep = verify_observe_jsonl_differential("obs_pass", MONITOR_SRC, &[], pass_jsonl)
        .expect("passing multi-partition PObserve differential check must match");
    assert!(pass_rep.ok);
    assert_eq!(pass_rep.events_processed, 9);
    assert_eq!(pass_rep.partitions, 4);
    assert!(pass_rep.violations.is_empty());

    // 2. Violating multi-partition JSONL stream:
    //    - acct-A: valid
    //    - acct-B: mismatched eResp id (AssertionFailure in RequestBalance)
    //    - acct-C: non-positive amount on eReq (AssertionFailure in RequestBalance)
    //    - acct-D: left in hot state Waiting at end-of-stream (HotAtEnd)
    let fail_jsonl = r#"
{"timestamp_ns": 1000, "seq": 1, "key": "acct-A", "event": "eReq", "payload": {"id": 1, "amount": 20}}
{"timestamp_ns": 2000, "seq": 2, "key": "acct-B", "event": "eReq", "payload": {"id": 2, "amount": 30}}
{"timestamp_ns": 3000, "seq": 3, "key": "acct-C", "event": "eReq", "payload": {"id": 3, "amount": 0}}
{"timestamp_ns": 4000, "seq": 4, "key": "acct-D", "event": "eReq", "payload": {"id": 4, "amount": 40}}
{"timestamp_ns": 5000, "seq": 5, "key": "acct-A", "event": "eResp", "payload": {"id": 1, "ok": true}}
{"timestamp_ns": 6000, "seq": 6, "key": "acct-B", "event": "eResp", "payload": {"id": 999, "ok": true}}
"#;

    let fail_rep = verify_observe_jsonl_differential("obs_fail", MONITOR_SRC, &[], fail_jsonl)
        .expect("violating multi-partition PObserve differential check must match");
    assert!(!fail_rep.ok);
    assert_eq!(fail_rep.events_processed, 6);
    assert_eq!(fail_rep.partitions, 4);
    assert_eq!(fail_rep.violations.len(), 2);
    assert_eq!(fail_rep.violations[0].partition.as_deref(), Some("acct-B"));
    assert_eq!(fail_rep.violations[0].monitor, "RequestBalance");
    assert_eq!(fail_rep.violations[0].event, "eResp");
    assert_eq!(fail_rep.violations[1].partition.as_deref(), Some("acct-C"));
    assert_eq!(fail_rep.violations[1].monitor, "RequestBalance");
    assert_eq!(fail_rep.violations[1].event, "eReq");
    assert!(
        fail_rep
            .verdicts
            .iter()
            .any(|v| v.kind == "hot_at_end" && v.partition.as_deref() == Some("acct-D")),
        "expected HotAtEnd verdict on acct-D, got: {:#?}",
        fail_rep.verdicts
    );
}
