#![forbid(unsafe_code)]
//! Reference Rust foreign port of `Tutorial/PriorityQueue` using `p-foreign-abi` SDK.

use std::path::PathBuf;
use std::sync::Arc;

use p_foreign_abi::{
    CheckConfig, ExplicitConfig, ExplicitMode, ForeignCheckHarness, ForeignRegistry,
    ForeignSdkBuilder, PForeignValue, PortableValue, StateKeyMode, VmError, args, canonical,
};

/// Canonical, deterministic Rust implementation of P's foreign type `tPriorityQueue`.
///
/// Elements are kept sorted by `(priority, value)` so structural equality, `Hash`,
/// `Ord`, and `encode_canonical` are 100% canonical and deterministic across threads and
/// explicit state hashing.
#[derive(Clone, Debug, Default, Eq, PartialEq, Hash)]
struct PriorityQueueForeign {
    entries: Vec<(i64, PortableValue)>,
}

impl PriorityQueueForeign {
    fn with_added(&self, elem: PortableValue, priority: i64) -> Self {
        let mut next = self.clone();
        next.entries.push((priority, elem));
        next.entries.sort();
        next
    }

    fn pop_highest_priority(&self) -> Result<(PortableValue, Self), VmError> {
        if self.entries.is_empty() {
            return Err(VmError::InvalidOperation(
                "RemoveElement called on empty tPriorityQueue".into(),
            ));
        }
        let mut next = self.clone();
        let (_, elem) = next.entries.remove(0);
        Ok((elem, next))
    }

    fn choose_deterministic(&self) -> Result<PortableValue, VmError> {
        let (_, elem) = self.entries.first().ok_or_else(|| {
            VmError::InvalidOperation("ChooseElement called on empty tPriorityQueue".into())
        })?;
        Ok(elem.clone())
    }

    fn len(&self) -> i64 {
        self.entries.len() as i64
    }
}

impl PForeignValue for PriorityQueueForeign {
    fn encode_canonical(&self, out: &mut Vec<u8>) {
        canonical::encode_u64(out, self.entries.len() as u64);
        for (priority, elem) in &self.entries {
            canonical::encode_i64(out, *priority);
            elem.encode_canonical(out);
        }
    }

    fn type_name(&self) -> &'static str {
        "tPriorityQueue"
    }
}

/// Builds the complete Rust foreign registry for `Tutorial/PriorityQueue`:
/// - `type tPriorityQueue;`
/// - `fun CreatePriorityQueue(): tPriorityQueue;`
/// - `fun AddElement(queue: tPriorityQueue, elem: any, priority: int): tPriorityQueue;`
/// - `fun ChooseElement(queue: tPriorityQueue): any;`
/// - `fun RemoveElement(queue: tPriorityQueue): (element: any, queue: tPriorityQueue);`
/// - `fun CountElement(queue: tPriorityQueue): int;`
/// - `fun AddIntToQueue(queue: tPriorityQueue, elem: int, p: int): tPriorityQueue;`
fn priority_queue_registry() -> Arc<ForeignRegistry> {
    ForeignSdkBuilder::new()
        .register_type::<PriorityQueueForeign>()
        .register_fn("CreatePriorityQueue", |a| {
            args::expect_arity(a, 0, "CreatePriorityQueue")?;
            Ok(args::wrap_foreign(PriorityQueueForeign::default()))
        })
        .register_fn("AddElement", |a| {
            args::expect_arity(a, 3, "AddElement")?;
            let q = args::arg_foreign::<PriorityQueueForeign>(a, 0)?;
            let elem = PortableValue::from_value(args::arg_at(a, 1)?);
            let priority = args::arg_int(a, 2)?;
            Ok(args::wrap_foreign(q.with_added(elem, priority)))
        })
        .register_fn("ChooseElement", |a| {
            args::expect_arity(a, 1, "ChooseElement")?;
            let q = args::arg_foreign::<PriorityQueueForeign>(a, 0)?;
            Ok(q.choose_deterministic()?.to_value())
        })
        .register_fn("RemoveElement", |a| {
            args::expect_arity(a, 1, "RemoveElement")?;
            let q = args::arg_foreign::<PriorityQueueForeign>(a, 0)?;
            let (elem, updated) = q.pop_highest_priority()?;
            Ok(args::wrap_tuple(vec![
                elem.to_value(),
                args::wrap_foreign(updated),
            ]))
        })
        .register_fn("CountElement", |a| {
            args::expect_arity(a, 1, "CountElement")?;
            let q = args::arg_foreign::<PriorityQueueForeign>(a, 0)?;
            Ok(args::wrap_int(q.len()))
        })
        .register_fn("AddIntToQueue", |a| {
            args::expect_arity(a, 3, "AddIntToQueue")?;
            let q = args::arg_foreign::<PriorityQueueForeign>(a, 0)?;
            let elem_int = args::arg_int(a, 1)?;
            let priority = args::arg_int(a, 2)?;
            Ok(args::wrap_foreign(
                q.with_added(PortableValue::Int(elem_int), priority),
            ))
        })
        .build()
}

fn tutorial_priority_queue_pproj() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../Tutorial/PriorityQueue/PriorityQueue.pproj")
}

#[test]
fn tutorial_priority_queue_bugfinding_and_incremental_hash_pass() {
    let pproj = tutorial_priority_queue_pproj();
    assert!(
        pproj.is_file(),
        "expected Tutorial/PriorityQueue/PriorityQueue.pproj at {}",
        pproj.display()
    );

    let harness = ForeignCheckHarness::from_pproj(&pproj, priority_queue_registry())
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

test tcPQOrder [main = PQVerifier] : { PQVerifier };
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
