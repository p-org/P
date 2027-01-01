//! Comprehensive integration tests for Unified `PEx` explicit-state model checking
//! (DFS/BFS/IDDFS, `Hash128` vs `ExactBytes`, multi-core parallel frontier/split-DFS,
//! Emerson-Lei SCC fair-cycle liveness on real `Tst/RegressionTests/Liveness/` fixtures,
//! `Auto` hybrid handoff, `expect_bug`, and bytecode mutation testing).

use std::path::PathBuf;
use std::sync::Arc;

use p_checker::explicit::auto::{MutationReport, run_auto, run_mutation_check};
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
    // - Long branch (`choose(1) == 0`): 5 self-sends (`eSlow`) before failing.
    // - Short branch (`choose(1) == 1`): 1 self-send (`eFast`) before failing.
    // DFS explores branch 0 first (longer path); BFS and IDDFS MUST find the exact shortest path!
    let src = r#"
        event eSlow;
        event eFast;

        machine Main {
            var count: int;
            start state Choose {
                entry {
                    var branch: int;
                    branch = choose(1);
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

        test tcWeakFair {
          system { Main, Spinner, Resolver };
          main Main;
          check LiveSpec;
        }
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

        test tcScenario {
          system { Main };
          main Main;
          check CovScenario;
        }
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
                    x = choose(2);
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

        test tcReqResp {
          system { Client, Server };
          main Client;
          check ReqRespSpec;
        }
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

/// A definition says what the test wants the model to run with, so a changed one says nothing
/// about the specs.
#[test]
fn mutation_testing_does_not_change_what_a_test_defines() {
    let run = |in_driver: &str, arguments: &str, in_test: &str| {
        let src = format!(
            "event eGo: int;
            const top: int;
            pure weight(n: int): int;
            machine Worker {{ start state S {{
                on eGo do (n: int) {{ if (n > 1) {{ assert weight(n) == top; }} }}
            }} }}
            machine Driver(first: int) {{ start state S {{ entry {{
                {in_driver}
                send new Worker(), eGo, first;
            }} }} }}
            test tc {{ system {{ Driver, Worker }}; main Driver({arguments}); {in_test} }}"
        );
        let (core, code) = compile_src(&src);
        let reg = Arc::new(ForeignRegistry::new());
        run_mutation_check(&core, code, 0, reg, &ExplicitConfig::default(), None)
    };
    let plain = run("define weight(n) = 3;", "2", "define top = 3;");
    let ops = |report: &MutationReport| {
        let found = report.surviving_mutants.iter();
        let found = found.map(|m| (m.func_name.clone(), m.operator));
        (
            report.total_mutants,
            report.killed,
            found.collect::<Vec<_>>(),
        )
    };
    assert_eq!(plain.total_mutants, 3, "{plain:?}");
    let with_conditions = run(
        "define weight(n) = if (n > 1 && n != 7) 3 else 4;",
        "if (top == 3) 2 else 1",
        "define top = if (1 < 2) 3 else 4;",
    );
    assert_eq!(ops(&with_conditions), ops(&plain));
}

#[test]
fn assume_false_pruned_cleanly_in_explicit_modes() {
    let src = r#"
        machine Main {
            start state S {
                entry {
                    var x: int;
                    x = choose(1);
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
                    x = choose(3);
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
                    s = f"str_{1}";
                    send this, eDone;
                }
                on eDone do {
                    s = f"common_{0}";
                }
            }
        }
        machine B {
            var s: string;
            start state S {
                entry {
                    s = f"str_{2}";
                    send this, eDone;
                }
                on eDone do {
                    s = f"common_{0}";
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
                    c = choose(3);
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

// ============================================================================
// DF-3 Formal Soundness Regression Tests (C-1, C-2, C-3, C-10, C-11, H-3..H-5, M-1, M-2, M-4)
// ============================================================================

#[test]
fn c1_emerson_lei_fair_choose_prunes_only_actor_edges_not_whole_node() {
    // Exact FA-3 C-1 counterexample:
    // - Spec monitor M starts Hot with `blocked: bool`: `eToggle` flips `blocked`, `eDone` goes
    //   Cold iff `!blocked`.
    // - Machine P loops forever doing `if ($$) { announce eDone; }` (fair choice `$$`).
    // - Machine Q loops forever announcing `eToggle`.
    // At state `u` (`blocked == false`, P at `$$`), P's `$$` branch 0 goes Cold (leaves Hot SCC),
    // while Q's edge `u -> v` sets `blocked = true`! At `v` (`blocked == true`), BOTH branches of
    // P's `$$` stay Hot! Thus `u --Q--> v --P($$ 0 & 1)--> v --Q--> u` IS a valid weakly fair AND
    // `$$`-fair Hot cycle! Deleting whole node `u` (old bug) broke Q's cycle and falsely passed;
    // edge-masked pruning deletes ONLY `(u, P)`'s `$$` edges and MUST catch the liveness bug.
    let src = r#"
        event eDone;
        event eToggle;
        event eStepP;
        event eStepQ;

        spec M observes eDone, eToggle {
            var blocked: bool;
            start hot state Wait {
                entry {
                    blocked = false;
                }
                on eToggle do {
                    blocked = !blocked;
                }
                on eDone do {
                    if (!blocked) {
                        goto Done;
                    }
                }
            }
            cold state Done {
                ignore eDone, eToggle;
            }
        }

        machine P {
            start state Loop {
                entry {
                    send this, eStepP;
                }
                on eStepP do {
                    if ($$) {
                        announce eDone;
                    }
                    send this, eStepP;
                }
            }
        }

        machine Q {
            start state Loop {
                entry {
                    send this, eStepQ;
                }
                on eStepQ do {
                    announce eToggle;
                    send this, eStepQ;
                }
            }
        }

        machine Main {
            start state Boot {
                entry {
                    new P();
                    new Q();
                }
            }
        }

        test tc {
          system union { Main }, { P }, { Q };
          main Main;
          check M;
        }
    "#;

    let (core, code) = compile_src(src);
    let reg = Arc::new(ForeignRegistry::new());
    let out = ExplicitEngine::run(
        &core,
        Arc::clone(&code),
        0,
        Arc::clone(&reg),
        &ExplicitConfig {
            mode: ExplicitMode::Dfs,
            check_liveness: true,
            shrink_bug_trace: false,
            max_states: 50_000,
            max_depth: 100,
            ..ExplicitConfig::default()
        },
    );
    assert!(
        !out.check.report.ok,
        "C-1: fair hot cycle MUST be caught when only (u, P) fair-choose edges are pruned"
    );
    let bug = out
        .check
        .report
        .bug
        .as_ref()
        .expect("expected liveness counterexample");
    assert_eq!(bug.category, BugCategory::LivenessViolation);
    assert!(
        out.check
            .trace
            .as_ref()
            .is_some_and(|t| !t.steps.is_empty()),
        "expected non-empty Emerson-Lei lasso witness trace"
    );
}

#[test]
fn c2_single_step_hot_cold_hot_not_false_positive_in_explicit_and_bugfinding() {
    // Exact FA-3 C-2 counterexample:
    // Every atomic step transitions the spec monitor `Working (Hot) -> Done (Cold) -> Working (Hot)`
    // synchronously inside a SINGLE VM step (via `Done { entry { goto Working; } }`), so the
    // pre-step and post-step state are BOTH `Hot`, yet the monitor visits `Cold` on EVERY step!
    // Both ExplicitEngine, BugFindingEngine, and FeedbackPctEngine MUST report PASS (0 bugs)!
    let src = r#"
        event ePulse;
        event eTick;

        spec M observes ePulse {
            start hot state Working {
                on ePulse goto Done;
            }
            cold state Done {
                entry {
                    goto Working;
                }
            }
        }

        machine Main {
            start state Loop {
                entry {
                    send this, eTick;
                }
                on eTick do {
                    announce ePulse;
                    send this, eTick;
                }
            }
        }

        test tc {
          system { Main };
          main Main;
          check M;
        }
    "#;

    let (core, code) = compile_src(src);
    let reg = Arc::new(ForeignRegistry::new());

    // 1. ExplicitEngine (Emerson-Lei liveness): MUST PASS (0 bugs)!
    let exp_out = ExplicitEngine::run(
        &core,
        Arc::clone(&code),
        0,
        Arc::clone(&reg),
        &ExplicitConfig {
            mode: ExplicitMode::Dfs,
            check_liveness: true,
            max_states: 10_000,
            max_depth: 100,
            ..ExplicitConfig::default()
        },
    );
    assert!(
        exp_out.check.report.ok,
        "C-2: ExplicitEngine must NOT report false-positive liveness on Hot->Cold->Hot atomic step, got: {:?}",
        exp_out.check.report.bug
    );
    assert!(exp_out.stats.exhaustive_completed);

    // 2. BugFindingEngine (LivenessTracker): MUST PASS (0 bugs)!
    let bf_out = p_checker::BugFindingEngine::check_plan(
        Arc::clone(&code),
        0,
        Arc::clone(&reg),
        &p_checker::CheckConfig {
            schedules: 5,
            max_steps: 40,
            liveness_temperature_threshold: Some(5),
            ..p_checker::CheckConfig::default()
        },
    );
    assert!(
        bf_out.report.ok,
        "C-2: BugFindingEngine must NOT report false-positive liveness on Hot->Cold->Hot atomic step, got: {:?}",
        bf_out.report.bug
    );

    // 3. FeedbackPctEngine (unified LivenessTracker, max_steps=120 -> threshold=60): MUST PASS!
    let fest_out = p_checker::fest::steering::FeedbackPctEngine::run(
        Arc::clone(&code),
        0,
        Arc::clone(&reg),
        &p_checker::fest::steering::FeedbackPctConfig {
            schedules: 5,
            max_steps: 120,
            ..p_checker::fest::steering::FeedbackPctConfig::default()
        },
    );
    assert_eq!(
        fest_out.bugs_found, 0,
        "C-2: FeedbackPctEngine must NOT report false-positive liveness on Hot->Cold->Hot atomic step"
    );
}

#[test]
fn c3_pruned_dfs_state_not_marked_fully_expanded_for_liveness() {
    // Protocol where actor B escapes Hot -> Cold, while actor A loops in Hot.
    // A custom Reduction that prunes B's action leaves states NOT fully expanded; Emerson-Lei
    // liveness MUST NOT mark pruned states `fully_expanded = true` or falsely report a Hot cycle!
    struct DropLastActorReduction;
    impl p_checker::Reduction for DropLastActorReduction {
        fn select_actions(
            &mut self,
            _state_hash: u128,
            enabled: &[p_vm::StepAction],
        ) -> Vec<p_vm::StepAction> {
            if enabled.len() > 1 {
                vec![enabled[0]]
            } else {
                enabled.to_vec()
            }
        }

        fn on_transition(
            &mut self,
            _state_hash: u128,
            _action: p_vm::StepAction,
            _meta: &p_vm::TransitionMeta,
        ) {
        }
    }

    let src = r#"
        event eSpin;
        event eEscape;

        spec M observes eEscape {
            start hot state Stuck {
                on eEscape goto Free;
            }
            cold state Free {}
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

        machine Escaper {
            start state Go {
                entry {
                    announce eEscape;
                }
            }
        }

        machine Main {
            start state Boot {
                entry {
                    new Spinner();
                    new Escaper();
                }
            }
        }

        test tc {
          system union { Main }, { Spinner }, { Escaper };
          main Main;
          check M;
        }
    "#;

    let (core, code) = compile_src(src);
    let reg = Arc::new(ForeignRegistry::new());
    let mut red = DropLastActorReduction;
    let out = ExplicitEngine::run_with_reduction(
        &core,
        Arc::clone(&code),
        0,
        Arc::clone(&reg),
        &ExplicitConfig {
            mode: ExplicitMode::Dfs,
            check_liveness: true,
            max_states: 5_000,
            max_depth: 50,
            ..ExplicitConfig::default()
        },
        &mut red,
    );
    assert!(
        out.check.report.ok,
        "C-3: pruned DFS state must NOT be marked fully_expanded and trigger a false liveness bug, got: {:?}",
        out.check.report.bug
    );
}

#[test]
fn c10_parallel_explicit_handles_foreign_types_without_skipping_states() {
    use p_vm::PForeignValue;
    use p_vm::value::{ForeignBox, Value};
    use std::rc::Rc;

    #[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
    struct CustomHandle(i64);
    impl PForeignValue for CustomHandle {
        fn encode_canonical(&self, out: &mut Vec<u8>) {
            out.extend_from_slice(&self.0.to_le_bytes());
        }
        fn type_name(&self) -> &'static str {
            "tHandle"
        }
    }

    let mut reg = ForeignRegistry::new();
    // Default handle has id 0, while foreign fn returns non-default handle id 99 (which
    // `decode_canonical` without custom decoder cannot round-trip!).
    reg.register_type("tHandle", || Box::new(CustomHandle(0)));
    reg.register_fn("makeNonDefault", |_args| {
        Ok(Value::Foreign(Rc::new(ForeignBox(Box::new(CustomHandle(
            99,
        ))))))
    });
    let reg = Arc::new(reg);

    let src = r#"
        type tHandle;
        fun makeNonDefault(): tHandle;
        event eStep;

        machine Main {
            var h: tHandle;
            var step: int;
            start state S {
                entry {
                    h = makeNonDefault();
                    step = 0;
                    send this, eStep;
                }
                on eStep do {
                    step = step + 1;
                    if (step == 3) {
                        assert false, "c10 foreign bug";
                    } else {
                        send this, eStep;
                    }
                }
            }
        }
    "#;

    let (core, code) = compile_src(src);
    assert!(!code.foreign_types.is_empty());

    for mode in [ExplicitMode::Bfs, ExplicitMode::Dfs] {
        let out = ExplicitEngine::run(
            &core,
            Arc::clone(&code),
            0,
            Arc::clone(&reg),
            &ExplicitConfig {
                mode,
                workers: 2,
                check_liveness: false,
                shrink_bug_trace: false,
                max_states: 10_000,
                max_depth: 50,
                ..ExplicitConfig::default()
            },
        );
        assert!(
            !out.check.report.ok,
            "C-10: workers=2 ({mode:?}) must NOT silently skip states with non-default Value::Foreign"
        );
        let bug = out.check.report.bug.as_ref().expect("expected foreign bug");
        assert!(
            bug.message.contains("c10 foreign bug"),
            "unexpected bug message: {}",
            bug.message
        );
    }
}

#[test]
fn c11_parallel_split_dfs_phase1_does_not_abort_siblings_on_max_depth() {
    // Exact FA-3 C-11 counterexample:
    // At depth 0, Main picks choose(1):
    // - Branch 0 (sA, depth 1): sends eDeep -> depth 2 hits `max_depth` (still has enabled eDeep).
    // - Branch 1 (sB, depth 1): sends eBoom -> depth 2 executes `assert false, "c11 sibling bug";`!
    // Parallel split-DFS (`workers = 2`) MUST NOT abort sibling sB when sA hits `max_depth`!
    let src = r#"
        event eDeep;
        event eBoom;

        machine Main {
            start state S {
                entry {
                    var b: int;
                    b = choose(1);
                    if (b == 0) {
                        send this, eDeep;
                    } else {
                        send this, eBoom;
                    }
                }
                on eDeep do {
                    send this, eDeep;
                }
                on eBoom do {
                    assert false, "c11 sibling bug";
                }
            }
        }
    "#;

    let (core, code) = compile_src(src);
    let reg = Arc::new(ForeignRegistry::new());
    for depth_limit in [3usize, 4] {
        let out = ExplicitEngine::run(
            &core,
            Arc::clone(&code),
            0,
            Arc::clone(&reg),
            &ExplicitConfig {
                mode: ExplicitMode::Dfs,
                workers: 2,
                max_depth: depth_limit,
                check_liveness: false,
                shrink_bug_trace: false,
                ..ExplicitConfig::default()
            },
        );
        assert!(
            !out.check.report.ok,
            "C-11: parallel split-DFS (workers=2, max_depth={depth_limit}) must NOT abort sibling branch sB when sA hits max_depth"
        );
        let bug = out.check.report.bug.as_ref().expect("expected sibling bug");
        assert!(
            bug.message.contains("c11 sibling bug"),
            "unexpected bug message: {}",
            bug.message
        );
    }
}

#[test]
fn h3_depth_bounded_dfs_transposition_does_not_miss_shallower_path() {
    // Diamond/shortcut transposition:
    // - Branch 0 takes 2 extra padding steps (ePad1 -> ePad2) before entering state Target (depth 4 == max_depth),
    //   so Target is depth-cutoff on branch 0 and NOT expanded.
    // - Branch 1 jumps directly to Target at depth 2 (< max_depth), where 1 step (`eTrigger`) hits `assert false`!
    // If branch 0 inserted unexpanded Target into `visited`, branch 1 would skip Target and MISS the bug!
    let src = r#"
        event ePad1;
        event ePad2;
        event eTrigger;

        machine Main {
            start state Choose {
                entry {
                    var b: int;
                    b = choose(1);
                    if (b == 0) {
                        send this, ePad1;
                    } else {
                        goto Target;
                    }
                }
                on ePad1 do {
                    send this, ePad2;
                }
                on ePad2 goto Target;
            }

            state Target {
                entry {
                    send this, eTrigger;
                }
                on eTrigger do {
                    assert false, "h3 transposition bug";
                }
            }
        }
    "#;

    let (core, code) = compile_src(src);
    let reg = Arc::new(ForeignRegistry::new());

    let configs = [
        (
            "single-dfs",
            ExplicitConfig {
                mode: ExplicitMode::Dfs,
                workers: 1,
                max_depth: 4,
                check_liveness: false,
                shrink_bug_trace: false,
                ..ExplicitConfig::default()
            },
        ),
        (
            "parallel-split-dfs",
            ExplicitConfig {
                mode: ExplicitMode::Dfs,
                workers: 2,
                max_depth: 4,
                check_liveness: false,
                shrink_bug_trace: false,
                ..ExplicitConfig::default()
            },
        ),
        (
            "unordered-bag-dfs",
            ExplicitConfig {
                mode: ExplicitMode::Dfs,
                default_buffer: p_checker::BufferKind::Bag,
                workers: 1,
                max_depth: 4,
                check_liveness: false,
                shrink_bug_trace: false,
                ..ExplicitConfig::default()
            },
        ),
    ];

    for (label, cfg) in configs {
        let out = ExplicitEngine::run(&core, Arc::clone(&code), 0, Arc::clone(&reg), &cfg);
        assert!(
            !out.check.report.ok,
            "H-3 ({label}): depth-cutoff transposition MUST NOT hide shallower path to assert false"
        );
        let bug = out.check.report.bug.as_ref().expect("expected bug");
        assert!(bug.message.contains("h3 transposition bug"));
    }
}

#[test]
fn h4_check_liveness_false_still_reports_specs_that_end_hot() {
    // Spec monitor starts Hot and never turns Cold; Main terminates cleanly (or explores enough
    // states to force Auto handoff to BugFinding). `check_liveness: false` only turns off the search
    // for cycles: a spec that is hot when a run ends is a bug in every mode.
    let src = r#"
        event eStep;

        spec AlwaysHot observes eStep {
            start hot state Stuck {
                ignore eStep;
            }
        }

        machine Main {
            var n: int;
            start state S {
                entry {
                    var b: int;
                    b = choose(3);
                    n = b;
                    send this, eStep;
                }
                on eStep do {
                    if (n > 0) {
                        n = n - 1;
                        send this, eStep;
                    }
                }
            }
        }

        test tc {
          system { Main };
          main Main;
          check AlwaysHot;
        }
    "#;

    let (core, code) = compile_src(src);
    let reg = Arc::new(ForeignRegistry::new());

    // Explicit DFS, BFS, IDDFS, parallel workers=2, and Source-Set DPOR:
    for (mode, workers, enable_dpor) in [
        (ExplicitMode::Dfs, 1, false),
        (ExplicitMode::Bfs, 1, false),
        (ExplicitMode::Iddfs, 1, false),
        (ExplicitMode::Dfs, 2, false),
        (ExplicitMode::Bfs, 2, false),
        (ExplicitMode::Dfs, 1, true),
    ] {
        let out = ExplicitEngine::run(
            &core,
            Arc::clone(&code),
            0,
            Arc::clone(&reg),
            &ExplicitConfig {
                mode,
                workers,
                enable_dpor,
                check_liveness: false,
                ..ExplicitConfig::default()
            },
        );
        assert!(
            !out.check.report.ok,
            "H-4: mode={mode:?} workers={workers} dpor={enable_dpor} with check_liveness=false must report the hot spec"
        );
    }

    // Auto mode forcing BugFinding handoff (`max_states: 2`):
    let auto_out = run_auto(
        &core,
        Arc::clone(&code),
        0,
        Arc::clone(&reg),
        &ExplicitConfig {
            mode: ExplicitMode::Auto,
            max_states: 2,
            check_liveness: false,
            auto_handoff_schedules: Some(10),
            auto_handoff_max_steps: Some(50),
            ..ExplicitConfig::default()
        },
    );
    assert!(
        !auto_out.check.report.ok,
        "H-4: Auto BugFinding handoff with check_liveness=false must report the hot spec"
    );
}

#[test]
fn h5_explicit_engine_run_wires_dpor_and_symmetry_and_iddfs_resets_reduction() {
    // 1. Protocol with 3 independent workers + dead choose(3): `ExplicitEngine::run` with
    //    `enable_dpor: true` and `enable_symmetry: true` MUST directly prune actions!
    let src = r#"
        event eWork;

        machine Worker {
            var x: int;
            start state S {
                entry {
                    var ignored: int;
                    ignored = choose(3);
                    x = 1;
                    send this, eWork;
                }
                on eWork do {
                    x = 2;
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

    let (core, code) = compile_src(src);
    let reg = Arc::new(ForeignRegistry::new());

    let base = ExplicitEngine::run(
        &core,
        Arc::clone(&code),
        0,
        Arc::clone(&reg),
        &ExplicitConfig {
            mode: ExplicitMode::Dfs,
            check_liveness: false,
            ..ExplicitConfig::default()
        },
    );
    let dpor = ExplicitEngine::run(
        &core,
        Arc::clone(&code),
        0,
        Arc::clone(&reg),
        &ExplicitConfig {
            mode: ExplicitMode::Dfs,
            enable_dpor: true,
            check_liveness: false,
            ..ExplicitConfig::default()
        },
    );
    let sym = ExplicitEngine::run(
        &core,
        Arc::clone(&code),
        0,
        Arc::clone(&reg),
        &ExplicitConfig {
            mode: ExplicitMode::Dfs,
            enable_symmetry: true,
            check_liveness: false,
            ..ExplicitConfig::default()
        },
    );
    let both = ExplicitEngine::run(
        &core,
        Arc::clone(&code),
        0,
        Arc::clone(&reg),
        &ExplicitConfig {
            mode: ExplicitMode::Dfs,
            enable_dpor: true,
            enable_symmetry: true,
            check_liveness: false,
            ..ExplicitConfig::default()
        },
    );

    assert!(
        base.check.report.ok && dpor.check.report.ok && sym.check.report.ok && both.check.report.ok
    );
    assert!(
        dpor.stats.dpor_pruned_actions > 0 && dpor.stats.states_visited < base.stats.states_visited,
        "H-5: ExplicitEngine::run(enable_dpor=true) must actively prune ({} vs {})",
        dpor.stats.states_visited,
        base.stats.states_visited
    );
    assert!(
        sym.stats.symmetry_pruned_actions > 0
            && sym.stats.transitions_explored < base.stats.transitions_explored,
        "H-5: ExplicitEngine::run(enable_symmetry=true) must actively prune transitions ({} vs {}, pruned={})",
        sym.stats.transitions_explored,
        base.stats.transitions_explored,
        sym.stats.symmetry_pruned_actions
    );
    assert!(
        both.stats.dpor_pruned_actions > 0 && both.stats.symmetry_pruned_actions > 0,
        "H-5: ExplicitEngine::run(enable_dpor=true, enable_symmetry=true) must compose both"
    );

    // 2. IDDFS with ActorDporReduction must reset reduction state cleanly between depth iterations
    //    and still find a multi-step bug!
    let bug_src = r#"
        event eStep;
        machine Worker {
            var n: int;
            start state S {
                entry {
                    n = 0;
                    send this, eStep;
                }
                on eStep do {
                    n = n + 1;
                    if (n == 3) {
                        assert false, "iddfs dpor bug";
                    } else {
                        send this, eStep;
                    }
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
    let (core_b, code_b) = compile_src(bug_src);
    let iddfs_out = ExplicitEngine::run(
        &core_b,
        Arc::clone(&code_b),
        0,
        Arc::clone(&reg),
        &ExplicitConfig {
            mode: ExplicitMode::Iddfs,
            enable_dpor: true,
            check_liveness: false,
            shrink_bug_trace: false,
            max_depth: 20,
            ..ExplicitConfig::default()
        },
    );
    assert!(
        !iddfs_out.check.report.ok,
        "H-5: IDDFS + DPOR must catch bug"
    );
    assert!(
        iddfs_out
            .check
            .report
            .bug
            .as_ref()
            .unwrap()
            .message
            .contains("iddfs dpor bug")
    );
}

#[test]
fn m1_m2_m4_exact_bytes_scalarset_parallel_bfs_and_mutation_assert_format() {
    // M-1: ExactBytes + enable_scalarset computes canonical bytes once and matches Hash128 collapse.
    let pool_src = r#"
        event eAck;
        machine Worker {
            start state S {
                entry { send this, eAck; }
                on eAck do {}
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
    let (core_p, code_p) = compile_src(pool_src);
    let reg = Arc::new(ForeignRegistry::new());
    let h_out = ExplicitEngine::run(
        &core_p,
        Arc::clone(&code_p),
        0,
        Arc::clone(&reg),
        &ExplicitConfig {
            mode: ExplicitMode::Dfs,
            state_key_mode: StateKeyMode::Hash128,
            enable_scalarset: true,
            check_liveness: false,
            ..ExplicitConfig::default()
        },
    );
    let e_out = ExplicitEngine::run(
        &core_p,
        Arc::clone(&code_p),
        0,
        Arc::clone(&reg),
        &ExplicitConfig {
            mode: ExplicitMode::Dfs,
            state_key_mode: StateKeyMode::ExactBytes,
            enable_scalarset: true,
            check_liveness: false,
            ..ExplicitConfig::default()
        },
    );
    assert!(h_out.check.report.ok && e_out.check.report.ok);
    assert_eq!(h_out.stats.states_visited, e_out.stats.states_visited);

    // M-2: Parallel BFS updates `max_depth_reached` even when next-depth children are terminal,
    //      and stops cleanly when `max_memory_bytes` is tight.
    let chain_src = r#"
        event eNext;
        machine Main {
            var n: int;
            start state S {
                entry { n = 0; send this, eNext; }
                on eNext do {
                    n = n + 1;
                    if (n < 3) {
                        send this, eNext;
                    }
                }
            }
        }
    "#;
    let (core_c, code_c) = compile_src(chain_src);
    let pbfs = ExplicitEngine::run(
        &core_c,
        Arc::clone(&code_c),
        0,
        Arc::clone(&reg),
        &ExplicitConfig {
            mode: ExplicitMode::Bfs,
            workers: 2,
            check_liveness: false,
            ..ExplicitConfig::default()
        },
    );
    assert!(pbfs.check.report.ok && pbfs.stats.exhaustive_completed);
    assert!(
        pbfs.stats.max_depth_reached >= 4,
        "M-2: parallel BFS must update max_depth_reached for terminal children, got {}",
        pbfs.stats.max_depth_reached
    );

    let pbfs_mem = ExplicitEngine::run(
        &core_p,
        Arc::clone(&code_p),
        0,
        Arc::clone(&reg),
        &ExplicitConfig {
            mode: ExplicitMode::Bfs,
            workers: 2,
            state_key_mode: StateKeyMode::ExactBytes,
            max_memory_bytes: 1,
            check_liveness: false,
            ..ExplicitConfig::default()
        },
    );
    assert!(
        !pbfs_mem.stats.exhaustive_completed,
        "M-2: parallel BFS with max_memory_bytes=1 must respect root/memory budget and truncate"
    );

    // M-4: `feeds_direct_assert` scans past `LoadConst`/`Format` instructions to `Instr::Assert`,
    //      so assertions with string messages or `format(...)` messages are NOT mutated into
    //      trivially equivalent/broken spec-assertion mutants.
    let assert_fmt_src = r#"
        machine Main {
            start state S {
                entry {
                    var x: int;
                    x = 1;
                    assert x == 1, "literal message";
                    assert x == 1, f"formatted value {x}";
                }
            }
        }
    "#;
    let (core_m, code_m) = compile_src(assert_fmt_src);
    let mut_report = run_mutation_check(
        &core_m,
        Arc::clone(&code_m),
        0,
        Arc::clone(&reg),
        &ExplicitConfig {
            mode: ExplicitMode::Dfs,
            check_liveness: false,
            ..ExplicitConfig::default()
        },
        Some(10),
    );
    assert_eq!(
        mut_report.total_mutants, 0,
        "M-4: comparisons feeding `assert expr, \"msg\"` or `assert expr, format(...)` must be skipped by mutation testing"
    );
}
