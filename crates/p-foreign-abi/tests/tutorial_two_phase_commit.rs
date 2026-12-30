#![forbid(unsafe_code)]
//! Reference Rust foreign port & `ForeignCheckHarness` verification of `Tutorial/2_TwoPhaseCommit`.

use std::path::PathBuf;
use std::sync::Arc;

use p_foreign_abi::{
    BugCategory, CheckConfig, ForeignCheckHarness, ForeignRegistry, ForeignSdkBuilder,
    PForeignValue, Value, args, canonical,
};
use p_vm::value::EMPTY_STR_ID;

/// Deterministic Rust foreign transaction-audit accumulator demonstrating Rust foreign types
/// attached to the `2_TwoPhaseCommit` protocol.
#[derive(Clone, Debug, Default, Eq, PartialEq, Hash)]
struct TxAuditLog {
    issued_ids: Vec<i64>,
}

impl TxAuditLog {
    fn with_recorded(&self, tx_id: i64) -> Self {
        let mut next = self.clone();
        next.issued_ids.push(tx_id);
        next
    }
}

impl PForeignValue for TxAuditLog {
    fn encode_canonical(&self, out: &mut Vec<u8>) {
        canonical::encode_u64(out, self.issued_ids.len() as u64);
        for &id in &self.issued_ids {
            canonical::encode_i64(out, id);
        }
    }

    fn type_name(&self) -> &'static str {
        "tTxAuditLog"
    }
}

fn tutorial_2pc_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../Tutorial/2_TwoPhaseCommit")
}

/// Builds the Rust foreign registry porting `PExForeignCode.java`'s `ChooseRandomTransaction`
/// plus deterministic transaction ID / audit helpers for `2_TwoPhaseCommit`.
fn two_phase_commit_foreign_registry() -> Arc<ForeignRegistry> {
    ForeignSdkBuilder::new()
        .register_type::<TxAuditLog>()
        .register_fn("CreateUniqueTransactionId", |a| {
            args::expect_arity(a, 2, "CreateUniqueTransactionId")?;
            let client_id = args::arg_int(a, 0)?;
            let seq_no = args::arg_int(a, 1)?;
            Ok(args::wrap_int(client_id * 100 + seq_no))
        })
        .register_fn("ChooseRandomTransaction", |a| {
            // Mirrors Tutorial/2_TwoPhaseCommit/PForeign/PExForeignCode.java:
            //   type tTrans = (key: string, val: int, transId: int);
            //   fun ChooseRandomTransaction(uniqueId: int): tTrans;
            args::expect_arity(a, 1, "ChooseRandomTransaction")?;
            let unique_id = args::arg_int(a, 0)?;
            let val = (unique_id.wrapping_mul(7).wrapping_add(3)).rem_euclid(10);
            Ok(args::wrap_tuple(vec![
                Value::Str(EMPTY_STR_ID),
                args::wrap_int(val),
                args::wrap_int(unique_id),
            ]))
        })
        .register_fn("RecordTxAudit", |a| {
            args::expect_arity(a, 2, "RecordTxAudit")?;
            let log = args::arg_foreign::<TxAuditLog>(a, 0)?;
            let tx_id = args::arg_int(a, 1)?;
            Ok(args::wrap_foreign(log.with_recorded(tx_id)))
        })
        .register_fn("AuditCount", |a| {
            args::expect_arity(a, 1, "AuditCount")?;
            let log = args::arg_foreign::<TxAuditLog>(a, 0)?;
            Ok(args::wrap_int(log.issued_ids.len() as i64))
        })
        .build()
}

#[test]
fn tutorial_two_phase_commit_pproj_passes_with_ignore_foreign_files() {
    let pproj = tutorial_2pc_dir().join("TwoPhaseCommit.pproj");
    assert!(
        pproj.is_file(),
        "expected Tutorial/2_TwoPhaseCommit/TwoPhaseCommit.pproj at {}",
        pproj.display()
    );

    // `TwoPhaseCommit.pproj` references `./PForeign/` containing legacy `PExForeignCode.java`;
    // `ForeignCheckHarness::from_pproj` compiles with `ignore_foreign_files: true`.
    let harness = ForeignCheckHarness::from_pproj(&pproj, two_phase_commit_foreign_registry())
        .expect("Tutorial/2_TwoPhaseCommit.pproj should compile cleanly");

    let plans = harness.plan_names();
    assert!(
        plans.contains(&"tcSingleClientNoFailure"),
        "expected tcSingleClientNoFailure in {plans:?}"
    );
    assert!(
        plans.contains(&"tcMultipleClientsNoFailure"),
        "expected tcMultipleClientsNoFailure in {plans:?}"
    );

    let cfg = CheckConfig {
        schedules: 20,
        max_steps: 5_000,
        seed: 2026,
        ..CheckConfig::default()
    };

    // Single-client 2PC without failures must pass cleanly.
    let single = harness
        .check_bugfinding(Some("tcSingleClientNoFailure"), &cfg)
        .expect("check_bugfinding failed for tcSingleClientNoFailure");
    assert!(
        single.report.ok,
        "Tutorial/2_TwoPhaseCommit `tcSingleClientNoFailure` reported unexpected bug: {:?}",
        single.report.bug
    );
    assert_eq!(single.report.bugs_found, 0);
    assert_eq!(single.report.schedules_explored, 20);

    // Multi-client 2PC without failures triggers the real, documented concurrency bug in
    // `PTst/Client.p` (Docs/docs/tutorial/twophasecommit.md:240-242).
    // About one random schedule in 250 shows it.
    let cfg = CheckConfig {
        schedules: 3_000,
        ..cfg
    };
    let multi = harness
        .check_bugfinding(Some("tcMultipleClientsNoFailure"), &cfg)
        .expect("check_bugfinding failed for tcMultipleClientsNoFailure");
    assert!(
        !multi.report.ok,
        "expected tcMultipleClientsNoFailure to catch the documented 2PC concurrency bug"
    );
    assert!(multi.report.bugs_found >= 1);
    let bug = multi
        .report
        .bug
        .as_ref()
        .expect("expected BugSummary for tcMultipleClientsNoFailure");
    assert_eq!(bug.category, BugCategory::AssertionFailure);
    assert!(
        bug.message
            .contains("Record read is not same as what was written by the client"),
        "unexpected bug message for tcMultipleClientsNoFailure: {}",
        bug.message
    );

    let steps = harness
        .verify_incremental_hash_invariants(Some("tcSingleClientNoFailure"), 2_000, 99)
        .expect("incremental hash must match hash_full on TwoPhaseCommit");
    assert!(steps > 0);
}

#[test]
fn tutorial_two_phase_commit_with_rust_foreign_transaction_generator_passes() {
    let root = tutorial_2pc_dir();
    let common = root.join("../Common");

    // Reuse the real unmodified Coordinator, Participant, Atomicity, Timer, FailureInjector,
    // and TestDriver files from Tutorial/2_TwoPhaseCommit, paired with a Client that invokes
    // the Rust foreign `ChooseRandomTransaction`, `CreateUniqueTransactionId`, and `tTxAuditLog`.
    let files: Vec<(String, String)> = vec![
        (
            "Coordinator.p".into(),
            std::fs::read_to_string(root.join("PSrc/Coordinator.p")).unwrap(),
        ),
        (
            "Participant.p".into(),
            std::fs::read_to_string(root.join("PSrc/Participant.p")).unwrap(),
        ),
        (
            "TwoPhaseCommitModules.p".into(),
            std::fs::read_to_string(root.join("PSrc/TwoPhaseCommitModules.p")).unwrap(),
        ),
        (
            "Atomicity.p".into(),
            std::fs::read_to_string(root.join("PSpec/Atomicity.p")).unwrap(),
        ),
        (
            "Timer.p".into(),
            std::fs::read_to_string(common.join("Timer/PSrc/Timer.p")).unwrap(),
        ),
        (
            "TimerModules.p".into(),
            std::fs::read_to_string(common.join("Timer/PSrc/TimerModules.p")).unwrap(),
        ),
        (
            "FailureInjector.p".into(),
            std::fs::read_to_string(common.join("FailureInjector/PSrc/FailureInjector.p")).unwrap(),
        ),
        (
            "TestDriver.p".into(),
            std::fs::read_to_string(root.join("PTst/TestDriver.p")).unwrap(),
        ),
        (
            "ForeignClient.p".into(),
            r#"
type tTxAuditLog;
fun CreateUniqueTransactionId(clientId: int, seqNo: int): int;
fun ChooseRandomTransaction(uniqueId: int): tTrans;
fun RecordTxAudit(log: tTxAuditLog, txId: int): tTxAuditLog;
fun AuditCount(log: tTxAuditLog): int;

machine Client {
  var coordinator: Coordinator;
  var currTransaction: tTrans;
  var audit: tTxAuditLog;
  var N: int;
  var id: int;

  start state Init {
    entry (payload: (coordinator: Coordinator, n: int, id: int)) {
      coordinator = payload.coordinator;
      N = payload.n;
      id = payload.id;
      goto SendWriteTransaction;
    }
  }

  state SendWriteTransaction {
    entry {
      var txId: int;
      txId = CreateUniqueTransactionId(id, N);
      audit = RecordTxAudit(audit, txId);
      assert AuditCount(audit) >= 1;
      currTransaction = ChooseRandomTransaction(txId);
      assert currTransaction.transId == txId;
      send coordinator, eWriteTransReq, (client = this, trans = currTransaction);
    }
    on eWriteTransResp goto ConfirmTransaction;
  }

  state ConfirmTransaction {
    entry (writeResp: tWriteTransResp) {
      if (writeResp.status == SUCCESS) {
        send coordinator, eReadTransReq, (client = this, key = currTransaction.key);
        receive {
          case eReadTransResp: (readResp: tReadTransResp) {
            assert readResp.key == currTransaction.key && readResp.val == currTransaction.val;
          }
        }
      }
      if (N > 0) {
        N = N - 1;
        goto SendWriteTransaction;
      }
    }
  }
}

module TwoPCClient = { Client };

test tcForeignSingleClient [main = SingleClientNoFailure]:
  assert AtomicityInvariant, Progress in
    (union TwoPhaseCommit, TwoPCClient, FailureInjector, { SingleClientNoFailure });
"#
            .into(),
        ),
    ];

    let harness =
        ForeignCheckHarness::from_inline_files(files, two_phase_commit_foreign_registry())
            .expect("foreign-backed 2PC model should compile");

    let cfg = CheckConfig {
        schedules: 25,
        max_steps: 5_000,
        seed: 1337,
        ..CheckConfig::default()
    };
    let outcome = harness
        .check_bugfinding(Some("tcForeignSingleClient"), &cfg)
        .expect("BugFinding should execute");
    assert!(
        outcome.report.ok,
        "foreign-backed 2PC failed BugFinding: {:?}",
        outcome.report.bug
    );
    assert_eq!(outcome.report.bugs_found, 0);
    assert_eq!(outcome.report.schedules_explored, 25);

    let steps = harness
        .verify_incremental_hash_invariants(Some("tcForeignSingleClient"), 2_000, 17)
        .expect("incremental hash must match hash_full with tTxAuditLog in 2PC state");
    assert!(steps > 0);
}
