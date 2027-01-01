#![forbid(unsafe_code)]
//! The Rust code of `Tutorial/PriorityQueue`.

use std::path::PathBuf;
use std::sync::Arc;

use p_foreign_abi::{
    CheckConfig, ExplicitConfig, ExplicitMode, ForeignCheckHarness, ForeignRegistry,
    ForeignSdkBuilder, StateKeyMode,
};

#[path = "../../../Tutorial/PriorityQueue/foreign/priority_queue.rs"]
mod priority_queue;

fn priority_queue_registry() -> Arc<ForeignRegistry> {
    priority_queue::register_foreign(ForeignSdkBuilder::new()).build()
}

fn tutorial_priority_queue_pproj() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../Tutorial/PriorityQueue/p.toml")
}

#[test]
fn tutorial_priority_queue_bugfinding_and_incremental_hash_pass() {
    let pproj = tutorial_priority_queue_pproj();
    assert!(
        pproj.is_file(),
        "expected Tutorial/PriorityQueue/p.toml at {}",
        pproj.display()
    );

    let harness = ForeignCheckHarness::from_project(&pproj, priority_queue_registry())
        .expect("Tutorial/PriorityQueue should compile with ignore_foreign_files: true");

    assert_eq!(harness.plan_names(), vec!["tcCheck_PriorityQueue"]);

    let cfg = CheckConfig {
        schedules: 25,
        max_steps: 2_000,
        seed: 42,
        ..CheckConfig::default()
    };
    let outcome = harness
        .check_bugfinding(Some("tcCheck_PriorityQueue"), &cfg)
        .expect("check_bugfinding should execute");
    assert!(
        outcome.report.ok,
        "Tutorial/PriorityQueue failed BugFinding: {:?}",
        outcome.report.bug
    );
    assert_eq!(outcome.report.bugs_found, 0);
    assert_eq!(outcome.report.schedules_explored, 25);

    // Verify p-vm's O(k) incremental u128 hash equals hash_full at every single step
    // while `tPriorityQueue` foreign values are created, mutated, and drained in machine state.
    let verified_steps = harness
        .verify_incremental_hash_invariants(Some("tcCheck_PriorityQueue"), 2_000, 7)
        .expect("incremental u128 hash must match hash_full with foreign values in state");
    assert!(
        verified_steps > 0,
        "expected Tutorial/PriorityQueue to execute at least one VM step"
    );

    // Verify explicit-state DFS also completes cleanly with foreign values hashed via u128.
    let exp_cfg = ExplicitConfig {
        mode: ExplicitMode::Dfs,
        state_key_mode: StateKeyMode::Hash128,
        max_states: 10_000,
        ..ExplicitConfig::default()
    };
    let exp_outcome = harness
        .check_explicit(Some("tcCheck_PriorityQueue"), &exp_cfg)
        .expect("explicit check should succeed");
    assert!(
        exp_outcome.check.report.ok,
        "ExplicitEngine failed on Tutorial/PriorityQueue: {:?}",
        exp_outcome.check.report.bug
    );
    assert!(exp_outcome.stats.exhaustive_completed);
    assert!(exp_outcome.stats.states_visited >= 1);
}

#[test]
fn priority_queue_strict_ordering_and_canonical_equality_verified_in_p() {
    let src = r#"
type tPriorityQueue;
fun CreatePriorityQueue(): tPriorityQueue;
fun AddElement(queue: tPriorityQueue, elem: any, priority: int): tPriorityQueue;
fun RemoveElement(queue: tPriorityQueue): (element: any, queue: tPriorityQueue);
fun CountElement(queue: tPriorityQueue): int;

machine PQVerifier {
    var q1: tPriorityQueue;
    var q2: tPriorityQueue;

    start state Init {
        entry {
            var r: (element: any, queue: tPriorityQueue);

            // Insert out-of-order in q1 vs in-order in q2; canonical sorting makes them equal.
            q1 = CreatePriorityQueue();
            q1 = AddElement(q1, 300, 30);
            q1 = AddElement(q1, 100, 10);
            q1 = AddElement(q1, 200, 20);

            q2 = CreatePriorityQueue();
            q2 = AddElement(q2, 100, 10);
            q2 = AddElement(q2, 200, 20);
            q2 = AddElement(q2, 300, 30);

            assert q1 == q2, "canonical priority queues with same entries must be equal";
            assert CountElement(q1) == 3;

            r = RemoveElement(q1);
            assert (r.element as int) == 100;
            q1 = r.queue;

            r = RemoveElement(q1);
            assert (r.element as int) == 200;
            q1 = r.queue;

            r = RemoveElement(q1);
            assert (r.element as int) == 300;
            q1 = r.queue;

            assert CountElement(q1) == 0;
        }
    }
}

test tcPQOrder {
  system { PQVerifier };
  main PQVerifier;
}
"#;

    let harness =
        ForeignCheckHarness::from_inline_p("PQVerifier.p", src, priority_queue_registry())
            .expect("inline PQVerifier should compile");

    let outcome = harness
        .check_bugfinding(
            Some("tcPQOrder"),
            &CheckConfig {
                schedules: 5,
                max_steps: 500,
                ..CheckConfig::default()
            },
        )
        .expect("check should run");
    assert!(
        outcome.report.ok,
        "unexpected bug: {:?}",
        outcome.report.bug
    );

    let steps = harness
        .verify_incremental_hash_invariants(Some("tcPQOrder"), 500, 1)
        .expect("incremental hash must match hash_full");
    assert!(steps > 0);
}
