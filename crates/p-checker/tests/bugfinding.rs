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
            var srv: Server;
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
                        case eNeverSent: {}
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
            }
        }
        test tcLive [main=Main]: assert Live in { Main };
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
        test tcLiveLoop [main=Main]: assert LiveLoop in { Main };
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
                    x = choose(2);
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
