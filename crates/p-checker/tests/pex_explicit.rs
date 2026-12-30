//! Comprehensive integration tests for Unified `PEx` explicit-state model checking
//! (DFS/BFS/IDDFS, `Hash128` vs `ExactBytes`, multi-core parallel frontier/split-DFS,
//! Emerson-Lei SCC fair-cycle liveness on real `Tst/RegressionTests/Liveness/` fixtures,
//! `Auto` hybrid handoff, `expect_bug`, and bytecode mutation testing).

use std::path::PathBuf;
use std::sync::Arc;

use p_checker::explicit::auto::{run_auto, run_mutation_check};
use p_checker::explicit::engine::ExplicitEngine;
use p_checker::{BugCategory, ExplicitConfig, ExplicitMode, LimitKind, StateKeyMode, Verdict};
use p_ir::{CoreProgram, LowerOptions};
use p_span::SourceMap;
use p_vm::code::Code;
use p_vm::codec::{decode_canonical, encode_canonical};
use p_vm::compile::compile_program;
use p_vm::hash::{hash_full, incremental_state_hash};
use p_vm::runtime::Runtime;
use p_vm::{ForeignRegistry, VmStepper};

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

fn compile_fixture(rel_path: &str) -> (CoreProgram, Arc<Code>) {
    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates dir")
        .parent()
        .expect("repo root")
        .to_path_buf();
    let full_path = repo_root.join(rel_path);
    let src = std::fs::read_to_string(&full_path)
        .unwrap_or_else(|e| panic!("failed to read fixture {}: {e}", full_path.display()));
    compile_src(&src)
}

#[test]
fn bfs_and_iddfs_find_exact_shortest_counterexample() {
    // Branching protocol with TWO paths to `assert false`:
    // - Long branch (`choose(2) == 0`): 5 self-sends (`eSlow`) before failing.
    // - Short branch (`choose(2) == 1`): 1 self-send (`eFast`) before failing.
    // DFS explores branch 0 first (longer path); BFS and IDDFS MUST find the exact shortest path!
    let src = r#"
        event eSlow;
        event eFast;

        machine Main {
            var count: int;
            start state Choose {
                entry {
                    var branch: int;
                    branch = choose(2);
                    if (branch == 0) {
                        count = 0;
                        send this, eSlow;
                    } else {
                        send this, eFast;
                    }
                }
                on eSlow do {
                    count = count + 1;
                    if (count >= 5) {
                        assert false, "slow bug";
                    } else {
                        send this, eSlow;
                    }
                }
                on eFast do {
                    assert false, "fast bug";
                }
            }
        }
    "#;

    let (core, code) = compile_src(src);
    let reg = Arc::new(ForeignRegistry::new());

    // Disable post-bug shrinking so we measure the raw counterexample length found by each search!
    let bfs_out = ExplicitEngine::run(
        &core,
        Arc::clone(&code),
        0,
        Arc::clone(&reg),
        &ExplicitConfig {
            mode: ExplicitMode::Bfs,
            shrink_bug_trace: false,
            check_liveness: false,
            ..ExplicitConfig::default()
        },
    );
    assert!(!bfs_out.check.report.ok);
    let bfs_bug = bfs_out.check.report.bug.as_ref().expect("BFS bug");
    assert_eq!(bfs_bug.category, BugCategory::AssertionFailure);
    assert!(
        bfs_bug.message.contains("fast bug"),
        "BFS should find the shortest ('fast bug') path, got: {}",
        bfs_bug.message
    );
    // Exact shortest path: PendingEntry (1) -> Choose(1) (2) -> eFast (3) = 3 steps.
    assert_eq!(bfs_bug.original_steps, 3);

    let iddfs_out = ExplicitEngine::run(
        &core,
        Arc::clone(&code),
        0,
        Arc::clone(&reg),
        &ExplicitConfig {
            mode: ExplicitMode::Iddfs,
            max_depth: 20,
            shrink_bug_trace: false,
            check_liveness: false,
            ..ExplicitConfig::default()
        },
    );
    assert!(!iddfs_out.check.report.ok);
    let iddfs_bug = iddfs_out.check.report.bug.as_ref().expect("IDDFS bug");
    assert_eq!(iddfs_bug.category, BugCategory::AssertionFailure);
    assert!(
        iddfs_bug.message.contains("fast bug"),
        "IDDFS should find the shortest ('fast bug') path, got: {}",
        iddfs_bug.message
    );
    assert_eq!(iddfs_bug.original_steps, bfs_bug.original_steps);

    // Parallel BFS (`workers: 2`) must also find the exact shortest counterexample.
    let par_bfs_out = ExplicitEngine::run(
        &core,
        Arc::clone(&code),
        0,
        Arc::clone(&reg),
        &ExplicitConfig {
            mode: ExplicitMode::Bfs,
            workers: 2,
            shrink_bug_trace: false,
            check_liveness: false,
            ..ExplicitConfig::default()
        },
    );
    assert!(!par_bfs_out.check.report.ok);
    let par_bug = par_bfs_out
        .check
        .report
        .bug
        .as_ref()
        .expect("parallel BFS bug");
    assert_eq!(par_bug.original_steps, bfs_bug.original_steps);
    assert!(par_bug.message.contains("fast bug"));
}

#[test]
fn hash128_and_exact_bytes_match_and_verify_hash_codec_invariants() {
    // Finite diamond + cycle protocol exercising both state merging and multi-actor interleaving.
    let src = r#"
        event ePing;
        event ePong;

        machine Worker {
            var c: int;
            start state Ready {
                on ePing do {
                    if (c < 2) {
                        c = c + 1;
                    }
                    send this, ePong;
                }
                on ePong do {
                    if (c < 2) {
                        send this, ePing;
                    }
                }
            }
        }

        machine Main {
            var w1: Worker;
            var w2: Worker;
            start state Init {
                entry {
                    w1 = new Worker();
                    w2 = new Worker();
                    send w1, ePing;
                    send w2, ePing;
                }
            }
        }
    "#;

    let (core, code) = compile_src(src);
    let reg = Arc::new(ForeignRegistry::new());

    for mode in [ExplicitMode::Dfs, ExplicitMode::Bfs, ExplicitMode::Iddfs] {
        let out_hash = ExplicitEngine::run(
            &core,
            Arc::clone(&code),
            0,
            Arc::clone(&reg),
            &ExplicitConfig {
                mode,
                state_key_mode: StateKeyMode::Hash128,
                check_liveness: false,
                ..ExplicitConfig::default()
            },
        );
        let out_exact = ExplicitEngine::run(
            &core,
            Arc::clone(&code),
            0,
            Arc::clone(&reg),
            &ExplicitConfig {
                mode,
                state_key_mode: StateKeyMode::ExactBytes,
                check_liveness: false,
                ..ExplicitConfig::default()
            },
        );

        assert!(out_hash.check.report.ok, "mode {mode:?} hash failed");
        assert!(out_exact.check.report.ok, "mode {mode:?} exact failed");
        assert!(
            out_hash.stats.exhaustive_completed,
            "mode {mode:?} hash should exhaustively complete"
        );
        assert!(
            out_exact.stats.exhaustive_completed,
            "mode {mode:?} exact should exhaustively complete"
        );
        assert_eq!(
            out_hash.stats.states_visited, out_exact.stats.states_visited,
            "Hash128 and ExactBytes must visit identical state counts in {mode:?}"
        );
        assert!(out_hash.stats.states_visited > 5);
    }

    // Parallel split-DFS (`workers: 2`) must also exhaustively verify the exact same state count.
    let par_dfs = ExplicitEngine::run(
        &core,
        Arc::clone(&code),
        0,
        Arc::clone(&reg),
        &ExplicitConfig {
            mode: ExplicitMode::Dfs,
            workers: 2,
            check_liveness: false,
            ..ExplicitConfig::default()
        },
    );
    assert!(par_dfs.check.report.ok);
    assert!(par_dfs.stats.exhaustive_completed);

    // Explicitly verify `incremental_state_hash(s) == hash_full(s)` and `decode(encode(s)) == s`
    // along an explicit traversal of the state space.
    let mut rt = Runtime::new(Arc::clone(&code), 0, Arc::clone(&reg)).expect("runtime init");
    let mut stack = vec![rt.clone()];
    let mut seen = rustc_hash::FxHashSet::default();
    let h0 = incremental_state_hash(&mut rt);
    assert_eq!(h0, hash_full(&rt));
    seen.insert(h0);

    while let Some(cur) = stack.pop() {
        for action in cur.enabled_actions() {
            let mut next = cur.clone();
            next.step(action).expect("valid step");

            // 1. Incremental hash == full hash invariant
            let h_inc = incremental_state_hash(&mut next);
            let h_full = hash_full(&next);
            assert_eq!(h_inc, h_full, "incremental hash diverged from full hash");

            // 2. Canonical codec round-trip invariant: `decode(encode(s)) == s`
            let encoded = encode_canonical(&next);
            let mut decoded =
                decode_canonical(Arc::clone(&code), Arc::clone(&reg), &encoded).expect("decode");
            assert_eq!(
                incremental_state_hash(&mut decoded),
                h_full,
                "decoded state hash mismatch"
            );
            assert_eq!(
                encode_canonical(&decoded),
                encoded,
                "canonical re-encoding diverged after decode"
            );

            if seen.insert(h_inc) {
                stack.push(next);
            }
        }
    }
    assert!(seen.len() > 5);
}

#[test]
fn exact_bytes_respects_max_memory_bytes_gracefully() {
    // Unbounded counter protocol: should stop cleanly before OOM when `max_memory_bytes` is small.
    let src = r#"
        event eInc;
        machine Main {
            var n: int;
            start state Loop {
                entry {
                    n = 0;
                    send this, eInc;
                }
                on eInc do {
                    n = n + 1;
                    send this, eInc;
                }
            }
        }
    "#;
    let (core, code) = compile_src(src);
    let out = ExplicitEngine::run(
        &core,
        code,
        0,
        Arc::new(ForeignRegistry::new()),
        &ExplicitConfig {
            mode: ExplicitMode::Dfs,
            state_key_mode: StateKeyMode::ExactBytes,
            max_states: 100_000,
            max_depth: 10_000,
            max_memory_bytes: 4096,
            check_liveness: false,
            ..ExplicitConfig::default()
        },
    );
    assert!(!out.check.report.ok, "a search cut short is not a pass");
    assert_eq!(out.check.report.verdict, Verdict::Incomplete);
    assert_eq!(out.check.report.limits.len(), 1);
    assert_eq!(out.check.report.limits[0].limit, LimitKind::Memory);
    assert_eq!(out.check.report.limits[0].bound, Some(4096));
    assert!(
        !out.stats.exhaustive_completed,
        "truncated exploration must NOT claim exhaustive_completed"
    );
    assert!(
        out.stats.states_visited < 200,
        "ExactBytes memory cap should stop early, visited {}",
        out.stats.states_visited
    );
}

#[test]
fn emerson_lei_liveness_correct_fixtures_pass() {
    let fixtures = [
        "Tst/RegressionTests/Liveness/Correct/Liveness_1/Liveness_1.p",
        "Tst/RegressionTests/Liveness/Correct/Liveness_FAIRNONDET/Liveness_FAIRNONDET.p",
        "Tst/RegressionTests/Liveness/Correct/Liveness_FAIRNONDET2/Liveness_FAIRNONDET.p",
        "Tst/RegressionTests/Liveness/Correct/WarmState_1/Liveness_2_WarmState.p",
    ];

    for fixture in fixtures {
        let (core, code) = compile_fixture(fixture);
        let reg = Arc::new(ForeignRegistry::new());
        let rt_check = Runtime::new(Arc::clone(&code), 0, Arc::clone(&reg)).expect("init");
        assert!(
            !rt_check.spec_monitor_temperatures().is_empty(),
            "Expected spec monitor WatchDog to be active in {fixture}"
        );

        let out = ExplicitEngine::run(
            &core,
            Arc::clone(&code),
            0,
            Arc::clone(&reg),
            &ExplicitConfig {
                mode: ExplicitMode::Dfs,
                state_key_mode: StateKeyMode::Hash128,
                check_liveness: true,
                ..ExplicitConfig::default()
            },
        );
        assert!(
            out.check.report.ok,
            "Expected liveness fixture {fixture} to PASS, got bug: {:?}",
            out.check.report.bug
        );
        assert!(
            out.stats.exhaustive_completed,
            "Expected {fixture} to complete exhaustively"
        );

        let out_exact = ExplicitEngine::run(
            &core,
            code,
            0,
            reg,
            &ExplicitConfig {
                mode: ExplicitMode::Dfs,
                state_key_mode: StateKeyMode::ExactBytes,
                check_liveness: true,
                ..ExplicitConfig::default()
            },
        );
        assert!(out_exact.check.report.ok);
        assert!(out_exact.stats.exhaustive_completed);
        assert_eq!(out.stats.states_visited, out_exact.stats.states_visited);
    }
}

#[test]
fn emerson_lei_liveness_dynamic_error_fixtures_detect_fair_cycles() {
    let fixtures = [
        "Tst/RegressionTests/Liveness/DynamicError/Liveness_1_WarmState/Liveness_1_WarmState.p",
        "Tst/RegressionTests/Liveness/DynamicError/Liveness_NONDET/Liveness_NONDET.p",
        "Tst/RegressionTests/Liveness/DynamicError/Liveness_NONDET2/Liveness_NONDET.p",
        "Tst/RegressionTests/Liveness/DynamicError/Liveness_2/Liveness_2.p",
        "Tst/RegressionTests/Liveness/DynamicError/Liveness_3/Liveness_3.p",
    ];

    for fixture in fixtures {
        let (core, code) = compile_fixture(fixture);
        let out = ExplicitEngine::run(
            &core,
            code,
            0,
            Arc::new(ForeignRegistry::new()),
            &ExplicitConfig {
                mode: ExplicitMode::Dfs,
                check_liveness: true,
                ..ExplicitConfig::default()
            },
        );
        assert!(
            !out.check.report.ok,
            "Expected liveness fixture {fixture} to FAIL with LivenessViolation, but it passed!"
        );
        let bug = out
            .check
            .report
            .bug
            .as_ref()
            .unwrap_or_else(|| panic!("Expected bug summary for {fixture}"));
        assert_eq!(
            bug.category,
            BugCategory::LivenessViolation,
            "Expected LivenessViolation for {fixture}, got {:?}",
            bug.category
        );
        assert!(
            out.check.trace.is_some(),
            "Expected concrete lasso ExecutionTrace for {fixture}"
        );
        assert!(
            out.stats.liveness_sccs_checked > 0,
            "Expected Emerson-Lei SCC checks to run for {fixture}"
        );
    }
}

#[test]
fn emerson_lei_weak_scheduling_fairness_and_scenario_exemption() {
    // 1. Weak scheduling fairness:
    //    `Spinner` loops forever on `eSpin`, while `Resolver` has `eResolve` in its inbox that
    //    announces `eDone` (moving `LiveSpec` back to `Cold`). Because `Resolver` is continuously
    //    enabled throughout any Spinner-only cycle, weak scheduling fairness rules out starving
    //    `Resolver` -> protocol is PROVED LIVE!
    let src_weak_fair = r#"
        event eSpin;
        event eResolve;
        event eStart;
        event eDone;

        spec LiveSpec observes eStart, eDone {
            start cold state Idle {
                on eStart goto Busy;
            }
            hot state Busy {
                on eDone goto Idle;
            }
        }

        machine Spinner {
            start state Loop {
                entry {
                    send this, eSpin;
                }
                on eSpin do {
                    send this, eSpin;
                }
            }
        }

        machine Resolver {
            start state Wait {
                on eResolve do {
                    announce eDone;
                }
            }
        }

        machine Main {
            var r: Resolver;
            start state Init {
                entry {
                    announce eStart;
                    new Spinner();
                    r = new Resolver();
                    send r, eResolve;
                }
            }
        }

        test tcWeakFair [main=Main]: assert LiveSpec in { Main, Spinner, Resolver };
    "#;
    let (core_wf, code_wf) = compile_src(src_weak_fair);
    let out_wf = ExplicitEngine::run(
        &core_wf,
        code_wf,
        0,
        Arc::new(ForeignRegistry::new()),
        &ExplicitConfig {
            mode: ExplicitMode::Dfs,
            check_liveness: true,
            ..ExplicitConfig::default()
        },
    );
    assert!(
        out_wf.check.report.ok,
        "Weak actor fairness must prove Resolver cannot be starved forever, got: {:?}",
        out_wf.check.report.bug
    );
    assert!(out_wf.stats.exhaustive_completed);

    // 2. `scenario` monitors are ALWAYS exempt from liveness violations even if they stay in a
    //    hot state forever.
    let src_scenario = r#"
        event eTick;

        scenario CovScenario observes eTick {
            start hot state Watching {
                on eTick do {}
            }
        }

        machine Main {
            start state Loop {
                entry {
                    announce eTick;
                    send this, eTick;
                }
                on eTick do {
                    announce eTick;
                    send this, eTick;
                }
            }
        }

        test tcScenario [main=Main]: assert CovScenario in { Main };
    "#;
    let (core_sc, code_sc) = compile_src(src_scenario);
    let out_sc = ExplicitEngine::run(
        &core_sc,
        code_sc,
        0,
        Arc::new(ForeignRegistry::new()),
        &ExplicitConfig {
            mode: ExplicitMode::Dfs,
            check_liveness: true,
            ..ExplicitConfig::default()
        },
    );
    assert!(
        out_sc.check.report.ok,
        "Scenario monitors must be exempt from liveness failures, got: {:?}",
        out_sc.check.report.bug
    );
    assert!(out_sc.stats.exhaustive_completed);
}

#[test]
fn auto_hybrid_exhaustive_completion_and_bugfinding_handoff() {
    // 1. Small finite protocol finishes exhaustively -> `handed_off_to_bugfinding == false`.
    let src_small = r#"
        event ePing;
        machine Main {
            var x: int;
            start state S {
                entry {
                    x = choose(3);
                    send this, ePing;
                }
                on ePing do {
                    assert x >= 0 && x < 3;
                }
            }
        }
    "#;
    let (core_s, code_s) = compile_src(src_small);
    let out_small = run_auto(
        &core_s,
        code_s,
        0,
        Arc::new(ForeignRegistry::new()),
        &ExplicitConfig {
            mode: ExplicitMode::Auto,
            max_states: 1_000,
            ..ExplicitConfig::default()
        },
    );
    assert!(out_small.check.report.ok);
    assert!(out_small.stats.exhaustive_completed);
    assert!(!out_small.stats.handed_off_to_bugfinding);
    assert_eq!(out_small.check.report.mode, "auto");

    // 2. Larger protocol with tiny `max_states: 10` hits explicit budget and cleanly hands off
    //    to BugFinding (`handed_off_to_bugfinding == true`), finding a deeper bug!
    let src_large = r#"
        event eStep;
        machine Main {
            var step: int;
            start state Run {
                entry {
                    step = 0;
                    send this, eStep;
                }
                on eStep do {
                    step = step + 1;
                    if (step == 25) {
                        assert false, "deep bug caught after handoff";
                    } else {
                        send this, eStep;
                    }
                }
            }
        }
    "#;
    let (core_l, code_l) = compile_src(src_large);
    let out_handoff = ExplicitEngine::run(
        &core_l,
        code_l,
        0,
        Arc::new(ForeignRegistry::new()),
        &ExplicitConfig {
            mode: ExplicitMode::Auto,
            max_states: 10,
            max_depth: 50,
            check_liveness: false,
            ..ExplicitConfig::default()
        },
    );
    assert!(
        out_handoff.stats.handed_off_to_bugfinding,
        "Expected Auto to hand off to BugFinding after hitting max_states=10"
    );
    assert!(!out_handoff.stats.exhaustive_completed);
    assert!(!out_handoff.check.report.ok);
    assert_eq!(out_handoff.check.report.schedules_explored, 1);
    assert_eq!(out_handoff.check.report.exploration.states, Some(10));
    let bug = out_handoff
        .check
        .report
        .bug
        .as_ref()
        .expect("expected handoff bug");
    assert_eq!(bug.category, BugCategory::AssertionFailure);
    assert!(bug.message.contains("deep bug caught after handoff"));
}

#[test]
fn expect_bug_flips_verdict_when_bug_present_or_absent() {
    let src_buggy = r#"
        machine Main {
            start state S {
                entry {
                    assert false, "intentional bug";
                }
            }
        }
    "#;
    let src_clean = r#"
        machine Main {
            start state S {
                entry {
                    assert true;
                }
            }
        }
    "#;

    let (core_b, code_b) = compile_src(src_buggy);
    let (core_c, code_c) = compile_src(src_clean);
    let reg = Arc::new(ForeignRegistry::new());

    // Bug present + `expect_bug: true` => `report.ok == true`!
    let out_expected_found = ExplicitEngine::run(
        &core_b,
        code_b,
        0,
        Arc::clone(&reg),
        &ExplicitConfig {
            mode: ExplicitMode::Dfs,
            expect_bug: true,
            ..ExplicitConfig::default()
        },
    );
    assert!(
        out_expected_found.check.report.ok,
        "expect_bug=true should PASS when bug is reproduced"
    );
    assert_eq!(out_expected_found.check.report.bugs_found, 1);

    // Bug absent + `expect_bug: true` => `report.ok == false`, without inventing a bug.
    let out_expected_missing = ExplicitEngine::run(
        &core_c,
        code_c,
        0,
        reg,
        &ExplicitConfig {
            mode: ExplicitMode::Dfs,
            expect_bug: true,
            ..ExplicitConfig::default()
        },
    );
    assert!(
        !out_expected_missing.check.report.ok,
        "expect_bug=true should FAIL when no bug is found"
    );
    let report = &out_expected_missing.check.report;
    assert_eq!(report.verdict, Verdict::ExpectedBugNotFound);
    assert!(report.bug.is_none());
    assert_eq!(report.bugs_found, 0);
}

#[test]
fn mutation_testing_kills_mutants_with_strong_spec() {
    // Request/response protocol monitored by a safety + liveness `spec` monitor:
    // - Dropping `send` causes `ReqRespSpec` to end in `Hot` state (liveness violation -> KILLED).
    // - Flipping branch / inverting comparison causes wrong payload or skipped response (KILLED).
    let clean_src = r#"
        event eReq: (Client, int);
        event eResp: int;
        event eAnnReq: int;
        event eAnnResp: int;

        spec ReqRespSpec observes eAnnReq, eAnnResp {
            var expected: int;
            start cold state Idle {
                on eAnnReq goto Waiting with (x: int) {
                    expected = x + 1;
                }
            }
            hot state Waiting {
                on eAnnResp goto Idle with (y: int) {
                    assert y == expected, "response value mismatch";
                }
            }
        }

        machine Server {
            start state Wait {
                on eReq do (req: (Client, int)) {
                    if (req.1 > 0) {
                        send req.0, eResp, req.1 + 1;
                    } else {
                        send req.0, eResp, 0;
                    }
                }
            }
        }

        machine Client {
            var srv: Server;
            start state Init {
                entry {
                    srv = new Server();
                    announce eAnnReq, 5;
                    send srv, eReq, (this, 5);
                }
                on eResp do (r: int) {
                    announce eAnnResp, r;
                }
            }
        }

        test tcReqResp [main=Client]: assert ReqRespSpec in { Client, Server };
    "#;

    let (core, code) = compile_src(clean_src);
    let reg = Arc::new(ForeignRegistry::new());
    let cfg = ExplicitConfig {
        mode: ExplicitMode::Dfs,
        check_liveness: true,
        ..ExplicitConfig::default()
    };

    // Baseline must pass first!
    let base = ExplicitEngine::run(&core, Arc::clone(&code), 0, Arc::clone(&reg), &cfg);
    assert!(base.check.report.ok, "baseline protocol must pass");

    let report = run_mutation_check(&core, code, 0, reg, &cfg, None);
    assert!(
        report.total_mutants >= 3,
        "expected >= 3 bytecode mutants (Send, Branch, Compare), got {}",
        report.total_mutants
    );
    assert!(
        report.killed > 0,
        "expected spec to kill mutants, report: {report:?}"
    );
    assert!(
        report.mutation_score_pct > 50.0,
        "expected high mutation score, got {}% (surviving: {:?})",
        report.mutation_score_pct,
        report.surviving_mutants
    );
    assert_eq!(report.killed + report.survived, report.total_mutants);
    assert_eq!(report.surviving_mutants.len(), report.survived);
}

#[test]
fn assume_false_pruned_cleanly_in_explicit_modes() {
    let src = r#"
        machine Main {
            start state S {
                entry {
                    var x: int;
                    x = choose(2);
                    if (x == 0) {
                        assume false;
                        assert false, "unreachable after assume false";
                    } else {
                        assert x == 1;
                    }
                }
            }
        }
    "#;
    let (core, code) = compile_src(src);
    let reg = Arc::new(ForeignRegistry::new());
    for mode in [ExplicitMode::Dfs, ExplicitMode::Bfs, ExplicitMode::Iddfs] {
        let out = ExplicitEngine::run(
            &core,
            Arc::clone(&code),
            0,
            Arc::clone(&reg),
            &ExplicitConfig {
                mode,
                check_liveness: false,
                ..ExplicitConfig::default()
            },
        );
        assert!(
            out.check.report.ok,
            "assume false must prune cleanly in {mode:?}, got: {:?}",
            out.check.report.bug
        );
        assert!(out.stats.exhaustive_completed);
    }
}

#[test]
fn reduction_hooks_balanced_and_pruned_count_reported() {
    use p_checker::Reduction;
    use p_vm::{StepAction, TransitionMeta};

    struct CountingReduction {
        select_calls: usize,
        transition_calls: usize,
        backtrack_calls: usize,
        pruned: usize,
    }

    impl Reduction for CountingReduction {
        fn select_actions(&mut self, _state_hash: u128, enabled: &[StepAction]) -> Vec<StepAction> {
            self.select_calls += 1;
            if enabled.len() > 1 {
                self.pruned += enabled.len() - 1;
                vec![enabled[0]]
            } else {
                enabled.to_vec()
            }
        }

        fn on_transition(
            &mut self,
            _state_hash: u128,
            _action: StepAction,
            _meta: &TransitionMeta,
        ) {
            self.transition_calls += 1;
        }

        fn on_backtrack(&mut self, _state_hash: u128) {
            self.backtrack_calls += 1;
        }

        fn pruned_count(&self) -> usize {
            self.pruned
        }
    }

    let src = r#"
        event eGo;
        machine Main {
            start state S {
                entry {
                    var x: int;
                    x = choose(4);
                    assert x >= 0;
                }
            }
        }
    "#;
    let (core, code) = compile_src(src);
    let mut red = CountingReduction {
        select_calls: 0,
        transition_calls: 0,
        backtrack_calls: 0,
        pruned: 0,
    };
    let out = ExplicitEngine::run_with_reduction(
        &core,
        code,
        0,
        Arc::new(ForeignRegistry::new()),
        &ExplicitConfig {
            mode: ExplicitMode::Dfs,
            enable_dpor: true,
            check_liveness: false,
            ..ExplicitConfig::default()
        },
        &mut red,
    );
    assert!(out.check.report.ok);
    assert!(out.stats.exhaustive_completed);
    assert_eq!(
        red.select_calls, red.backtrack_calls,
        "select_actions and on_backtrack must be 1:1 balanced"
    );
    assert!(red.transition_calls > 0);
    assert_eq!(red.pruned, 3);
    assert_eq!(out.stats.dpor_pruned_actions, 3);
}

#[test]
fn exact_state_key_aligns_with_hash128_for_dynamic_strings_and_unhashed_fields() {
    // 1. Dynamic string interning order independence:
    //    Two actors format distinct strings ("a" vs "b") in opposite interleaving orders and both
    //    overwrite the same local field with a shared final string ("done"). At convergence, the
    //    VM string tables interned "a" and "b" in opposite StrId orders, yet `--exact-state` MUST
    //    encode strings by UTF-8 content so ExactBytes and Hash128 visit the exact same state count!
    let src_dyn_str = r#"
        event eDone;
        machine A {
            var s: string;
            start state S {
                entry {
                    s = format("str_{0}", 1);
                    send this, eDone;
                }
                on eDone do {
                    s = format("common_{0}", 0);
                }
            }
        }
        machine B {
            var s: string;
            start state S {
                entry {
                    s = format("str_{0}", 2);
                    send this, eDone;
                }
                on eDone do {
                    s = format("common_{0}", 0);
                }
            }
        }
        machine Main {
            start state Init {
                entry {
                    new A();
                    new B();
                }
            }
        }
    "#;
    let (core_s, code_s) = compile_src(src_dyn_str);
    let reg = Arc::new(ForeignRegistry::new());
    let out_h128 = ExplicitEngine::run(
        &core_s,
        Arc::clone(&code_s),
        0,
        Arc::clone(&reg),
        &ExplicitConfig {
            mode: ExplicitMode::Dfs,
            state_key_mode: StateKeyMode::Hash128,
            check_liveness: false,
            ..ExplicitConfig::default()
        },
    );
    let out_exact = ExplicitEngine::run(
        &core_s,
        Arc::clone(&code_s),
        0,
        Arc::clone(&reg),
        &ExplicitConfig {
            mode: ExplicitMode::Dfs,
            state_key_mode: StateKeyMode::ExactBytes,
            check_liveness: false,
            ..ExplicitConfig::default()
        },
    );
    assert!(out_h128.check.report.ok && out_exact.check.report.ok);
    assert_eq!(
        out_exact.stats.states_visited, out_h128.stats.states_visited,
        "ExactBytes must match Hash128 state count regardless of dynamic string interning order"
    );

    // 2. Write-only (`unhashed`) field collapse under BOTH Hash128 and ExactBytes when
    //    `enable_unhashed: true`, and full distinction when `enable_unhashed: false`!
    let src_unhashed = r#"
        event eTick;
        machine Main {
            var write_only_log: int;
            var live_state: int;
            start state S {
                entry {
                    var c: int;
                    c = choose(4);
                    write_only_log = c;
                    live_state = 1;
                    send this, eTick;
                }
                on eTick do {
                    assert live_state == 1;
                }
            }
        }
    "#;
    let (core_u, code_u) = compile_src(src_unhashed);
    let h_on = ExplicitEngine::run(
        &core_u,
        Arc::clone(&code_u),
        0,
        Arc::clone(&reg),
        &ExplicitConfig {
            mode: ExplicitMode::Dfs,
            state_key_mode: StateKeyMode::Hash128,
            enable_unhashed: true,
            check_liveness: false,
            ..ExplicitConfig::default()
        },
    );
    let h_off = ExplicitEngine::run(
        &core_u,
        Arc::clone(&code_u),
        0,
        Arc::clone(&reg),
        &ExplicitConfig {
            mode: ExplicitMode::Dfs,
            state_key_mode: StateKeyMode::Hash128,
            enable_unhashed: false,
            check_liveness: false,
            ..ExplicitConfig::default()
        },
    );
    let e_on = ExplicitEngine::run(
        &core_u,
        Arc::clone(&code_u),
        0,
        Arc::clone(&reg),
        &ExplicitConfig {
            mode: ExplicitMode::Dfs,
            state_key_mode: StateKeyMode::ExactBytes,
            enable_unhashed: true,
            check_liveness: false,
            ..ExplicitConfig::default()
        },
    );
    let e_off = ExplicitEngine::run(
        &core_u,
        Arc::clone(&code_u),
        0,
        Arc::clone(&reg),
        &ExplicitConfig {
            mode: ExplicitMode::Dfs,
            state_key_mode: StateKeyMode::ExactBytes,
            enable_unhashed: false,
            check_liveness: false,
            ..ExplicitConfig::default()
        },
    );
    assert!(h_on.check.report.ok && h_off.check.report.ok);
    assert!(e_on.check.report.ok && e_off.check.report.ok);
    assert_eq!(
        e_on.stats.states_visited, h_on.stats.states_visited,
        "enable_unhashed=true must collapse identically under ExactBytes and Hash128"
    );
    assert_eq!(
        e_off.stats.states_visited, h_off.stats.states_visited,
        "enable_unhashed=false must distinguish write-only fields identically under ExactBytes and Hash128"
    );
    assert!(
        h_on.stats.states_visited < h_off.stats.states_visited,
        "enable_unhashed=true ({}) must visit fewer states than enable_unhashed=false ({})",
        h_on.stats.states_visited,
        h_off.stats.states_visited
    );
}
