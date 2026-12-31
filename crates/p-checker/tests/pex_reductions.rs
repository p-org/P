//! CI Reduction Soundness Oracle (Gate `V3`) and unit/integration suite for:
//! - Receiver-FIFO Actor DPOR (`are_independent`, `ActorDporReduction`, `run_source_set_dpor`)
//! - `choose(n)` value-class symmetry reduction (`ChooseSymmetryReduction`, `CompositeReduction`)
//! - `Unhashed` write-only field projection verification (`verify_unhashed_projection`)

use std::path::PathBuf;
use std::sync::Arc;

use p_checker::explicit::dpor::{ActorDporReduction, are_independent, run_source_set_dpor};
use p_checker::explicit::engine::ExplicitEngine;
use p_checker::explicit::symmetry::{ChooseSymmetryReduction, CompositeReduction};
use p_checker::explicit::unhashed::{
    summarize_ir_unhashed, summarize_unhashed, verify_ir_code_unhashed_alignment,
    verify_unhashed_projection,
};
use p_checker::{BugCategory, ExplicitConfig, ExplicitMode, NoReduction, Reduction, StateKeyMode};
use p_ir::{CoreProgram, LowerOptions};
use p_span::SourceMap;
use p_vm::code::Code;
use p_vm::compile::compile_program;
use p_vm::{ActionKind, ForeignRegistry, MachineInstanceId, SendTarget, TransitionMeta};

fn compile_src(src: &str) -> (CoreProgram, Arc<Code>) {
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
    let code = compile_program(&core).expect("bytecode compilation failed");
    (core, code)
}

fn compile_p_dir(rel_dir: &str) -> (CoreProgram, Arc<Code>) {
    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates dir")
        .parent()
        .expect("repo root")
        .to_path_buf();
    let base = repo_root.join(rel_dir);

    let mut files = Vec::new();
    for sub in ["PSrc", "PSpec", "PTst"] {
        let dir = base.join(sub);
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.extension().and_then(|s| s.to_str()) == Some("p") {
                    files.push(p);
                }
            }
        }
    }
    files.sort();
    assert!(
        !files.is_empty(),
        "no .p files found under {}",
        base.display()
    );

    let mut sm = SourceMap::new();
    let mut parsed_files = Vec::new();
    for path in files {
        let src = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("failed reading {}: {e}", path.display()));
        let fid = sm.add_file(path.to_string_lossy().to_string(), src.clone());
        let parsed = p_syntax::parse(fid, &src);
        assert!(
            parsed.errors.is_empty(),
            "parse errors in {}: {:?}",
            path.display(),
            parsed.errors
        );
        parsed_files.push(parsed.file);
    }

    let (program, sema_diag) = p_sema::analyze(&sm, &parsed_files, false);
    assert!(
        !sema_diag.has_errors(),
        "sema errors in {rel_dir}: {:?}",
        sema_diag.diagnostics
    );
    let (core, ir_diag) = p_ir::lower(&program, &LowerOptions::default());
    assert!(
        !ir_diag.has_errors(),
        "ir errors in {rel_dir}: {:?}",
        ir_diag.diagnostics
    );
    let code = compile_program(&core).expect("bytecode compilation failed");
    (core, code)
}

fn oracle_config() -> ExplicitConfig {
    ExplicitConfig {
        mode: ExplicitMode::Dfs,
        state_key_mode: StateKeyMode::Hash128,
        max_states: 50_000,
        max_depth: 200,
        check_liveness: false,
        shrink_bug_trace: false,
        ..ExplicitConfig::default()
    }
}

fn bug_cat(outcome: &p_checker::ExplicitOutcome) -> Option<BugCategory> {
    outcome.check.report.bug.as_ref().map(|b| b.category)
}

// ---------------------------------------------------------------------------
// 1. Independence Relation Unit Tests (`are_independent`)
// ---------------------------------------------------------------------------

#[test]
fn independence_relation_covers_all_receiver_fifo_cases() {
    let a1 = MachineInstanceId(1);
    let a2 = MachineInstanceId(2);
    let r1 = MachineInstanceId(3);
    let r2 = MachineInstanceId(4);
    let child = MachineInstanceId(5);

    // Same actor -> NEVER independent.
    let t_same_1 = TransitionMeta {
        actor: a1,
        kind: ActionKind::Control,
        sends: vec![],
        created: vec![],
        reads_shared_spec: false,
        ..TransitionMeta::default()
    };
    let t_same_2 = TransitionMeta {
        actor: a1,
        kind: ActionKind::Control,
        sends: vec![],
        created: vec![],
        reads_shared_spec: false,
        ..TransitionMeta::default()
    };
    assert!(!are_independent(&t_same_1, &t_same_2));

    // Distinct actors, purely local control steps -> independent.
    let t_local_a1 = TransitionMeta {
        actor: a1,
        kind: ActionKind::Control,
        sends: vec![],
        created: vec![],
        reads_shared_spec: false,
        ..TransitionMeta::default()
    };
    let t_local_a2 = TransitionMeta {
        actor: a2,
        kind: ActionKind::Control,
        sends: vec![],
        created: vec![],
        reads_shared_spec: false,
        ..TransitionMeta::default()
    };
    assert!(are_independent(&t_local_a1, &t_local_a2));

    // Disjoint sends (a1 -> r1, a2 -> r2) -> independent.
    let t_send_r1 = TransitionMeta {
        actor: a1,
        kind: ActionKind::Control,
        sends: vec![SendTarget {
            receiver: r1,
            event_id: 2,
        }],
        created: vec![],
        reads_shared_spec: false,
        ..TransitionMeta::default()
    };
    let t_send_r2 = TransitionMeta {
        actor: a2,
        kind: ActionKind::Control,
        sends: vec![SendTarget {
            receiver: r2,
            event_id: 3,
        }],
        created: vec![],
        reads_shared_spec: false,
        ..TransitionMeta::default()
    };
    assert!(are_independent(&t_send_r1, &t_send_r2));

    // Same-receiver sends (a1 -> r1, a2 -> r1) -> DEPENDENT (receiver-FIFO ordering!).
    let t_send_r1_from_a2 = TransitionMeta {
        actor: a2,
        kind: ActionKind::Control,
        sends: vec![SendTarget {
            receiver: r1,
            event_id: 3,
        }],
        created: vec![],
        reads_shared_spec: false,
        ..TransitionMeta::default()
    };
    assert!(!are_independent(&t_send_r1, &t_send_r1_from_a2));
    assert!(!are_independent(&t_send_r1_from_a2, &t_send_r1));

    // Send to other actor (a1 -> a2 vs a2 local) -> DEPENDENT (both directions).
    let t_a1_to_a2 = TransitionMeta {
        actor: a1,
        kind: ActionKind::Control,
        sends: vec![SendTarget {
            receiver: a2,
            event_id: 2,
        }],
        created: vec![],
        reads_shared_spec: false,
        ..TransitionMeta::default()
    };
    assert!(!are_independent(&t_a1_to_a2, &t_local_a2));
    assert!(!are_independent(&t_local_a2, &t_a1_to_a2));

    // Shared spec monitor (`reads_shared_spec == true`) -> DEPENDENT (either or both).
    let t_spec_a1 = TransitionMeta {
        actor: a1,
        kind: ActionKind::Control,
        sends: vec![],
        created: vec![],
        reads_shared_spec: true,
        ..TransitionMeta::default()
    };
    let t_spec_a2 = TransitionMeta {
        actor: a2,
        kind: ActionKind::Control,
        sends: vec![],
        created: vec![],
        reads_shared_spec: true,
        ..TransitionMeta::default()
    };
    assert!(!are_independent(&t_spec_a1, &t_spec_a2));
    assert!(!are_independent(&t_spec_a1, &t_local_a2));
    assert!(!are_independent(&t_local_a1, &t_spec_a2));

    // `Create { child }`: creating other's actor, sending to child, or concurrent `Create` -> DEPENDENT.
    let t_create_a2 = TransitionMeta {
        actor: a1,
        kind: ActionKind::Create { child: a2 },
        sends: vec![],
        created: vec![a2],
        reads_shared_spec: false,
        ..TransitionMeta::default()
    };
    assert!(!are_independent(&t_create_a2, &t_local_a2));
    assert!(!are_independent(&t_local_a2, &t_create_a2));

    let t_create_child = TransitionMeta {
        actor: a1,
        kind: ActionKind::Create { child },
        sends: vec![],
        created: vec![child],
        reads_shared_spec: false,
        ..TransitionMeta::default()
    };
    let t_send_child = TransitionMeta {
        actor: a2,
        kind: ActionKind::Control,
        sends: vec![SendTarget {
            receiver: child,
            event_id: 2,
        }],
        created: vec![],
        reads_shared_spec: false,
        ..TransitionMeta::default()
    };
    let t_create_other = TransitionMeta {
        actor: a2,
        kind: ActionKind::Create { child: r1 },
        sends: vec![],
        created: vec![r1],
        reads_shared_spec: false,
        ..TransitionMeta::default()
    };
    assert!(!are_independent(&t_create_child, &t_send_child));
    assert!(!are_independent(&t_send_child, &t_create_child));
    assert!(!are_independent(&t_create_child, &t_create_other));

    // Deliver/Control step that dynamically spawns a child via `TransitionMeta::created`:
    let t_deliver_creates = TransitionMeta {
        actor: a1,
        kind: ActionKind::Control,
        sends: vec![],
        created: vec![child],
        reads_shared_spec: false,
        ..TransitionMeta::default()
    };
    let t_other_creates = TransitionMeta {
        actor: a2,
        kind: ActionKind::Control,
        sends: vec![],
        created: vec![r1],
        reads_shared_spec: false,
        ..TransitionMeta::default()
    };
    assert!(!are_independent(&t_deliver_creates, &t_send_child));
    assert!(!are_independent(&t_deliver_creates, &t_other_creates));
}

// ---------------------------------------------------------------------------
// 2. Mandatory CI Reduction Soundness Oracle (>= 10 diverse multi-actor protocols)
// ---------------------------------------------------------------------------

struct OracleProtocol {
    name: &'static str,
    expect_ok: bool,
    expect_bug: Option<BugCategory>,
    src: &'static str,
}

fn oracle_protocols() -> Vec<OracleProtocol> {
    vec![
        // Protocol 1: Subtle cross-actor FIFO send-order bug (bug only when Sender2 arrives before Sender1!)
        OracleProtocol {
            name: "cross_actor_send_order_bug",
            expect_ok: false,
            expect_bug: Some(BugCategory::AssertionFailure),
            src: r#"
                event eFirst;
                event eSecond;

                machine Receiver {
                    var seenFirst: bool;
                    start state Wait {
                        on eFirst do { seenFirst = true; }
                        on eSecond do {
                            assert seenFirst, "eSecond arrived before eFirst!";
                        }
                    }
                }

                machine Sender1 {
                    start state S {
                        entry (r: Receiver) { send r, eFirst; }
                    }
                }

                machine Sender2 {
                    start state S {
                        entry (r: Receiver) { send r, eSecond; }
                    }
                }

                machine Main {
                    start state Init {
                        entry {
                            var r: Receiver;
                            r = new Receiver();
                            new Sender1(r);
                            new Sender2(r);
                        }
                    }
                }
            "#,
        },
        // Protocol 2: Passing cross-actor FIFO protocol (order-independent receiver accumulator)
        OracleProtocol {
            name: "cross_actor_commutative_pass",
            expect_ok: true,
            expect_bug: None,
            src: r#"
                event eAdd: int;

                machine Accum {
                    var total: int;
                    var count: int;
                    start state Collect {
                        on eAdd do (v: int) {
                            total = total + v;
                            count = count + 1;
                            if (count == 2) {
                                assert total == 30, "sum must be 30";
                            }
                        }
                    }
                }

                machine SenderA {
                    start state S {
                        entry (a: Accum) { send a, eAdd, 10; }
                    }
                }

                machine SenderB {
                    start state S {
                        entry (a: Accum) { send a, eAdd, 20; }
                    }
                }

                machine Main {
                    start state Init {
                        entry {
                            var a: Accum;
                            a = new Accum();
                            new SenderA(a);
                            new SenderB(a);
                        }
                    }
                }
            "#,
        },
        // Protocol 3: Shared spec monitor assertion bug (monitor fails if eCommit precedes ePrepare)
        OracleProtocol {
            name: "shared_monitor_order_bug",
            expect_ok: false,
            expect_bug: Some(BugCategory::AssertionFailure),
            src: r#"
                event ePrepare;
                event eCommit;

                spec OrderSpec observes ePrepare, eCommit {
                    var prepared: bool;
                    start state Watching {
                        on ePrepare do { prepared = true; }
                        on eCommit do {
                            assert prepared, "commit announced before prepare!";
                        }
                    }
                }

                machine WorkerPrepare {
                    start state S {
                        entry { announce ePrepare; }
                    }
                }

                machine WorkerCommit {
                    start state S {
                        entry { announce eCommit; }
                    }
                }

                machine Main {
                    start state Init {
                        entry {
                            new WorkerPrepare();
                            new WorkerCommit();
                        }
                    }
                }

                test tMonitorBug [main = Main]: assert OrderSpec in { Main, WorkerPrepare, WorkerCommit };
            "#,
        },
        // Protocol 4: Passing shared spec monitor protocol (causal prepare -> commit handshake)
        OracleProtocol {
            name: "shared_monitor_causal_pass",
            expect_ok: true,
            expect_bug: None,
            src: r#"
                event ePrepare;
                event eCommit;
                event eReady;

                spec OrderSpec observes ePrepare, eCommit {
                    var prepared: bool;
                    start state Watching {
                        on ePrepare do { prepared = true; }
                        on eCommit do {
                            assert prepared, "commit must follow prepare";
                        }
                    }
                }

                machine Committer {
                    start state Wait {
                        on eReady do { announce eCommit; }
                    }
                }

                machine Preparer {
                    start state S {
                        entry (c: Committer) {
                            announce ePrepare;
                            send c, eReady;
                        }
                    }
                }

                machine Main {
                    start state Init {
                        entry {
                            var c: Committer;
                            c = new Committer();
                            new Preparer(c);
                        }
                    }
                }

                test tMonitorPass [main = Main]: assert OrderSpec in { Main, Preparer, Committer };
            "#,
        },
        // Protocol 5: Diamond independent actors (passing)
        OracleProtocol {
            name: "diamond_independent_actors_pass",
            expect_ok: true,
            expect_bug: None,
            src: r#"
                event eStep1;
                event eStep2;

                machine Worker {
                    var x: int;
                    start state S {
                        entry {
                            x = 1;
                            send this, eStep1;
                        }
                        on eStep1 do {
                            x = x + 1;
                            send this, eStep2;
                        }
                        on eStep2 do {
                            assert x == 2;
                        }
                    }
                }

                machine Main {
                    start state Init {
                        entry {
                            new Worker();
                            new Worker();
                            new Worker();
                        }
                    }
                }
            "#,
        },
        // Protocol 6: Independent actors with injected bug in one worker
        OracleProtocol {
            name: "independent_worker_bug",
            expect_ok: false,
            expect_bug: Some(BugCategory::AssertionFailure),
            src: r#"
                event eStep1;
                event eStep2;

                machine Worker {
                    var id: int;
                    start state S {
                        entry (i: int) {
                            id = i;
                            send this, eStep1;
                        }
                        on eStep1 do {
                            send this, eStep2;
                        }
                        on eStep2 do {
                            assert id != 2, "worker 2 bug";
                        }
                    }
                }

                machine Main {
                    start state Init {
                        entry {
                            new Worker(0);
                            new Worker(1);
                            new Worker(2);
                            new Worker(3);
                        }
                    }
                }
            "#,
        },
        // Protocol 7: `choose(n)` branching bug among multiple actors
        OracleProtocol {
            name: "choose_n_branching_bug",
            expect_ok: false,
            expect_bug: Some(BugCategory::AssertionFailure),
            src: r#"
                event eCheck: int;

                machine Checker {
                    start state Wait {
                        on eCheck do (v: int) {
                            assert v != 3, "bad choice 3";
                        }
                    }
                }

                machine Chooser {
                    start state S {
                        entry (c: Checker) {
                            var pick: int;
                            var dead: int;
                            dead = choose(3);
                            pick = choose(4);
                            send c, eCheck, pick;
                        }
                    }
                }

                machine Main {
                    start state Init {
                        entry {
                            var c: Checker;
                            c = new Checker();
                            new Chooser(c);
                            new Chooser(c);
                        }
                    }
                }
            "#,
        },
        // Protocol 8: Multi-actor deadlock bug (blocked `receive` waiting for unsent event on one branch)
        OracleProtocol {
            name: "multi_actor_deadlock_bug",
            expect_ok: false,
            expect_bug: Some(BugCategory::Deadlock),
            src: r#"
                event eReq: Client;
                event eResp;

                machine Peer {
                    start state S {
                        on eReq do (caller: Client) {
                            if ($) {
                                send caller, eResp;
                            }
                        }
                    }
                }

                machine Client {
                    start state S {
                        entry (p: Peer) {
                            send p, eReq, this;
                            receive {
                                case eResp: {}
                            }
                        }
                    }
                }

                machine Main {
                    start state Init {
                        entry {
                            var p: Peer;
                            p = new Peer();
                            new Client(p);
                        }
                    }
                }
            "#,
        },
        // Protocol 9: Write-only `unhashed` counter protocol (passing)
        OracleProtocol {
            name: "unhashed_write_only_counter_pass",
            expect_ok: true,
            expect_bug: None,
            src: r#"
                event eTick;

                machine CounterWorker {
                    var writeOnlyAudit: int;
                    var stepsLeft: int;
                    start state Run {
                        entry {
                            stepsLeft = 2;
                            writeOnlyAudit = 1;
                            send this, eTick;
                        }
                        on eTick do {
                            writeOnlyAudit = 42;
                            if (stepsLeft > 0) {
                                stepsLeft = stepsLeft - 1;
                                send this, eTick;
                            }
                        }
                    }
                }

                machine Main {
                    start state Init {
                        entry {
                            new CounterWorker();
                            new CounterWorker();
                        }
                    }
                }
            "#,
        },
        // Protocol 10: `assume false` in Actor A must NOT hide `assert false` in Actor B!
        OracleProtocol {
            name: "assume_false_does_not_mask_concurrent_bug",
            expect_ok: false,
            expect_bug: Some(BugCategory::AssertionFailure),
            src: r#"
                machine Pruner {
                    start state S {
                        entry {
                            assume false;
                        }
                    }
                }

                machine Buggy {
                    start state S {
                        entry {
                            assert false, "buggy actor must still fire";
                        }
                    }
                }

                machine Main {
                    start state Init {
                        entry {
                            new Pruner();
                            new Buggy();
                        }
                    }
                }
            "#,
        },
    ]
}

#[test]
fn ci_reduction_soundness_oracle_matches_baseline_on_all_ten_protocols() {
    let reg = Arc::new(ForeignRegistry::new());
    let cfg = oracle_config();
    let protocols = oracle_protocols();
    assert!(protocols.len() >= 8);

    for proto in &protocols {
        let (core, code) = compile_src(proto.src);

        // 1. Baseline exhaustive DFS (`NoReduction`)
        let mut no_red = NoReduction;
        let baseline = ExplicitEngine::run_with_reduction(
            &core,
            Arc::clone(&code),
            0,
            Arc::clone(&reg),
            &cfg,
            &mut no_red,
        );
        assert_eq!(
            baseline.check.report.ok, proto.expect_ok,
            "[{}] baseline ok mismatch: {:?}",
            proto.name, baseline.check.report.bug
        );
        assert_eq!(
            bug_cat(&baseline),
            proto.expect_bug,
            "[{}] baseline bug category mismatch",
            proto.name
        );

        // 2. `ActorDporReduction` inside `ExplicitEngine::run_with_reduction`
        let mut dpor_red = ActorDporReduction::new(Arc::clone(&code));
        let dpor_out = ExplicitEngine::run_with_reduction(
            &core,
            Arc::clone(&code),
            0,
            Arc::clone(&reg),
            &cfg,
            &mut dpor_red,
        );
        assert_eq!(
            dpor_out.check.report.ok, baseline.check.report.ok,
            "[{}] ActorDporReduction ok diverged from baseline!",
            proto.name
        );
        assert_eq!(
            bug_cat(&dpor_out),
            bug_cat(&baseline),
            "[{}] ActorDporReduction bug category diverged from baseline!",
            proto.name
        );

        // 3. `CompositeReduction<ActorDporReduction, ChooseSymmetryReduction>`
        let mut composite_red = CompositeReduction::new(
            ActorDporReduction::new(Arc::clone(&code)),
            ChooseSymmetryReduction::new(Arc::clone(&code)),
        );
        let composite_out = ExplicitEngine::run_with_reduction(
            &core,
            Arc::clone(&code),
            0,
            Arc::clone(&reg),
            &cfg,
            &mut composite_red,
        );
        assert_eq!(
            composite_out.check.report.ok, baseline.check.report.ok,
            "[{}] CompositeReduction ok diverged from baseline!",
            proto.name
        );
        assert_eq!(
            bug_cat(&composite_out),
            bug_cat(&baseline),
            "[{}] CompositeReduction bug category diverged from baseline!",
            proto.name
        );

        // 4. Full Dynamic Source-Set / Sleep-Set DPOR (`run_source_set_dpor`)
        let ss_dpor_out = run_source_set_dpor(&core, Arc::clone(&code), 0, Arc::clone(&reg), &cfg);
        assert_eq!(
            ss_dpor_out.check.report.ok, baseline.check.report.ok,
            "[{}] run_source_set_dpor ok diverged from baseline! (bug: {:?})",
            proto.name, ss_dpor_out.check.report.bug
        );
        assert_eq!(
            bug_cat(&ss_dpor_out),
            bug_cat(&baseline),
            "[{}] run_source_set_dpor bug category diverged from baseline!",
            proto.name
        );
    }
}

// ---------------------------------------------------------------------------
// 3. Reduction Effectiveness Proofs (DPOR + Choose Symmetry + Composite)
// ---------------------------------------------------------------------------

#[test]
fn dpor_achieves_exponential_reduction_on_four_independent_workers() {
    // 4 independent workers, each performing 3 local steps (`entry` -> `e1` -> `e2`).
    // Naive interleaving explores 4^4 = 256+ states!
    // Both `ActorDporReduction` and `run_source_set_dpor` collapse this to ~14 states (1 trace).
    let src = r#"
        event e1;
        event e2;

        machine Worker {
            var stage: int;
            start state S {
                entry {
                    stage = 1;
                    send this, e1;
                }
                on e1 do {
                    stage = 2;
                    send this, e2;
                }
                on e2 do {
                    stage = 3;
                    assert stage == 3;
                }
            }
        }

        machine Main {
            start state Init {
                entry {
                    new Worker();
                    new Worker();
                    new Worker();
                    new Worker();
                }
            }
        }
    "#;

    let (core, code) = compile_src(src);
    let reg = Arc::new(ForeignRegistry::new());
    let cfg = oracle_config();

    let mut no_red = NoReduction;
    let naive = ExplicitEngine::run_with_reduction(
        &core,
        Arc::clone(&code),
        0,
        Arc::clone(&reg),
        &cfg,
        &mut no_red,
    );
    assert!(naive.check.report.ok);
    assert!(naive.stats.exhaustive_completed);
    assert!(
        naive.stats.states_visited >= 250,
        "expected >= 250 naive states for 4x3 independent workers, got {}",
        naive.stats.states_visited
    );

    let mut dpor_red = ActorDporReduction::new(Arc::clone(&code));
    let dpor = ExplicitEngine::run_with_reduction(
        &core,
        Arc::clone(&code),
        0,
        Arc::clone(&reg),
        &cfg,
        &mut dpor_red,
    );
    assert!(dpor.check.report.ok);
    assert!(dpor.stats.exhaustive_completed);
    assert!(
        dpor_red.pruned_count() > 0,
        "ActorDporReduction should prune actions (naive={}, dpor={})",
        naive.stats.states_visited,
        dpor.stats.states_visited
    );
    assert!(
        dpor.stats.states_visited < naive.stats.states_visited / 10,
        "ActorDporReduction should achieve >10x state reduction (naive={}, dpor={})",
        naive.stats.states_visited,
        dpor.stats.states_visited
    );

    let ss_dpor = run_source_set_dpor(&core, Arc::clone(&code), 0, Arc::clone(&reg), &cfg);
    assert!(ss_dpor.check.report.ok);
    assert!(ss_dpor.stats.exhaustive_completed);
    assert!(
        ss_dpor.stats.dpor_pruned_actions > 0,
        "run_source_set_dpor should prune actions"
    );
    assert!(
        ss_dpor.stats.states_visited < naive.stats.states_visited / 10,
        "run_source_set_dpor should achieve >10x state reduction (naive={}, ss_dpor={})",
        naive.stats.states_visited,
        ss_dpor.stats.states_visited
    );

    // Now inject a bug into worker #3 and verify BOTH reductions still find it!
    let buggy_src = r#"
        event e1;
        event e2;

        machine Worker {
            var id: int;
            start state S {
                entry (i: int) {
                    id = i;
                    send this, e1;
                }
                on e1 do {
                    send this, e2;
                }
                on e2 do {
                    assert id != 3, "injected worker 3 bug";
                }
            }
        }

        machine Main {
            start state Init {
                entry {
                    new Worker(0);
                    new Worker(1);
                    new Worker(2);
                    new Worker(3);
                }
            }
        }
    "#;
    let (b_core, b_code) = compile_src(buggy_src);
    let mut b_dpor_red = ActorDporReduction::new(Arc::clone(&b_code));
    let b_dpor = ExplicitEngine::run_with_reduction(
        &b_core,
        Arc::clone(&b_code),
        0,
        Arc::clone(&reg),
        &cfg,
        &mut b_dpor_red,
    );
    assert!(!b_dpor.check.report.ok);
    assert_eq!(bug_cat(&b_dpor), Some(BugCategory::AssertionFailure));

    let b_ss = run_source_set_dpor(&b_core, Arc::clone(&b_code), 0, Arc::clone(&reg), &cfg);
    assert!(!b_ss.check.report.ok);
    assert_eq!(bug_cat(&b_ss), Some(BugCategory::AssertionFailure));
}

#[test]
fn choose_symmetry_prunes_dead_choose5_and_preserves_live_choose5_bug() {
    let dead_src = r#"
        machine Main {
            var writeOnly: int;
            start state S {
                entry {
                    var dead1: int;
                    dead1 = choose(4);
                    writeOnly = choose(4);
                }
            }
        }
    "#;
    let (d_core, d_code) = compile_src(dead_src);
    let reg = Arc::new(ForeignRegistry::new());
    let mut cfg = oracle_config();
    cfg.enable_symmetry = true;
    cfg.enable_dpor = false;

    let mut no_red = NoReduction;
    let naive = ExplicitEngine::run_with_reduction(
        &d_core,
        Arc::clone(&d_code),
        0,
        Arc::clone(&reg),
        &cfg,
        &mut no_red,
    );
    assert!(naive.check.report.ok);

    let mut sym_red = ChooseSymmetryReduction::new(Arc::clone(&d_code));
    assert_eq!(
        sym_red.dead_choose_site_count(),
        2,
        "both dead local and write-only unhashed choose(4) sites should be detected as dead"
    );
    let sym = ExplicitEngine::run_with_reduction(
        &d_core,
        Arc::clone(&d_code),
        0,
        Arc::clone(&reg),
        &cfg,
        &mut sym_red,
    );
    assert!(sym.check.report.ok);
    assert!(sym.stats.exhaustive_completed);
    assert!(
        sym.stats.symmetry_pruned_actions >= 8,
        "expected >= 8 pruned actions across two dead choose(4) sites, got {}",
        sym.stats.symmetry_pruned_actions
    );
    assert!(
        sym.stats.transitions_explored < naive.stats.transitions_explored,
        "symmetry must explore strictly fewer transitions (naive={}, sym={})",
        naive.stats.transitions_explored,
        sym.stats.transitions_explored
    );

    // Live `choose(4)` bug on branch 4 MUST NOT be pruned!
    let live_bug_src = r#"
        machine Main {
            start state S {
                entry {
                    var pick: int;
                    pick = choose(4);
                    assert pick != 4, "live choose(4) bug on choice 4";
                }
            }
        }
    "#;
    let (l_core, l_code) = compile_src(live_bug_src);
    let mut live_sym_red = ChooseSymmetryReduction::new(Arc::clone(&l_code));
    assert_eq!(live_sym_red.dead_choose_site_count(), 0);
    let live_sym = ExplicitEngine::run_with_reduction(
        &l_core,
        Arc::clone(&l_code),
        0,
        Arc::clone(&reg),
        &cfg,
        &mut live_sym_red,
    );
    assert!(!live_sym.check.report.ok);
    assert_eq!(bug_cat(&live_sym), Some(BugCategory::AssertionFailure));
    assert_eq!(live_sym_red.pruned_count(), 0);
}

#[test]
fn composite_dpor_plus_symmetry_stacks_both_reductions() {
    // 4 independent workers, each performing a dead `choose(3)` before finishing.
    let src = r#"
        machine Worker {
            var done: bool;
            start state S {
                entry {
                    var unused: int;
                    unused = choose(3);
                    done = true;
                }
            }
        }

        machine Main {
            start state Init {
                entry {
                    new Worker();
                    new Worker();
                    new Worker();
                    new Worker();
                }
            }
        }
    "#;
    let (core, code) = compile_src(src);
    let reg = Arc::new(ForeignRegistry::new());
    let cfg = oracle_config();

    let mut no_red = NoReduction;
    let naive = ExplicitEngine::run_with_reduction(
        &core,
        Arc::clone(&code),
        0,
        Arc::clone(&reg),
        &cfg,
        &mut no_red,
    );
    assert!(naive.check.report.ok);

    let mut comp = CompositeReduction::new(
        ActorDporReduction::new(Arc::clone(&code)),
        ChooseSymmetryReduction::new(Arc::clone(&code)),
    );
    let reduced = ExplicitEngine::run_with_reduction(
        &core,
        Arc::clone(&code),
        0,
        Arc::clone(&reg),
        &cfg,
        &mut comp,
    );
    assert!(reduced.check.report.ok);
    assert!(reduced.stats.exhaustive_completed);
    assert!(comp.first.pruned_count() > 0, "DPOR component must prune");
    assert!(
        comp.second.pruned_count() > 0,
        "Symmetry component must prune"
    );
    assert!(
        reduced.stats.transitions_explored < naive.stats.transitions_explored / 5,
        "composite reduction must strongly reduce transitions (naive={}, reduced={})",
        naive.stats.transitions_explored,
        reduced.stats.transitions_explored
    );
}

// ---------------------------------------------------------------------------
// 4. `Unhashed` Projection Verification & State-Space Collapse
// ---------------------------------------------------------------------------

#[test]
fn unhashed_projection_verifies_tutorials_and_collapses_write_only_counter() {
    // 1. Verify real multi-file tutorial projects (`Tutorial/1_ClientServer` and `Tutorial/6_Raft`).
    for tutorial in ["Tutorial/1_ClientServer", "Tutorial/6_Raft"] {
        let (core, code) = compile_p_dir(tutorial);
        verify_ir_code_unhashed_alignment(&core, &code)
            .unwrap_or_else(|errs| panic!("IR/Code unhashed drift in {tutorial}: {errs:?}"));
        let summary = verify_unhashed_projection(&code).unwrap_or_else(|errs| {
            panic!("verify_unhashed_projection failed on {tutorial}: {errs:?}")
        });
        assert_eq!(summary, summarize_unhashed(&code));
        assert_eq!(summary, summarize_ir_unhashed(&core));
    }

    // 2. Custom protocol with a write-only counter field assigned N distinct values via `choose(7)`:
    //    - `verify_unhashed_projection` confirms `writeOnlyCounter` is unhashed and never read.
    //    - In `ExplicitEngine` (`StateKeyMode::Hash128`), all 8 distinct counter values collapse
    //      into a SINGLE post-choice state (whereas `ExactBytes` keeps all 8 distinct states)!
    let src = r#"
        event eFinish;

        machine Main {
            var writeOnlyCounter: int;
            start state S {
                entry {
                    var n: int;
                    n = choose(7);
                    writeOnlyCounter = n;
                    send this, eFinish;
                }
                on eFinish do {}
            }
        }
    "#;
    let (core, code) = compile_src(src);
    verify_ir_code_unhashed_alignment(&core, &code).expect("alignment ok");
    let summary = verify_unhashed_projection(&code).expect("unhashed projection must be sound");
    assert_eq!(summary.unhashed_fields, 1);
    assert_eq!(
        summary.per_machine,
        vec![("Main".to_string(), vec!["writeOnlyCounter".to_string()])]
    );

    let reg = Arc::new(ForeignRegistry::new());
    let hash128_on = ExplicitEngine::run(
        &core,
        Arc::clone(&code),
        0,
        Arc::clone(&reg),
        &ExplicitConfig {
            state_key_mode: StateKeyMode::Hash128,
            enable_unhashed: true,
            check_liveness: false,
            ..ExplicitConfig::default()
        },
    );
    let exact_on = ExplicitEngine::run(
        &core,
        Arc::clone(&code),
        0,
        Arc::clone(&reg),
        &ExplicitConfig {
            state_key_mode: StateKeyMode::ExactBytes,
            enable_unhashed: true,
            check_liveness: false,
            ..ExplicitConfig::default()
        },
    );
    let hash128_off = ExplicitEngine::run(
        &core,
        Arc::clone(&code),
        0,
        Arc::clone(&reg),
        &ExplicitConfig {
            state_key_mode: StateKeyMode::Hash128,
            enable_unhashed: false,
            check_liveness: false,
            ..ExplicitConfig::default()
        },
    );
    let exact_off = ExplicitEngine::run(
        &core,
        Arc::clone(&code),
        0,
        Arc::clone(&reg),
        &ExplicitConfig {
            state_key_mode: StateKeyMode::ExactBytes,
            enable_unhashed: false,
            check_liveness: false,
            ..ExplicitConfig::default()
        },
    );
    assert!(hash128_on.check.report.ok && exact_on.check.report.ok);
    assert!(hash128_off.check.report.ok && exact_off.check.report.ok);
    // With `enable_unhashed: true`, BOTH Hash128 and ExactBytes collapse all 8 `writeOnlyCounter = n`
    // states into 1 post-choose state (+1 quiescence = 4 total), while `enable_unhashed: false`
    // keeps all 8 distinct values (2 + 8 + 8 = 18 states) under both Hash128 and ExactBytes!
    assert_eq!(
        hash128_on.stats.states_visited, exact_on.stats.states_visited,
        "Hash128 and ExactBytes must agree when enable_unhashed=true"
    );
    assert_eq!(
        hash128_off.stats.states_visited, exact_off.stats.states_visited,
        "Hash128 and ExactBytes must agree when enable_unhashed=false"
    );
    assert!(
        hash128_on.stats.states_visited < hash128_off.stats.states_visited,
        "unhashed field slicing must collapse N counter states (on={}, off={})",
        hash128_on.stats.states_visited,
        hash128_off.stats.states_visited
    );
    assert_eq!(
        exact_off.stats.states_visited - exact_on.stats.states_visited,
        14,
        "expected 7 collapsed post-choose states + 7 collapsed quiescent states"
    );

    // 3. Negative soundness check: if a READ field is falsely marked `unhashed`, verifier MUST fail!
    let read_src = r#"
        machine Main {
            var liveField: int;
            start state S {
                entry {
                    liveField = 1;
                    assert liveField == 1;
                }
            }
        }
    "#;
    let (_r_core, r_code) = compile_src(read_src);
    let mut tampered = (*r_code).clone();
    tampered.unhashed[0][0] = true;
    let err = verify_unhashed_projection(&tampered)
        .expect_err("tampered unhashed mask on a read field MUST be rejected");
    assert!(
        err.iter()
            .any(|msg| msg.contains("liveField") && msg.contains("LoadField")),
        "expected LoadField diagnostic mentioning liveField, got: {err:?}"
    );
}

// ---------------------------------------------------------------------------
// 5. Deep Soundness Stress Tests (C3 Ignoring Problem, Deep Race, `on null` Race)
// ---------------------------------------------------------------------------

#[test]
fn cyclic_local_actor_does_not_mask_concurrent_bug() {
    // Classic Peled C3 ignoring-problem stress test:
    // `Spinner` loops infinitely (`eSpin -> eSpin`); `Buggy` fails `assert false`.
    // Every reduction MUST still discover `Buggy`'s assertion failure!
    let src = r#"
        event eSpin;

        machine Spinner {
            start state Loop {
                entry { send this, eSpin; }
                on eSpin do { send this, eSpin; }
            }
        }

        machine Buggy {
            start state Fail {
                entry { assert false, "must not be ignored behind Spinner cycle"; }
            }
        }

        machine Main {
            start state Init {
                entry {
                    new Spinner();
                    new Buggy();
                }
            }
        }
    "#;
    let (core, code) = compile_src(src);
    let reg = Arc::new(ForeignRegistry::new());
    let cfg = oracle_config();

    let mut dpor_red = ActorDporReduction::new(Arc::clone(&code));
    let dpor_out = ExplicitEngine::run_with_reduction(
        &core,
        Arc::clone(&code),
        0,
        Arc::clone(&reg),
        &cfg,
        &mut dpor_red,
    );
    assert!(!dpor_out.check.report.ok);
    assert_eq!(bug_cat(&dpor_out), Some(BugCategory::AssertionFailure));

    let ss_out = run_source_set_dpor(&core, Arc::clone(&code), 0, Arc::clone(&reg), &cfg);
    assert!(!ss_out.check.report.ok);
    assert_eq!(bug_cat(&ss_out), Some(BugCategory::AssertionFailure));
}

#[test]
fn deep_dynamic_dpor_backtracks_across_independent_prefix_to_catch_fifo_race() {
    // Sender1 and Sender2 each execute 2 independent local steps before racing on Receiver's FIFO queue.
    // Bug only fires when Sender2's `eSecond` arrives BEFORE Sender1's `eFirst`.
    let src = r#"
        event eLocal1;
        event eLocal2;
        event eFirst;
        event eSecond;

        machine Receiver {
            var gotFirst: bool;
            start state Wait {
                on eFirst do { gotFirst = true; }
                on eSecond do {
                    assert gotFirst, "deep FIFO race: eSecond preceded eFirst";
                }
            }
        }

        machine Sender1 {
            var target: Receiver;
            start state S {
                entry (r: Receiver) {
                    target = r;
                    send this, eLocal1;
                }
                on eLocal1 do { send this, eLocal2; }
                on eLocal2 do { send target, eFirst; }
            }
        }

        machine Sender2 {
            var target: Receiver;
            start state S {
                entry (r: Receiver) {
                    target = r;
                    send this, eLocal1;
                }
                on eLocal1 do { send this, eLocal2; }
                on eLocal2 do { send target, eSecond; }
            }
        }

        machine Main {
            start state Init {
                entry {
                    var r: Receiver;
                    r = new Receiver();
                    new Sender1(r);
                    new Sender2(r);
                }
            }
        }
    "#;

    let (core, code) = compile_src(src);
    let reg = Arc::new(ForeignRegistry::new());
    let cfg = oracle_config();

    let mut no_red = NoReduction;
    let baseline = ExplicitEngine::run_with_reduction(
        &core,
        Arc::clone(&code),
        0,
        Arc::clone(&reg),
        &cfg,
        &mut no_red,
    );
    assert!(!baseline.check.report.ok);
    assert_eq!(bug_cat(&baseline), Some(BugCategory::AssertionFailure));

    let ss_out = run_source_set_dpor(&core, Arc::clone(&code), 0, Arc::clone(&reg), &cfg);
    assert!(!ss_out.check.report.ok);
    assert_eq!(bug_cat(&ss_out), Some(BugCategory::AssertionFailure));
    assert!(
        ss_out.stats.dpor_pruned_actions > 0,
        "source-set DPOR should prune redundant local interleavings while catching the deep race"
    );
}

#[test]
fn on_null_vs_send_race_is_preserved_by_all_reductions() {
    // Receiver has `on null` that sets `timedOut = true` and moves to `TimedOut`,
    // where arriving `eMsg` triggers `assert false`.
    let src = r#"
        event eMsg;

        machine NullReceiver {
            start state Ready {
                on eMsg do {}
                on null goto TimedOut;
            }
            state TimedOut {
                on eMsg do {
                    assert false, "eMsg arrived after on-null timeout!";
                }
            }
        }

        machine Sender {
            start state S {
                entry (r: NullReceiver) {
                    send r, eMsg;
                }
            }
        }

        machine Main {
            start state Init {
                entry {
                    var r: NullReceiver;
                    r = new NullReceiver();
                    new Sender(r);
                }
            }
        }
    "#;

    let (core, code) = compile_src(src);
    let reg = Arc::new(ForeignRegistry::new());
    let cfg = oracle_config();

    let mut no_red = NoReduction;
    let baseline = ExplicitEngine::run_with_reduction(
        &core,
        Arc::clone(&code),
        0,
        Arc::clone(&reg),
        &cfg,
        &mut no_red,
    );
    assert!(!baseline.check.report.ok);
    assert_eq!(bug_cat(&baseline), Some(BugCategory::AssertionFailure));

    let mut dpor_red = ActorDporReduction::new(Arc::clone(&code));
    let dpor_out = ExplicitEngine::run_with_reduction(
        &core,
        Arc::clone(&code),
        0,
        Arc::clone(&reg),
        &cfg,
        &mut dpor_red,
    );
    assert!(!dpor_out.check.report.ok);
    assert_eq!(bug_cat(&dpor_out), Some(BugCategory::AssertionFailure));

    let ss_out = run_source_set_dpor(&core, Arc::clone(&code), 0, Arc::clone(&reg), &cfg);
    assert!(!ss_out.check.report.ok);
    assert_eq!(bug_cat(&ss_out), Some(BugCategory::AssertionFailure));
}

#[test]
fn dpor_and_symmetry_for_plan_catch_bugs_in_plan_1_when_plan_0_is_isolated() {
    // Regression test for P0-1:
    // - Plan 0 (`tcIsolated`): isolated acyclic non-main workers + dead `choose(3)` (so analyzing
    //   plan 0 would mark all non-main actors isolated and mark `choose(3)` dead/collapsible!).
    // - Plan 1 (`tcBuggy`): live race between two senders targeting a shared Receiver AND a live
    //   `choose(3)` where only `choice == 3` triggers an assertion failure!
    // Using `ActorDporReduction::for_plan(code, 1)` and `ChooseSymmetryReduction::for_plan(code, 1)`
    // MUST analyze plan 1 and catch the live bugs!
    let src = r#"
        event eA;
        event eB;
        event eLocal;

        machine SafeWorker {
            start state S {
                entry {
                    var ignored: int;
                    ignored = choose(3);
                    send this, eLocal;
                }
                on eLocal do {}
            }
        }

        machine SafeMain {
            start state Init {
                entry {
                    new SafeWorker();
                    new SafeWorker();
                }
            }
        }

        machine Target {
            var saw_b: bool;
            start state S {
                on eA do {
                    assert !saw_b, "race bug: eB arrived before eA!";
                }
                on eB do {
                    saw_b = true;
                }
            }
        }

        machine SenderA {
            start state S {
                entry (t: Target) {
                    send t, eA;
                }
            }
        }

        machine SenderB {
            start state S {
                entry (t: Target) {
                    var x: int;
                    x = choose(3);
                    if (x == 3) {
                        send t, eB;
                    }
                }
            }
        }

        machine BuggyMain {
            start state Init {
                entry {
                    var t: Target;
                    t = new Target();
                    new SenderA(t);
                    new SenderB(t);
                }
            }
        }

        test tcIsolated [main=SafeMain]: { SafeMain, SafeWorker };
        test tcBuggy [main=BuggyMain]: { BuggyMain, Target, SenderA, SenderB };
    "#;

    let (core, code) = compile_src(src);
    assert_eq!(code.plans.len(), 2, "expected 2 test plans");
    let plan_buggy = code
        .plans
        .iter()
        .position(|p| p.name.as_str() == "tcBuggy")
        .expect("tcBuggy plan");
    assert_eq!(plan_buggy, 1);

    let reg = Arc::new(ForeignRegistry::new());
    let cfg = oracle_config();

    // 1. ActorDporReduction::for_plan(_, 1) catches the race bug in plan 1!
    let mut dpor_p1 = ActorDporReduction::for_plan(Arc::clone(&code), plan_buggy)
        .with_queue_bound(cfg.max_queue_size.is_some());
    let dpor_out = ExplicitEngine::run_with_reduction(
        &core,
        Arc::clone(&code),
        plan_buggy,
        Arc::clone(&reg),
        &cfg,
        &mut dpor_p1,
    );
    assert!(
        !dpor_out.check.report.ok,
        "ActorDporReduction::for_plan(_, 1) MUST catch the bug in plan 1"
    );
    assert_eq!(bug_cat(&dpor_out), Some(BugCategory::AssertionFailure));

    // 2. ChooseSymmetryReduction::for_plan(_, 1) catches the live choose(3) bug in plan 1!
    let mut sym_p1 = ChooseSymmetryReduction::for_plan(Arc::clone(&code), plan_buggy);
    let sym_out = ExplicitEngine::run_with_reduction(
        &core,
        Arc::clone(&code),
        plan_buggy,
        Arc::clone(&reg),
        &cfg,
        &mut sym_p1,
    );
    assert!(
        !sym_out.check.report.ok,
        "ChooseSymmetryReduction::for_plan(_, 1) MUST catch the live choose bug in plan 1"
    );
    assert_eq!(bug_cat(&sym_out), Some(BugCategory::AssertionFailure));

    // 3. CompositeReduction of both for plan 1 also catches the bug!
    let mut comp_p1 = CompositeReduction::new(
        ActorDporReduction::for_plan(Arc::clone(&code), plan_buggy)
            .with_queue_bound(cfg.max_queue_size.is_some()),
        ChooseSymmetryReduction::for_plan(Arc::clone(&code), plan_buggy),
    );
    let comp_out = ExplicitEngine::run_with_reduction(
        &core,
        Arc::clone(&code),
        plan_buggy,
        Arc::clone(&reg),
        &cfg,
        &mut comp_p1,
    );
    assert!(
        !comp_out.check.report.ok,
        "CompositeReduction for plan 1 MUST catch the bug"
    );
    assert_eq!(bug_cat(&comp_out), Some(BugCategory::AssertionFailure));
}

// ============================================================================
// DF-3 Formal Soundness Regression Tests (C-4, C-5, C-6, C-9, H-2)
// ============================================================================

#[test]
fn c4_source_set_dpor_assume_false_wakes_all_ancestors() {
    // Exact FA-3 C-4 counterexample:
    // - Monitor M tracks `a_ran`: `on eA` sets `a_ran = true`; `on eC` runs `assume !a_ran; assert false;`.
    // - Machine A announces `eA`; Machine C announces `eC`.
    // When DPOR explores `A` first, `C`'s step returns `assume false` (pruned). Previously, DPOR
    // only woke the top stack frame (where `A` had already run), NEVER waking the ancestor frame
    // where `C` could run BEFORE `A`! With C-4 fixed, `assume false` wakes ALL ancestor frames
    // `0..=depth` and marks `subtree_summary.opaque = true`, so `C` runs before `A` and catches the bug!
    let src = r#"
        event eA;
        event eC;

        spec M observes eA, eC {
            var a_ran: bool;
            start state S {
                entry {
                    a_ran = false;
                }
                on eA do {
                    a_ran = true;
                }
                on eC do {
                    assume !a_ran;
                    assert false, "c4 assume_false bug";
                }
            }
        }

        machine A {
            start state S {
                entry {
                    announce eA;
                }
            }
        }

        machine C {
            start state S {
                entry {
                    announce eC;
                }
            }
        }

        machine Main {
            start state S {
                entry {
                    new A();
                    new C();
                }
            }
        }

        test tc [main=Main]:
            assert M in union { Main }, { A }, { C };
    "#;

    let (core, code) = compile_src(src);
    let reg = Arc::new(ForeignRegistry::new());
    let out = run_source_set_dpor(&core, Arc::clone(&code), 0, reg, &oracle_config());
    assert!(
        !out.check.report.ok,
        "C-4: run_source_set_dpor MUST wake all ancestors on `assume false` and catch assert false"
    );
    let bug = out.check.report.bug.as_ref().expect("expected c4 bug");
    assert_eq!(bug.category, BugCategory::AssertionFailure);
    assert!(
        bug.message.contains("c4 assume_false bug"),
        "unexpected bug message: {}",
        bug.message
    );
}

#[test]
fn c5_actor_dpor_peled_c3_rejects_state_cycles_exit_cycles_and_recursive_nondet() {
    // Variant 1: Exact FA-3 C-5 12-line counterexample:
    // Worker toggles S0 <-> S1 using `$` (NO self-send at all!). Main spawns Worker and on `$`
    // hits `assert false`! Because Worker has a state-transition cycle with `$`, Peled C3 MUST
    // reject Worker from `all_non_main_isolated` so Main is NOT postponed forever!
    let src_state_cycle = r#"
        machine Worker {
            start state S0 {
                entry {
                    if ($) {
                        goto S1;
                    }
                }
            }
            state S1 {
                entry {
                    if ($) {
                        goto S0;
                    }
                }
            }
        }

        machine Main {
            start state Boot {
                entry {
                    new Worker();
                    if ($) {
                        assert false, "c5 state cycle main bug";
                    }
                }
            }
        }
    "#;

    // Variant 2: Recursive function cycle containing `$` (NO while loop, NO self-send!).
    let src_recursive_nondet = r#"
        machine Worker {
            fun spin(): int {
                if ($) {
                    return spin();
                }
                return 0;
            }
            start state S0 {
                entry {
                    spin();
                }
            }
        }

        machine Main {
            start state Boot {
                entry {
                    new Worker();
                    if ($) {
                        assert false, "c5 recursive nondet main bug";
                    }
                }
            }
        }
    "#;

    // Variant 3: `exit` handler containing a cycle-forming `goto` (via self-send event dispatch).
    let src_exit_cycle = r#"
        event eTick;
        machine Worker {
            start state S0 {
                entry {
                    send this, eTick;
                }
                on eTick goto S1;
                exit {
                    send this, eTick;
                }
            }
            state S1 {
                on eTick goto S0;
            }
        }

        machine Main {
            start state Boot {
                entry {
                    new Worker();
                    if ($) {
                        assert false, "c5 exit cycle main bug";
                    }
                }
            }
        }
    "#;

    let reg = Arc::new(ForeignRegistry::new());
    let cfg = ExplicitConfig {
        mode: ExplicitMode::Dfs,
        max_states: 10_000,
        max_depth: 20,
        check_liveness: false,
        shrink_bug_trace: false,
        ..ExplicitConfig::default()
    };

    for (label, src, expected_msg) in [
        ("state-cycle", src_state_cycle, "c5 state cycle main bug"),
        (
            "recursive-nondet",
            src_recursive_nondet,
            "c5 recursive nondet main bug",
        ),
        ("exit-cycle", src_exit_cycle, "c5 exit cycle main bug"),
    ] {
        let (core, code) = compile_src(src);
        let mut dpor = ActorDporReduction::for_plan(Arc::clone(&code), 0);
        let out = ExplicitEngine::run_with_reduction(
            &core,
            Arc::clone(&code),
            0,
            Arc::clone(&reg),
            &cfg,
            &mut dpor,
        );
        assert!(
            !out.check.report.ok,
            "C-5 ({label}): ActorDporReduction MUST NOT starve Main behind a cyclic local Worker"
        );
        let bug = out.check.report.bug.as_ref().expect("expected bug");
        assert!(
            bug.message.contains(expected_msg),
            "C-5 ({label}): expected '{expected_msg}', got '{}'",
            bug.message
        );
    }
}

#[test]
fn c6_multi_interface_binding_discovers_second_bound_machine_in_dpor_and_symmetry() {
    // Same machine `Wrapper` is bound under TWO distinct interfaces (`IWrapSafe` and `IWrapBuggy`)
    // whose `link_map` binds `ILeaf` to TWO DIFFERENT leaf machines:
    // - `IWrapSafe`  -> `Wrapper` -> `ILeafSafe`  -> `SafeLeaf`  (isolated, dead choose)
    // - `IWrapBuggy` -> `Wrapper` -> `ILeafBuggy` -> `BuggyLeaf` (live choose(3) bug + shared race!)
    // Reachable machine discovery MUST key visited on `(tmid, bound_iface)` — NOT `tmid` alone —
    // so BOTH `ActorDporReduction::for_plan` and `ChooseSymmetryReduction::for_plan` discover
    // `BuggyLeaf`!
    let src = r#"
        event eA;
        event eB;

        interface ILeaf();
        interface ILeafSafe();
        interface ILeafBuggy();
        interface IWrapSafe();
        interface IWrapBuggy();

        machine Wrapper {
            start state S {
                entry {
                    new ILeaf();
                }
            }
        }

        machine SafeLeaf {
            start state S {
                entry {
                    var ignored: int;
                    ignored = choose(3);
                }
            }
        }

        machine BuggyLeaf {
            start state S {
                entry {
                    var x: int;
                    x = choose(3);
                    if (x == 3) {
                        assert false, "c6 second binding bug";
                    }
                }
            }
        }

        machine Main {
            start state Boot {
                entry {
                    new IWrapSafe();
                    new IWrapBuggy();
                }
            }
        }

        module MSafe = rename Wrapper to IWrapSafe in (
            rename ILeaf to ILeafSafe in (
                union { Wrapper }, { SafeLeaf -> ILeaf }
            )
        );
        module MBuggy = rename Wrapper to IWrapBuggy in (
            rename ILeaf to ILeafBuggy in (
                union { Wrapper }, { BuggyLeaf -> ILeaf }
            )
        );

        test tc [main=Main]:
            union { Main }, MSafe, MBuggy;
    "#;

    let (core, code) = compile_src(src);
    let reg = Arc::new(ForeignRegistry::new());
    let cfg = oracle_config();

    let mut sym = ChooseSymmetryReduction::for_plan(Arc::clone(&code), 0);
    let sym_out = ExplicitEngine::run_with_reduction(
        &core,
        Arc::clone(&code),
        0,
        Arc::clone(&reg),
        &cfg,
        &mut sym,
    );
    assert!(
        !sym_out.check.report.ok,
        "C-6: ChooseSymmetryReduction::for_plan MUST discover BuggyLeaf via second (Wrapper, IWrapBuggy) binding"
    );
    assert!(
        sym_out
            .check
            .report
            .bug
            .as_ref()
            .unwrap()
            .message
            .contains("c6 second binding bug")
    );

    let mut dpor = ActorDporReduction::for_plan(Arc::clone(&code), 0);
    let dpor_out = ExplicitEngine::run_with_reduction(
        &core,
        Arc::clone(&code),
        0,
        Arc::clone(&reg),
        &cfg,
        &mut dpor,
    );
    assert!(
        !dpor_out.check.report.ok,
        "C-6: ActorDporReduction::for_plan MUST discover BuggyLeaf via second (Wrapper, IWrapBuggy) binding"
    );
    assert!(
        dpor_out
            .check
            .report
            .bug
            .as_ref()
            .unwrap()
            .message
            .contains("c6 second binding bug")
    );
}

#[test]
fn c9_choose_symmetry_with_symmetric_bound_never_collapses_fair_choose() {
    // Even with `.with_symmetric_bound(2)`, a fair choice `$$` MUST NEVER be collapsed!
    let src = r#"
        event eDone;
        event eStep;

        spec M observes eDone {
            start hot state Wait {
                on eDone goto Done;
            }
            cold state Done {}
        }

        machine Main {
            start state S {
                entry {
                    send this, eStep;
                }
                on eStep do {
                    if ($$) {
                        send this, eStep;
                    } else {
                        announce eDone;
                    }
                }
            }
        }

        test tc [main=Main]:
            assert M in { Main };
    "#;

    let (core, code) = compile_src(src);
    let reg = Arc::new(ForeignRegistry::new());
    let mut sym = ChooseSymmetryReduction::for_plan(Arc::clone(&code), 0).with_symmetric_bound(2);
    let out = ExplicitEngine::run_with_reduction(
        &core,
        Arc::clone(&code),
        0,
        Arc::clone(&reg),
        &ExplicitConfig {
            mode: ExplicitMode::Dfs,
            check_liveness: true,
            max_states: 10_000,
            max_depth: 50,
            ..ExplicitConfig::default()
        },
        &mut sym,
    );
    assert_eq!(
        out.stats.symmetry_pruned_actions, 0,
        "C-9: with_symmetric_bound(2) MUST NOT collapse fair `$$` choice!"
    );
    assert!(
        out.check.report.ok,
        "C-9: fair `$$` always eventually takes `announce eDone` -> Cold, must PASS, got: {:?}",
        out.check.report.bug
    );
}

#[test]
fn h2_dpor_self_loop_sleep_and_merged_summary_races_and_bfs_no_stack_leak() {
    // 1. Self-loop + concurrent actor: self-looping actor A carries a sleep set from B;
    //    `anc <= my_depth` prevents caching a frame that hit a sleeping self-cycle.
    let src_self_loop = r#"
        event ePing;
        event eBoom;

        machine Server {
            var armed: bool;
            start state S {
                entry { armed = false; }
                on ePing do { armed = !armed; }
                on eBoom do {
                    if (armed) {
                        assert false, "h2 self loop race bug";
                    }
                }
            }
        }

        machine Toggle {
            var s: Server;
            start state S {
                entry (srv: Server) {
                    s = srv;
                    send s, ePing;
                    send s, ePing;
                }
            }
        }

        machine Trigger {
            start state S {
                entry (srv: Server) {
                    send srv, eBoom;
                }
            }
        }

        machine Main {
            start state Boot {
                entry {
                    var s: Server;
                    s = new Server();
                    new Toggle(s);
                    new Trigger(s);
                }
            }
        }
    "#;
    let (core1, code1) = compile_src(src_self_loop);
    let reg = Arc::new(ForeignRegistry::new());
    let out1 = run_source_set_dpor(
        &core1,
        Arc::clone(&code1),
        0,
        Arc::clone(&reg),
        &oracle_config(),
    );
    assert!(
        !out1.check.report.ok,
        "H-2: source-set DPOR must catch interleaved race between two pings and boom"
    );
    assert!(
        out1.check
            .report
            .bug
            .as_ref()
            .unwrap()
            .message
            .contains("h2 self loop race bug")
    );

    // 2. Merged summary race where step B sends to C (does NOT strictly create C!), and C races
    //    with A on Server: removing `sends` from `step_strictly_causes_actor` and removing
    //    cross-summary `eff_hb` masking guarantees DPOR explores the racing order!
    let src_summary_race = r#"
        event eFirst;
        event eSecond;
        event eWake;

        machine Server {
            var first_seen: bool;
            start state S {
                entry { first_seen = false; }
                on eFirst do { first_seen = true; }
                on eSecond do {
                    if (!first_seen) {
                        assert false, "h2 summary race bug";
                    }
                }
            }
        }

        machine ActorA {
            start state S {
                entry (srv: Server) {
                    send srv, eFirst;
                }
            }
        }

        machine ActorC {
            var srv: Server;
            start state S {
                entry (s: Server) {
                    srv = s;
                }
                on eWake do {
                    send srv, eSecond;
                }
            }
        }

        machine ActorB {
            start state S {
                entry (c: ActorC) {
                    send c, eWake;
                }
            }
        }

        machine Main {
            start state Boot {
                entry {
                    var s: Server;
                    var c: ActorC;
                    s = new Server();
                    c = new ActorC(s);
                    new ActorA(s);
                    new ActorB(c);
                }
            }
        }
    "#;
    let (core2, code2) = compile_src(src_summary_race);
    let out2 = run_source_set_dpor(
        &core2,
        Arc::clone(&code2),
        0,
        Arc::clone(&reg),
        &oracle_config(),
    );
    assert!(
        !out2.check.report.ok,
        "H-2: source-set DPOR must catch summary race when B wakes C to race with A"
    );
    assert!(
        out2.check
            .report
            .bug
            .as_ref()
            .unwrap()
            .message
            .contains("h2 summary race bug")
    );

    // 3. ActorDporReduction used in BFS mode must balance on_backtrack cleanly without stack leak.
    let mut dpor_bfs = ActorDporReduction::for_plan(Arc::clone(&code2), 0);
    let out_bfs = ExplicitEngine::run_with_reduction(
        &core2,
        Arc::clone(&code2),
        0,
        Arc::clone(&reg),
        &ExplicitConfig {
            mode: ExplicitMode::Bfs,
            check_liveness: false,
            shrink_bug_trace: false,
            ..ExplicitConfig::default()
        },
        &mut dpor_bfs,
    );
    assert!(
        !out_bfs.check.report.ok,
        "H-2: ActorDporReduction in BFS mode must catch the bug cleanly"
    );
}
