//! Comprehensive tests & CI Reduction Soundness Oracle for:
//! - Opt-in Scalarset Machine-ID Symmetry Reduction (`p-checker::explicit::scalarset`)
//! - The search with `perSender` buffers and bags

use std::sync::Arc;

use p_checker::explicit::engine::ExplicitEngine;
use p_checker::explicit::scalarset::{IneligibilityReason, ScalarsetConfig, ScalarsetSymmetry};
use p_checker::{
    BufferKind, BugCategory, ExplicitConfig, ExplicitMode, InfiniteRunCheck, StateKeyMode,
};
use p_ir::{CoreProgram, LowerOptions};
use p_span::SourceMap;
use p_vm::ForeignRegistry;
use p_vm::code::Code;
use p_vm::compile::compile_program;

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

fn bug_cat(outcome: &p_checker::ExplicitOutcome) -> Option<BugCategory> {
    outcome.check.report.bug.as_ref().map(|b| b.category)
}

fn base_cfg() -> ExplicitConfig {
    ExplicitConfig {
        mode: ExplicitMode::Dfs,
        state_key_mode: StateKeyMode::Hash128,
        max_states: 100_000,
        max_depth: 200,
        check_liveness: false,
        shrink_bug_trace: false,
        ..ExplicitConfig::default()
    }
}

// ---------------------------------------------------------------------------
// 1. Exponential State-Space Collapse on Symmetric Multi-Worker Pools (N=3, N=4)
// ---------------------------------------------------------------------------

fn symmetric_worker_pool_src(num_workers: usize) -> String {
    let mut spawns = String::new();
    for _ in 0..num_workers {
        spawns.push_str("new Worker(c);\n");
    }
    format!(
        r#"
        event eWork: Worker;
        event eAck;
        event eDone: Worker;

        machine Coordinator {{
            var acked: int;
            var completed: int;

            start state Running {{
                on eWork do (w: Worker) {{
                    acked = acked + 1;
                    send w, eAck;
                }}
                on eDone do (w: Worker) {{
                    completed = completed + 1;
                    assert completed <= {num_workers}, "too many completions";
                }}
            }}
        }}

        machine Worker {{
            var coord: Coordinator;

            start state Init {{
                entry (c: Coordinator) {{
                    coord = c;
                    send coord, eWork, this;
                    goto WaitingAck;
                }}
            }}

            state WaitingAck {{
                on eAck do {{
                    send coord, eDone, this;
                    goto Finished;
                }}
            }}

            state Finished {{}}
        }}

        machine Main {{
            start state Boot {{
                entry {{
                    var c: Coordinator;
                    c = new Coordinator();
                    {spawns}
                }}
            }}
        }}
        "#
    )
}

#[test]
fn scalarset_exponential_collapse_on_3_and_4_identical_workers() {
    let reg = Arc::new(ForeignRegistry::new());

    // N = 3 workers (Hash128 + ExactBytes)
    let (core3, code3) = compile_src(&symmetric_worker_pool_src(3));

    let base_out_3 = ExplicitEngine::run(
        &core3,
        Arc::clone(&code3),
        0,
        Arc::clone(&reg),
        &ExplicitConfig {
            enable_scalarset: false,
            ..base_cfg()
        },
    );
    let sym_out_3 = ExplicitEngine::run(
        &core3,
        Arc::clone(&code3),
        0,
        Arc::clone(&reg),
        &ExplicitConfig {
            enable_scalarset: true,
            ..base_cfg()
        },
    );
    let sym_exact_3 = ExplicitEngine::run(
        &core3,
        Arc::clone(&code3),
        0,
        Arc::clone(&reg),
        &ExplicitConfig {
            enable_scalarset: true,
            state_key_mode: StateKeyMode::ExactBytes,
            ..base_cfg()
        },
    );

    assert!(base_out_3.check.report.ok);
    assert!(sym_out_3.check.report.ok);
    assert!(sym_exact_3.check.report.ok);
    assert!(base_out_3.stats.exhaustive_completed);
    assert!(sym_out_3.stats.exhaustive_completed);
    assert!(sym_exact_3.stats.exhaustive_completed);
    assert_eq!(
        sym_out_3.stats.states_visited, sym_exact_3.stats.states_visited,
        "Hash128 and ExactBytes scalarset state counts must match exactly"
    );

    let ratio_3 = base_out_3.stats.states_visited as f64 / sym_out_3.stats.states_visited as f64;
    eprintln!(
        "[Scalarset N=3] baseline={} states, scalarset={} states ({ratio_3:.2}x reduction, pruned={})",
        base_out_3.stats.states_visited,
        sym_out_3.stats.states_visited,
        sym_out_3.stats.symmetry_pruned_actions
    );
    assert!(
        ratio_3 >= 3.0,
        "expected >= 3.0x reduction for 3 workers, got {ratio_3:.2}x ({} -> {})",
        base_out_3.stats.states_visited,
        sym_out_3.stats.states_visited
    );

    // N = 4 workers (BFS mode as well!)
    let (core4, code4) = compile_src(&symmetric_worker_pool_src(4));
    let base_out_4 = ExplicitEngine::run(
        &core4,
        Arc::clone(&code4),
        0,
        Arc::clone(&reg),
        &ExplicitConfig {
            mode: ExplicitMode::Bfs,
            enable_scalarset: false,
            ..base_cfg()
        },
    );
    let sym_out_4 = ExplicitEngine::run(
        &core4,
        Arc::clone(&code4),
        0,
        Arc::clone(&reg),
        &ExplicitConfig {
            mode: ExplicitMode::Bfs,
            enable_scalarset: true,
            ..base_cfg()
        },
    );

    assert!(base_out_4.check.report.ok);
    assert!(sym_out_4.check.report.ok);
    assert!(base_out_4.stats.exhaustive_completed);
    assert!(sym_out_4.stats.exhaustive_completed);

    let ratio_4 = base_out_4.stats.states_visited as f64 / sym_out_4.stats.states_visited as f64;
    eprintln!(
        "[Scalarset N=4 BFS] baseline={} states, scalarset={} states ({ratio_4:.2}x reduction, pruned={})",
        base_out_4.stats.states_visited,
        sym_out_4.stats.states_visited,
        sym_out_4.stats.symmetry_pruned_actions
    );
    assert!(
        ratio_4 >= 6.0,
        "expected >= 6.0x reduction for 4 workers, got {ratio_4:.2}x ({} -> {})",
        base_out_4.stats.states_visited,
        sym_out_4.stats.states_visited
    );
}

// ---------------------------------------------------------------------------
// 2. CI Reduction Soundness Oracle: Exact Verdict Agreement (Zero Missed Bugs!)
// ---------------------------------------------------------------------------

struct SoundnessCase {
    name: &'static str,
    expect_ok: bool,
    expect_bug: Option<BugCategory>,
    src: &'static str,
}

fn soundness_cases() -> Vec<SoundnessCase> {
    vec![
        // Buggy Case 1: 3-worker race condition on a shared lock without proper release check
        SoundnessCase {
            name: "three_worker_race_collision_bug",
            expect_ok: false,
            expect_bug: Some(BugCategory::AssertionFailure),
            src: r#"
                event eAcquire: Worker;
                event eRelease: Worker;
                event eGrant;

                machine LockServer {
                    var active: int;

                    start state Ready {
                        on eAcquire do (w: Worker) {
                            active = active + 1;
                            // Bug: grants even when already held -> two workers enter critical section!
                            assert active <= 1, "mutual exclusion violated by concurrent workers!";
                            send w, eGrant;
                        }
                        on eRelease do (w: Worker) {
                            active = active - 1;
                        }
                    }
                }

                machine Worker {
                    var srv: LockServer;

                    start state Idle {
                        entry (s: LockServer) {
                            srv = s;
                            send srv, eAcquire, this;
                            goto Waiting;
                        }
                    }

                    state Waiting {
                        on eGrant do {
                            send srv, eRelease, this;
                            goto Done;
                        }
                    }

                    state Done {}
                }

                machine Main {
                    start state Boot {
                        entry {
                            var s: LockServer;
                            s = new LockServer();
                            new Worker(s);
                            new Worker(s);
                            new Worker(s);
                        }
                    }
                }
            "#,
        },
        // Buggy Case 2: Spec monitor violation triggered by worker ordering
        SoundnessCase {
            name: "monitor_spec_violation_symmetric_workers",
            expect_ok: false,
            expect_bug: Some(BugCategory::AssertionFailure),
            src: r#"
                event eStart;
                event eFinish;
                event eDoneStep;

                spec BoundedActive observes eStart, eFinish {
                    var running: int;
                    start state Watch {
                        on eStart do {
                            running = running + 1;
                            assert running <= 2, "more than 2 workers active simultaneously!";
                        }
                        on eFinish do {
                            running = running - 1;
                        }
                    }
                }

                machine Worker {
                    start state Run {
                        entry {
                            announce eStart;
                            send this, eDoneStep;
                        }
                        on eDoneStep goto Finish;
                    }
                    state Finish {
                        entry {
                            announce eFinish;
                        }
                    }
                }

                machine Main {
                    start state Boot {
                        entry {
                            new Worker();
                            new Worker();
                            new Worker();
                        }
                    }
                }
            "#,
        },
        // Buggy Case 3: Symmetric deadlock where 3 workers wait in receive for an event never sent
        SoundnessCase {
            name: "symmetric_worker_deadlock_bug",
            expect_ok: false,
            expect_bug: Some(BugCategory::Deadlock),
            src: r#"
                event eWake;
                event ePing;

                machine Worker {
                    start state S {
                        entry {
                            receive {
                                case eWake: {}
                            }
                        }
                    }
                }

                machine Main {
                    start state Boot {
                        entry {
                            var w1: Worker;
                            var w2: Worker;
                            var w3: Worker;
                            w1 = new Worker();
                            w2 = new Worker();
                            w3 = new Worker();
                            // Only wake 2 of 3 -> 1 worker stays deadlocked in receive!
                            send w1, eWake;
                            send w2, eWake;
                        }
                    }
                }
            "#,
        },
        // Buggy Case 4: Asymmetric initial payloads — ONLY Worker(2) triggers the bug!
        SoundnessCase {
            name: "asymmetric_payload_worker2_bug",
            expect_ok: false,
            expect_bug: Some(BugCategory::AssertionFailure),
            src: r#"
                event eCheck: int;

                machine Checker {
                    start state S {
                        on eCheck do (id: int) {
                            assert id != 2, "only Worker(2) triggers this failure!";
                        }
                    }
                }

                machine Worker {
                    var my_id: int;
                    start state S {
                        entry (cfg: (Checker, int)) {
                            my_id = cfg.1;
                            send cfg.0, eCheck, my_id;
                        }
                    }
                }

                machine Main {
                    start state Boot {
                        entry {
                            var c: Checker;
                            c = new Checker();
                            new Worker((c, 1));
                            new Worker((c, 2));
                            new Worker((c, 3));
                        }
                    }
                }
            "#,
        },
        // Passing Case 5: Coupled symmetric 3-node directed ring (W1 -> W2 -> W3 -> W1)
        SoundnessCase {
            name: "symmetric_3_node_ring_pass",
            expect_ok: true,
            expect_bug: None,
            src: r#"
                event ePeer: Node;
                event eToken: int;

                machine Node {
                    var next: Node;
                    var seen: bool;

                    start state WaitPeer {
                        defer eToken;
                        on ePeer do (p: Node) {
                            next = p;
                            goto Active;
                        }
                    }

                    state Active {
                        on eToken do (hops: int) {
                            assert !seen, "node visited twice";
                            seen = true;
                            if (hops > 1) {
                                send next, eToken, hops - 1;
                            }
                        }
                    }
                }

                machine Main {
                    start state Boot {
                        entry {
                            var n1: Node;
                            var n2: Node;
                            var n3: Node;
                            n1 = new Node();
                            n2 = new Node();
                            n3 = new Node();
                            send n1, ePeer, n2;
                            send n2, ePeer, n3;
                            send n3, ePeer, n1;
                            send n1, eToken, 3;
                        }
                    }
                }
            "#,
        },
        // Passing Case 6: Multi-pool symmetric protocol (2 Clients + 2 Servers) with diagnostic format
        SoundnessCase {
            name: "multi_pool_clients_servers_pass",
            expect_ok: true,
            expect_bug: None,
            src: r#"
                event eReq: Client;
                event eResp;

                machine Server {
                    var served: int;
                    start state Ready {
                        on eReq do (c: Client) {
                            served = served + 1;
                            assert served <= 2, format("server {0} overloaded", this);
                            send c, eResp;
                        }
                    }
                }

                machine Client {
                    start state Send {
                        entry (s: Server) {
                            send s, eReq, this;
                            goto Wait;
                        }
                    }
                    state Wait {
                        on eResp goto Done;
                    }
                    state Done {}
                }

                machine Main {
                    start state Boot {
                        entry {
                            var s1: Server;
                            var s2: Server;
                            s1 = new Server();
                            s2 = new Server();
                            new Client(s1);
                            new Client(s2);
                        }
                    }
                }
            "#,
        },
    ]
}

#[test]
fn scalarset_soundness_oracle_agrees_with_baseline_on_all_protocols() {
    let reg = Arc::new(ForeignRegistry::new());

    for case in soundness_cases() {
        let (core, code) = compile_src(case.src);

        let baseline = ExplicitEngine::run(
            &core,
            Arc::clone(&code),
            0,
            Arc::clone(&reg),
            &ExplicitConfig {
                enable_scalarset: false,
                ..base_cfg()
            },
        );
        let scalarset = ExplicitEngine::run(
            &core,
            Arc::clone(&code),
            0,
            Arc::clone(&reg),
            &ExplicitConfig {
                enable_scalarset: true,
                ..base_cfg()
            },
        );
        let scalarset_exact = ExplicitEngine::run(
            &core,
            Arc::clone(&code),
            0,
            Arc::clone(&reg),
            &ExplicitConfig {
                enable_scalarset: true,
                state_key_mode: StateKeyMode::ExactBytes,
                ..base_cfg()
            },
        );

        assert_eq!(
            baseline.check.report.ok, case.expect_ok,
            "[{}] baseline ok mismatch",
            case.name
        );
        assert_eq!(
            bug_cat(&baseline),
            case.expect_bug,
            "[{}] baseline bug category mismatch",
            case.name
        );

        assert_eq!(
            scalarset.check.report.ok, baseline.check.report.ok,
            "[{}] scalarset Hash128 verdict diverged from baseline!",
            case.name
        );
        assert_eq!(
            bug_cat(&scalarset),
            bug_cat(&baseline),
            "[{}] scalarset Hash128 bug category diverged from baseline!",
            case.name
        );

        assert_eq!(
            scalarset_exact.check.report.ok, baseline.check.report.ok,
            "[{}] scalarset ExactBytes verdict diverged from baseline!",
            case.name
        );
        assert_eq!(
            bug_cat(&scalarset_exact),
            bug_cat(&baseline),
            "[{}] scalarset ExactBytes bug category diverged from baseline!",
            case.name
        );

        eprintln!(
            "[Oracle {:<40}] ok={} baseline_states={} scalarset_states={}",
            case.name,
            scalarset.check.report.ok,
            baseline.stats.states_visited,
            scalarset.stats.states_visited
        );
    }
}

// ---------------------------------------------------------------------------
// 3. Soundness Gate: Automatic Rejection of Symmetry-Breaking Operations
// ---------------------------------------------------------------------------

#[test]
fn scalarset_soundness_gate_rejects_format_escape_and_ordered_set_map_ops() {
    // 3a. `format("{0}", this)` escaping into a string comparison -> FormatEscape!
    let src_format = r#"
        machine Worker {
            var label: string;
            start state S {
                entry {
                    label = format("{0}", this);
                    if (label == "machine(2)") {
                        assert false, "broke symmetry via format!";
                    }
                }
            }
        }
        machine Main {
            start state Boot {
                entry {
                    new Worker();
                    new Worker();
                    new Worker();
                }
            }
        }
    "#;
    let (core_fmt, code_fmt) = compile_src(src_format);
    let sym_fmt = ScalarsetSymmetry::analyze(&code_fmt, 0, &ScalarsetConfig::default());
    let worker_rep = sym_fmt
        .pool_reports()
        .iter()
        .find(|r| r.machine_name == "Worker")
        .expect("Worker report");
    assert!(
        !worker_rep.eligible,
        "Worker with escaping format must be rejected"
    );
    assert_eq!(worker_rep.reason, Some(IneligibilityReason::FormatEscape));

    // And running ExplicitEngine with enable_scalarset: true MUST still catch the bug!
    let reg = Arc::new(ForeignRegistry::new());
    let out_fmt = ExplicitEngine::run(
        &core_fmt,
        Arc::clone(&code_fmt),
        0,
        Arc::clone(&reg),
        &ExplicitConfig {
            enable_scalarset: true,
            ..base_cfg()
        },
    );
    assert!(!out_fmt.check.report.ok);
    assert_eq!(bug_cat(&out_fmt), Some(BugCategory::AssertionFailure));

    // 3b. `foreach` / positional indexing into `set[Worker]` -> OrderedSetIndexing!
    let src_set_idx = r#"
        event ePing;
        machine Worker {
            start state S {
                on ePing do {}
            }
        }
        machine Main {
            var ws: set[Worker];
            start state Boot {
                entry {
                    var w1: Worker;
                    var w2: Worker;
                    var w: Worker;
                    w1 = new Worker();
                    w2 = new Worker();
                    ws += (w1);
                    ws += (w2);
                    foreach (w in ws) {
                        send w, ePing;
                    }
                }
            }
        }
    "#;
    let (_, code_set) = compile_src(src_set_idx);
    let sym_set = ScalarsetSymmetry::analyze(&code_set, 0, &ScalarsetConfig::default());
    let w_set = sym_set
        .pool_reports()
        .iter()
        .find(|r| r.machine_name == "Worker")
        .expect("Worker report");
    assert!(
        !w_set.eligible,
        "Worker indexed via set[Worker] must be rejected"
    );
    assert_eq!(w_set.reason, Some(IneligibilityReason::OrderedSetIndexing));

    // 3c. `keys(map[Worker, int])` -> OrderedMapKeyOrder!
    let src_map_keys = r#"
        machine Worker {
            start state S {}
        }
        machine Main {
            var m: map[Worker, int];
            start state Boot {
                entry {
                    var w1: Worker;
                    var ks: seq[Worker];
                    w1 = new Worker();
                    m[w1] = 1;
                    ks = keys(m);
                    assert sizeof(ks) == 1;
                }
            }
        }
    "#;
    let (_, code_map) = compile_src(src_map_keys);
    let sym_map = ScalarsetSymmetry::analyze(&code_map, 0, &ScalarsetConfig::default());
    let w_map = sym_map
        .pool_reports()
        .iter()
        .find(|r| r.machine_name == "Worker")
        .expect("Worker report");
    assert!(
        !w_map.eligible,
        "Worker extracted via keys(map[Worker, int]) must be rejected"
    );
    assert_eq!(w_map.reason, Some(IneligibilityReason::OrderedMapKeyOrder));

    // 3d. Diagnostic-only `assert ok, format("...", this)` -> STILL ELIGIBLE!
    let src_diag_fmt = r#"
        machine Worker {
            start state S {
                entry {
                    assert true, format("diagnostic for {0}", this);
                }
            }
        }
        machine Main {
            start state Boot {
                entry {
                    new Worker();
                    new Worker();
                }
            }
        }
    "#;
    let (_, code_diag) = compile_src(src_diag_fmt);
    let sym_diag = ScalarsetSymmetry::analyze(&code_diag, 0, &ScalarsetConfig::default());
    let w_diag = sym_diag
        .pool_reports()
        .iter()
        .find(|r| r.machine_name == "Worker")
        .expect("Worker report");
    assert!(
        w_diag.eligible,
        "diagnostic-only assert format should keep Worker eligible, got: {:?}",
        w_diag.reason
    );

    // 3e. Explicit allowlist restricts eligible pools.
    let sym_allow = ScalarsetSymmetry::analyze(
        &code_diag,
        0,
        &ScalarsetConfig {
            allowlist: Some(vec!["Worker".to_string()]),
            ..ScalarsetConfig::default()
        },
    );
    assert!(
        sym_allow
            .pool_reports()
            .iter()
            .find(|r| r.machine_name == "Worker")
            .unwrap()
            .eligible
    );
    assert_eq!(
        sym_allow
            .pool_reports()
            .iter()
            .find(|r| r.machine_name == "Main")
            .unwrap()
            .reason,
        Some(IneligibilityReason::NotInAllowlist)
    );
}

// ---------------------------------------------------------------------------
// 4. Buffers that are not queues
// ---------------------------------------------------------------------------

#[test]
fn the_search_supports_buffers_that_are_not_queues() {
    let reg = Arc::new(ForeignRegistry::new());

    // 4a. Single-sender reordering bug: passes with a queue, caught with a bag
    let reordering_src = r#"
        event eFirst;
        event eSecond;

        machine Receiver {
            var seen_first: bool;
            start state Wait {
                on eFirst do { seen_first = true; }
                on eSecond do {
                    assert seen_first, "reordered eSecond delivered before eFirst!";
                }
            }
        }

        machine Main {
            start state Boot {
                entry {
                    var r: Receiver;
                    r = new Receiver();
                    send r, eFirst;
                    send r, eSecond;
                }
            }
        }
    "#;
    let (core_reord, code_reord) = compile_src(reordering_src);

    let fifo_out = ExplicitEngine::run(
        &core_reord,
        Arc::clone(&code_reord),
        0,
        Arc::clone(&reg),
        &ExplicitConfig {
            default_buffer: BufferKind::Queue,
            ..base_cfg()
        },
    );
    assert!(
        fifo_out.check.report.ok,
        "a queue keeps the order of one sender"
    );

    // `--dpor` has no effect here, because its rules need queues.
    let bag_out = ExplicitEngine::run(
        &core_reord,
        Arc::clone(&code_reord),
        0,
        Arc::clone(&reg),
        &ExplicitConfig {
            mode: ExplicitMode::Bfs,
            default_buffer: BufferKind::Bag,
            enable_dpor: true,
            ..base_cfg()
        },
    );
    assert_eq!(bug_cat(&bag_out), Some(BugCategory::AssertionFailure));
    assert_eq!(bag_out.stats.dpor_pruned_actions, 0);
    assert!(bag_out.check.trace.is_some());

    // 4b. Order-independent protocol passes with every kind
    let comm_src = r#"
        event eA: int;
        event eB: int;

        machine Collector {
            var sum: int;
            var cnt: int;
            start state S {
                on eA do (x: int) {
                    sum = sum + x;
                    cnt = cnt + 1;
                    if (cnt == 2) { assert sum == 7; }
                }
                on eB do (x: int) {
                    sum = sum + x;
                    cnt = cnt + 1;
                    if (cnt == 2) { assert sum == 7; }
                }
            }
        }
        machine Main {
            start state Boot {
                entry {
                    var c: Collector;
                    c = new Collector();
                    send c, eA, 3;
                    send c, eB, 4;
                }
            }
        }
    "#;
    let (core_comm, code_comm) = compile_src(comm_src);
    for mode in [ExplicitMode::Dfs, ExplicitMode::Bfs] {
        for key_mode in [StateKeyMode::Hash128, StateKeyMode::ExactBytes] {
            let out = ExplicitEngine::run(
                &core_comm,
                Arc::clone(&code_comm),
                0,
                Arc::clone(&reg),
                &ExplicitConfig {
                    mode,
                    state_key_mode: key_mode,
                    default_buffer: BufferKind::Bag,
                    ..base_cfg()
                },
            );
            assert!(
                out.check.report.ok,
                "a sum does not depend on the order ({mode:?}, {key_mode:?})"
            );
            assert!(out.stats.exhaustive_completed);
        }
    }

    // 4c. A spec that is hot when a run ends is a liveness bug with every kind.
    let hot_liveness_src = r#"
        event eDone;
        spec NeverSatisfied observes eDone {
            start hot state Waiting {
                on eDone goto Cold;
            }
            cold state Cold {}
        }
        machine Main {
            start state Boot {
                entry {}
            }
        }
    "#;
    let (core_live, code_live) = compile_src(hot_liveness_src);
    let fifo_live = ExplicitEngine::run(
        &core_live,
        Arc::clone(&code_live),
        0,
        Arc::clone(&reg),
        &ExplicitConfig {
            default_buffer: BufferKind::Queue,
            check_liveness: true,
            ..base_cfg()
        },
    );
    assert!(!fifo_live.check.report.ok);
    assert_eq!(bug_cat(&fifo_live), Some(BugCategory::LivenessViolation));

    let bag_live = ExplicitEngine::run(
        &core_live,
        Arc::clone(&code_live),
        0,
        Arc::clone(&reg),
        &ExplicitConfig {
            default_buffer: BufferKind::Bag,
            check_liveness: true,
            ..base_cfg()
        },
    );
    assert!(!bag_live.check.report.ok);
    assert_eq!(bug_cat(&bag_live), Some(BugCategory::LivenessViolation));
    let liveness = bag_live
        .check
        .report
        .liveness
        .as_ref()
        .expect("the model has a hot state");
    assert_eq!(
        liveness.infinite_runs,
        InfiniteRunCheck::Cycles,
        "the cycle check covers bags"
    );

    // 4d. Exchanging machines also makes the search over bags smaller.
    let (core3, code3) = compile_src(&symmetric_worker_pool_src(3));
    let bag_base = ExplicitEngine::run(
        &core3,
        Arc::clone(&code3),
        0,
        Arc::clone(&reg),
        &ExplicitConfig {
            default_buffer: BufferKind::Bag,
            enable_scalarset: false,
            ..base_cfg()
        },
    );
    let bag_sym = ExplicitEngine::run(
        &core3,
        Arc::clone(&code3),
        0,
        Arc::clone(&reg),
        &ExplicitConfig {
            default_buffer: BufferKind::Bag,
            enable_scalarset: true,
            ..base_cfg()
        },
    );
    assert!(bag_base.check.report.ok);
    assert!(bag_sym.check.report.ok);
    assert!(bag_base.stats.exhaustive_completed);
    assert!(bag_sym.stats.exhaustive_completed);
    let bag_ratio = bag_base.stats.states_visited as f64 / bag_sym.stats.states_visited as f64;
    eprintln!(
        "[bag, 3 workers] baseline={} states, scalarset={} states ({bag_ratio:.2}x reduction)",
        bag_base.stats.states_visited, bag_sym.stats.states_visited
    );
    assert!(
        bag_sym.stats.states_visited < bag_base.stats.states_visited,
        "exchanging workers must save states ({} vs {})",
        bag_sym.stats.states_visited,
        bag_base.stats.states_visited
    );
}

#[test]
fn nested_container_taint_in_tuple_is_rejected_soundly() {
    // Regression test for P0-3: a `set[Worker]` wrapped inside a tuple `(set[Worker], int)`
    // must propagate taint through `MakeTuple`/`TupleGet`/`IndexGet` so positional set indexing
    // rejects `Worker` from scalarset symmetry instead of silently dropping states.
    let src = r#"
        machine Worker {
            start state S {}
        }
        machine Main {
            var ws: set[Worker];
            start state Boot {
                entry {
                    var w1: Worker;
                    var w2: Worker;
                    var t: (set[Worker], int);
                    var s: set[Worker];
                    var w: Worker;
                    w1 = new Worker();
                    w2 = new Worker();
                    ws += (w1);
                    ws += (w2);
                    t = (ws, 1);
                    s = t.0;
                    w = s[0];
                    assert w == w1 || w == w2;
                }
            }
        }
    "#;
    let (_, code) = compile_src(src);
    let sym = ScalarsetSymmetry::analyze(&code, 0, &ScalarsetConfig::default());
    let worker_rep = sym
        .pool_reports()
        .iter()
        .find(|r| r.machine_name == "Worker")
        .expect("Worker report");
    assert!(
        !worker_rep.eligible,
        "Worker extracted from tuple-wrapped set[Worker] via s[0] must be rejected, got eligible!"
    );
    assert_eq!(
        worker_rep.reason,
        Some(IneligibilityReason::OrderedSetIndexing)
    );
}

// ============================================================================
// DF-3 Formal Soundness Regression Tests (C-7, C-8)
// ============================================================================

#[test]
fn c7_eventset_typed_set_sent_to_coordinator_is_tainted_and_rejected_soundly() {
    // Exact FA-3 C-7 counterexample:
    // `eventset esWork = { eWork };` — Main inserts two Worker instances into `set[esWork]` and
    // sends it to Coordinator, which picks `s[0]` (ordered by machine ID!) and triggers a bug
    // depending on which Worker arrived first. `PType::EventSet(_)` MUST taint all machine refs
    // so `ScalarsetSymmetry::analyze` rejects Worker soundly and ExplicitEngine catches the bug!
    let src = r#"
        event eWork;
        event eBatch: set[esWork];
        eventset esWork = { eWork };

        machine Worker receives eWork; {
            start state S {
                ignore eWork;
            }
        }

        machine Coordinator {
            var has_first: bool;
            var first: esWork;
            var picked: esWork;
            start state S {
                entry {
                    has_first = false;
                }
                on eBatch do (s: set[esWork]) {
                    picked = s[0];
                    if (has_first && picked == first) {
                        assert false, "c7 eventset ordered set bug";
                    }
                    first = picked;
                    has_first = true;
                }
            }
        }

        machine Main {
            start state Boot {
                entry {
                    var c: Coordinator;
                    var w1: Worker;
                    var w2: Worker;
                    var s: set[esWork];
                    c = new Coordinator();
                    w1 = new Worker();
                    w2 = new Worker();
                    s += (w1 as esWork);
                    s += (w2 as esWork);
                    send c, eBatch, s;
                    send c, eBatch, s;
                }
            }
        }
    "#;

    let (core, code) = compile_src(src);
    let sym = ScalarsetSymmetry::analyze(&code, 0, &ScalarsetConfig::default());
    let worker_rep = sym
        .pool_reports()
        .iter()
        .find(|r| r.machine_name == "Worker")
        .expect("Worker report");
    assert!(
        !worker_rep.eligible,
        "C-7: set[esWork] indexed via s[0] MUST reject Worker from scalarset symmetry, got eligible!"
    );
    assert_eq!(
        worker_rep.reason,
        Some(IneligibilityReason::OrderedSetIndexing)
    );

    let out = ExplicitEngine::run(
        &core,
        Arc::clone(&code),
        0,
        Arc::new(ForeignRegistry::new()),
        &ExplicitConfig {
            enable_scalarset: true,
            ..base_cfg()
        },
    );
    assert!(
        !out.check.report.ok,
        "C-7: ExplicitEngine must catch the bug"
    );
    assert_eq!(bug_cat(&out), Some(BugCategory::AssertionFailure));
}

#[test]
fn c8_permission_subtyped_interface_and_payload_taint_rejected_soundly() {
    // Exact FA-3 C-8 counterexample (two variants):
    // Variant 1: Permission-subtyped `interface IReceiver() receives eWork;` where `Worker`
    // receives `eWork, eExtra` (NOT explicitly bound to `IReceiver` via `plan.interface_def`!).
    // Main sends `set[IReceiver]` containing `Worker` instances to Coordinator, which indexes `s[0]`.
    let src_subtype = r#"
        event eWork;
        event eExtra;
        event eBatch: set[IReceiver];
        interface IReceiver() receives eWork;

        machine Worker receives eWork, eExtra; {
            start state S {
                ignore eWork, eExtra;
            }
        }

        machine Coordinator {
            var count: int;
            start state S {
                on eBatch do (s: set[IReceiver]) {
                    var picked: IReceiver;
                    picked = s[0];
                    send picked, eWork;
                    count = count + 1;
                    if (count == 1) {
                        assert false, "c8 permission subtype bug";
                    }
                }
            }
        }

        machine Main {
            start state Boot {
                entry {
                    var c: Coordinator;
                    var w1: Worker;
                    var w2: Worker;
                    var s: set[IReceiver];
                    c = new Coordinator();
                    w1 = new Worker();
                    w2 = new Worker();
                    s += (w1 to IReceiver);
                    s += (w2 to IReceiver);
                    send c, eBatch, s;
                }
            }
        }
    "#;

    let (core1, code1) = compile_src(src_subtype);
    let sym1 = ScalarsetSymmetry::analyze(&code1, 0, &ScalarsetConfig::default());
    let worker_rep1 = sym1
        .pool_reports()
        .iter()
        .find(|r| r.machine_name == "Worker")
        .expect("Worker report");
    assert!(
        !worker_rep1.eligible,
        "C-8 (subtype): permission-subtyped set[IReceiver] indexed via s[0] MUST reject Worker!"
    );
    assert_eq!(
        worker_rep1.reason,
        Some(IneligibilityReason::OrderedSetIndexing)
    );

    let out1 = ExplicitEngine::run(
        &core1,
        Arc::clone(&code1),
        0,
        Arc::new(ForeignRegistry::new()),
        &ExplicitConfig {
            enable_scalarset: true,
            ..base_cfg()
        },
    );
    assert!(
        !out1.check.report.ok,
        "C-8 (subtype): ExplicitEngine must catch the bug"
    );
    assert!(
        out1.check
            .report
            .bug
            .as_ref()
            .unwrap()
            .message
            .contains("c8 permission subtype bug")
    );

    // Variant 2: Payload register taint propagated through `Send` -> `Receive` and `Create` -> `entry`
    // using an opaque `any` payload (so static parameter type alone would be `Any`, OR testing exact
    // taint flow into a `receive` case handler).
    let src_payload = r#"
        event eDeliver: any;

        machine Worker {
            start state S {}
        }

        machine Coordinator {
            start state Wait {
                entry {
                    receive {
                        case eDeliver: (raw: any) {
                            var s: set[Worker];
                            var picked: Worker;
                            s = raw as set[Worker];
                            picked = s[0];
                            assert picked == picked;
                            assert false, "c8 receive payload bug";
                        }
                    }
                }
            }
        }

        machine Main {
            start state Boot {
                entry {
                    var c: Coordinator;
                    var w1: Worker;
                    var w2: Worker;
                    var s: set[Worker];
                    c = new Coordinator();
                    w1 = new Worker();
                    w2 = new Worker();
                    s += (w1);
                    s += (w2);
                    send c, eDeliver, s;
                }
            }
        }
    "#;

    let (core2, code2) = compile_src(src_payload);
    let sym2 = ScalarsetSymmetry::analyze(&code2, 0, &ScalarsetConfig::default());
    let worker_rep2 = sym2
        .pool_reports()
        .iter()
        .find(|r| r.machine_name == "Worker")
        .expect("Worker report");
    assert!(
        !worker_rep2.eligible,
        "C-8 (payload): Send -> Receive payload taint must reject Worker on s[0]!"
    );
    let out2 = ExplicitEngine::run(
        &core2,
        Arc::clone(&code2),
        0,
        Arc::new(ForeignRegistry::new()),
        &ExplicitConfig {
            enable_scalarset: true,
            ..base_cfg()
        },
    );
    assert!(
        !out2.check.report.ok,
        "C-8 (payload): ExplicitEngine must catch the bug"
    );
}

/// A query looks at the elements of a set in some order, but the result does not depend on it.
#[test]
fn a_query_does_not_tell_workers_apart() {
    let main = |steps: &str| {
        format!(
            "machine Worker {{ start state S {{ }} }}
            machine Main {{
                var ws: set[Worker];
                var votes: map[Worker, int];
                var groups: set[set[Worker]];
                entry {{
                    ws = {{new Worker(), new Worker()}};
                    {steps}
                }}
            }}"
        )
    };
    let in_order = Some(IneligibilityReason::OrderedSetIndexing);
    for (steps, expected) in [
        ("assert forall (w in ws) :: w !in votes;", None),
        (
            "assert !(exists (w, n in votes) :: n > 1 && w in ws);",
            None,
        ),
        ("ws = {w for w in ws if w !in votes};", None),
        ("var n = {votes[w] for w in ws}.size();", None),
        ("ws = {w for w, n in votes if n > 1};", None),
        ("ws = {w for w in votes};", None),
        ("groups = {{v for v in ws if v != w} for w in ws};", None),
        (
            "assert forall (g in groups) :: forall (w in g) :: w in ws;",
            None,
        ),
        // The result is a set like any other.
        ("for (w in {w for w in ws}) { }", in_order),
        ("for (g in groups) { var w = g[0]; }", in_order),
        ("var first = {g[0] for g in groups};", in_order),
        (
            "var names = {f\"{w}\" for w in ws};",
            Some(IneligibilityReason::FormatEscape),
        ),
    ] {
        assert_eq!(why_workers_differ(&main(steps)), expected, "{steps}");
    }
}

/// Why the machine `Worker` of `src` cannot be exchanged for another worker.
fn why_workers_differ(src: &str) -> Option<IneligibilityReason> {
    let (_, code) = compile_src(src);
    let symmetry = ScalarsetSymmetry::analyze(&code, 0, &ScalarsetConfig::default());
    let mut reports = symmetry.pool_reports().iter();
    let worker = reports.find(|r| r.machine_name == "Worker");
    worker.expect("Worker report").reason
}

#[test]
fn a_machine_that_comes_out_of_an_option_still_tells_workers_apart() {
    let main = |steps: &str| {
        format!(
            "machine Worker {{ start state S {{ }} }}
            machine Main {{
                var last: option[Worker];
                var all: map[int, Worker];
                entry {{
                    all[1] = new Worker();
                    all[2] = new Worker();
                    last = all[2];
                    {steps}
                }}
            }}"
        )
    };
    let in_order = Some(IneligibilityReason::OrderedSetIndexing);
    let text = Some(IneligibilityReason::FormatEscape);
    for (steps, expected) in [
        ("var ws = {last.value()}; for (w in ws) { }", in_order),
        ("var ws = {last}; for (w in ws) { }", in_order),
        ("var ws = {last.getOr(all[1])}; for (w in ws) { }", in_order),
        (
            "if (var w = all.get(1)) { var ws = {w}; for (x in ws) { } }",
            in_order,
        ),
        (
            "var t = f\"{last.value()}\"; assert t != \"machine(2)\";",
            text,
        ),
        (
            "var n = last.value(); assert n != all[1] && last != none;",
            None,
        ),
        (
            "var ws = {all[1]}.union({all[2]}); for (w in ws) { }",
            in_order,
        ),
        (
            "var s = [all[1]] + [all[2]]; for (w in {s.slice(0, 1)}) { }",
            in_order,
        ),
        // The same in a function, where nothing else has held a machine.
        (
            "f({all[1]}, {all[2]}); }
            fun f(s: set[Worker], t: set[Worker]) { for (w in s.union(t)) { }",
            in_order,
        ),
        (
            "f([all[1]], [all[2]]); }
            fun f(s: seq[Worker], t: seq[Worker]) { var u = s + t; for (x in {u}) { }",
            in_order,
        ),
        (
            "var s = [all[1]] + [all[2]]; assert s.indexOf(all[2]) == 1;",
            None,
        ),
    ] {
        assert_eq!(why_workers_differ(&main(steps)), expected, "{steps}");
    }
}

/// What goes into a definition and what it gives can tell workers apart, as with any function.
#[test]
fn a_definition_can_tell_workers_apart() {
    let model = |driver: &str, test: &str| {
        format!(
            "pure chosen(): machine;
            pure isFirst(w: machine): bool;
            pure members(): set[machine];
            pure first(s: set[machine]): machine;
            pure list(): seq[machine];
            pure count(s: set[machine]): int;
            pure label(w: machine): string;
            machine Worker {{ start state S {{ }} }}
            machine Main {{
                entry {{
                    var w = new Worker();
                    var ws: set[machine] = {{w, new Worker()}};
                    var me: machine = this;
                    {driver}
                }}
            }}
            test tc {{ system {{ Main, Worker }}; main Main; {test} }}"
        )
    };
    let in_order = Some(IneligibilityReason::OrderedSetIndexing);
    let text = Some(IneligibilityReason::FormatEscape);
    for (driver, test, expected) in [
        ("define chosen() = w; assert chosen() in ws;", "", None),
        ("define isFirst(x) = x == w; assert isFirst(w);", "", None),
        (
            "define members() = ws; assert forall (x in members()) :: x in ws;",
            "",
            None,
        ),
        (
            "assert count(ws) == 2;",
            "define count(s) = s.size();",
            None,
        ),
        // The value that a definition takes from the driver, its argument, and its result.
        (
            "define members() = ws; for (x in members()) { }",
            "",
            in_order,
        ),
        ("var x = first(ws);", "define first(s) = s[0];", in_order),
        ("define first(s) = s[0]; var x = first(ws);", "", in_order),
        (
            "define list() = [w]; for (x in {list()[0]}) { }",
            "",
            in_order,
        ),
        (
            "define label(x) = f\"{x}\"; assert label(w) != \"\";",
            "",
            text,
        ),
        (
            "assert label(w) != \"\";",
            "define label(x) = f\"{x}\";",
            text,
        ),
        // With a value from the driver and an argument.
        (
            "var n = 0; define first(s) = s[n]; var x = first(ws);",
            "",
            in_order,
        ),
        (
            "var name = f\"{w}\"; define isFirst(x) = name == \"\"; assert !isFirst(w);",
            "",
            text,
        ),
        // One that uses another one.
        (
            "define members() = ws; var x = chosen();",
            "define chosen() = first(members()); define first(s) = s[0];",
            in_order,
        ),
    ] {
        assert_eq!(
            why_workers_differ(&model(driver, test)),
            expected,
            "{driver} {test}"
        );
    }
}
