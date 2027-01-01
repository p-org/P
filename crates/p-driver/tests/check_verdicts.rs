//! `p check` must not pass off a check that was cut short, that checked nothing, or that found no
//! expected bug as a success: exit codes, JSON verdicts, text, and replay by seed.

use p_checker::{CheckReport, CheckRunReport, InfiniteRunCheck, LimitKind, Verdict};
use p_driver::{MemHost, run_cli};

fn check(src: &str, extra: &[&str]) -> (i32, MemHost) {
    let mut host = MemHost::new();
    host.add_file("/work/M.p", src);
    let argv = ["check", "-pf", "/work/M.p"].iter().chain(extra);
    let rc = run_cli(argv.map(|a| a.to_string()), &mut host);
    (rc, host)
}

fn check_json(src: &str, extra: &[&str]) -> (i32, CheckReport) {
    let (rc, host) = check(src, &[&["--json"], extra].concat());
    let mut run: CheckRunReport = serde_json::from_str(&host.stdout)
        .unwrap_or_else(|e| panic!("{e}: {}{}", host.stdout, host.stderr));
    assert_eq!(run.reports.len(), 1, "{extra:?}");
    (rc, run.reports.remove(0))
}

/// Counts for ever; the bug is at step `at`.
fn counter(at: usize) -> String {
    format!(
        "event eTick;
         machine Main {{
             var n: int;
             start state S {{
                 entry {{ send this, eTick; }}
                 on eTick do {{ n = n + 1; assert n < {at}, \"deep\"; send this, eTick; }}
             }}
         }}"
    )
}

const FINISHES: &str = "machine Main { start state S { entry { assert $ || true; } } }";

const DISCARDED: &str = "machine Main { start state S { entry { assume false; } } }";

/// Fails in one of two ways, depending on which message arrives first and on choices.
const RACE: &str = r#"
    event eMsg: int;
    machine Sink {
        var last: int;
        start state S {
            on eMsg do (n: int) { assert n + last < 40, f"sum {n + last}"; last = n; }
        }
    }
    machine Source(sink: Sink) {
        start state S {
            entry {
                var i: int;
                while (i < 6) { send sink, eMsg, choose(24); i = i + 1; }
            }
        }
    }
    machine Main {
        start state S {
            entry {
                var sink: Sink;
                sink = new Sink();
                new Source(sink);
                new Source(sink);
            }
        }
    }
"#;

#[test]
fn a_search_cut_short_is_incomplete_in_every_view() {
    for mode in [
        &["--mode", "pex"][..],
        &["--bfs"],
        &["--iddfs"],
        &["--dpor"],
        &["--dpor", "--no-liveness"],
        &["--mode", "pex", "--no-liveness", "-j", "2"],
        &["--mode", "pex", "--default-buffer", "bag"],
    ] {
        for (flags, limit, bound) in [
            (["--max-depth", "12"], LimitKind::Depth, 12),
            (["--max-states", "7"], LimitKind::States, 7),
        ] {
            let args = [mode, &flags].concat();
            let (rc, report) = check_json(&counter(50), &args);
            assert_eq!(rc, 3, "{args:?}");
            assert!(!report.ok, "{args:?}");
            assert_eq!(report.verdict, Verdict::Incomplete, "{args:?}");
            assert_eq!(report.bugs_found, 0, "{args:?}");
            let hit = &report.limits[0];
            assert_eq!((hit.limit, hit.bound), (limit, Some(bound)), "{args:?}");
            assert!(!report.exploration.exhaustive, "{args:?}");
            assert!(
                report.exploration.states.is_some_and(|n| n >= 7),
                "{args:?}"
            );

            let (rc, host) = check(&counter(50), &args);
            assert_eq!(rc, 3, "{args:?}");
            assert!(host.stdout.contains("[INCOMPLETE]"), "{}", host.stdout);
            assert!(!host.stdout.contains("[PASS]"), "{}", host.stdout);
            assert!(host.stdout.contains(flags[0]), "{}", host.stdout);
        }
    }
}

#[test]
fn a_finished_search_passes_and_reports_what_it_explored() {
    let (rc, report) = check_json(FINISHES, &["--mode", "pex"]);
    assert_eq!((rc, report.verdict), (0, Verdict::Pass));
    assert!(report.exploration.exhaustive);
    assert!(report.limits.is_empty());
    assert_eq!(report.exploration.states, Some(3));
    assert_eq!(report.schedules_explored, 0);
    assert_eq!(report.coverage.expect("measured").statements_pct, 100.0);

    let (_, host) = check(FINISHES, &["--mode", "pex"]);
    assert!(host.stdout.contains("[PASS]"), "{}", host.stdout);
    assert!(!host.stdout.contains("schedules:"), "{}", host.stdout);
}

#[test]
fn random_testing_passes_without_claiming_to_be_exhaustive() {
    let (rc, report) = check_json(FINISHES, &["-s", "8"]);
    assert_eq!((rc, report.verdict), (0, Verdict::Pass));
    assert!(!report.exploration.exhaustive);
    assert_eq!(report.schedules_explored, 8);
    let (_, host) = check(FINISHES, &["-s", "8"]);
    assert!(host.stdout.contains("other schedules were not tried"));
    assert!(!host.stdout.contains("Every behaviour"));
}

#[test]
fn auto_mode_says_what_it_covered() {
    let (rc, report) = check_json(FINISHES, &["--mode", "auto"]);
    assert_eq!((rc, report.verdict), (0, Verdict::Pass));
    assert!(report.exploration.exhaustive);

    // The search is cut and the random schedules stop before the bug: not a pass.
    let args = [
        "--mode",
        "auto",
        "--max-states",
        "5",
        "-s",
        "4",
        "--max-steps",
        "20",
    ];
    let (rc, report) = check_json(&counter(1000), &args);
    assert_eq!((rc, report.verdict), (3, Verdict::Incomplete));
    assert_eq!(report.limits[0].limit, LimitKind::States);
    assert_eq!(report.schedules_explored, 4);
    let (_, host) = check(&counter(1000), &args);
    assert!(
        host.stdout.contains("sampled with 4 random schedule(s)"),
        "{}",
        host.stdout
    );
}

#[test]
fn a_check_whose_runs_are_all_discarded_is_not_a_pass() {
    for mode in [
        &["-s", "5"][..],
        &["--sch-feedbackpct", "-s", "5"],
        &["--mode", "pex"],
        &["--dpor", "--no-liveness"],
        &["--default-buffer", "bag", "-s", "5"],
        &["--mode", "pex", "--default-buffer", "bag"],
        &["--mode", "auto"],
    ] {
        let (rc, report) = check_json(DISCARDED, mode);
        assert_eq!(
            (rc, report.verdict),
            (3, Verdict::AllRunsDiscarded),
            "{mode:?}"
        );
        assert!(!report.ok);
    }
}

#[test]
fn expect_bug_never_succeeds_without_a_bug() {
    for mode in [
        &["-s", "5"][..],
        &["--mode", "pex"],
        &["--dpor", "--no-liveness"],
    ] {
        let args = [mode, &["--expect-bug"]].concat();
        let (rc, report) = check_json(FINISHES, &args);
        assert_eq!(
            (rc, report.verdict),
            (1, Verdict::ExpectedBugNotFound),
            "{args:?}"
        );
        assert!(report.bug.is_none() && report.bugs_found == 0, "{args:?}");

        let (rc, report) = check_json(DISCARDED, &args);
        assert_ne!(rc, 0, "{args:?}: {report:?}");
        assert!(report.bug.is_none(), "{args:?}");
    }
    // An endless loop is a limit, so it is not the expected bug either.
    let spin = "machine Main { start state S { entry { while (true) { } } } }";
    for mode in [&["-s", "1"][..], &["--mode", "pex"]] {
        let args = [mode, &["--expect-bug"]].concat();
        let (rc, report) = check_json(spin, &args);
        assert_eq!((rc, report.verdict), (3, Verdict::Incomplete), "{args:?}");
        assert_eq!(report.limits[0].limit, LimitKind::Instructions, "{args:?}");
        assert!(report.bug.is_none(), "{args:?}");
    }
    let (rc, report) = check_json(&counter(5), &["--mode", "pex", "--expect-bug"]);
    assert_eq!((rc, report.verdict, report.ok), (0, Verdict::Bug, true));
}

#[test]
fn the_reported_replay_argument_reproduces_the_run() {
    for strategy in [
        "mixed",
        "random",
        "pct:3",
        "fairpct:3",
        "pos",
        "probabilistic",
    ] {
        for seed in ["1", "77", "4096"] {
            let args = [
                "--no-shrink",
                "--seed",
                seed,
                "--strategy",
                strategy,
                "-s",
                "200",
            ];
            let (rc, first) = check_json(RACE, &args);
            assert_eq!(rc, 1, "{args:?}");
            let bug = first.bug.expect("a bug");
            let replay = first.replay.expect("a replay argument");

            // The seed of the check must not matter, nor the number of schedules.
            let args = [
                "--no-shrink",
                "--seed",
                "5",
                "--strategy",
                &replay,
                "-s",
                "9",
            ];
            let (rc, again) = check_json(RACE, &args);
            assert_eq!(rc, 1, "{strategy} {seed} {replay}");
            let same = again.bug.expect("the same bug");
            assert_eq!(
                (&same.message, same.original_steps, &same.state),
                (&bug.message, bug.original_steps, &bug.state),
                "{strategy} {seed} {replay}"
            );
            assert_eq!(again.schedules_explored, 1);
        }
    }
}

#[test]
fn without_a_strategy_the_mix_runs() {
    for seed in ["0", "1", "2", "3"] {
        let args = ["--no-shrink", "--seed", seed, "-s", "50"];
        let (rc, default) = check_json(RACE, &args);
        let (_, mixed) = check_json(RACE, &[&args[..], &["--strategy", "mixed"]].concat());
        assert_eq!(rc, 1);
        assert_eq!(default.replay, mixed.replay);
        assert_eq!(default.schedules_explored, mixed.schedules_explored);
    }
}

const HOT_FOR: &str = r#"
    event eReq; event eResp; event eNext: int;
    spec Reply observes eReq, eResp {
        start cold state Idle { on eReq goto Waiting; }
        hot state Waiting { on eResp goto Idle; }
    }
    machine Main {
        start state S {
            entry { announce eReq; send this, eNext, 0; }
            on eNext do (n: int) {
                if (n < 300) { send this, eNext, n + 1; } else { announce eResp; }
            }
        }
    }
    test tc {
      system { Main };
      main Main;
      check Reply;
    }
"#;

#[test]
fn the_liveness_threshold_follows_the_fair_step_bound_and_only_fair_schedulers() {
    // Hot for about 300 steps. The threshold is half the fair bound: 5000, then 200.
    let (rc, report) = check_json(HOT_FOR, &["-s", "3", "--max-steps", "1000"]);
    assert_eq!((rc, report.verdict), (0, Verdict::Pass));
    let liveness = report.liveness.expect("hot states");
    assert_eq!(liveness.infinite_runs, InfiniteRunCheck::Threshold);
    assert_eq!(liveness.threshold, Some(5000));

    let args = ["-s", "3", "--max-steps", "400,400"];
    let (rc, report) = check_json(HOT_FOR, &args);
    assert_eq!((rc, report.verdict), (1, Verdict::Bug));

    // PCT may starve a machine for ever, so a long wait proves nothing.
    let (rc, report) = check_json(HOT_FOR, &[&args[..], &["--strategy", "pct:2"]].concat());
    assert_eq!((rc, report.verdict), (0, Verdict::Pass));
    let liveness = report.liveness.expect("hot states");
    assert_eq!(liveness.infinite_runs, InfiniteRunCheck::NotChecked);

    let (rc, _) = check(HOT_FOR, &["--max-steps", "400,300"]);
    assert_eq!(rc, 2, "fair schedules cannot have the smaller bound");
}

#[test]
fn exceeding_the_queue_bound_is_a_limit() {
    let src = "event e;
        machine W { start state S { ignore e; } }
        machine Main { start state S { entry { var w: W; w = new W(); send w, e; send w, e; } } }";
    for mode in [
        &["-s", "3"][..],
        &["--mode", "pex"],
        &["--dpor", "--no-liveness"],
    ] {
        let (rc, report) = check_json(src, &[mode, &["--max-queue-size", "1"]].concat());
        assert_eq!((rc, report.verdict), (3, Verdict::Incomplete), "{mode:?}");
        assert_eq!(report.limits[0].limit, LimitKind::Queue, "{mode:?}");
        let (rc, _) = check_json(src, &[mode, &["--max-queue-size", "2"]].concat());
        assert_eq!(rc, 0, "{mode:?}");
    }
}

/// Fails only if the second message is taken first, which a bag allows and a queue does not.
const REORDER: &str = r#"
    event eFirst;
    event eSecond;
    machine Receiver {
        var sawFirst: bool;
        start state S {
            on eFirst do { sawFirst = true; }
            on eSecond do { assert sawFirst, "wrong order"; }
        }
    }
    machine Main {
        start state S {
            entry {
                var r: Receiver;
                r = new Receiver();
                send r, eFirst;
                send r, eSecond;
            }
        }
    }
"#;

#[test]
fn every_mode_uses_the_default_buffer_that_was_asked_for() {
    for mode in [
        &[][..],
        &["--mode", "bugfinding"],
        &["--strategy", "pct"],
        &["--strategy", "fairpct"],
        &["--strategy", "pos"],
        &["--strategy", "probabilistic", "-j", "2"],
        &["--mode", "feedbackpct"],
        &["--sch-feedbackpct"],
        &["--mode", "pex"],
        &["--bfs"],
        &["--iddfs"],
        &["--symmetry"],
        &["--scalarset"],
        &["--mode", "auto"],
        // Too few states for the search, so the bug is left to the random schedules.
        &["--mode", "auto", "--max-states", "2"],
    ] {
        let bag = &["--default-buffer", "bag"][..];
        for args in [[mode, bag].concat(), [bag, mode].concat()] {
            let (rc, report) = check_json(REORDER, &args);
            assert_eq!((rc, report.verdict), (1, Verdict::Bug), "{args:?}");
            assert_eq!(report.default_buffer, "bag", "{args:?}");
        }
        for kind in [&[][..], &["--default-buffer", "perSender"]] {
            let args = [mode, kind].concat();
            let (rc, report) = check_json(REORDER, &args);
            assert_ne!((rc, report.verdict), (1, Verdict::Bug), "{args:?}");
            let expected = kind.last().unwrap_or(&"queue");
            assert_eq!(report.default_buffer, *expected, "{args:?}");
        }
        // What a machine declares goes before the default.
        let declared = REORDER.replace("machine Receiver {", "machine Receiver [buffer = bag] {");
        assert_ne!(declared, REORDER);
        let (rc, report) = check_json(&declared, mode);
        assert_eq!((rc, report.verdict), (1, Verdict::Bug), "{mode:?}");
        let declared = REORDER.replace("machine Receiver {", "machine Receiver [buffer = queue] {");
        let (rc, report) = check_json(&declared, &[mode, &["--default-buffer", "bag"]].concat());
        assert_ne!((rc, report.verdict), (1, Verdict::Bug), "{mode:?}");
    }
}

#[test]
fn a_bug_that_needs_a_bag_is_shrunk_and_replayed_with_the_bag() {
    let (_, host) = check(REORDER, &["--default-buffer", "bag"]);
    let line = host
        .stdout
        .lines()
        .find_map(|l| l.trim().strip_prefix("Replay:"))
        .expect("a line that says how to replay the bug");
    let replay: Vec<&str> = line.split_whitespace().collect();
    assert_eq!(replay[..2], ["--default-buffer", "bag"]);
    // The shrunk schedule: Main sends both, Receiver starts, Receiver takes the second message.
    assert!(host.stdout.contains("3 shrunk step(s)"), "{}", host.stdout);
    assert!(
        host.stdout.contains("dequeue Receiver(1) event=eSecond"),
        "{}",
        host.stdout
    );

    let (rc, report) = check_json(REORDER, &replay);
    assert_eq!((rc, report.schedules_explored), (1, 1));
    assert!(report.bug.unwrap().message.contains("wrong order"));
}
