//! What a test says about itself: `expect violation X;` and `reachable name: e;`. The verdicts for
//! each engine are in `Tst/runtime/expected_*.p` and `Tst/runtime/reachable_in_test*.p`; here are
//! the reports, the exit codes and the options of `p check`.

use p_checker::{CheckReport, CheckRunReport, Verdict};
use p_driver::{MemHost, run_cli};
use serde_json::{Value, json};

const MODES: [&str; 5] = ["bugfinding", "pex", "bfs", "iddfs", "auto"];

fn check(src: &str, extra: &[&str]) -> (i32, MemHost) {
    let mut host = MemHost::new();
    host.add_file("/work/Model.p", src);
    let args = ["check", "-pf", "/work/Model.p", "-s", "30"];
    let args: Vec<String> = args.iter().chain(extra).map(|a| a.to_string()).collect();
    let rc = run_cli(args, &mut host);
    (rc, host)
}

fn reports(src: &str, extra: &[&str]) -> (i32, Vec<CheckReport>) {
    let (rc, host) = check(src, &[extra, &["--json"]].concat());
    let run: CheckRunReport = serde_json::from_str(&host.stdout)
        .unwrap_or_else(|e| panic!("{e}: {} {}", host.stdout, host.stderr));
    assert_eq!(run.ok, rc == 0, "{extra:?}: {}", host.stdout);
    (rc, run.reports)
}

fn report(src: &str, extra: &[&str]) -> (i32, CheckReport) {
    let (rc, mut reports) = reports(src, extra);
    assert_eq!(reports.len(), 1);
    (rc, reports.remove(0))
}

/// The driver adds `n` numbers from 0 to 2. `Few` fails at a 2, and the driver itself if it draws
/// a 1 first.
fn model(tests: &str) -> String {
    format!(
        "
event eAdd: int;
machine Counter {{
  var count: int;
  start state S {{ on eAdd do (n: int) {{ count += n; }} }}
}}
machine Driver(n: int) {{
  start state S {{
    entry {{
      var counter = new Counter();
      for (i in 0 ..< n) {{
        var x = choose(2);
        send counter, eAdd, x;
        assert i > 0 || x != 1, \"one\";
      }}
    }}
  }}
}}
spec Few observes eAdd {{ start state S {{ on eAdd do (n: int) {{ assert n < 2, \"two\"; }} }} }}
invariant small: forall (c: Counter) :: c.count < 4;
invariant positive: forall (c: Counter) :: c.count >= 0;
reachable three: exists (c: Counter) :: c.count == 3;
{tests}
"
    )
}

#[test]
fn a_violation_that_is_found_makes_the_test_pass() {
    let src = model("test tc { system { Counter }; main Driver(2); expect violation small; }");
    for mode in MODES {
        let (rc, host) = check(&src, &["--mode", mode]);
        assert_eq!(rc, 0, "{mode}: {}", host.stdout);
        for line in [
            "[PASS] tc (mode: ",
            "The test expects a violation of invariant `small`, and it was found. It checks nothing else.",
            "  - invariant small: VIOLATED, evaluated ",
            "Bug (invariant_violation): Invariant 'small' is false for c = Counter(1), c.count = 4",
            "Location: /work/Model.p:20:",
        ] {
            assert!(
                host.stdout.contains(line),
                "{mode}, {line}: {}",
                host.stdout
            );
        }
        // Nothing about the rest: it is not what the test is for.
        for word in ["Not evaluated", "positive", "three", "was explored"] {
            assert!(
                !host.stdout.contains(word),
                "{mode}, {word}: {}",
                host.stdout
            );
        }
    }
}

#[test]
fn a_violation_that_is_not_found_makes_the_test_fail() {
    let src = model("test tc { system { Counter }; main Driver(1); expect violation small; }");
    for mode in MODES {
        let (rc, host) = check(&src, &["--mode", mode]);
        assert_eq!(rc, 1, "{mode}: {}", host.stdout);
        assert!(host.stdout.contains("[FAIL] tc (mode: "), "{}", host.stdout);
        let why = if mode == "bugfinding" {
            "`small`, but none of the 30 schedule(s) showed one. It checks nothing else."
        } else {
            "`small`, but no behaviour of the model shows one. It checks nothing else."
        };
        assert!(host.stdout.contains(why), "{mode}: {}", host.stdout);
        // The bug that the check met, once.
        let other = "Another bug on the way: Assertion failed in Driver(0): one";
        assert_eq!(
            host.stdout.matches(other).count(),
            1,
            "{mode}: {}",
            host.stdout
        );
        assert!(!host.stdout.contains("\nBug ("), "{mode}: {}", host.stdout);
    }
}

#[test]
fn the_json_report_says_what_was_expected() {
    let tests = "test tc { system { Counter }; main Driver(1); check Few; expect violation Few; }";
    for mode in MODES {
        let (rc, host) = check(&model(tests), &["--mode", mode, "--json"]);
        let run: Value = serde_json::from_str(&host.stdout).unwrap();
        let report = &run["reports"][0];
        assert_eq!((rc, &run["ok"]), (0, &json!(true)), "{mode}: {run}");
        assert_eq!(
            (&report["ok"], &report["verdict"], &report["bugs_found"]),
            (&json!(true), &json!("bug"), &json!(1)),
            "{mode}: {report}"
        );
        assert_eq!(report["bug"]["category"], "assertion_failure", "{report}");
        let expected = &report["expected_violation"];
        assert_eq!(
            (&expected["name"], &expected["kind"]),
            (&json!("Few"), &json!("spec")),
            "{report}"
        );
        for bug in expected["other_bugs"].as_array().into_iter().flatten() {
            assert_eq!(
                bug["message"], "Assertion failed in Driver(1): one",
                "{report}"
            );
            assert_eq!(bug["category"], "assertion_failure", "{report}");
        }
        assert!(report.get("not_evaluated").is_none(), "{report}");
    }
    // A report without an expectation does not have the field.
    let tests = "test tc { system { Counter }; main Driver(1); check Few; }";
    let (_, host) = check(&model(tests), &["--json"]);
    assert!(
        !host.stdout.contains("expected_violation"),
        "{}",
        host.stdout
    );
}

#[test]
fn the_other_views_say_the_same() {
    let tests = "
test tcFound { system { Counter }; main Driver(2); expect violation small; }
test tcNot { system { Counter }; main Driver(1); expect violation small; }";
    let src = model(tests);
    let (rc, host) = check(&src, &["--ndjson"]);
    let last: Vec<Value> = (host.stdout.lines())
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .filter(|l| l.get("verdict").is_some())
        .collect();
    let verdicts: Vec<_> = last.iter().map(|r| (&r["ok"], &r["verdict"])).collect();
    assert_eq!(rc, 1);
    assert_eq!(
        verdicts,
        [
            (&json!(true), &json!("bug")),
            (&json!(false), &json!("expected_bug_not_found"))
        ]
    );

    let (_, host) = check(&src, &["--mermaid", "-tc", "tcFound"]);
    assert!(host.stdout.contains("Invariant 'small'"), "{}", host.stdout);
    let (_, host) = check(&src, &["--mermaid", "-tc", "tcNot"]);
    assert!(host.stdout.contains("tcNot failed"), "{}", host.stdout);

    let (rc, host) = check(&src, &["--legacy-output", "-o", "/out", "-tc", "tcNot"]);
    assert_eq!(rc, 1);
    let log = (host.files.iter())
        .find(|(name, _)| name.to_string().ends_with("_0_0.txt"))
        .map(|(_, text)| text.to_string())
        .expect("a log");
    assert!(
        log.contains("The test expects a violation of invariant `small`, but"),
        "{log}"
    );
}

/// The printed options run the same schedule again. They name `--invariants` only if it was given:
/// with it, the replay would evaluate the axioms as well.
#[test]
fn the_printed_replay_finds_the_violation_again() {
    let src = model("test tc { system { Counter }; main Driver(2); expect violation small; }");
    for given in [&[][..], &["--invariants"]] {
        let (_, host) = check(&src, given);
        let bug = |out: &str| {
            out.lines()
                .find(|l| l.starts_with("Bug"))
                .map(str::to_string)
        };
        let line = (host.stdout.lines())
            .find_map(|l| l.trim().strip_prefix("Replay:"))
            .expect("the report says how to repeat the run");
        let options: Vec<&str> = line.split_whitespace().collect();
        assert_eq!(
            options.contains(&"--invariants"),
            !given.is_empty(),
            "{line}"
        );
        let (rc, again) = check(&src, &options);
        assert_eq!(rc, 0, "{}", again.stdout);
        assert!(again.stdout.contains("schedules: 1,"), "{}", again.stdout);
        assert!(bug(&host.stdout).is_some());
        assert_eq!(bug(&host.stdout), bug(&again.stdout));
    }
}

/// Each variant is a test of its own.
#[test]
fn every_variant_has_to_show_the_violation() {
    let src = model(
        "test tc(n: int in [1, 2, 3]) { system { Counter }; main Driver(n); expect violation small; }",
    );
    for mode in MODES {
        let (rc, reports) = reports(&src, &["--mode", mode]);
        let results: Vec<_> = (reports.iter())
            .map(|r| (r.test_case.as_str(), r.verdict, r.ok))
            .collect();
        assert_eq!(rc, 1);
        assert_eq!(
            results,
            [
                ("tc_n_1", Verdict::ExpectedBugNotFound, false),
                ("tc_n_2", Verdict::Bug, true),
                ("tc_n_3", Verdict::Bug, true),
            ],
            "{mode}"
        );
    }
    assert_eq!(check(&src, &["-tc", "tc_n_2"]).0, 0);
}

/// A test that breaks an invariant on purpose is no test of the others: what it sees does not
/// count for them.
#[test]
fn a_test_that_expects_a_violation_does_not_stand_in_for_another() {
    let breaks = "test tcBreaks { system { Counter }; main Driver(2); expect violation small; }";
    let ok = "test tcFine { system { Counter }; main Driver(0); }";
    let (rc, both) = reports(
        &model(&format!("{breaks}\n{ok}")),
        &["--invariants", "--mode", "pex"],
    );
    assert_eq!((rc, both[0].verdict, both[0].ok), (1, Verdict::Bug, true));
    let names = |r: &CheckReport| -> Vec<String> {
        r.properties.iter().map(|p| p.name.to_string()).collect()
    };
    assert_eq!(names(&both[0]), ["small"]);
    // `tcBreaks` gets to a counter of 3, but only `tcFine` is asked for `three`.
    assert_eq!(names(&both[1]), ["small", "positive", "three"]);
    assert_eq!(both[1].verdict, Verdict::NotReached);
    assert!(both[1].properties[2].reached_by.is_none(), "{both:?}");

    // With only such tests, nothing is left to be checked.
    let (rc, one) = report(&model(breaks), &["--invariants"]);
    assert_eq!((rc, one.verdict, one.ok), (0, Verdict::Bug, true));

    // `tcBreaks` shows where `few` is false, and nobody checks it where it should hold.
    let src = "
event e;
machine Loud { start state S { entry { send this, e; } ignore e; } }
spec Few observes e { var n: int; start state S { on e do { n += 1; } } }
invariant few: Few.n < 1;
test tcBreaks { system { Loud }; main Loud; check Few; expect violation few; }
test tcPlain { system { Loud }; main Loud; }";
    let (rc, both) = reports(src, &["--invariants", "--mode", "pex"]);
    let verdicts = (both[0].verdict, both[1].verdict);
    assert_eq!(rc, 3);
    assert_eq!(verdicts, (Verdict::Bug, Verdict::InvariantsNotChecked));
    assert!(both[1].properties[0].checked_by.is_none(), "{both:?}");
}

#[test]
fn a_reachable_in_a_test_needs_no_option() {
    let tests = "
test tcTwo { system { Counter }; main Driver(1); check Few; reachable two: exists (c: Counter) :: c.count == 2; }
test tcFour { system { Counter }; main Driver(1); reachable four: exists (c: Counter) :: c.count == 4; }
test tcNone { system { Counter }; main Driver(0); reachable zero: exists (c: Counter) :: c.count == 0; }";
    let src = model(tests);
    for mode in MODES {
        let (rc, host) = check(&src, &["--mode", mode, "-tc", "tcNone"]);
        assert_eq!(rc, 0, "{mode}: {}", host.stdout);
        for line in [
            "[PASS] tcNone",
            "  - reachable zero: reached, evaluated ",
            // Only what stands outside of the tests needs the option.
            "Not evaluated: 2 `invariant`, 1 `reachable` declaration(s).",
        ] {
            assert!(
                host.stdout.contains(line),
                "{mode}, {line}: {}",
                host.stdout
            );
        }
        // Only the driver's own `assert` can fail in `tcFour`, and a bug is worse.
        let (rc, host) = check(&src, &["--mode", mode, "-tc", "tcFour"]);
        assert_eq!(rc, 1, "{mode}: {}", host.stdout);
        assert!(
            host.stdout.contains("reachable four: NOT REACHED"),
            "{mode}: {}",
            host.stdout
        );
    }

    let (_, all) = reports(&src, &["--invariants", "--mode", "pex"]);
    let of = |i: usize| -> Vec<String> {
        all[i]
            .properties
            .iter()
            .map(|p| p.name.to_string())
            .collect()
    };
    assert!(of(0).contains(&"two".to_string()) && !of(0).contains(&"four".to_string()));
    assert_eq!(of(2), ["small", "positive", "three", "zero"]);
}

/// A `reachable` in a test is about that test: another one with the same name cannot help it.
#[test]
fn a_reachable_in_a_test_has_to_be_reached_by_that_test() {
    let src = "
event eAdd;
machine C { var n: int; start state S { on eAdd do { n += 1; } } }
machine D(n: int) { start state S { entry { var c = new C(); for (i in 0 ..< n) { send c, eAdd; } } } }
test tcYes { system { C }; main D(1); reachable one: exists (c: C) :: c.n == 1; }
test tcNo { system { C }; main D(0); reachable one: exists (c: C) :: c.n == 1; }
test tcEach(n: int in [0, 1]) { system { C }; main D(n); reachable one: exists (c: C) :: c.n == 1; }";
    for mode in MODES {
        for extra in [&[][..], &["--invariants"]] {
            let (rc, all) = reports(src, &[&["--mode", mode][..], extra].concat());
            let results: Vec<_> = all
                .iter()
                .map(|r| (r.test_case.as_str(), r.verdict))
                .collect();
            assert_eq!(rc, 1);
            assert_eq!(
                results,
                [
                    ("tcYes", Verdict::Pass),
                    ("tcNo", Verdict::NotReached),
                    ("tcEach_n_0", Verdict::NotReached),
                    ("tcEach_n_1", Verdict::Pass),
                ],
                "{mode} {extra:?}"
            );
            assert!(all[1].properties[0].reached_by.is_none(), "{mode}: {all:?}");
        }
    }
}

/// A test that does not check a spec cannot evaluate what reads it. That is no pass, and no other
/// test can make up for it.
#[test]
fn what_cannot_be_evaluated_is_no_pass() {
    let src = |tests: &str| {
        format!(
            "event eAdd: int;
machine C {{ var n: int; start state S {{ on eAdd do (k: int) {{ n += k; }} }} }}
machine D {{ start state S {{ entry {{ send new C(), eAdd, 2; }} }} }}
spec Sum observes eAdd {{ var total: int; start state S {{ on eAdd do (k: int) {{ total += k; }} }} }}
invariant same: forall (c: C) :: c.n == Sum.total;
invariant waiting: forall (e: eAdd) :: !unsent e;
{tests}"
        )
    };
    let with_sum = "test tcSum { system { C }; main D; check Sum; ";
    let without = "test tcNoSum { system { C }; main D; ";
    let cases = [
        (with_sum, "expect violation same;", 0, Verdict::Bug, None),
        (
            with_sum,
            "reachable two: Sum.total == 2;",
            0,
            Verdict::Pass,
            None,
        ),
        (
            without,
            "expect violation same;",
            3,
            Verdict::InvariantsNotChecked,
            Some("it reads spec `Sum`, which test `tcNoSum` does not check"),
        ),
        (
            without,
            "reachable two: Sum.total == 2;",
            3,
            Verdict::InvariantsNotChecked,
            Some("it reads spec `Sum`, which test `tcNoSum` does not check"),
        ),
        (
            with_sum,
            "expect violation waiting;",
            3,
            Verdict::InvariantsNotChecked,
            Some("it only speaks of `unsent` messages"),
        ),
    ];
    for mode in MODES {
        for (test, clause, code, verdict, reason) in cases {
            let (rc, report) = report(&src(&format!("{test}{clause} }}")), &["--mode", mode]);
            assert_eq!(
                (rc, report.verdict),
                (code, verdict),
                "{mode} {clause}: {report:?}"
            );
            let found = report.properties[0].reason.as_deref();
            assert_eq!(
                found.is_some(),
                reason.is_some(),
                "{mode} {clause}: {found:?}"
            );
            let expected = reason.unwrap_or_default();
            assert!(
                found.unwrap_or_default().starts_with(expected),
                "{mode} {clause}: {found:?}"
            );
        }
        // The first test evaluates `two`, the second one cannot.
        let clause = "reachable two: Sum.total == 2; }";
        let tests = format!("{with_sum}{clause}\n{without}{clause}");
        let (rc, both) = reports(&src(&tests), &["--mode", mode]);
        let verdicts: Vec<_> = both.iter().map(|r| r.verdict).collect();
        let expected = [Verdict::Pass, Verdict::InvariantsNotChecked];
        assert_eq!((rc, &verdicts[..]), (3, &expected[..]), "{mode}");
        assert!(
            both[1].properties[0].checked_by.is_none(),
            "{mode}: {both:?}"
        );
    }
}

#[test]
fn feedback_guided_testing_refuses_what_it_cannot_do() {
    let tests = "
test tcBreaks { system { Counter }; main Driver(2); expect violation small; }
test tcReach { system { Counter }; main Driver(0); reachable zero: exists (c: Counter) :: c.count == 0; }
test tcPlain { system { Counter }; main Driver(0); }";
    let src = model(tests);
    for (test, works) in [("tcBreaks", false), ("tcReach", false), ("tcPlain", true)] {
        let (rc, host) = check(&src, &["--mode", "feedbackpct", "-tc", test]);
        assert_eq!(
            rc,
            if works { 0 } else { 2 },
            "{test}: {} {}",
            host.stdout,
            host.stderr
        );
        let message = format!("error: test '{test}' has an `expect violation` or a `reachable`");
        assert_eq!(host.stderr.contains(&message), !works, "{}", host.stderr);
    }
    let (rc, _) = check(&src, &["--mode", "feedbackpct"]);
    assert_eq!(rc, 2);
}

#[test]
fn mutation_testing_leaves_out_tests_that_expect_a_violation() {
    let breaks = "test tcBreaks { system { Counter }; main Driver(2); expect violation small; }";
    let plain = "test tcPlain { system { Counter }; main Driver(1); check Few; }";
    let left_out = "note: mutation testing leaves out test 'tcBreaks', which expects a violation";
    let (_, host) = check(
        &model(&format!("{breaks}\n{plain}")),
        &["--mutation", "--json"],
    );
    let run: Value = serde_json::from_str(&host.stdout).unwrap();
    let names: Vec<_> = (run["reports"].as_array().unwrap().iter())
        .map(|r| r["test_case"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["tcPlain"], "{run}");
    assert!(host.stderr.contains(left_out), "{}", host.stderr);

    let (rc, host) = check(&model(breaks), &["--mutation"]);
    assert_eq!(rc, 2);
    assert!(host.stderr.contains(left_out), "{}", host.stderr);
    assert!(
        host.stderr.contains("no test is left for mutation testing"),
        "{}",
        host.stderr
    );
}

/// `--expect-bug` asks the same as the test, so it changes nothing.
#[test]
fn the_option_for_an_expected_bug_agrees_with_the_test() {
    let test = |n: u32| {
        model(&format!(
            "test tc {{ system {{ Counter }}; main Driver({n}); expect violation small; }}"
        ))
    };
    for mode in MODES {
        let with = &["--mode", mode, "--expect-bug"];
        let (rc, found) = report(&test(2), with);
        assert_eq!((rc, found.verdict), (0, Verdict::Bug), "{mode}");
        let (rc, not) = report(&test(1), with);
        assert_eq!(
            (rc, not.verdict),
            (1, Verdict::ExpectedBugNotFound),
            "{mode}"
        );
    }
}

/// The result does not depend on the number of threads.
#[test]
fn several_workers_find_the_same() {
    let tests = "
test tcSmall { system { Counter }; main Driver(2); expect violation small; }
test tcFew { system { Counter }; main Driver(2); check Few; expect violation Few; }
test tcNot { system { Counter }; main Driver(1); expect violation small; }";
    for mode in ["bugfinding", "pex", "auto"] {
        let args = ["--mode", mode, "--no-liveness", "-j", "4"];
        let (rc, all) = reports(&model(tests), &args);
        let results: Vec<_> = all.iter().map(|r| (r.verdict, r.ok)).collect();
        assert_eq!(rc, 1);
        assert_eq!(
            results,
            [
                (Verdict::Bug, true),
                (Verdict::Bug, true),
                (Verdict::ExpectedBugNotFound, false)
            ],
            "{mode}"
        );
        let others = &all[2].expected_violation.as_ref().unwrap().other_bugs;
        assert_eq!(others.len(), 1, "{mode}: {others:?}");
    }
}

/// The report lists a few of the other bugs, each once.
#[test]
fn the_list_of_other_bugs_is_short() {
    let src = "
event e;
machine D { start state S { entry { var x = choose(9); assert x > 8, format(\"bug {0}\", x); } } }
invariant never: forall (d: D) :: true;
test tc { system { D }; main D; expect violation never; }";
    for mode in ["pex", "bfs", "bugfinding"] {
        let (rc, report) = report(src, &["--mode", mode, "-s", "200"]);
        assert_eq!(
            (rc, report.verdict),
            (1, Verdict::ExpectedBugNotFound),
            "{mode}"
        );
        let others = report.expected_violation.unwrap().other_bugs;
        let mut messages: Vec<_> = others.iter().map(|b| b.message.clone()).collect();
        messages.sort();
        messages.dedup();
        assert_eq!((others.len(), messages.len()), (5, 5), "{mode}: {others:?}");
    }
}

/// Every mode, and several workers. An exhaustive search uses them only if it does not look for
/// cycles.
const RUNS: [&[&str]; 9] = [
    &["--mode", "bugfinding"],
    &["--mode", "bugfinding", "-j", "4"],
    &["--mode", "pex"],
    &["--mode", "pex", "-j", "4"],
    &["--mode", "pex", "-j", "4", "--no-liveness"],
    &["--mode", "bfs", "-j", "4", "--no-liveness"],
    &["--mode", "bfs"],
    &["--mode", "iddfs"],
    &["--mode", "auto"],
];

#[test]
fn a_bug_at_the_start_or_the_end_of_a_run_is_another_bug() {
    let src = "
event e;
machine Early { start state S { entry { assert false, \"early\"; } } }
machine Stuck { start state S { entry { receive { case e: { } } } } }
machine Loud { start state S { entry { send this, e; } ignore e; } }
spec Bad observes e { start state S { entry { assert false, \"bad\"; } ignore e; } }
spec Good observes e { start state S { ignore e; } }
spec Hot observes e { start hot state S { ignore e; } }
test tcEarly { system { Early, Loud }; main Early; check Good; expect violation Good; }
test tcStuck { system { Stuck, Loud }; main Stuck; check Good; expect violation Good; }
test tcBad { system { Loud }; main Loud; check Good, Bad; expect violation Good; }
test tcHot { system { Loud }; main Loud; check Good, Hot; expect violation Good; }";
    let bugs = [
        ("tcEarly", "Assertion failed in Early(1): early"),
        (
            "tcStuck",
            "Deadlock detected: machine Stuck(1) is stuck in state 'S', waiting in `receive` for e",
        ),
        ("tcBad", "Assertion failed in Bad(0): bad"),
        ("tcHot", "Hot("),
    ];
    for run in RUNS {
        for (test, message) in bugs {
            let (rc, report) = report(src, &[run, &["-tc", test]].concat());
            let found = (rc, report.verdict);
            assert_eq!(found, (1, Verdict::ExpectedBugNotFound), "{run:?} {test}");
            let others = report.expected_violation.unwrap().other_bugs;
            let messages: Vec<&str> = others.iter().map(|b| b.message.as_str()).collect();
            assert_eq!(messages.len(), 1, "{run:?} {test}: {messages:?}");
            assert!(
                messages[0].contains(message),
                "{run:?} {test}: {messages:?}"
            );
        }
    }
}

#[test]
fn a_test_that_expects_a_spec_to_fail_evaluates_no_invariant() {
    // `none` is false long before the spec fails.
    let tests = "
invariant none: forall (c: Counter) :: false;
test tc { system { Counter }; main Driver(2); check Few; expect violation Few; }";
    for run in RUNS {
        let (rc, report) = report(&model(tests), &[run, &["--invariants"]].concat());
        assert_eq!((rc, report.verdict), (0, Verdict::Bug), "{run:?}");
        assert!(
            report.properties.is_empty(),
            "{run:?}: {:?}",
            report.properties
        );
    }
}

/// What a test expects or has in its block is about this test, so it does not help that another
/// one checks the spec that it reads.
#[test]
fn no_other_test_checks_the_spec_in_place_of_this_one() {
    let src = "
event e;
machine Loud { start state S { entry { send this, e; } ignore e; } }
spec Few observes e { var n: int; start state S { on e do { n += 1; } } }
invariant small: Few.n < 5;
test tcWith { system { Loud }; main Loud; check Few; reachable one: Few.n == 1; }
test tcExpect { system { Loud }; main Loud; expect violation small; }
test tcReach { system { Loud }; main Loud; reachable one: Few.n == 1; }";
    for run in RUNS {
        let (rc, reports) = reports(src, &[run, &["--invariants"]].concat());
        assert_eq!(rc, 3, "{run:?}");
        let verdicts: Vec<Verdict> = reports.iter().map(|r| r.verdict).collect();
        let unchecked = Verdict::InvariantsNotChecked;
        assert_eq!(verdicts, [Verdict::Pass, unchecked, unchecked], "{run:?}");
        for (report, name) in [(&reports[1], "small"), (&reports[2], "one")] {
            let property = report.properties.iter().find(|p| p.name == name).unwrap();
            let reason = property.reason.as_deref().unwrap();
            let text = format!(
                "it reads spec `Few`, which test `{}` does not check",
                report.test_case
            );
            assert_eq!(
                (reason, &property.checked_by),
                (text.as_str(), &None),
                "{run:?}"
            );
        }
    }
}

/// A test without `check` gets a warning, but not if it has something else to say.
#[test]
fn a_test_with_an_expectation_checks_something() {
    let warns = |tests: &str| {
        let mut host = MemHost::new();
        host.add_file("/work/Model.p", model(tests));
        let args = ["compile", "-pf", "/work/Model.p"].map(str::to_string);
        assert_eq!(run_cli(args.to_vec(), &mut host), 0, "{}", host.stderr);
        [host.stdout, host.stderr].concat().contains("tc")
    };
    let test = |rest: &str| format!("test tc {{ system {{ Counter }}; main Driver(2); {rest} }}");
    assert!(warns(&test("")));
    assert!(!warns(&test("expect violation small;")));
    assert!(!warns(&test(
        "reachable two: exists (c: Counter) :: c.count == 2;"
    )));
    assert!(!warns(&test("check Few; expect violation Few;")));
}

/// Several workers share the search only after its first steps. This bug comes later.
#[test]
fn workers_note_what_the_test_does_not_expect() {
    let src = "
event e;
machine C(late: bool) {
  var n: int;
  start state S {
    entry { send this, e; }
    on e do {
      n += 1;
      assert !late || n < 6, \"late\";
      if (n < 6) { send this, e; }
    }
  }
}
machine D { start state S { entry { new C(true); new C(false); new C(false); } } }
invariant never: forall (c: C) :: true;
test tc { system { C }; main D; expect violation never; }";
    for run in RUNS {
        let (rc, report) = report(src, run);
        let found = (rc, report.verdict);
        assert_eq!(found, (1, Verdict::ExpectedBugNotFound), "{run:?}");
        let others = report.expected_violation.unwrap().other_bugs;
        assert_eq!(others.len(), 1, "{run:?}: {others:?}");
        assert!(others[0].message.ends_with("late"), "{run:?}: {others:?}");
    }
}

/// The second part of `--mode auto` is random testing, which gets further than the bounded search.
#[test]
fn both_parts_of_the_automatic_mode_list_other_bugs() {
    let src = "
event e;
machine D {
  var n: int;
  start state S {
    entry { send this, e; }
    on e do { n += 1; assert n < 20, \"late\"; send this, e; }
  }
}
invariant never: forall (d: D) :: true;
test tc { system { D }; main D; expect violation never; }";
    let others = |mode| {
        let (rc, report) = report(src, &["--mode", mode, "--max-depth", "5"]);
        assert_ne!(rc, 0, "{mode}");
        report.expected_violation.unwrap().other_bugs
    };
    assert!(others("pex").is_empty());
    let found = others("auto");
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].message.ends_with("late"), "{found:?}");
}

/// A mutant is caught if the test no longer gets to a state that it has to reach.
#[test]
fn mutation_testing_looks_at_the_reachables_of_a_test() {
    let src = |reachable: &str| {
        format!(
            "
event e;
machine D {{
  var n: int;
  start state S {{ entry {{ send this, e; }} on e do {{ n = 7; }} }}
}}
test tc {{ system {{ D }}; main D; {reachable} }}"
        )
    };
    let killed = |src: &str| {
        let (_, host) = check(src, &["--mutation", "--json"]);
        let run: Value = serde_json::from_str(&host.stdout).unwrap();
        let of = |key: &str| run["reports"][0][key].as_u64().unwrap();
        (of("killed"), of("total_mutants"))
    };
    let (without, all) = killed(&src(""));
    let (with, same) = killed(&src("reachable seven: exists (d: D) :: d.n == 7;"));
    assert_eq!(all, same);
    assert!(with > without, "{with} and {without} of {all}");
}

/// In some runs the key is missing, which is a mistake in the invariant. In others the invariant
/// is false, which is what the test expects.
#[test]
fn an_invariant_can_have_no_value_in_one_run_and_be_false_in_another() {
    let src = "
event e;
machine D {
  var m: map[int, int];
  start state S {
    entry { if (choose()) { m[0] = 0; send this, e; } }
    on e do { m[0] = 5; }
  }
}
invariant low: forall (d: D) :: d.m[0] < 5;
test tc { system { D }; main D; expect violation low; }";
    let mut with_both = 0;
    for run in RUNS {
        let (rc, report) = report(src, run);
        assert_eq!((rc, report.verdict), (0, Verdict::Bug), "{run:?}");
        let low = &report.properties[0];
        assert!(low.describe().contains("low: VIOLATED"), "{run:?}: {low:?}");
        assert_eq!(low.failure, None, "{run:?}");
        with_both += report.expected_violation.unwrap().other_bugs.len();
    }
    // The breadth-first search always meets the missing key first.
    assert!(with_both > 0);
}
