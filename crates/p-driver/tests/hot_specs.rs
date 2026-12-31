#![forbid(unsafe_code)]
//! How often a spec with `hot` states gets into one, and that never is no pass.

use p_checker::{CheckReport, CheckRunReport, HotSpec, Verdict};
use p_driver::{MemHost, run_cli};

/// Runs `p check` on `src`.
fn check(src: &str, extra: &[&str]) -> (i32, MemHost) {
    let mut host = MemHost::new();
    host.add_file("/work/Model.p", src);
    let mut args = vec!["check", "-pf", "/work/Model.p"];
    args.extend_from_slice(extra);
    let args: Vec<String> = args.into_iter().map(str::to_string).collect();
    (run_cli(args, &mut host), host)
}

fn reports(src: &str, extra: &[&str]) -> (i32, Vec<CheckReport>) {
    let (rc, host) = check(src, &[extra, &["--json"]].concat());
    let run: CheckRunReport = serde_json::from_str(&host.stdout).expect(&host.stdout);
    (rc, run.reports)
}

fn report(src: &str, extra: &[&str]) -> (i32, CheckReport) {
    let (rc, mut all) = reports(src, extra);
    assert_eq!(all.len(), 1);
    (rc, all.remove(0))
}

/// A client that asks `asks` times, one after the other. `Answered` is hot while it waits.
fn model(tests: &str) -> String {
    format!(
        "event eAsk: Client;
event eAnswer;
event eStart: int;
machine Client(server: Server, asks: int) {{
    var left: int;
    start state S {{
        entry {{ left = asks; Ask(); }}
        on eAnswer do Ask;
    }}
    fun Ask() {{
        if (left > 0) {{ left -= 1; send server, eAsk, this; }}
    }}
}}
machine Server {{ start state S {{ on eAsk do (c) {{ send c, eAnswer; }} }} }}
machine Driver(asks: int) {{ start state S {{ entry {{ new Client(new Server(), asks); }} }} }}
spec Answered(name: int) observes eAsk, eAnswer {{
    start cold state Quiet {{ on eAsk goto Waits; ignore eAnswer; }}
    hot state Waits {{ on eAnswer goto Quiet; ignore eAsk; }}
}}
spec Never observes eAsk, eAnswer {{
    start state Quiet {{ ignore eAsk, eAnswer; }}
    hot state Waits {{ ignore eAsk, eAnswer; }}
}}
spec Safe observes eAsk {{ start state S {{ ignore eAsk; }} }}
{tests}"
    )
}

fn hot(report: &CheckReport) -> Vec<(&str, u64)> {
    (report.hot_specs().iter())
        .map(|s| (s.name.as_str(), s.became_hot))
        .collect()
}

/// All engines, and the ways to run them with several threads.
const MODES: [&[&str]; 10] = [
    &["--mode", "bugfinding", "-s", "20"],
    &["--mode", "bugfinding", "-s", "20", "-j", "4"],
    &["--mode", "feedbackpct", "-s", "20"],
    &["--mode", "pex"],
    &["--mode", "bfs"],
    &["--mode", "iddfs"],
    &["--mode", "bfs", "-j", "4"],
    &["--mode", "pex", "-j", "4", "--no-liveness"],
    &["--mode", "pex", "--dpor", "--no-liveness"],
    &["--mode", "auto"],
];

#[test]
fn the_report_counts_how_often_a_spec_became_hot() {
    let src = model(
        "test tc { system { Client, Server }; main Driver(3); check Answered(1), Safe, Answered(2); }",
    );
    for mode in MODES {
        let (rc, report) = report(&src, mode);
        assert_eq!((rc, report.verdict), (0, Verdict::Pass), "{mode:?}");
        // The two instances are one spec, and `Safe` has no hot state.
        let hot = hot(&report);
        assert_eq!(hot.len(), 1, "{mode:?}: {hot:?}");
        assert_eq!(hot[0].0, "Answered");
        // Two instances and three questions in each run. An exhaustive search counts each step that
        // it tries, and tries some of them again after others.
        if report.exploration.states.is_none() {
            assert_eq!(hot[0].1, 6 * 20, "{mode:?}");
        } else {
            assert!((6..100).contains(&hot[0].1), "{mode:?}: {hot:?}");
        }
    }
    let (_, host) = check(&src, &["--mode", "pex"]);
    let line = "\n  Spec Answered became hot 8 times.\n";
    assert!(host.stdout.contains(line), "{}", host.stdout);
}

#[test]
fn a_spec_that_never_becomes_hot_is_no_pass() {
    let src =
        model("test tc { system { Client, Server }; main Driver(0); check Answered(1), Safe; }");
    for mode in MODES {
        let (rc, report) = report(&src, mode);
        assert_eq!((rc, report.verdict), (1, Verdict::NotReached), "{mode:?}");
        assert!(!report.ok, "{mode:?}");
        let why = match report.exploration.exhaustive {
            true => "every state was explored, so this test never gets there",
            false => "random testing does not see every state, so more schedules may get there",
        };
        let expected = HotSpec {
            name: "Answered".to_string(),
            became_hot: 0,
            hot_in: None,
            reason: Some(why.to_string()),
        };
        assert_eq!(report.hot_specs(), [expected], "{mode:?}");
        let (_, host) = check(&src, mode);
        assert!(
            host.stdout.starts_with("[NOT REACHED] tc "),
            "{}",
            host.stdout
        );
        let line = format!(
            "\n  Spec Answered never became hot, so its liveness was not checked: {why}.\n"
        );
        assert!(host.stdout.contains(&line), "{mode:?}: {}", host.stdout);
        // No `reachable` is missing.
        assert!(!host.stdout.contains("`reachable`"), "{}", host.stdout);
    }
    let (_, host) = check(&src, &["--mode", "pex", "--mermaid"]);
    let note = "Note over System: tc did not get everywhere that it has to (";
    assert!(host.stdout.contains(note), "{}", host.stdout);
}

/// As for a `reachable`, one test of the command is enough.
#[test]
fn another_test_can_make_it_hot() {
    let src = model(
        "test tcNone { system { Client, Server }; main Driver(0); check Answered(1); }
test tcSome { system { Client, Server }; main Driver(2); check Answered(2); }",
    );
    for mode in ["bugfinding", "pex", "auto"] {
        let (rc, both) = reports(&src, &["--mode", mode, "-s", "5"]);
        assert_eq!(rc, 0, "{mode}: {both:#?}");
        assert!(both.iter().all(|r| r.ok && r.verdict == Verdict::Pass));
        let spec = &both[0].hot_specs()[0];
        assert_eq!(
            (spec.became_hot, spec.hot_in.as_deref()),
            (0, Some("tcSome"))
        );
        assert_eq!(spec.reason, None);
        assert_eq!(both[1].hot_specs()[0].hot_in, None);
    }
    let (_, host) = check(&src, &["--mode", "pex"]);
    let line = "\n  Spec Answered never became hot here; it does in test `tcSome`.\n";
    assert!(host.stdout.contains(line), "{}", host.stdout);

    let (rc, alone) = report(&src, &["--mode", "pex", "-tc", "tcNone"]);
    assert_eq!((rc, alone.verdict), (1, Verdict::NotReached));
    assert_eq!(
        alone.hot_specs()[0].reason.as_deref(),
        Some(
            "every state was explored, so this test never gets there; 1 other test(s) were not run"
        )
    );
    // Each spec counts on its own.
    let src = src.replace("check Answered(1);", "check Answered(1), Never;");
    let (rc, both) = reports(&src, &["--mode", "pex"]);
    assert_eq!((rc, both[0].verdict), (1, Verdict::NotReached));
    let missing: Vec<(&str, bool)> = (both[0].hot_specs().iter())
        .map(|s| (s.name.as_str(), s.is_unreached()))
        .collect();
    assert_eq!(missing, [("Answered", false), ("Never", true)]);
}

/// What a test sees that breaks something on purpose says nothing about the others.
#[test]
fn a_test_that_expects_a_violation_does_not_make_it_hot_for_others() {
    let src = model(
        "machine Deaf { start state S { ignore eAsk; } }
machine Lost { start state S { entry { var s: machine; s = new Deaf(); send s, eAsk, default(Client); } } }
test tcNone { system { Client, Server }; main Driver(0); check Answered(1); }
test tcLost { system { Deaf }; main Lost; check Answered(1); expect violation Answered; }",
    )
    .replace("default(Client)", "new Client(new Server(), 0)")
    .replace("system { Deaf }", "system { Deaf, Client, Server }");
    let (rc, both) = reports(&src, &["--mode", "pex"]);
    assert_eq!(rc, 1);
    assert_eq!(both[0].verdict, Verdict::NotReached);
    assert_eq!((both[1].verdict, both[1].ok), (Verdict::Bug, true));
    assert_eq!(hot(&both[1]), [("Answered", 1)]);
    let (_, host) = check(&src, &["--mode", "pex", "-tc", "tcLost"]);
    let line = "\n  Spec Answered became hot once.\n";
    assert!(host.stdout.contains(line), "{}", host.stdout);

    // Such a test itself fails because it did not find the violation, and says why.
    let src = src.replace("main Lost;", "main Driver(0);");
    let (_, host) = check(&src, &["--mode", "pex", "-tc", "tcLost"]);
    assert!(host.stdout.starts_with("[FAIL] tcLost "), "{}", host.stdout);
    assert!(
        host.stdout
            .contains("Spec Answered never became hot, so its liveness"),
        "{}",
        host.stdout
    );
}

/// A bug or a limit says more than a spec that was never hot.
#[test]
fn other_verdicts_stay() {
    let failing = "machine Wrong { start state S { entry { assert false; } } }
test tc { system { Client, Server, Wrong }; main Wrong; check Answered(1); }";
    let (rc, report) = report(&model(failing), &["--mode", "pex"]);
    assert_eq!((rc, report.verdict), (1, Verdict::Bug));
    let (_, host) = check(&model(failing), &["--mode", "pex"]);
    assert!(!host.stdout.contains("became hot"), "{}", host.stdout);

    let long = "machine Long { var n: int; start state S { entry { goto S2; } }
    state S2 { entry { n += 1; if (n < 50) { send this, eAnswer; } } on eAnswer goto S2; } }
test tc { system { Client, Server, Long }; main Long; check Answered(1); }";
    let (rc, host) = check(&model(long), &["--mode", "pex", "--max-depth", "5"]);
    assert_eq!(rc, 3, "{}", host.stdout);
    assert!(
        host.stdout.starts_with("[INCOMPLETE] tc "),
        "{}",
        host.stdout
    );
    assert!(
        host.stdout.contains(
            "never became hot, so its liveness was not checked: the check did not finish"
        ),
        "{}",
        host.stdout
    );

    // `--expect-bug` asks for a bug, and there is none.
    let quiet = "test tc { system { Client, Server }; main Driver(0); check Answered(1); }";
    let (rc, host) = check(&model(quiet), &["--mode", "pex", "--expect-bug"]);
    assert_eq!(rc, 1);
    assert!(host.stdout.starts_with("[FAIL] tc "), "{}", host.stdout);
}

/// A change of the model after which the spec never waits is noticed.
#[test]
fn mutation_testing_notices_that_a_spec_is_no_longer_hot() {
    let src = "event eAsk;
event eAnswer;
machine Main { start state S {
    entry { if (this == this) { send this, eAsk; } }
    on eAsk do { send this, eAnswer; }
    ignore eAnswer;
} }
spec Answered observes eAsk, eAnswer {
    start state Quiet { on eAsk goto Waits; ignore eAnswer; }
    hot state Waits { on eAnswer goto Quiet; ignore eAsk; }
}
test tc { system { Main }; main Main; check Answered; }";
    let (rc, host) = check(src, &["--mutation", "--json"]);
    let out: serde_json::Value = serde_json::from_str(&host.stdout).expect(&host.stdout);
    let result = &out["reports"][0];
    assert!(result["total_mutants"].as_u64().unwrap() > 0, "{out:#}");
    assert_eq!(result["killed"], result["total_mutants"], "{rc} {out:#}");
}

#[test]
fn the_json_report_has_the_counts() {
    let src = model("test tc { system { Client, Server }; main Driver(1); check Answered(1); }");
    let (_, host) = check(&src, &["--mode", "pex", "--json"]);
    let out: serde_json::Value = serde_json::from_str(&host.stdout).unwrap();
    assert_eq!(
        out["reports"][0]["liveness"],
        serde_json::json!({
            "infinite_runs": "cycles",
            "specs": [{ "name": "Answered", "became_hot": 2 }]
        })
    );
}

/// From one `hot` state to another one, the spec stays hot.
#[test]
fn a_step_between_hot_states_does_not_count() {
    let src = "event eAsk; event eAccept; event eAnswer;
machine Main { start state S {
    entry { send this, eAsk; }
    on eAsk do { send this, eAccept; }
    on eAccept do { send this, eAnswer; }
    ignore eAnswer;
} }
spec Answered observes eAsk, eAccept, eAnswer {
    start state Quiet { on eAsk goto Asked; ignore eAccept, eAnswer; }
    hot state Asked { on eAccept goto Accepted; ignore eAsk, eAnswer; }
    hot state Accepted { on eAnswer goto Quiet; ignore eAsk, eAccept; }
}
test tc { system { Main }; main Main; check Answered; }";
    let (_, report) = report(src, &["--mode", "pex"]);
    assert_eq!(hot(&report), [("Answered", 1)]);
}

/// `--mode auto` goes on with random testing, in three parts, when the exhaustive search stops at a
/// limit.
#[test]
fn all_parts_of_the_automatic_mode_count() {
    let src = |waits: u32| {
        format!(
            "event eNext; event eAsk; event eAnswer;
machine Main {{ var n: int; start state S {{
    entry {{ send this, eNext; }}
    on eNext do {{
        n += 1;
        if (n == {waits}) {{ send this, eAsk; }}
        if (n < 20) {{ send this, eNext; }}
    }}
    on eAsk do {{ send this, eAnswer; }}
    ignore eAnswer;
}} }}
spec Answered observes eAsk, eAnswer {{
    start state Quiet {{ on eAsk goto Waits; ignore eAnswer; }}
    hot state Waits {{ on eAnswer goto Quiet; ignore eAsk; }}
}}
test tc {{ system {{ Main }}; main Main; check Answered; }}"
        )
    };
    let count = |src: &str, mode: &str| {
        let (_, report) = report(src, &["--mode", mode, "--max-depth", "5", "-s", "30"]);
        report.hot_specs()[0].became_hot
    };
    // The search gets to the question only if it comes early.
    assert_eq!((count(&src(2), "pex"), count(&src(15), "pex")), (1, 0));
    assert_eq!((count(&src(2), "auto"), count(&src(15), "auto")), (31, 30));
}
