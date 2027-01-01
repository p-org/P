//! Comprehensive integration tests for `p-checker` BugFinding, strategies, bug categories,
//! `assume false` pruning, multi-core `-j` determinism, trace shrinking, and blocking lints.

use std::sync::Arc;

use p_checker::{BugCategory, BugFindingEngine, CheckConfig, LimitKind, Strategy, Verdict};
use p_ir::{CoreProgram, LowerOptions};
use p_span::SourceMap;
use p_vm::ForeignRegistry;
use p_vm::code::Code;
use p_vm::compile::compile_program;

fn compile_src(src: &str) -> (SourceMap, CoreProgram, Arc<Code>) {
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
    (sm, core, code)
}

#[test]
fn bug_category_assertion_failure() {
    let src = r#"
        machine Main {
            start state S {
                entry {
                    assert false, "boom";
                }
            }
        }
    "#;
    let (sm, core, code) = compile_src(src);
    let cfg = CheckConfig {
        schedules: 5,
        ..CheckConfig::default()
    };
    let out = BugFindingEngine::check_with_context(
        code,
        0,
        Arc::new(ForeignRegistry::new()),
        Some(&core),
        Some(&sm),
        &cfg,
        None,
    );
    assert!(!out.report.ok);
    assert_eq!(out.report.bugs_found, 1);
    let bug = out.report.bug.as_ref().expect("expected bug summary");
    assert_eq!(bug.category, BugCategory::AssertionFailure);
    assert!(bug.message.contains("boom"));
    assert_eq!(bug.failing_machine.as_deref(), Some("Main(0)"));
    assert_eq!(bug.state.as_deref(), Some("S"));
    assert!(bug.span.is_some());
}

#[test]
fn bug_category_unhandled_event() {
    let src = r#"
        event ePing;
        event eUnexpected;

        machine Server {
            start state Wait {
                on ePing do {}
            }
        }

        machine Main {
            var srv: machine;
            start state Init {
                entry {
                    srv = new Server();
                    send srv, eUnexpected;
                }
            }
        }
    "#;
    let (sm, core, code) = compile_src(src);
    let cfg = CheckConfig {
        schedules: 5,
        ..CheckConfig::default()
    };
    let out = BugFindingEngine::check_with_context(
        code,
        0,
        Arc::new(ForeignRegistry::new()),
        Some(&core),
        Some(&sm),
        &cfg,
        None,
    );
    assert!(!out.report.ok);
    let bug = out.report.bug.as_ref().expect("expected bug summary");
    assert_eq!(bug.category, BugCategory::UnhandledEvent);
    assert_eq!(bug.failing_machine.as_deref(), Some("Server(1)"));
    assert_eq!(bug.state.as_deref(), Some("Wait"));
    assert_eq!(bug.event.as_deref(), Some("eUnexpected"));
    assert_eq!(bug.sender.as_deref(), Some("Main(0)"));
}

#[test]
fn bug_category_null_target() {
    let src = r#"
        event eGo;
        machine Worker {
            start state Idle {
                on eGo do {}
            }
        }
        machine Main {
            var w: Worker;
            start state Init {
                entry {
                    send w, eGo;
                }
            }
        }
    "#;
    let (_sm, _core, code) = compile_src(src);
    let cfg = CheckConfig {
        schedules: 5,
        run_lints: false,
        ..CheckConfig::default()
    };
    let out = BugFindingEngine::check_plan(code, 0, Arc::new(ForeignRegistry::new()), &cfg);
    assert!(!out.report.ok);
    let bug = out.report.bug.as_ref().expect("expected bug summary");
    assert_eq!(bug.category, BugCategory::NullTarget);
    assert_eq!(bug.failing_machine.as_deref(), Some("Main(0)"));
}

#[test]
fn bug_category_deadlock_blocked_receive() {
    let src = r#"
        event eNeverSent;
        machine Main {
            start state Wait {
                entry {
                    receive {
                        case eNeverSent {}
                    }
                }
            }
        }
    "#;
    let (_sm, _core, code) = compile_src(src);
    let cfg = CheckConfig {
        schedules: 5,
        ..CheckConfig::default()
    };
    let out = BugFindingEngine::check_plan(code, 0, Arc::new(ForeignRegistry::new()), &cfg);
    assert!(!out.report.ok);
    let bug = out.report.bug.as_ref().expect("expected bug summary");
    assert_eq!(bug.category, BugCategory::Deadlock);
    assert_eq!(bug.failing_machine.as_deref(), Some("Main(0)"));
    assert_eq!(bug.state.as_deref(), Some("Wait"));
}

#[test]
fn bug_category_liveness_violation_at_termination_and_threshold() {
    // 1. Stuck in hot state at quiescence.
    let src_term = r#"
        event eStart;
        event eDone;
        spec Live observes eStart, eDone {
            start cold state Idle {
                on eStart goto Waiting;
            }
            hot state Waiting {
                on eDone goto Idle;
            }
        }
        machine Main {
            start state S {
                entry {
                    announce eStart;
                }
                // Main never gets an eStart, so eDone never comes.
                on eStart do {
                    announce eDone;
                }
            }
        }
        test tcLive {
          system { Main };
          main Main;
          check Live;
        }
    "#;
    let (_sm, _core, code) = compile_src(src_term);
    let cfg = CheckConfig {
        schedules: 5,
        ..CheckConfig::default()
    };
    let out = BugFindingEngine::check_plan(code, 0, Arc::new(ForeignRegistry::new()), &cfg);
    assert!(!out.report.ok);
    let bug = out.report.bug.as_ref().expect("expected liveness bug");
    assert_eq!(bug.category, BugCategory::LivenessViolation);
    assert_eq!(bug.failing_machine.as_deref(), Some("Live(0)"));
    assert_eq!(bug.state.as_deref(), Some("Waiting"));

    // 2. Infinite loop staying hot past liveness_temperature_threshold.
    let src_loop = r#"
        event eStart;
        event eTick;
        spec LiveLoop observes eStart {
            start cold state Idle {
                on eStart goto StuckHot;
            }
            hot state StuckHot {}
        }
        machine Main {
            start state Loop {
                entry {
                    announce eStart;
                    send this, eTick;
                }
                on eTick do {
                    send this, eTick;
                }
            }
        }
        test tcLiveLoop {
          system { Main };
          main Main;
          check LiveLoop;
        }
    "#;
    let (_sm2, _core2, code2) = compile_src(src_loop);
    let cfg2 = CheckConfig {
        schedules: 5,
        max_steps: 200,
        liveness_temperature_threshold: Some(25),
        ..CheckConfig::default()
    };
    let out2 = BugFindingEngine::check_plan(code2, 0, Arc::new(ForeignRegistry::new()), &cfg2);
    assert!(!out2.report.ok);
    let bug2 = out2
        .report
        .bug
        .as_ref()
        .expect("expected threshold liveness bug");
    assert_eq!(bug2.category, BugCategory::LivenessViolation);
    assert!(bug2.message.contains("threshold is 25"));
}

#[test]
fn exceeding_the_queue_bound_is_a_limit_not_a_bug() {
    let src = r#"
        event eMsg;
        machine Sink {
            start state Idle {
                on eMsg do {}
            }
        }
        machine Main {
            var s: Sink;
            start state Init {
                entry {
                    s = new Sink();
                    send s, eMsg;
                    send s, eMsg;
                    send s, eMsg;
                }
            }
        }
    "#;
    let (_sm, _core, code) = compile_src(src);
    let cfg = CheckConfig {
        schedules: 5,
        max_queue_size: Some(2),
        ..CheckConfig::default()
    };
    let out = BugFindingEngine::check_plan(code, 0, Arc::new(ForeignRegistry::new()), &cfg);
    assert!(!out.report.ok);
    assert!(out.report.bug.is_none());
    assert_eq!(out.report.verdict, Verdict::Incomplete);
    let hit = &out.report.limits[0];
    assert_eq!((hit.limit, hit.bound), (LimitKind::Queue, Some(2)));
    assert!(hit.detail.as_deref().unwrap_or("").contains("Sink(1)"));
}

#[test]
fn assume_false_prunes_schedule_without_reporting_bug() {
    let src = r#"
        machine Main {
            start state Init {
                entry {
                    var x: int;
                    x = choose(1);
                    assume x == 1;
                    assert x == 1;
                }
            }
        }
    "#;
    let (_sm, _core, code) = compile_src(src);
    let cfg = CheckConfig {
        schedules: 30,
        seed: 7,
        ..CheckConfig::default()
    };
    let out = BugFindingEngine::check_plan(code, 0, Arc::new(ForeignRegistry::new()), &cfg);
    assert!(out.report.ok, "assume false must prune, not fail");
    assert_eq!(out.report.bugs_found, 0);
    assert!(
        out.pruned_schedules > 0,
        "expected at least one pruned schedule"
    );
}

#[test]
fn all_strategies_and_multicore_reproducibility() {
    let src = r#"
        event eWork;
        machine Worker {
            var count: int;
            start state S {
                entry {
                    count = 0;
                    send this, eWork;
                }
                on eWork do {
                    var b: bool;
                    count = count + 1;
                    if (count < 3) {
                        send this, eWork;
                    } else {
                        b = $;
                        assert !b, "triggered nondet bug";
                    }
                }
            }
        }
        machine Main {
            start state Init {
                entry {
                    new Worker();
                    new Worker();
                }
            }
        }
    "#;
    let (_sm, _core, code) = compile_src(src);
    let strategies = [
        Strategy::Mixed,
        Strategy::Random,
        Strategy::Pct {
            max_priority_switch_points: 3,
        },
        Strategy::FairPct {
            max_priority_switch_points: 3,
        },
        Strategy::Pos,
        Strategy::Probabilistic { delay_prob: 0.4 },
    ];

    for strat in &strategies {
        let cfg = CheckConfig {
            schedules: 40,
            seed: 12345,
            strategy: strat.clone(),
            workers: 1,
            ..CheckConfig::default()
        };
        let out = BugFindingEngine::check_plan(
            Arc::clone(&code),
            0,
            Arc::new(ForeignRegistry::new()),
            &cfg,
        );
        assert!(!out.report.ok, "strategy {} should find bug", strat.name());
        assert_eq!(
            out.report.bug.as_ref().unwrap().category,
            BugCategory::AssertionFailure
        );
    }

    // Verify Replay strategy reproduces the exact winning seed on schedule 0.
    let single = BugFindingEngine::check_plan(
        Arc::clone(&code),
        0,
        Arc::new(ForeignRegistry::new()),
        &CheckConfig {
            schedules: 40,
            seed: 99,
            strategy: Strategy::Pos,
            workers: 1,
            ..CheckConfig::default()
        },
    );
    let winning_seed = single.winning_seed.expect("expected winning seed");
    let replayed = BugFindingEngine::check_plan(
        Arc::clone(&code),
        0,
        Arc::new(ForeignRegistry::new()),
        &CheckConfig {
            schedules: 1,
            seed: 0,
            strategy: Strategy::Replay {
                seed: winning_seed,
                depth: None,
                strategy: Box::new(Strategy::Pos),
            },
            workers: 1,
            ..CheckConfig::default()
        },
    );
    assert!(!replayed.report.ok);
    assert_eq!(
        replayed.report.bug.as_ref().unwrap().category,
        BugCategory::AssertionFailure
    );

    // Multi-core `-j 2` reproducibility on passing & failing schedules (deterministic per-schedule seed).
    let multi_a = BugFindingEngine::check_plan(
        Arc::clone(&code),
        0,
        Arc::new(ForeignRegistry::new()),
        &CheckConfig {
            schedules: 20,
            seed: 42,
            strategy: Strategy::Random,
            workers: 2,
            stop_on_first_bug: false,
            ..CheckConfig::default()
        },
    );
    let multi_b = BugFindingEngine::check_plan(
        Arc::clone(&code),
        0,
        Arc::new(ForeignRegistry::new()),
        &CheckConfig {
            schedules: 20,
            seed: 42,
            strategy: Strategy::Random,
            workers: 1,
            stop_on_first_bug: false,
            ..CheckConfig::default()
        },
    );
    assert_eq!(multi_a.report.bugs_found, multi_b.report.bugs_found);
    assert_eq!(multi_a.winning_seed, multi_b.winning_seed);
    assert_eq!(
        multi_a.report.bug.as_ref().unwrap().shrunk_steps,
        multi_b.report.bug.as_ref().unwrap().shrunk_steps
    );
}

#[test]
fn trace_shrinking_reduces_irrelevant_interleaved_steps() {
    // Noise actor executes 15 irrelevant self-sends while Buggy actor triggers assert false in 2 steps.
    let src = r#"
        event eTick;
        event eFail;

        machine Noise {
            var n: int;
            start state S {
                entry {
                    n = 0;
                    send this, eTick;
                }
                on eTick do {
                    n = n + 1;
                    if (n < 15) {
                        send this, eTick;
                    }
                }
            }
        }

        machine Buggy {
            start state S {
                entry {
                    send this, eFail;
                }
                on eFail do {
                    assert false, "minimal failure";
                }
            }
        }

        machine Main {
            start state Init {
                entry {
                    new Noise();
                    new Buggy();
                }
            }
        }
    "#;
    let (_sm, _core, code) = compile_src(src);
    let cfg = CheckConfig {
        schedules: 20,
        seed: 1,
        strategy: Strategy::Random,
        shrink_bug_trace: true,
        ..CheckConfig::default()
    };
    let out = BugFindingEngine::check_plan(code, 0, Arc::new(ForeignRegistry::new()), &cfg);
    assert!(!out.report.ok);
    let bug = out.report.bug.as_ref().expect("expected bug");
    assert_eq!(bug.category, BugCategory::AssertionFailure);
    assert!(
        bug.shrunk_steps < bug.original_steps,
        "expected shrink_bug_trace to reduce steps: shrunk={} original={}",
        bug.shrunk_steps,
        bug.original_steps
    );
    // Main entry (1) + Buggy entry (1) + Buggy eFail (1) = 3 steps!
    assert!(
        bug.shrunk_steps <= 4,
        "expected minimal shrunk trace <= 4 steps, got {}",
        bug.shrunk_steps
    );
}

#[test]
fn a_run_that_may_end_among_plain_actions_is_shortened() {
    // `Noise` can always do something, but nothing that has to happen. What is wrong at the end does
    // not depend on it.
    let source = |main: &str, check: &str| {
        format!(
            r#"
            event eGo; event eOpen;
            spec Closes observes eOpen {{
                start cold state Closed {{ on eOpen goto Open; }}
                hot state Open {{ ignore eOpen; }}
            }}
            machine Noise {{
                var n: int;
                start state S {{ action spin when n < 1 {{ n = n + 1; }} }}
            }}
            machine Main {{
                start state S {{ entry {{ new Noise(); new Noise(); announce eOpen; {main} }} }}
            }}
            test tc {{
              system {{ Main, Noise }};
              main Main;
              {check}
            }}
            "#
        )
    };
    for (main, check, category) in [
        ("receive { case eGo {} }", "", BugCategory::Deadlock),
        ("", "check Closes;", BugCategory::LivenessViolation),
    ] {
        let (_sm, _core, code) = compile_src(&source(main, check));
        let mut shortened = 0;
        let mut lengths = std::collections::BTreeSet::new();
        for seed in 0..40 {
            let cfg = CheckConfig {
                schedules: 1,
                seed,
                strategy: Strategy::Random,
                ..CheckConfig::default()
            };
            let registry = Arc::new(ForeignRegistry::new());
            let out = BugFindingEngine::check_plan(Arc::clone(&code), 0, registry, &cfg);
            let bug = out.report.bug.as_ref().expect("expected bug");
            assert_eq!(bug.category, category);
            let message = &bug.message;
            assert!(message.contains("`spin` of Noise("), "{message}");
            lengths.insert(bug.shrunk_steps);
            shortened += usize::from(bug.shrunk_steps < bug.original_steps);
        }
        assert!(shortened > 5, "{shortened}");
        // Only the steps of `Main` are left.
        assert_eq!(lengths.len(), 1, "{lengths:?}");
    }
}

#[test]
fn blocking_lints_reported_and_enforced_when_strict() {
    // Dead state triggers L0101 blocking lint.
    let src = r#"
        machine Main {
            start state Alive {
                entry {}
            }
            state NeverReached {}
        }
    "#;
    let (sm, core, code) = compile_src(src);

    // Default (`fail_on_blocking_lints = false`): reports lints but still runs and passes.
    let out_default = BugFindingEngine::check_with_context(
        Arc::clone(&code),
        0,
        Arc::new(ForeignRegistry::new()),
        Some(&core),
        Some(&sm),
        &CheckConfig {
            schedules: 5,
            fail_on_blocking_lints: false,
            ..CheckConfig::default()
        },
        None,
    );
    assert!(out_default.report.ok);
    assert!(
        out_default
            .report
            .lints
            .iter()
            .any(|l| l.code.as_deref() == Some("L0101"))
    );

    // Strict (`fail_on_blocking_lints = true`): fails immediately on blocking lint.
    let out_strict = BugFindingEngine::check_with_context(
        code,
        0,
        Arc::new(ForeignRegistry::new()),
        Some(&core),
        Some(&sm),
        &CheckConfig {
            schedules: 5,
            fail_on_blocking_lints: true,
            ..CheckConfig::default()
        },
        None,
    );
    assert!(!out_strict.report.ok);
    assert_eq!(out_strict.report.schedules_explored, 0);
}

// ============================================================================
// DF-3 Formal Soundness Regression Tests (H-6, H-7, H-8)
// ============================================================================

#[test]
fn h6_replay_reproduces_unfair_bias_and_parallel_pct_is_deterministic() {
    // Part A: Unfair `$` liveness loop — find a liveness bug with `BugFindingEngine`, then replay
    // `Strategy::Replay { seed: winning_seed, .. }` and assert 100% deterministic reproduction!
    let unfair_src = r#"
        event eLoop;
        event eDone;

        spec MustFinish observes eDone {
            start hot state Waiting {
                on eDone goto Done;
            }
            cold state Done {}
        }

        machine Main {
            start state S {
                entry {
                    send this, eLoop;
                }
                on eLoop do {
                    if ($) {
                        send this, eLoop;
                    } else {
                        announce eDone;
                    }
                }
            }
        }

        test tc {
          system { Main };
          main Main;
          check MustFinish;
        }
    "#;
    let (_, _, code_u) = compile_src(unfair_src);
    let reg = Arc::new(ForeignRegistry::new());

    for base_seed in [1u64, 2, 3, 4] {
        let orig_strategy = Strategy::Random;
        let out = BugFindingEngine::check_plan(
            Arc::clone(&code_u),
            0,
            Arc::clone(&reg),
            &CheckConfig {
                schedules: 40,
                max_steps: 40,
                seed: base_seed,
                strategy: orig_strategy.clone(),
                liveness_temperature_threshold: Some(15),
                shrink_bug_trace: false,
                ..CheckConfig::default()
            },
        );
        assert!(
            !out.report.ok,
            "H-6: unfair `$` liveness bug must be found for seed={base_seed}"
        );
        let winning_seed = out.winning_seed.expect("winning seed");
        let orig_steps = out.report.bug.as_ref().unwrap().original_steps;
        let orig_events = out.trace.as_ref().expect("original trace").steps.len();

        let replay_out = BugFindingEngine::check_plan(
            Arc::clone(&code_u),
            0,
            Arc::clone(&reg),
            &CheckConfig {
                schedules: 1,
                max_steps: 40,
                seed: 999_999,
                strategy: Strategy::Replay {
                    seed: winning_seed,
                    strategy: Box::new(orig_strategy),
                    depth: None,
                },
                liveness_temperature_threshold: Some(15),
                shrink_bug_trace: false,
                ..CheckConfig::default()
            },
        );
        assert!(
            !replay_out.report.ok,
            "H-6: Strategy::Replay(seed={winning_seed}) MUST reproduce unfair-bias liveness bug 100% of the time!"
        );
        let rbug = replay_out.report.bug.as_ref().unwrap();
        assert_eq!(rbug.category, BugCategory::LivenessViolation);
        assert_eq!(
            rbug.original_steps, orig_steps,
            "H-6: Strategy::Replay must match exact step count!"
        );
        assert_eq!(
            replay_out.trace.as_ref().expect("replay trace").steps.len(),
            orig_events,
            "H-6: Strategy::Replay must reproduce identical trace event count!"
        );
    }

    // Part B: Parallel PCT and FairPCT (`workers = 4`) must produce IDENTICAL results to
    // single-threaded (`workers = 1`) — no racy cross-worker `estimated_depth` mutation!
    let race_src = r#"
        event e1;
        event e2;

        machine Server {
            var got1: bool;
            start state S {
                entry { got1 = false; }
                on e1 do { got1 = true; }
                on e2 do {
                    if (!got1) {
                        assert false, "pct race";
                    }
                }
            }
        }

        machine W1(s: Server) {
            start state S {
                entry {
                    if ($) { send s, e1; } else { send s, e1; }
                }
            }
        }

        machine W2(s: Server) {
            start state S {
                entry {
                    send s, e2;
                }
            }
        }

        machine Main {
            start state Boot {
                entry {
                    var s: Server;
                    s = new Server();
                    new W1(s);
                    new W2(s);
                }
            }
        }
    "#;
    let (_, _, code_r) = compile_src(race_src);

    for strat in [
        Strategy::Pct {
            max_priority_switch_points: 3,
        },
        Strategy::FairPct {
            max_priority_switch_points: 3,
        },
    ] {
        let single = BugFindingEngine::check_plan(
            Arc::clone(&code_r),
            0,
            Arc::clone(&reg),
            &CheckConfig {
                schedules: 32,
                max_steps: 50,
                seed: 12345,
                workers: 1,
                strategy: strat.clone(),
                stop_on_first_bug: false,
                shrink_bug_trace: false,
                ..CheckConfig::default()
            },
        );
        let parallel = BugFindingEngine::check_plan(
            Arc::clone(&code_r),
            0,
            Arc::clone(&reg),
            &CheckConfig {
                schedules: 32,
                max_steps: 50,
                seed: 12345,
                workers: 4,
                strategy: strat.clone(),
                stop_on_first_bug: false,
                shrink_bug_trace: false,
                ..CheckConfig::default()
            },
        );
        assert_eq!(
            single.report.bugs_found, parallel.report.bugs_found,
            "H-6 ({strat:?}): parallel workers=4 must match workers=1 bugs_found"
        );
        assert_eq!(
            single.winning_seed, parallel.winning_seed,
            "H-6 ({strat:?}): parallel workers=4 must match workers=1 winning_seed"
        );
        assert_eq!(
            single.report.bug.as_ref().map(|b| b.original_steps),
            parallel.report.bug.as_ref().map(|b| b.original_steps),
            "H-6 ({strat:?}): parallel workers=4 must match workers=1 winning trace length"
        );
    }
}

#[test]
fn h7_unified_liveness_tracker_threshold_one_and_warm_state_semantics() {
    let reg = Arc::new(ForeignRegistry::new());

    // 1. `threshold = 1` with step 0 transitioning `Hot -> Cold` MUST PASS (no off-by-one bug!).
    let immediate_cold_src = r#"
        event eDone;

        spec M observes eDone {
            start hot state H {
                on eDone goto C;
            }
            cold state C {}
        }

        machine Main {
            start state S {
                entry {
                    announce eDone;
                }
            }
        }

        test tc {
          system { Main };
          main Main;
          check M;
        }
    "#;
    let (_, _, code_ic) = compile_src(immediate_cold_src);
    let out_ic = BugFindingEngine::check_plan(
        Arc::clone(&code_ic),
        0,
        Arc::clone(&reg),
        &CheckConfig {
            schedules: 3,
            max_steps: 10,
            liveness_temperature_threshold: Some(1),
            ..CheckConfig::default()
        },
    );
    assert!(
        out_ic.report.ok,
        "H-7: threshold=1 must NOT falsely fire when step 0 moves Hot -> Cold, got: {:?}",
        out_ic.report.bug
    );

    // 2. `Hot -> Warm (loop 4 steps) -> Hot`:
    //    - Must NOT trigger while in `Warm` (even if hot steps before Warm > 0).
    //    - Must NOT reset its `hot_steps_since_cold` counter on `Warm`!
    //    - With `threshold = 1`, 1 step in Hot (count=1), some steps in Warm (still count=1, no
    //      trigger), then the step back to Hot (count=2 > threshold=1) MUST trigger!
    let warm_src = r#"
        event eToWarm;
        event eToHot;
        event eTick;

        spec M observes eToWarm, eToHot {
            start hot state H {
                on eToWarm goto W;
            }
            state W {
                on eToHot goto H;
            }
            cold state C {}
        }

        machine Main {
            var step: int;
            start state S {
                entry {
                    step = 0;
                    send this, eTick;
                }
                on eTick do {
                    step = step + 1;
                    if (step == 1) {
                        announce eToWarm;
                        send this, eTick;
                    } else if (step < 5) {
                        send this, eTick;
                    } else if (step == 5) {
                        announce eToHot;
                        send this, eTick;
                    } else {
                        send this, eTick;
                    }
                }
            }
        }

        test tc {
          system { Main };
          main Main;
          check M;
        }
    "#;
    let (sm_w, core_w, code_w) = compile_src(warm_src);
    let out_bf = BugFindingEngine::check_with_context(
        Arc::clone(&code_w),
        0,
        Arc::clone(&reg),
        Some(&core_w),
        Some(&sm_w),
        &CheckConfig {
            schedules: 3,
            max_steps: 20,
            liveness_temperature_threshold: Some(1),
            shrink_bug_trace: false,
            ..CheckConfig::default()
        },
        None,
    );
    assert!(
        !out_bf.report.ok,
        "H-7: Hot->Warm->Hot must trigger when count exceeds threshold=1"
    );
    let bug_w = out_bf.report.bug.as_ref().expect("bug summary");
    assert_eq!(bug_w.category, BugCategory::LivenessViolation);
    // A handler pauses before every visible operation but its first, so:
    // - Step 1: entry (stays Hot -> count=1),
    // - Step 2: step=1 announce eToWarm [yields] (now Warm -> count stays 1, no trigger),
    // - Step 3: resume step=1 send this, eTick (Warm -> count stays 1),
    // - Steps 4..6: step=2..4 (Warm -> count stays 1, no trigger),
    // - Step 7: step=5 announce eToHot [yields] (back in Hot -> count=2 > 1 -> triggers on step 7!).
    // (If Warm erroneously reset `count` to 0, it would trigger on step 8 instead of 7!)
    assert_eq!(
        bug_w.original_steps, 7,
        "H-7: must trigger strictly upon returning to Hot (7 steps, not in Warm and not reset on Warm), got {} steps",
        bug_w.original_steps
    );

    // Verify `FeedbackPctEngine` agrees identically with `BugFindingEngine` for `max_steps=100`
    // (threshold 50 for both):
    let out_bf50 = BugFindingEngine::check_plan(
        Arc::clone(&code_w),
        0,
        Arc::clone(&reg),
        &CheckConfig {
            schedules: 3,
            max_steps: 100,
            liveness_temperature_threshold: Some(50),
            shrink_bug_trace: false,
            ..CheckConfig::default()
        },
    );
    let out_fest = p_checker::fest::steering::FeedbackPctEngine::run(
        Arc::clone(&code_w),
        0,
        Arc::clone(&reg),
        &p_checker::fest::steering::FeedbackPctConfig {
            schedules: 3,
            max_steps: 100,
            max_fair_steps: Some(100),
            ..p_checker::fest::steering::FeedbackPctConfig::default()
        },
    );
    assert!(!out_bf50.report.ok && out_fest.bugs_found > 0);
    assert_eq!(
        out_fest.first_bug.as_ref().map(|b| b.original_steps),
        out_bf50.report.bug.as_ref().map(|b| b.original_steps),
        "H-7: FeedbackPctEngine must match BugFindingEngine exact threshold trigger step"
    );
}

#[test]
fn h8_shrink_bug_trace_preserves_exact_bug_signature_and_truncates_tail() {
    use p_checker::quality::shrink::{DEFAULT_MAX_SHRINK_REPLAYS, shrink_bug_trace};
    use p_vm::runtime::{Runtime, RuntimeConfig};
    use p_vm::{StepAction, VmStepper};

    // Protocol with TWO distinct AssertionFailure bugs:
    // - If `Prep` does NOT run (`denom == 0`), `Crasher` triggers `InvalidOperation` (division by zero)
    //   — which maps to the SAME coarse `BugCategory::AssertionFailure`!
    // - If `Prep` runs first (`denom == 1`), `Noise` runs an irrelevant step, and `Crasher` hits
    //   `assert false, "target assertion";`!
    // `shrink_bug_trace` MUST NOT delete `Prep` (which would substitute division-by-zero for
    // `"target assertion"`!), MUST remove irrelevant `Noise`, AND MUST truncate trailing dead steps!
    let src = r#"
        event ePrep;
        event eNoise;
        event eCheck;

        machine Shared {
            var denom: int;
            var noise: int;
            start state S {
                entry {
                    denom = 0;
                    noise = 0;
                }
                on ePrep do {
                    denom = 1;
                }
                on eNoise do {
                    noise = noise + 1;
                }
                on eCheck do {
                    var q: int;
                    q = 10 / denom;
                    assert q < 0, "target assertion";
                }
            }
        }

        machine Prep(sh: Shared) {
            start state S {
                entry { send sh, ePrep; }
            }
        }

        machine Noise(sh: Shared) {
            start state S {
                entry { send sh, eNoise; }
            }
        }

        machine Crasher(sh: Shared) {
            start state S {
                entry { send sh, eCheck; }
            }
        }

        machine Main {
            start state Boot {
                entry {
                    var sh: Shared;
                    sh = new Shared();
                    new Prep(sh);
                    new Noise(sh);
                    new Crasher(sh);
                }
            }
        }
    "#;

    let (_, _, code) = compile_src(src);
    let reg = Arc::new(ForeignRegistry::new());

    // Build an explicit valid trace: Main(0) -> Shared(1) -> Prep(2) -> Shared(1)[ePrep]
    // -> Noise(3) -> Shared(1)[eNoise] -> Crasher(4) -> Shared(1)[eCheck -> "target assertion"],
    // PLUS append 2 bogus trailing dead actions to verify tail truncation!
    let mut rt = Runtime::new(Arc::clone(&code), 0, Arc::clone(&reg)).expect("rt");
    let mut trace: Vec<StepAction> = Vec::new();
    // Pick actors deterministically in creation order: Main(0), Shared(1), Prep(2), Shared(1),
    // Noise(3), Shared(1), Crasher(4), Shared(1).
    let mut saw_target = false;
    for _ in 0..20 {
        let enabled = rt.enabled_actions();
        assert!(!enabled.is_empty());
        let act = enabled[0];
        trace.push(act);
        match rt.step(act) {
            Ok(_) => {}
            Err(p_vm::VmError::AssertionFailed { message, .. }) => {
                assert!(
                    message.contains("target assertion"),
                    "setup trace must hit target assertion, got: {message}"
                );
                saw_target = true;
                break;
            }
            Err(other) => panic!("unexpected setup error: {other:?}"),
        }
    }
    assert!(saw_target);
    let exact_len = trace.len();
    // Append trailing dead steps after the failing step.
    trace.push(trace[0]);
    trace.push(trace[0]);

    let shrunk = shrink_bug_trace(
        Arc::clone(&code),
        0,
        Arc::clone(&reg),
        RuntimeConfig::default(),
        100,
        &trace,
        BugCategory::AssertionFailure,
        DEFAULT_MAX_SHRINK_REPLAYS,
    );

    assert!(
        shrunk.actions.len() < exact_len,
        "H-8: shrink_bug_trace should remove irrelevant Noise steps and trailing dead steps ({} vs {})",
        shrunk.actions.len(),
        exact_len
    );

    // Replay `shrunk.actions` and verify it STILL fails with `"target assertion"` (NOT div-by-zero!)
    // AND triggers on the EXACT last step (no trailing dead steps!).
    let mut check_rt = Runtime::new(Arc::clone(&code), 0, Arc::clone(&reg)).expect("rt");
    for (idx, &act) in shrunk.actions.iter().enumerate() {
        let enabled = check_rt.enabled_actions();
        assert!(
            enabled.contains(&act),
            "shrunk action at {idx} must be valid"
        );
        match check_rt.step(act) {
            Ok(_) => {
                assert!(
                    idx + 1 < shrunk.actions.len(),
                    "shrunk trace did not fail on final step"
                );
            }
            Err(p_vm::VmError::AssertionFailed { message, .. }) => {
                assert!(
                    message.contains("target assertion"),
                    "H-8 VIOLATION: shrink_bug_trace substituted a different error: {message}"
                );
                assert_eq!(
                    idx + 1,
                    shrunk.actions.len(),
                    "H-8 VIOLATION: trailing dead steps were not truncated!"
                );
            }
            Err(other) => {
                panic!(
                    "H-8 VIOLATION: shrink_bug_trace substituted non-target error {other:?} for 'target assertion'!"
                );
            }
        }
    }
}

/// Two workers each send one message; the server fails if the second one is faster.
const ORDER_BUG: &str = r#"
    event eFirst;
    event eSecond;
    machine Server {
        var first: bool;
        start state S {
            on eFirst do { first = true; }
            on eSecond do { assert first, "wrong order"; }
        }
    }
    machine A(s: Server) { start state S { entry { send s, eFirst; } } }
    machine B(s: Server) { start state S { entry { send s, eSecond; } } }
    machine Main {
        start state S {
            entry { var s: Server; s = new Server(); new A(s); new B(s); }
        }
    }
"#;

fn check(code: &Arc<Code>, cfg: &CheckConfig) -> p_checker::CheckOutcome {
    BugFindingEngine::check_plan(Arc::clone(code), 0, Arc::new(ForeignRegistry::new()), cfg)
}

#[test]
fn a_bug_found_by_the_mix_names_its_strategy_and_replays() {
    let (_, _, code) = compile_src(ORDER_BUG);
    let mut found_by = std::collections::BTreeSet::new();
    for seed in 0..60 {
        let cfg = CheckConfig {
            seed,
            shrink_bug_trace: false,
            ..CheckConfig::default()
        };
        let first = check(&code, &cfg);
        assert_eq!(first.report.verdict, Verdict::Bug);
        let bug = first.report.bug.unwrap();
        let replay = Strategy::parse(&first.report.replay.unwrap()).unwrap();
        assert_eq!(first.strategy_name, replay.effective().name());
        found_by.insert(first.strategy_name);

        let again = check(
            &code,
            &CheckConfig {
                seed: 999,
                strategy: replay,
                ..cfg
            },
        );
        assert_eq!(again.report.schedules_explored, 1);
        let same = again.report.bug.unwrap();
        assert_eq!(
            (same.message, same.original_steps),
            (bug.message, bug.original_steps)
        );
    }
    let found_by: Vec<_> = found_by.iter().map(String::as_str).collect();
    assert_eq!(found_by, ["pct", "pos", "random"]);
}

#[test]
fn the_mix_gives_the_same_result_with_any_number_of_workers() {
    let (_, _, code) = compile_src(ORDER_BUG);
    for seed in [1, 2, 3] {
        let run = |workers| {
            let out = check(
                &code,
                &CheckConfig {
                    seed,
                    workers,
                    stop_on_first_bug: false,
                    ..CheckConfig::default()
                },
            );
            assert_eq!(out.report.schedules_explored, 100);
            (out.report.bugs_found, out.report.replay, out.winning_seed)
        };
        let one = run(1);
        assert!(one.0 > 0 && one.0 < 100);
        assert_eq!(run(4), one);
    }
}

/// `Busy` keeps itself going forever, and `Server` answers only if it gets a turn.
fn busy_and_server(answer: &str) -> String {
    format!(
        r#"
        event eTick;
        event eReq;
        event eResp;
        spec Reply observes eReq, eResp {{
            start cold state Idle {{ on eReq goto Waiting; }}
            hot state Waiting {{ on eResp goto Idle; }}
        }}
        machine Busy {{ start state S {{ entry {{ send this, eTick; }} on eTick do {{ send this, eTick; }} }} }}
        machine Server {{ start state S {{ on eReq do {{ {answer} }} }} }}
        machine Main {{
            start state S {{
                entry {{
                    var s: Server;
                    if (false) {{ announce eResp; }}
                    s = new Server();
                    new Busy();
                    send s, eReq;
                }}
            }}
        }}
        test tc {{
          system {{ Busy, Server, Main }};
          main Main;
          check Reply;
        }}
        "#
    )
}

#[test]
fn only_the_fair_schedules_of_the_mix_judge_a_spec_that_stays_hot() {
    let cfg = |strategy| CheckConfig {
        strategy,
        max_steps: 300,
        max_fair_steps: Some(1000),
        liveness_temperature_threshold: Some(200),
        ..CheckConfig::default()
    };
    // The server answers. `pos` and `pct` may starve it, which is not a bug.
    let (_, _, ok) = compile_src(&busy_and_server("announce eResp;"));
    let out = check(&ok, &cfg(Strategy::Mixed));
    assert_eq!(out.report.verdict, Verdict::Pass, "{:?}", out.report.bug);
    assert_eq!(out.report.schedules_explored, 100);

    // The server never answers. A fair schedule shows it, and only a fair one may.
    let (_, _, bad) = compile_src(&busy_and_server(""));
    for seed in 0..5 {
        let out = check(
            &bad,
            &CheckConfig {
                seed,
                ..cfg(Strategy::Mixed)
            },
        );
        let bug = out.report.bug.expect("the server never answers");
        assert_eq!(bug.category, BugCategory::LivenessViolation);
        assert_eq!(out.strategy_name, "random");
    }
    for unfair in [
        Strategy::Pos,
        Strategy::Pct {
            max_priority_switch_points: 3,
        },
    ] {
        let out = check(&bad, &cfg(unfair));
        assert_eq!(out.report.verdict, Verdict::Pass);
        let live = out.report.liveness.unwrap();
        assert_eq!(live.infinite_runs, p_checker::InfiniteRunCheck::NotChecked);
    }
}

#[test]
fn the_report_gives_both_step_bounds_of_the_mix() {
    let (_, _, code) = compile_src(&busy_and_server("announce eResp;"));
    let cfg = CheckConfig {
        schedules: 6,
        max_steps: 50,
        ..CheckConfig::default()
    };
    let report = check(&code, &cfg).report;
    assert_eq!(report.exploration.schedules_cut_at_step_bound, 6);
    let bounds = (
        report.exploration.step_bound,
        report.exploration.unfair_step_bound,
    );
    assert_eq!(bounds, (Some(500), Some(50)));
    let note = "6 schedule(s) were still running at the step bound \
                (500 for fair schedules, 50 for others).";
    assert!(
        report.notes().iter().any(|n| n == note),
        "{:?}",
        report.notes()
    );

    // One strategy has one bound.
    let one = check(
        &code,
        &CheckConfig {
            strategy: Strategy::Pos,
            ..cfg
        },
    );
    assert_eq!(one.report.exploration.step_bound, Some(50));
    assert_eq!(one.report.exploration.unfair_step_bound, None);
}
