//! `p check --invariants`: the option, the text report, the JSON report and the exit codes, and
//! the comparison with what `p verify` proves.

use std::collections::BTreeSet;

use p_checker::{CheckReport, CheckRunReport, Verdict};
use p_driver::{MemHost, run_cli};
use serde_json::{Value, json};

fn check(src: &str, extra: &[&str]) -> (i32, MemHost) {
    let mut host = MemHost::new();
    host.add_file("/work/Model.p", src);
    let args = ["check", "-pf", "/work/Model.p", "-s", "20"];
    let args: Vec<String> = args.iter().chain(extra).map(|a| a.to_string()).collect();
    let rc = run_cli(args, &mut host);
    (rc, host)
}

fn report(host: &MemHost) -> CheckReport {
    let mut run: CheckRunReport = serde_json::from_str(&host.stdout)
        .unwrap_or_else(|e| panic!("{e}: {} {}", host.stdout, host.stderr));
    assert_eq!(run.reports.len(), 1);
    run.reports.remove(0)
}

const COUNTER: &str = "
event eAdd;
machine N { var x: int; start state S { on eAdd do { x = x + 1; } } }
machine Main { start state S { entry { var n: N; n = new N(); send n, eAdd; send n, eAdd; } } }
test tc [main=Main]: { Main, N };
pure rank(n: int): int;
";

#[test]
fn the_text_report_has_a_line_for_each_invariant() {
    let src = format!(
        "{COUNTER}
         invariant positive: forall (n: N) :: n.x >= 0;
         invariant small: forall (n: N) :: n.x < 2;"
    );
    for mode in ["bugfinding", "pex", "bfs", "iddfs", "auto"] {
        let (rc, host) = check(&src, &["--invariants", "--mode", mode]);
        assert_eq!(rc, 1, "{mode}: {}", host.stdout);
        for expected in [
            "Properties (2):",
            "  - invariant positive: held, evaluated ",
            "  - invariant small: VIOLATED, evaluated ",
            "Bug (invariant_violation): Invariant 'small' is false for n = N(1), n.x = 2",
            "Location: /work/Model.p:9:",
            "error System (Invariant 'small' is false for n = N(1), n.x = 2)",
        ] {
            assert!(
                host.stdout.contains(expected),
                "{mode}, {expected}: {}",
                host.stdout
            );
        }
        assert!(!host.stdout.contains("Not evaluated"));
    }
}

#[test]
fn the_printed_replay_finds_the_same_violation() {
    let src = format!("{COUNTER} invariant small: forall (n: N) :: n.x < 2;");
    let (_, host) = check(&src, &["--invariants"]);
    let line = (host.stdout.lines())
        .find_map(|l| l.trim().strip_prefix("Replay:"))
        .expect("the report says how to repeat the run");
    let options: Vec<&str> = line.split_whitespace().collect();
    assert!(options.contains(&"--invariants"), "{line}");
    let (rc, again) = check(&src, &options);
    assert_eq!(rc, 1);
    let bug = |out: &str| {
        out.lines()
            .find(|l| l.starts_with("Bug"))
            .map(str::to_string)
    };
    assert!(bug(&host.stdout).is_some());
    assert_eq!(bug(&host.stdout), bug(&again.stdout));
}

#[test]
fn exit_codes_tell_a_pass_from_an_invariant_that_was_not_checked() {
    let holds = "invariant positive: forall (n: N) :: n.x >= 0;";
    let unknown = "invariant ranked: forall (n: N) :: rank(n.x) > 0;";
    let violated = "invariant small: forall (n: N) :: n.x < 2;";
    for (invariants, rc, verdict) in [
        (holds.to_string(), 0, Verdict::Pass),
        (
            format!("{holds} {unknown}"),
            3,
            Verdict::InvariantsNotChecked,
        ),
        (format!("{unknown} {violated}"), 1, Verdict::Bug),
    ] {
        let src = format!("{COUNTER} {invariants}");
        for mode in ["bugfinding", "pex"] {
            let (code, host) = check(&src, &["--invariants", "--mode", mode, "--json"]);
            let report = report(&host);
            assert_eq!((code, report.verdict), (rc, verdict), "{invariants}");
            assert_eq!(report.ok, rc == 0);
        }
        // Without the option, nothing is evaluated, and the report says so.
        let (code, host) = check(&src, &[]);
        assert_eq!(code, 0);
        assert!(host.stdout.contains("Not evaluated: "));
        assert!(!host.stdout.contains("Properties"));
    }
    let (rc, host) = check(&format!("{COUNTER} {unknown}"), &["--invariants"]);
    assert_eq!(rc, 3);
    assert!(host.stdout.starts_with("[INVARIANTS NOT CHECKED] tc"));
    let line = "invariant ranked: not checked: it uses `rank`, which has no body";
    assert!(host.stdout.contains(line), "{}", host.stdout);
}

#[test]
fn the_json_report_has_the_counts_and_the_values() {
    let src = format!(
        "{COUNTER}
         invariant positive: forall (n: N) :: n.x >= 0;
         invariant ranked: forall (n: N) :: rank(n.x) > 0;
         invariant small: forall (n: N) :: n.x < 2;"
    );
    let (_, host) = check(&src, &["--invariants", "--mode", "pex", "--json"]);
    let run: Value = serde_json::from_str(&host.stdout).unwrap();
    let mut properties = run["reports"][0]["properties"].clone();
    for p in properties.as_array_mut().unwrap() {
        let p = p.as_object_mut().unwrap();
        let span = p.remove("span").unwrap();
        assert_eq!(span["file"], "/work/Model.p");
    }
    assert_eq!(
        properties,
        json!([
            {"name": "positive", "kind": "invariant", "status": "held", "evaluations": 4},
            {"name": "ranked", "kind": "invariant", "status": "not_checked", "evaluations": 0,
             "reason": "it uses `rank`, which has no body"},
            {"name": "small", "kind": "invariant", "status": "violated", "evaluations": 4},
        ])
    );
    let bug = &run["reports"][0]["bug"];
    assert_eq!(bug["category"], "invariant_violation");
    assert_eq!(
        bug["property"],
        json!({"name": "small", "kind": "invariant", "values": [
            {"name": "n", "value": "N(1)"}, {"name": "n.x", "value": "2"},
        ]})
    );
}

#[test]
fn a_false_init_condition_has_its_own_category() {
    let src = format!("{COUNTER} init-condition exists (n: N) :: n.x == 1;");
    let (rc, host) = check(&src, &["--invariants", "--json"]);
    assert_eq!(rc, 1);
    let run: Value = serde_json::from_str(&host.stdout).unwrap();
    let report = &run["reports"][0];
    assert_eq!(report["bug"]["category"], "init_condition_violation");
    assert_eq!(
        report["bug"]["property"],
        json!({"name": "init-condition 1", "kind": "init_condition", "values": []})
    );
    let property = &report["properties"][0];
    assert_eq!(property["kind"], "init_condition");
    assert_eq!(property["status"], "violated");
    assert_eq!(property["evaluations"], 1);

    let (_, host) = check(&src, &["--invariants"]);
    for expected in [
        "  - init-condition 1: VIOLATED, evaluated once",
        "Bug (init_condition_violation): Init-condition 1 is false. This test sets up a system \
         that `p verify` does not cover, because the proof assumes this fact",
        "  Location: /work/Model.p:7:",
    ] {
        assert!(host.stdout.contains(expected), "{}", host.stdout);
    }
}

#[test]
fn an_axiom_is_evaluated_for_each_variant_of_a_test() {
    let src = "
        param size: int;
        machine Main { start state S {} }
        axiom enough: size > 2;
        axiom size != 9;
        test param (size in [3, 2, 9]) tc [main=Main]: { Main };";
    let (rc, host) = check(src, &["--invariants", "--json"]);
    assert_eq!(rc, 1);
    let run: Value = serde_json::from_str(&host.stdout).unwrap();
    let bugs: Vec<_> = (run["reports"].as_array().unwrap().iter())
        .map(|r| (&r["bug"]["category"], &r["bug"]["property"]["name"]))
        .collect();
    let (category, none) = (json!("axiom_violation"), json!(null));
    assert_eq!(
        bugs,
        [
            (&none, &none),
            (&category, &json!("enough")),
            (&category, &json!("axiom 2")),
        ]
    );
}

/// Test `one` reaches 1, `two` reaches 2, and no test reaches 3.
const THREE_VALUES: &str = "
param limit: int;
machine Main { var x: int; start state S { entry { x = limit; } } }
test param (limit in [1]) one [main=Main]: { Main };
test param (limit in [2]) two [main=Main]: { Main };
";

#[test]
fn some_test_has_to_reach_a_reachable() {
    let some = "reachable at_one: exists (m: Main) :: m.x == 1;
                reachable at_two: exists (m: Main) :: m.x == 2;";
    let none = "reachable at_three: exists (m: Main) :: m.x == 3;";
    let run = |extra: &str, options: &[&str]| {
        let options = [&["--invariants"], options].concat();
        check(&format!("{THREE_VALUES} {extra}"), &options)
    };
    for (mode, times) in [("pex", "once"), ("bugfinding", "20 times")] {
        // Each test reaches one, and together they reach both.
        let (rc, host) = run(some, &["--mode", mode]);
        assert_eq!(rc, 0, "{}", host.stdout);
        assert_eq!(host.stdout.matches("[PASS]").count(), 2, "{}", host.stdout);
        let line = format!("  - reachable at_two: not reached here, evaluated {times}: test `two");
        assert!(host.stdout.contains(&line), "{}", host.stdout);

        let (rc, host) = run(&format!("{some} {none}"), &["--mode", mode]);
        assert_eq!(rc, 1);
        assert_eq!(host.stdout.matches("[NOT REACHED]").count(), 2);
        let note = "  The check got to no state that satisfies the `reachable` `at_three`, so this is not a pass.";
        assert_eq!(host.stdout.matches(note).count(), 2, "{}", host.stdout);
    }
    // How much it means depends on the mode, and on the tests that were left out.
    let line = |options: &[&str]| {
        let (rc, host) = run(none, options);
        assert_eq!(rc, 1);
        let line = host.stdout.lines().find(|l| l.contains("at_three: "));
        line.expect("a line for it").trim().to_string()
    };
    assert_eq!(
        line(&["--mode", "pex"]),
        "- reachable at_three: NOT REACHED, evaluated once: every state was explored, so this \
         test never gets there"
    );
    assert_eq!(
        line(&["-tc", "one"]),
        "- reachable at_three: NOT REACHED, evaluated 20 times: random testing does not see \
         every state, so more schedules may get there; 1 other test(s) were not run"
    );
}

#[test]
fn the_json_report_tells_what_is_reached() {
    let src = format!("{THREE_VALUES} reachable at_two: exists (m: Main) :: m.x == 2;");
    let status = |options: &[&str]| {
        let (rc, host) = check(&src, &[&["--invariants", "--json"], options].concat());
        let run: Value = serde_json::from_str(&host.stdout).unwrap();
        assert_eq!(run["ok"], rc == 0);
        let all: Vec<_> = (run["reports"].as_array().unwrap().iter())
            .map(|r| {
                let mut p = r["properties"][0].clone();
                p.as_object_mut().unwrap().remove("span");
                (r["verdict"].clone(), p)
            })
            .collect();
        (rc, all)
    };
    let (rc, all) = status(&["--mode", "pex"]);
    let two = all[1].1["name"].clone();
    assert_eq!((rc, &two), (0, &json!("at_two")));
    assert_eq!(all[0].0, "pass");
    assert_eq!(all[0].1["status"], "not_reached");
    assert!(all[0].1["reached_by"].as_str().unwrap().starts_with("two"));
    assert_eq!(
        all[1],
        (
            json!("pass"),
            json!({"name": "at_two", "kind": "reachable", "status": "reached", "evaluations": 1})
        )
    );
    let (rc, all) = status(&["--mode", "pex", "-tc", "one"]);
    assert_eq!((rc, &all[0].0), (1, &json!("not_reached")));
    assert!(all[0].1.get("reached_by").is_none());

    // Without the option, the report says that nothing was looked at.
    let (_, host) = check(&src, &["--json", "-tc", "one"]);
    let run: Value = serde_json::from_str(&host.stdout).unwrap();
    assert_eq!(run["reports"][0]["not_evaluated"]["reachables"], 1);
}

#[test]
fn a_reachable_and_other_verdicts() {
    let far = "
        machine Main { var x: int; start state S {
            entry { goto S; } exit { x = x + 1; }
        } }
        test tc [main=Main]: { Main };
        reachable far: exists (m: Main) :: m.x == 1000000;
        reachable near: exists (m: Main) :: m.x == 3;";
    // The search stops at a limit, so it cannot say that the state is not reachable.
    let options = ["--invariants", "--mode", "pex", "--max-states", "20"];
    let (rc, host) = check(far, &options);
    assert_eq!(rc, 3, "{}", host.stdout);
    assert!(host.stdout.starts_with("[INCOMPLETE]"));
    assert!((host.stdout).contains("reachable far: NOT REACHED"));
    assert!((host.stdout).contains(": the check did not finish"));
    assert!((host.stdout).contains("reachable near: reached"));

    // `--expect-bug` wants a bug, and a state that is not reached is none.
    let src = format!("{THREE_VALUES} reachable at_three: exists (m: Main) :: m.x == 3;");
    let (rc, host) = check(&src, &["--invariants", "--expect-bug"]);
    assert_eq!(rc, 1);
    assert!((host.stdout).contains("A bug was expected (--expect-bug), but none was found."));
}

#[test]
fn modes_that_cannot_evaluate_invariants_say_so() {
    let (rc, host) = check(COUNTER, &["--invariants", "--mode", "feedbackpct"]);
    assert_eq!(rc, 2);
    assert!(
        host.stderr
            .contains("--invariants does not work with --mode feedbackpct")
    );

    let src = format!("{COUNTER} invariant positive: forall (n: N) :: n.x >= 0;");
    let (rc, host) = check(&src, &["--invariants", "--mode", "pex", "--dpor"]);
    assert_eq!(rc, 0);
    assert!(
        (host.stdout).contains("--dpor had no effect: it is switched off with `--invariants`"),
        "{}",
        host.stdout
    );
}

/// `p verify` proves a model for every system that satisfies its axioms and init conditions, so
/// nothing that it proves may be false in a test. (That it does prove these files is checked by
/// `verify_suite` in `p-backend-plean`.)
#[test]
fn no_invariant_that_is_proved_is_false_in_a_test() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../Tst/verify");
    let mut files: Vec<_> = (std::fs::read_dir(dir).unwrap())
        .map(|f| f.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "p"))
        .collect();
    files.sort();
    let (mut evaluated, mut false_ones) = (BTreeSet::new(), Vec::new());
    for path in files {
        let src = std::fs::read_to_string(&path).unwrap();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let proved = src.contains("//@ verify: pass");
        for (mode, buffer) in [
            ("bugfinding", "queue"),
            ("pex", "queue"),
            ("pex", "perSender"),
            ("pex", "bag"),
        ] {
            let options = ["--invariants", "--json", "--max-states", "1000"];
            let place = ["--mode", mode, "--default-buffer", buffer];
            let (_, host) = check(&src, &[options, place].concat());
            let Ok(run) = serde_json::from_str::<CheckRunReport>(&host.stdout) else {
                assert!(!proved, "{name}: {} {}", host.stdout, host.stderr);
                continue;
            };
            for report in run.reports {
                if proved && report.properties.iter().any(|p| p.evaluations > 0) {
                    evaluated.insert(name.clone());
                }
                let Some(bug) = report.bug.filter(|bug| bug.property.is_some()) else {
                    continue;
                };
                // A test can break an assumption of the proof. Then the proof does not cover it.
                assert!(
                    !proved || bug.property.is_some_and(|p| p.kind == "init_condition"),
                    "{name}, {mode}, {buffer}: {}",
                    bug.message
                );
                false_ones.push(name.clone());
            }
        }
    }
    false_ones.dedup();
    // Most of the other proved models have no invariant.
    assert!(evaluated.len() >= 14, "{evaluated:?}");
    for name in [
        "exists_machine.p",
        "spec_state_in_invariant.p",
        "event_exists_sent.p",
        "init_condition_other_variable.p",
    ] {
        assert!(
            false_ones.iter().any(|f| f == name),
            "{name} is not in {false_ones:?}"
        );
    }
}
