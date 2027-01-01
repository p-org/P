//! End-to-end integration tests for `p check` CLI, all 4 report views, `--list-tests`,
//! `Tutorial/1_ClientServer`, and `Tutorial/6_Raft`.

use std::path::{Path, PathBuf};

use p_checker::{
    BugCategory, CHECK_SCHEMA_VERSION, CheckReport, CheckRunReport, InfiniteRunCheck, Verdict,
};
use p_driver::{Host, MemHost, run_cli};

struct FsTestHost {
    stdout: String,
    stderr: String,
    written: std::collections::BTreeMap<String, String>,
}

impl FsTestHost {
    fn new() -> Self {
        Self {
            stdout: String::new(),
            stderr: String::new(),
            written: std::collections::BTreeMap::new(),
        }
    }
}

impl Host for FsTestHost {
    fn read_to_string(&self, path: &str) -> Result<String, String> {
        std::fs::read_to_string(path).map_err(|e| e.to_string())
    }

    fn exists(&self, path: &str) -> bool {
        Path::new(path).exists()
    }

    fn is_dir(&self, path: &str) -> bool {
        Path::new(path).is_dir()
    }

    fn read_dir(&self, dir: &str) -> Result<Vec<String>, String> {
        let mut out = Vec::new();
        for entry in std::fs::read_dir(dir).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            out.push(entry.path().to_string_lossy().into_owned());
        }
        out.sort();
        Ok(out)
    }

    fn canonicalize(&self, path: &str) -> Result<String, String> {
        std::fs::canonicalize(path)
            .map(|p| p.to_string_lossy().into_owned())
            .map_err(|e| e.to_string())
    }

    fn write_file(&mut self, path: &str, contents: &str) -> Result<(), String> {
        self.written.insert(path.to_string(), contents.to_string());
        Ok(())
    }

    fn write_stdout(&mut self, text: &str) {
        self.stdout.push_str(text);
    }

    fn write_stderr(&mut self, text: &str) {
        self.stderr.push_str(text);
    }
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates/")
        .parent()
        .expect("repo root")
        .to_path_buf()
}

fn args(slice: &[&str]) -> Vec<String> {
    slice.iter().map(|s| s.to_string()).collect()
}

fn all_reports(stdout: &str) -> CheckRunReport {
    let run: CheckRunReport =
        serde_json::from_str(stdout).unwrap_or_else(|e| panic!("{e}: {stdout}"));
    assert_eq!(run.schema_version, CHECK_SCHEMA_VERSION);
    run
}

fn only_report(stdout: &str) -> CheckReport {
    let mut run = all_reports(stdout);
    assert_eq!(run.reports.len(), 1);
    run.reports.remove(0)
}

#[test]
fn list_tests_via_memhost_text_and_json() {
    let mut host = MemHost::new();
    host.add_file(
        "/work/Tests.p",
        r#"
        machine Main {
            start state S { entry {} }
        }
        test tcAlpha {
          system { Main };
          main Main;
        }
        test tcBeta {
          system { Main };
          main Main;
        }
        "#,
    );

    let rc = run_cli(
        args(&["check", "--list-tests", "-pf", "/work/Tests.p"]),
        &mut host,
    );
    assert_eq!(rc, 0, "stderr: {}", host.stderr);
    let lines: Vec<&str> = host.stdout.lines().collect();
    assert_eq!(lines, vec!["tcAlpha", "tcBeta"]);

    host.stdout.clear();
    let rc_json = run_cli(
        args(&["check", "--list-tests", "--json", "-pf", "/work/Tests.p"]),
        &mut host,
    );
    assert_eq!(rc_json, 0);
    let val: serde_json::Value = serde_json::from_str(&host.stdout).unwrap();
    assert_eq!(val["schema_version"], CHECK_SCHEMA_VERSION);
    assert_eq!(val["tests"], serde_json::json!(["tcAlpha", "tcBeta"]));
}

#[test]
fn a_test_block_runs_once_for_each_combination_of_its_parameters() {
    let names = |header: &str| -> Vec<String> {
        let src = format!(
            "machine Driver {{ entry {{}} }}
             test tcA{header} {{ system {{ Driver }}; main Driver; }}"
        );
        let mut host = MemHost::new();
        host.add_file("/work/Tests.p", &src);
        let rc = run_cli(
            args(&["check", "--list-tests", "-pf", "/work/Tests.p"]),
            &mut host,
        );
        assert_eq!(rc, 0, "stderr: {}", host.stderr);
        host.stdout.lines().map(str::to_string).collect()
    };
    assert_eq!(names(""), ["tcA"]);
    assert_eq!(names("(n: int in [3, -1])"), ["tcA_n_3", "tcA_n_-1"]);
    let mut all = names("(n: int in [1, 2], b: bool in [true, false]) where b || n == 2");
    all.sort();
    assert_eq!(all, ["tcA_n_1_b_true", "tcA_n_2_b_false", "tcA_n_2_b_true"]);

    // `cover 2`: every pair of values is in some test, with fewer tests than combinations.
    let some =
        names("(x: int in [0, 1], y: int in [0, 1], z: int in [0, 1], w: int in [0, 1]) cover 2");
    assert!(some.len() < 16, "{some:?}");
    let params = ["x", "y", "z", "w"];
    for (i, a) in params.iter().enumerate() {
        for b in &params[i + 1..] {
            for (va, vb) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
                let has = |name: &str| {
                    let name = format!("{name}_");
                    name.contains(&format!("_{a}_{va}_")) && name.contains(&format!("_{b}_{vb}_"))
                };
                assert!(some.iter().any(|n| has(n)), "{a}={va} {b}={vb}: {some:?}");
            }
        }
    }
}

#[test]
fn a_spec_without_events_is_named_once_however_often_the_test_checks_it() {
    let src = "event eGo: int;
        spec AtMost(most: int) observes eGo { on eGo do (n: int) { assert n <= most; } }
        spec Other observes eGo { on eGo do (n: int) {} }
        machine Driver { entry { if (choose(0) == 1) { announce eGo, 1; } } }
        test tcA {
            system { Driver };
            main Driver;
            check AtMost(9), Other, AtMost(5);
        }";
    let (rc, host) = check_model(src, &["--json", "-s", "5"]);
    assert_eq!(rc, 0, "{}", host.stdout);
    let report = only_report(&host.stdout);
    assert_eq!(report.specs_without_events, ["AtMost", "Other"]);
}

#[test]
fn a_trace_shows_the_arguments_of_specs_and_of_the_driver() {
    let src = "event eGo: int;
        spec AtMost(most: int) observes eGo { on eGo do (n: int) { assert n <= most; } }
        machine Driver(n: int) { entry { announce eGo, n; } }
        test tcA {
            system { Driver };
            main Driver(7);
            check AtMost(9), AtMost(5);
        }";
    let (rc, host) = check_model(src, &["--json", "-s", "1"]);
    assert_eq!(rc, 1, "{}", host.stdout);
    let report = only_report(&host.stdout);
    let bug = report.bug.unwrap();
    assert_eq!(bug.failing_machine.as_deref(), Some("AtMost(1)"));
    let created: Vec<(&str, &str)> = (bug.shrunk_trace_summary.iter())
        .filter(|s| s.kind.starts_with("create"))
        .map(|s| (s.machine.as_str(), s.payload.as_deref().unwrap_or("")))
        .collect();
    assert_eq!(
        created,
        [
            ("AtMost(0)", "(most = 9)"),
            ("AtMost(1)", "(most = 5)"),
            ("Driver(2)", "(n = 7)")
        ]
    );
}

#[test]
fn a_trace_shows_which_machines_a_spec_watches() {
    let src = "event eGo: int;
        spec AtMost(most: int) observes eGo { on eGo do (n: int) { assert n <= most; } }
        spec Never observes eGo { on eGo do { assert false; } }
        machine Other { entry { announce eGo, 1; } }
        machine Driver { entry { announce eGo, 7; } }
        module Drivers = { Driver };
        test tcA {
            system union Drivers, { Other };
            main Driver;
            check Never, AtMost(1) in { Other };
            check AtMost(5) in Drivers;
            check AtMost(9);
        }";
    let (rc, host) = check_model(src, &["--json", "-s", "1"]);
    assert_eq!(rc, 1, "{}", host.stdout);
    let bug = only_report(&host.stdout).bug.unwrap();
    assert_eq!(bug.failing_machine.as_deref(), Some("AtMost(1)"));
    let created: Vec<(&str, &str)> = (bug.shrunk_trace_summary.iter())
        .filter(|s| s.kind.starts_with("create"))
        .map(|s| (s.machine.as_str(), s.payload.as_deref().unwrap_or("")))
        .collect();
    assert_eq!(
        created,
        [
            ("AtMost(0)", "(most = 1) in { Other }"),
            ("AtMost(1)", "(most = 5) in Drivers"),
            ("AtMost(2)", "(most = 9)"),
            ("Never(3)", "in { Other }"),
            ("Driver(4)", "")
        ]
    );
}

#[test]
fn all_four_report_views_on_buggy_program_via_memhost() {
    let src = r#"
        event eCancel;
        machine Server {
            start state Wait {}
        }
        machine Client {
            var s: machine;
            start state Init {
                entry {
                    s = new Server();
                    send s, eCancel;
                }
            }
        }
        test tcBug {
          system { Client, Server };
          main Client;
        }
    "#;

    // 1. Text view
    let mut host = MemHost::new();
    host.add_file("/work/Bug.p", src);
    let rc = run_cli(
        args(&["check", "-pf", "/work/Bug.p", "-tc", "tcBug", "-s", "5"]),
        &mut host,
    );
    assert_eq!(rc, 1);
    assert!(host.stdout.contains("[FAIL] tcBug"));
    assert!(host.stdout.contains("unhandled_event"));
    assert!(host.stdout.contains("Coverage:"));

    // 2. JSON view (Contract 2 CheckReport) + `--legacy-output`
    let mut host = MemHost::new();
    host.add_file("/work/Bug.p", src);
    let rc = run_cli(
        args(&[
            "check",
            "-pf",
            "/work/Bug.p",
            "-tc",
            "tcBug",
            "-s",
            "5",
            "--json",
            "--legacy-output",
            "-o",
            "/work/out",
        ]),
        &mut host,
    );
    assert_eq!(rc, 1);
    let report = only_report(&host.stdout);
    assert_eq!(report.schema_version, CHECK_SCHEMA_VERSION);
    assert!(!report.ok);
    assert_eq!(report.test_case, "tcBug");
    assert_eq!(report.bugs_found, 1);
    let bug = report.bug.as_ref().expect("bug summary");
    assert_eq!(bug.category, BugCategory::UnhandledEvent);
    assert_eq!(bug.event.as_deref(), Some("eCancel"));
    assert_eq!(
        bug.full_trace_path.as_deref(),
        Some("/work/out/tcBug_0_0.trace.json")
    );

    // Verify legacy output files written through Host::write_file
    let legacy_txt = host
        .read_to_string("/work/out/tcBug_0_0.txt")
        .expect("legacy txt");
    assert!(legacy_txt.contains("<StateLog>"));
    assert!(legacy_txt.contains("<SendLog>"));
    assert!(legacy_txt.contains("<ErrorLog>"));
    assert!(legacy_txt.contains("<StrategyLog>"));

    let legacy_json_str = host
        .read_to_string("/work/out/tcBug_0_0.trace.json")
        .expect("legacy trace json");
    let legacy_arr: Vec<serde_json::Value> =
        serde_json::from_str(&legacy_json_str).expect("legacy trace JSON array");
    assert!(!legacy_arr.is_empty());
    assert!(
        legacy_arr
            .iter()
            .all(|e| e["type"].is_string() && e["details"].is_object())
    );

    let legacy_cov = host
        .read_to_string("/work/out/tcBug.coverage.txt")
        .expect("legacy coverage txt");
    assert!(legacy_cov.contains("Total statement coverage:"));

    // 3. NDJSON view (streaming progress + final result)
    let mut host = MemHost::new();
    host.add_file("/work/Bug.p", src);
    let rc = run_cli(
        args(&[
            "check",
            "-pf",
            "/work/Bug.p",
            "-tc",
            "tcBug",
            "-s",
            "5",
            "--ndjson",
        ]),
        &mut host,
    );
    assert_eq!(rc, 1);
    let nd_lines: Vec<serde_json::Value> = host
        .stdout
        .lines()
        .map(|l| serde_json::from_str(l).expect("valid NDJSON line"))
        .collect();
    assert!(
        nd_lines.len() >= 2,
        "expected progress + final result lines"
    );
    assert!(nd_lines.iter().any(|l| l["type"] == "progress"));
    let final_line = nd_lines.last().unwrap();
    assert_eq!(final_line["type"], "result");
    assert_eq!(final_line["schema_version"], CHECK_SCHEMA_VERSION);
    assert_eq!(final_line["ok"], false);

    // 4. Mermaid sequenceDiagram view
    let mut host = MemHost::new();
    host.add_file("/work/Bug.p", src);
    let rc = run_cli(
        args(&[
            "check",
            "-pf",
            "/work/Bug.p",
            "-tc",
            "tcBug",
            "-s",
            "5",
            "--mermaid",
        ]),
        &mut host,
    );
    assert_eq!(rc, 1);
    assert!(host.stdout.starts_with("sequenceDiagram\n"));
    assert!(host.stdout.contains("participant "));
    assert!(host.stdout.contains("->>"));
    assert!(host.stdout.contains("eCancel"));
    assert!(host.stdout.contains("ERROR"));
}

#[test]
fn a_missing_machine_is_shown_where_it_is_created() {
    let src = "machine Timer { entry {} }
machine Server { fun Start() { new Timer(); } entry { Start(); } }
machine Driver { entry { new Server(); } }
test tcA { system { Server }; main Driver; }
";
    let mut host = MemHost::new();
    host.add_file("/work/A.p", src);
    let rc = run_cli(args(&["compile", "--json", "-pf", "/work/A.p"]), &mut host);
    assert_eq!(rc, 1, "{}", host.stdout);
    let report: serde_json::Value = serde_json::from_str(&host.stdout).unwrap();
    let labels = report["diagnostics"][0]["labels"].as_array().unwrap();
    let places: Vec<(&str, u64, u64)> = (labels.iter())
        .map(|l| {
            (
                l["style"].as_str().unwrap(),
                l["line"].as_u64().unwrap(),
                l["col"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(places, [("primary", 4, 19), ("secondary", 2, 32)]);
}

#[test]
fn cli_exit_codes_for_usage_error_and_compile_error() {
    let mut host = MemHost::new();
    let rc_usage = run_cli(args(&["check", "--unknown-flag"]), &mut host);
    assert_eq!(rc_usage, 2);

    host.stdout.clear();
    host.stderr.clear();
    host.add_file("/work/Bad.p", "machine Broken { invalid syntax !!! }");
    let rc_compile = run_cli(args(&["check", "--json", "-pf", "/work/Bad.p"]), &mut host);
    assert_eq!(rc_compile, 1);
    let rep = only_report(&host.stdout);
    assert!(!rep.ok);
    assert!(!rep.lints.is_empty());
}

#[test]
fn tutorial_1_client_server_single_passes_and_abstract_finds_bug() {
    let pproj = repo_root()
        .join("Tutorial/1_ClientServer/p.toml")
        .to_string_lossy()
        .into_owned();

    // tcSingleClient PASSES
    let mut host = FsTestHost::new();
    let rc_ok = run_cli(
        args(&[
            "check",
            "--pproj",
            &pproj,
            "-tc",
            "tcSingleClient",
            "-s",
            "20",
            "--seed",
            "0",
            "--json",
        ]),
        &mut host,
    );
    assert_eq!(rc_ok, 0, "stderr: {}\nstdout: {}", host.stderr, host.stdout);
    let rep_ok = only_report(&host.stdout);
    assert!(rep_ok.ok);
    assert_eq!(rep_ok.bugs_found, 0);
    assert_eq!(rep_ok.schedules_explored, 20);

    // tcAbstractServer FINDS AssertionFailure on BankBalanceIsAlwaysCorrect
    let mut host = FsTestHost::new();
    let rc_bug = run_cli(
        args(&[
            "check",
            "--pproj",
            &pproj,
            "-tc",
            "tcAbstractServer",
            "-s",
            "25",
            "--seed",
            "0",
            "--json",
        ]),
        &mut host,
    );
    assert_eq!(rc_bug, 1, "expected tcAbstractServer to find bug");
    let rep_bug = only_report(&host.stdout);
    assert!(!rep_bug.ok);
    assert_eq!(rep_bug.bugs_found, 1);
    let bug = rep_bug.bug.as_ref().expect("bug summary");
    assert_eq!(bug.category, BugCategory::AssertionFailure);
    assert!(
        bug.failing_machine
            .as_deref()
            .unwrap_or("")
            .contains("BankBalanceIsAlwaysCorrect"),
        "expected failure in BankBalanceIsAlwaysCorrect, got {:?}",
        bug.failing_machine
    );
}

#[test]
fn tutorial_6_raft_runs_cleanly_without_internal_vm_errors() {
    let pproj = repo_root()
        .join("Tutorial/6_Raft/p.toml")
        .to_string_lossy()
        .into_owned();

    let mut host = FsTestHost::new();
    let rc = run_cli(
        args(&[
            "check",
            "--pproj",
            &pproj,
            "-tc",
            "oneClientOneServerReliable",
            "-s",
            "5",
            "--max-steps",
            "500",
            "--seed",
            "1",
            "-j",
            "2",
            "--json",
        ]),
        &mut host,
    );
    assert_eq!(rc, 0, "stderr: {}\nstdout: {}", host.stderr, host.stdout);
    let rep = only_report(&host.stdout);
    assert!(rep.ok);
    assert_eq!(rep.bugs_found, 0);
    assert_eq!(rep.schedules_explored, 5);
}

#[test]
fn legacy_output_matches_correct_logs_bugs2_structure() {
    // Regression test for P0-5: compare `--legacy-output` artifacts structurally against
    // `Tst/CorrectLogs/bugs2/{bug2_0_0.txt, bug2_0_0.trace.json, bug2.coverage.txt}`.
    let bugs2_dir = repo_root().join("Tst/CorrectLogs/bugs2");
    let ref_txt = std::fs::read_to_string(bugs2_dir.join("bug2_0_0.txt")).expect("bug2_0_0.txt");
    let ref_json_raw = std::fs::read_to_string(bugs2_dir.join("bug2_0_0.trace.json"))
        .expect("bug2_0_0.trace.json");
    let ref_cov =
        std::fs::read_to_string(bugs2_dir.join("bug2.coverage.txt")).expect("bug2.coverage.txt");

    assert!(ref_txt.contains("<StrategyLog> Found bug using 'random' strategy."));
    let ref_trace: Vec<serde_json::Value> =
        serde_json::from_str(&ref_json_raw).expect("valid ref trace.json");
    assert!(
        ref_trace
            .iter()
            .any(|e| e["details"]["payload"] == serde_json::json!(3)),
        "expected typed integer payload in CorrectLogs/bugs2 reference"
    );
    assert!(ref_cov.contains("Total event coverage:"));
    assert!(ref_cov.contains("StateMachine: Main"));

    // Run a structurally analogous program raising an unhandled event with integer payload 3.
    let src = r#"
        event eX: int;
        event eA: int;
        machine Main {
            start state S {
                entry {
                    raise eX, 3;
                }
                on eX do (v: int) {
                    raise eA, v;
                }
            }
        }
        test tcBug2 {
          system { Main };
          main Main;
        }
    "#;
    let mut host = MemHost::new();
    host.add_file("/work/Bug2.p", src);
    let rc = run_cli(
        args(&[
            "check",
            "-pf",
            "/work/Bug2.p",
            "-tc",
            "tcBug2",
            "--strategy",
            "random",
            "-s",
            "1",
            "--legacy-output",
            "-o",
            "/work/out",
            "--json",
        ]),
        &mut host,
    );
    assert_eq!(rc, 1, "expected unhandled event bug");

    let out_txt = host
        .read_to_string("/work/out/tcBug2_0_0.txt")
        .expect("legacy txt");
    assert!(
        out_txt.contains("<StrategyLog> Found bug using 'random' strategy."),
        "expected strategy label in legacy txt, got:\n{out_txt}"
    );
    assert!(out_txt.contains("<StrategyLog> Checking statistics:"));
    assert!(out_txt.contains("<StrategyLog> Found 1 bug."));
    assert!(out_txt.contains("<StrategyLog> Scheduling statistics:"));
    assert!(out_txt.contains("<StrategyLog> Explored 1 schedule"));
    assert!(out_txt.contains("<StrategyLog> Explored 1 timeline"));
    assert!(out_txt.contains("<StrategyLog> Found 100.00% buggy schedules."));

    let out_trace_raw = host
        .read_to_string("/work/out/tcBug2_0_0.trace.json")
        .expect("legacy trace.json");
    let out_trace: Vec<serde_json::Value> =
        serde_json::from_str(&out_trace_raw).expect("valid trace json");
    assert!(
        out_trace
            .iter()
            .any(|e| e["type"] == "RaiseEvent" && e["details"]["payload"] == serde_json::json!(3)),
        "expected typed integer payload 3 in RaiseEvent entry, got:\n{out_trace_raw}"
    );
    assert!(
        out_trace.iter().any(|e| e["type"] == "AssertionFailure"),
        "expected AssertionFailure entry in legacy trace json"
    );

    let out_cov = host
        .read_to_string("/work/out/tcBug2.coverage.txt")
        .expect("legacy coverage.txt");
    assert!(
        out_cov.contains("Total event coverage:"),
        "missing Total event coverage:\n{out_cov}"
    );
    assert!(
        out_cov.contains("StateMachine: Main"),
        "missing StateMachine: Main:\n{out_cov}"
    );
    assert!(
        out_cov.contains("\tState: S"),
        "missing State: S:\n{out_cov}"
    );
    assert!(
        out_cov.contains("\t\tEvents sent:"),
        "missing Events sent:\n{out_cov}"
    );
    assert!(
        out_cov.contains("Total statement coverage:"),
        "missing Total statement coverage:\n{out_cov}"
    );
}

#[test]
fn cli_flags_no_liveness_expect_bug_strict_lints_compile_lints_and_merge_dir_filter() {
    // 1. `p check --help` advertises `--no-liveness` and Foreign Rust flags unconditionally.
    let mut host = MemHost::new();
    let rc_help = run_cli(args(&["check", "--help"]), &mut host);
    assert_eq!(rc_help, 0);
    assert!(host.stdout.contains("--no-liveness"));
    assert!(host.stdout.contains("--allow-foreign"));
    assert!(host.stdout.contains("--foreign-rs"));
    assert!(host.stdout.contains("--foreign-cache-dir"));
    assert!(host.stdout.contains("replay"));

    // 2. `p compile --json` populates `lints` without failing `ok` (R-1 P1-7).
    let lint_src = r#"
        event eGo;
        machine Main {
            start state S {
                entry {
                    return;
                    assert true;
                }
            }
            state UnreachableState {
                on eGo do {}
            }
        }
    "#;
    let mut host = MemHost::new();
    host.add_file("/work/Lints.p", lint_src);
    let rc_compile = run_cli(
        args(&["compile", "--json", "-pf", "/work/Lints.p"]),
        &mut host,
    );
    assert_eq!(rc_compile, 0, "lints must not fail compile ok");
    let comp_val: serde_json::Value = serde_json::from_str(&host.stdout).expect("compile json");
    assert_eq!(comp_val["ok"], true);
    assert!(
        comp_val["lints"]
            .as_array()
            .is_some_and(|arr| !arr.is_empty()),
        "p compile --json must populate lints, got: {comp_val:#}"
    );

    // 3. `--strict-lints` fails cleanly in Explicit (`--mode pex`), Auto, and FeedbackPct modes!
    for extra in [
        &["--mode", "pex"][..],
        &["--mode", "auto"][..],
        &["--sch-feedbackpct", "-s", "2"][..],
    ] {
        let mut host = MemHost::new();
        host.add_file("/work/Lints.p", lint_src);
        let mut argv = vec!["check", "-pf", "/work/Lints.p", "--strict-lints", "--json"];
        argv.extend_from_slice(extra);
        let rc = run_cli(args(&argv), &mut host);
        assert_eq!(
            rc, 1,
            "--strict-lints must fail for {extra:?}: {}",
            host.stdout
        );
        let rep = only_report(&host.stdout);
        assert!(!rep.ok);
        assert!(!rep.lints.is_empty());
    }

    // 4. `--expect-bug` in BugFinding & FeedbackPct modes inverts verdict cleanly!
    let bug_src = r#"
        machine Main {
            start state S {
                entry {
                    assert false, "known bug";
                }
            }
        }
    "#;
    for mode_args in [
        &["-s", "2"][..],
        &["--sch-feedbackpct", "-s", "2"][..],
        &["--mode", "pex", "--dpor", "--no-liveness"][..],
    ] {
        let mut host = MemHost::new();
        host.add_file("/work/Bug.p", bug_src);
        let mut argv = vec!["check", "-pf", "/work/Bug.p", "--expect-bug", "--json"];
        argv.extend_from_slice(mode_args);
        let rc = run_cli(args(&argv), &mut host);
        assert_eq!(
            rc, 0,
            "--expect-bug should return 0 when bug reproduced for {mode_args:?}: {}",
            host.stdout
        );
        let rep = only_report(&host.stdout);
        assert!(rep.ok);
        assert!(rep.bugs_found >= 1);
    }

    // 5. `--no-liveness` turns the search for hot cycles off, and the report says so.
    let hot_src = r#"
        event eNever;
        event eStop;
        event eTick;
        machine Main {
            start state S {
                entry { send this, eTick; }
                on eTick do { send this, eTick; }
                on eStop do { announce eNever; }
            }
        }
        spec HotMon observes eNever {
            start hot state Stuck {
                on eNever goto ColdDone;
            }
            cold state ColdDone {}
        }
        test tcHot {
          system { Main };
          main Main;
          check HotMon;
        }
    "#;
    let mut host = MemHost::new();
    host.add_file("/work/Hot.p", hot_src);
    let rc_live = run_cli(
        args(&["check", "-pf", "/work/Hot.p", "--dpor", "--json"]),
        &mut host,
    );
    assert_eq!(
        rc_live, 1,
        "default --dpor checks liveness and fails hot monitor"
    );

    let mut host = MemHost::new();
    host.add_file("/work/Hot.p", hot_src);
    let rc_nolive = run_cli(
        args(&[
            "check",
            "-pf",
            "/work/Hot.p",
            "--dpor",
            "--no-liveness",
            "--json",
        ]),
        &mut host,
    );
    assert_eq!(
        rc_nolive, 0,
        "--dpor --no-liveness must not look for hot cycles: {}",
        host.stdout
    );
    let rep = only_report(&host.stdout);
    let liveness = rep.liveness.expect("the model has a hot state");
    assert_eq!(liveness.infinite_runs, InfiniteRunCheck::NotChecked);
    assert!(
        liveness
            .reason
            .unwrap_or_default()
            .contains("--no-liveness")
    );

    // 6. `merge-scenario-coverage <dir>` ignores unrelated `.json` files in directories (P1-7)!
    let mut host = MemHost::new();
    host.add_file("/out/unrelated.json", r#"{"not": "a scenario report"}"#);
    host.add_file(
        "/out/tc1_scenario_coverage.json",
        r#"{
            "version": 1,
            "testCase": "tc1",
            "scenarios": []
        }"#,
    );
    let rc_merge = run_cli(
        args(&["merge-scenario-coverage", "/out", "--json"]),
        &mut host,
    );
    assert_eq!(
        rc_merge, 0,
        "merge-scenario-coverage must ignore unrelated .json files in dir, stderr: {}",
        host.stderr
    );
}

#[test]
fn fa6_10_to_14_cli_driver_hardening_regressions() {
    let multi_src = r#"
        machine M1 { start state S { entry {} } }
        machine M2 { start state S { entry { assert false, "bug in second plan"; } } }
        test tcOne {
          system { M1 };
          main M1;
        }
        test tcTwo {
          system { M2 };
          main M2;
        }
    "#;

    // FA6-10: `--timeout inf` and negative timeout MUST return usage error (exit 2), never panic!
    for bad_timeout in ["inf", "-inf", "NaN", "-1", "1e20"] {
        let mut host = MemHost::new();
        host.add_file("/work/Multi.p", multi_src);
        let rc = run_cli(
            args(&[
                "check",
                "-pf",
                "/work/Multi.p",
                "-tc",
                "tcOne",
                "--timeout",
                bad_timeout,
            ]),
            &mut host,
        );
        assert_eq!(
            rc, 2,
            "--timeout {bad_timeout} must exit 2, stderr={}",
            host.stderr
        );
    }

    // FA6-11: `--json` + `--ndjson` mutually exclusive -> exit 2.
    {
        let mut host = MemHost::new();
        host.add_file("/work/Multi.p", multi_src);
        let rc = run_cli(
            args(&[
                "check",
                "-pf",
                "/work/Multi.p",
                "-tc",
                "tcOne",
                "--json",
                "--ndjson",
            ]),
            &mut host,
        );
        assert_eq!(rc, 2, "--json + --ndjson must exit 2");
    }

    // FA6-13: Mermaid sanitization neutralizes `%%`, HTML tags, colons, and declares System for empty machine.
    let sanitized = p_driver::sanitize_mermaid_label("a%%{init}%%<b>x:y</b>\u{2028}z");
    assert!(!sanitized.contains("%%"), "got: {sanitized}");
    assert!(
        !sanitized.contains('<') && !sanitized.contains('>'),
        "got: {sanitized}"
    );
    assert!(!sanitized.contains(':'), "got: {sanitized}");
    assert!(!sanitized.contains('\u{2028}'), "got: {sanitized}");

    let trace = p_checker::ExecutionTrace {
        test_case: "tc%%bad".to_string(),
        seed: 0,
        steps: vec![p_checker::TraceStep {
            step: 0,
            kind: "error".to_string(),
            machine: String::new(),
            state: None,
            event: None,
            target: None,
            payload: None,
            detail: Some("%%{init: {'theme':'dark'}}%% <script>".to_string()),
        }],
    };
    let mmd = p_driver::render_mermaid_sequence(&trace);
    assert!(
        mmd.contains("participant M0 as System"),
        "empty machine must declare System participant:\n{mmd}"
    );
    assert!(!mmd.contains("%%"), "Mermaid directive leaked:\n{mmd}");
    assert!(!mmd.contains("<script>"), "HTML tag leaked:\n{mmd}");

    // FA6-14: `merge-scenario-coverage` on nonexistent path fails exit 1; empty `-pf` fails exit 2.
    {
        let mut host = MemHost::new();
        let rc = run_cli(
            args(&["merge-scenario-coverage", "/does/not/exist"]),
            &mut host,
        );
        assert_eq!(rc, 1, "nonexistent path must exit 1");

        let rc_empty_pf = run_cli(args(&["compile", "-pf", "--json"]), &mut host);
        assert_eq!(rc_empty_pf, 2, "empty -pf must exit 2");
    }

    // FA6-14: `--mutation --json` includes the schema version of check reports and an `ok` boolean.
    {
        let mut host = MemHost::new();
        host.add_file(
            "/work/Mut.p",
            "machine Main { var x: int; start state S { entry { x = 1; assert x == 1; } } }\n",
        );
        let rc = run_cli(
            args(&["check", "-pf", "/work/Mut.p", "--mutation", "--json"]),
            &mut host,
        );
        assert!(rc == 0 || rc == 1, "unexpected rc={rc}");
        let v: serde_json::Value =
            serde_json::from_str(&host.stdout).expect("valid mutation report");
        assert_eq!(v["schema_version"], CHECK_SCHEMA_VERSION);
        assert_eq!(v["ok"], rc == 0);
        assert!(v["reports"][0]["total_mutants"].is_u64());
    }
}

/// Without a test, the check starts with `Main`, so this is the driver that has to define `n`.
#[test]
fn a_constant_without_a_value_and_without_a_test() {
    for (main, idle, rc) in [
        ("assert n > 0;", "", 1),
        ("define n = 1; assert n > 0;", "", 0),
        // Nothing that runs uses it.
        ("", "assert n > 0;", 0),
    ] {
        let source = format!(
            "const n: int;\n\
             machine Main {{ start state S {{ entry {{ {main} }} }} }}\n\
             machine Idle {{ start state S {{ entry {{ {idle} }} }} }}\n"
        );
        let mut host = MemHost::new();
        host.add_file("/app/Main.p", source);
        let compiled = run_cli(args(&["compile", "-pf", "/app/Main.p"]), &mut host);
        assert_eq!(compiled, 0, "{}", host.stdout);
        let code = run_cli(args(&["check", "-pf", "/app/Main.p", "-s", "2"]), &mut host);
        assert_eq!(code, rc, "{main}: {}{}", host.stdout, host.stderr);
        let message = "neither the test nor its driver defines 'n'";
        assert_eq!(host.stdout.contains(message), rc == 1, "{}", host.stdout);
    }
}

const THREE_TESTS: &str = r#"
    const n: int;
    machine Good { start state S { entry {} } }
    machine Bad { start state S { entry { assert false, "bug in the second test"; } } }
    machine Sized { start state S { entry { assert n < 3, "too large"; } } }
    test tcGood {
      system { Good };
      main Good;
    }
    test tcBad {
      system { Bad };
      main Bad;
    }
    test tcSized(n_value: int in [1, 2, 3]) {
      system { Sized };
      main Sized;
      define n = n_value;
    }
"#;

/// Runs `p check` on [`THREE_TESTS`].
fn check_three_tests(extra: &[&str]) -> (i32, MemHost) {
    let mut host = MemHost::new();
    host.add_file("/work/Three.p", THREE_TESTS);
    let argv = [&["check", "-pf", "/work/Three.p"], extra].concat();
    let rc = run_cli(args(&argv), &mut host);
    (rc, host)
}

#[test]
fn json_reports_every_selected_test() {
    for mode in [
        &[][..],
        &["--mode", "pex"],
        &["--mode", "auto"],
        &["--sch-feedbackpct"],
    ] {
        let (rc, host) = check_three_tests(&[&["--json"], mode].concat());
        let run = all_reports(&host.stdout);
        assert_eq!((rc, run.ok), (1, false), "{mode:?}");
        let verdicts: Vec<_> = run
            .reports
            .iter()
            .map(|r| (r.test_case.as_str(), r.verdict))
            .collect();
        assert_eq!(
            verdicts,
            [
                ("tcGood", Verdict::Pass),
                ("tcBad", Verdict::Bug),
                ("tcSized_n_value_1", Verdict::Pass),
                ("tcSized_n_value_2", Verdict::Pass),
                ("tcSized_n_value_3", Verdict::Bug),
            ],
            "{mode:?}"
        );

        // The name of a parametric test selects all its variants, any other name one test.
        let (rc, host) = check_three_tests(&[&["--json", "-tc", "tcSized"], mode].concat());
        let run = all_reports(&host.stdout);
        assert_eq!((rc, run.ok, run.reports.len()), (1, false, 3), "{mode:?}");
        let (rc, host) = check_three_tests(&[&["--json", "-tc", "tcGood"], mode].concat());
        assert_eq!((rc, only_report(&host.stdout).ok), (0, true), "{mode:?}");
    }
}

#[test]
fn mermaid_draws_a_diagram_for_every_selected_test() {
    let (rc, host) = check_three_tests(&["--mermaid"]);
    assert_eq!(rc, 1);
    let sections: Vec<&str> = host.stdout.split("## ").skip(1).collect();
    assert_eq!(sections.len(), 5, "{}", host.stdout);
    for section in &sections {
        assert!(
            section.contains("\n```mermaid\nsequenceDiagram\n"),
            "{section}"
        );
        assert!(section.trim_end().ends_with("\n```"), "{section}");
    }
    assert!(sections[1].starts_with("tcBad\n"), "{}", sections[1]);
    assert!(
        sections[1].contains("bug in the second test"),
        "{}",
        sections[1]
    );

    // One test gives a plain Mermaid file, in every mode.
    for mode in [&[][..], &["--sch-feedbackpct"], &["--mode", "pex"]] {
        let (rc, host) = check_three_tests(&[&["--mermaid", "-tc", "tcBad"], mode].concat());
        assert_eq!(rc, 1, "{mode:?}");
        assert!(
            host.stdout.starts_with("sequenceDiagram\n"),
            "{}",
            host.stdout
        );
    }
}

#[test]
fn mutation_json_reports_every_selected_test() {
    let (rc, host) = check_three_tests(&["--mutation", "--json"]);
    let run: serde_json::Value = serde_json::from_str(&host.stdout).expect("one JSON document");
    assert_eq!(run["ok"], rc == 0);
    let names: Vec<_> = run["reports"]
        .as_array()
        .expect("a list of reports")
        .iter()
        .map(|r| r["test_case"].as_str().unwrap())
        .collect();
    assert_eq!(names.len(), 5, "{names:?}");
    assert_eq!(names[1], "tcBad");
}

fn check_model(src: &str, extra: &[&str]) -> (i32, MemHost) {
    let mut host = MemHost::new();
    host.add_file("/work/Model.p", src);
    let mut all = args(&["check", "-pf", "/work/Model.p", "-s", "5"]);
    all.extend(args(extra));
    let rc = run_cli(all, &mut host);
    (rc, host)
}

#[test]
fn a_model_without_tests_is_not_a_pass() {
    // Without a test, only a machine `Main` without a parameter says what to run.
    let worker = "machine Worker { start state S { entry { assert false; } } }";
    let main_with_parameter = "machine Main(n: int) { start state S { entry {} } }";
    let no_named_main = "machine Main { start state S {} } implementation I: { Worker };";
    for extra in ["", main_with_parameter, "implementation I: { Worker };"] {
        let src = format!("{worker} {extra}");
        for mode in ["bugfinding", "pex", "feedbackpct"] {
            let (rc, host) = check_model(&src, &["--mode", mode]);
            assert_eq!(rc, 3, "{src} {mode}: {}", host.stdout);
            assert!(
                host.stdout
                    .starts_with("[NOTHING CHECKED] The model declares no `test`")
            );

            let (rc, host) = check_model(&src, &["--mode", mode, "--json"]);
            assert_eq!(rc, 3);
            let run = all_reports(&host.stdout);
            assert!(!run.ok);
            let report = only_report(&host.stdout);
            assert_eq!((report.ok, report.verdict), (false, Verdict::NoTests));
            assert_eq!(
                (report.schedules_explored, report.exploration.states),
                (0, None)
            );
        }
        let (rc, host) = check_model(&src, &["--list-tests", "--json"]);
        assert_eq!(rc, 0);
        assert!(host.stdout.contains("\"tests\": []"), "{}", host.stdout);
        let (rc, host) = check_model(&src, &["-tc", "Default"]);
        assert_eq!((rc, host.stdout.as_str()), (1, ""));
        assert!(host.stderr.contains("the model declares no test"));
    }
    let (rc, _) = check_model(&format!("{worker} {no_named_main}"), &[]);
    assert_eq!(rc, 3, "`Main` is not part of the implementation");

    // A machine `Main` is run as before, and so is every declared test.
    let main = "machine Main { start state S { entry { new Worker(); } } }";
    for (test, name) in [
        ("", "Default"),
        ("test tc { system { Main, Worker }; main Main; }", "tc"),
    ] {
        let (rc, host) = check_model(&format!("{worker} {main} {test}"), &["--json"]);
        assert_eq!(rc, 1);
        let report = only_report(&host.stdout);
        assert_eq!(
            (report.test_case.as_str(), report.verdict),
            (name, Verdict::Bug)
        );
    }
}

#[test]
fn declarations_that_are_not_evaluated_are_counted() {
    let decls = "init true; axiom a1: true; axiom a2: 1 < 2; \
                 invariant wrong: forall (m: Main) :: m.n < 3; \
                 lemma l { invariant a: true; invariant b: true; }";
    let note = "Not evaluated: 3 `invariant`, 1 `init-condition`, 2 `axiom` declaration(s).";
    let machine = |cond| {
        format!(
            "machine Main {{ var n: int; start state S {{ entry {{ n = 5; assert {cond}; }} }} }}"
        )
    };
    let no_test = "machine Other { start state S {} }".to_string();
    for (model, rc) in [(machine("true"), 0), (machine("false"), 1), (no_test, 3)] {
        let decls = if rc == 3 {
            decls.replace("(m: Main) :: m.n < 3", "(m: Other) :: true")
        } else {
            decls.to_string()
        };
        for mode in ["bugfinding", "pex", "bfs", "auto", "feedbackpct"] {
            let src = format!("{model} {decls}");
            let (code, host) = check_model(&src, &["--mode", mode]);
            assert_eq!(code, rc, "{mode}: {} {}", host.stdout, host.stderr);
            assert!(host.stdout.contains(note), "{mode}: {}", host.stdout);

            let (_, host) = check_model(&src, &["--mode", mode, "--json"]);
            let counts = only_report(&host.stdout).not_evaluated;
            assert_eq!(
                (counts.invariants, counts.init_conditions, counts.axioms),
                (3, 1, 2)
            );
        }
        let (_, host) = check_model(&model, &["--json"]);
        assert!(!host.stdout.contains("not_evaluated"));
    }
}

#[test]
fn a_spec_that_saw_no_event_is_named_but_passes() {
    // `eRare` is sent only if all choices are true, which most random schedules do not do.
    let src = r#"
        event eGo; event eRead: int; event eRare; event eUnseen;
        machine Main { var n: int; start state S {
            entry { send this, eGo; }
            on eGo do {
                if (false) { announce eRead, 7; }
                if ($) { n = n + 1; if (n == 5) { announce eRare; } else { send this, eGo; } }
            }
        } }
        spec Reads observes eRead { start state S { on eRead do (x: int) { assert x == 0; } } }
        spec Rare observes eRare { start state S { ignore eRare; } }
        scenario Unseen observes eUnseen {
            start cold state S { on eUnseen goto Seen; } hot state Seen {} }
        test tcBoth {
          system { Main };
          main Main;
          check Reads, Rare;
        }
        test tcNone {
          system { Main };
          main Main;
        }
    "#;
    for mode in [
        &["-s", "300"][..],
        &["-s", "300", "--jobs", "3"],
        &["-s", "300", "--default-buffer", "bag"],
        &["-s", "300", "--default-buffer", "perSender"],
        &["-s", "300", "--mode", "feedbackpct"],
        &["--mode", "pex"],
        &["--mode", "pex", "--default-buffer", "bag"],
        &["--mode", "pex", "--default-buffer", "perSender"],
        &["--mode", "bfs", "--jobs", "3", "--default-buffer", "bag"],
        &["--mode", "bfs"],
        &["--mode", "bfs", "--jobs", "3"],
        &["--mode", "pex", "--jobs", "3", "--no-liveness"],
        &["--mode", "iddfs"],
        &["--mode", "pex", "--dpor"],
        &["--mode", "pex", "--dpor", "--no-liveness"],
        &["--mode", "pex", "--symmetry", "--scalarset"],
        &["--mode", "auto"],
        &["--mode", "auto", "--max-depth", "2", "-s", "400"],
    ] {
        let mut extra = mode.to_vec();
        extra.push("--json");
        let (_, host) = check_model(src, &extra);
        let run = all_reports(&host.stdout);
        let names: Vec<_> = run
            .reports
            .iter()
            .map(|r| &r.specs_without_events)
            .collect();
        assert_eq!(names, [&vec!["Reads".to_string()], &vec![]], "{mode:?}");
        assert_eq!(run.ok, !mode.contains(&"--max-depth"), "{mode:?}");
    }
    let (rc, host) = check_model(src, &["--mode", "pex"]);
    assert_eq!(rc, 0);
    let note = "No event reached spec Reads in any run, so this check says nothing about it.";
    assert_eq!(host.stdout.matches(note).count(), 1, "{}", host.stdout);

    // One schedule is not enough for `Rare`.
    let (_, host) = check_model(src, &["-s", "1", "-tc", "tcBoth", "--json"]);
    assert_eq!(
        only_report(&host.stdout).specs_without_events,
        ["Reads", "Rare"]
    );

    // A bug ends the check early, so that nothing can be said about the specs.
    let buggy = src.replace("if (false)", "assert false; if (false)");
    let (rc, host) = check_model(&buggy, &["-tc", "tcBoth", "--json"]);
    assert_eq!(rc, 1);
    assert!(only_report(&host.stdout).specs_without_events.is_empty());
}

#[test]
fn a_reduction_without_effect_is_named() {
    let unused = |src: &str, extra: &[&str]| {
        let mut extra = extra.to_vec();
        extra.push("--json");
        let (_, host) = check_model(src, &extra);
        let report = only_report(&host.stdout);
        let list = report.reductions_without_effect.into_iter();
        let list: Vec<(String, String)> = list.map(|r| (r.reduction, r.reason)).collect();
        let size = (report.exploration.states, report.exploration.transitions);
        (list, size)
    };

    // The workers can be exchanged, although a number that came with a worker is compared.
    let pool = include_str!("../../../Tst/runtime/scalarset_numbers_next_to_machines.p")
        .replace("assert m.round >= last", "assert m.round > 0");
    let (_, all_states) = unused(&pool, &["--mode", "pex"]);
    for bag in [
        &[][..],
        &["--default-buffer", "bag"],
        &["--default-buffer", "perSender"],
        &["--exact-state"],
        &["--mode", "auto"],
    ] {
        let (list, states) = unused(&pool, &[bag, &["--scalarset"]].concat());
        assert_eq!(list, [], "{bag:?}");
        assert!(states < all_states, "{bag:?}: {states:?} {all_states:?}");
    }

    // Source sets must not make this search larger, and they say that they do not help.
    let (_, exchanged) = unused(&pool, &["--mode", "pex", "--scalarset"]);
    let (list, both) = unused(&pool, &["--scalarset", "--dpor", "--no-liveness"]);
    assert!(both <= exchanged, "{both:?} {exchanged:?}");
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].1, "`--scalarset` leaves it nothing to skip");

    // Here every worker has a number of its own.
    let numbered = pool
        .replace("new Worker(this);", "new Worker(this, i);")
        .replace(
            "Worker(boss: machine)",
            "Worker(boss: machine, number: int)",
        )
        .replace(
            "entry {\n            send",
            "entry {\n            round = 10 * number; send",
        );
    let (list, states) = unused(&numbered, &["--scalarset"]);
    assert_eq!(list.len(), 1);
    assert!(
        list[0]
            .1
            .starts_with("no two states differed only in which machine")
    );
    assert_eq!(states, unused(&numbered, &["--mode", "pex"]).1);
    let (list, _) = unused(&numbered, &["--scalarset", "--dpor", "--no-liveness"]);
    let last = list.last().expect("the option is named");
    assert!(
        last.1
            .ends_with("It also leaves `--dpor` hardly any step to skip")
    );

    // Here the program can tell the workers apart.
    let text = pool.replace("last = m.round;", "text = f\"{m.from}\";");
    let text = text.replace("var last: int;", "var last: int; var text: string;");
    let (list, _) = unused(&(text + "fun f(s: string) {}"), &["--scalarset"]);
    let why = "cannot be exchanged, because the program uses text made from one";
    assert_eq!(list[0].0, "scalarset");
    assert_eq!(list[0].1, format!("Worker, Main {why}"));

    // Ordinary machines send to each other, so only source sets skip steps.
    for (extra, reason) in [
        (&["--dpor"][..], "this form of it helps only if"),
        (
            &["--dpor", "--default-buffer", "bag"],
            "it needs `[buffer = queue]` on every machine, which `Worker` and `Main` do not have",
        ),
        (
            &["--dpor", "--mode", "bugfinding"],
            "only an exhaustive search uses it",
        ),
        (
            &["--dpor", "--mode", "feedbackpct"],
            "only an exhaustive search uses it",
        ),
    ] {
        let (list, _) = unused(&pool, extra);
        assert_eq!(list.len(), 1, "{extra:?}");
        assert_eq!(list[0].0, "dpor");
        assert!(list[0].1.starts_with(reason), "{extra:?}: {}", list[0].1);
    }
    assert_eq!(unused(&pool, &["--dpor", "--no-liveness"]).0, []);
    let (list, _) = unused(&pool, &["--dpor", "--symmetry", "--no-liveness"]);
    assert_eq!(list.len(), 2);
    assert!(list[0].1.starts_with("this form of it helps only if"));

    let choice = |used| {
        format!(
            "machine Main {{ var n: int; start state S {{ entry {{ var b: bool; b = $; \
             if ({used}) {{ n = 1; }} }} }} }}"
        )
    };
    for mode in [
        &[][..],
        &["--dpor"],
        &["--scalarset"],
        &["--default-buffer", "bag"],
    ] {
        let extra = [mode, &["--symmetry"]].concat();
        let names = |src: &str| {
            let (list, _) = unused(src, &extra);
            list.into_iter().any(|(name, _)| name == "symmetry")
        };
        assert!(names(&choice("b")), "{mode:?}");
        assert!(!names(&choice("true")), "{mode:?}");
    }

    // The text report says it too, and nothing is said about reductions that nobody asked for.
    let (_, host) = check_model(&numbered, &["--scalarset"]);
    assert!(
        host.stdout
            .contains("--scalarset had no effect: no two states")
    );
    let (_, host) = check_model(&numbered, &["--mode", "pex"]);
    assert!(!host.stdout.contains("had no effect"));
}

/// The liveness spec of the Client Server tutorial says that every request is answered. A correct
/// bank that serves a client forever must satisfy it, and one that stops answering must not.
#[test]
fn the_client_server_tutorial_accepts_a_bank_that_serves_forever() {
    let tutorial = include_str!("../../../Tutorial/1_ClientServer/spec/BankBalanceCorrect.p");
    let start = tutorial.find("spec GuaranteedWithDrawProgress");
    let spec = &tutorial[start.expect("the tutorial has this spec")..];
    let model = |answers: &str| {
        format!(
            "type tWithDrawReq = (source: machine, rId: int);
             type tWithDrawResp = (rId: int);
             event eWithDrawReq: tWithDrawReq;
             event eWithDrawResp: tWithDrawResp;
             machine Bank {{ start state S {{ on eWithDrawReq do (r: tWithDrawReq) {{
                if ({answers}) {{ send r.source, eWithDrawResp, (rId = r.rId,); }} }} }} }}
             machine Main {{ var bank: machine; start state S {{
                entry {{ bank = new Bank(); send bank, eWithDrawReq, (source = this, rId = 1); }}
                on eWithDrawResp do (r: tWithDrawResp) {{
                    send bank, eWithDrawReq, (source = this, rId = 1); }} }} }}
             {spec}
             test tc {{ system {{ Main, Bank }}; main Main; check GuaranteedWithDrawProgress; }}"
        )
    };
    let (code, host) = check_model(&model("true"), &["--mode", "pex"]);
    assert_eq!(code, 0, "{}", host.stdout);
    let (code, host) = check_model(&model("false"), &["--mode", "pex"]);
    assert_eq!(code, 1, "{}", host.stdout);
}

#[test]
fn buffer_flags_that_do_not_exist_are_usage_errors() {
    let src = "machine Main { start state S { } } test tc { system { Main }; main Main; }";
    for old in ["fifo", "bag"] {
        let (rc, host) = check_model(src, &["--transport", old]);
        assert_eq!(rc, 2, "{}", host.stderr);
        assert!(host.stderr.contains("--transport is now --default-buffer"));
        assert!(host.stderr.contains("`--default-buffer queue` for `fifo`"));
        assert!(!host.stdout.contains("PASS"), "{}", host.stdout);
    }
    // The names are those of the annotation.
    for wrong in [&["--default-buffer", "fifo"][..], &["--default-buffer"]] {
        let (rc, host) = check_model(src, wrong);
        assert_eq!(rc, 2, "{}", host.stderr);
        assert!((host.stderr).contains("--default-buffer requires queue, perSender or bag"));
    }
    for kind in ["queue", "perSender", "bag"] {
        let (rc, host) = check_model(src, &["--default-buffer", kind]);
        assert_eq!(rc, 0, "{kind}: {}", host.stderr);
    }
}

/// The specs start before the first step of a run.
#[test]
fn a_report_says_which_spec_failed_when_it_started() {
    let report = |entry: &str, mode: &str| {
        let src = format!(
            "event eGo;
            machine Driver {{ start state Init {{ entry {{ announce eGo; }} }} }}
            spec Fine observes eGo {{ start state Init {{ ignore eGo; }} }}
            spec S(limit: int) observes eGo {{
                var m: map[int, int];
                start state Init {{ entry {{ goto Next; }} ignore eGo; }}
                state Next {{
                    entry {{ var n = 4; {entry} }}
                    ignore eGo;
                }}
            }}
            test tc {{ system {{ Driver }}; main Driver; check Fine, S(3); }}"
        );
        let (rc, host) = check_model(&src, &["--mode", mode, "--json"]);
        let mut run: CheckRunReport = serde_json::from_str(&host.stdout)
            .unwrap_or_else(|e| panic!("{e}: {} {}", host.stdout, host.stderr));
        (rc, run.reports.remove(0))
    };
    for mode in ["bugfinding", "pex", "bfs", "iddfs", "auto", "feedbackpct"] {
        for (entry, message) in [
            ("assert n < limit, f\"{n}\";", "Assertion failed in S(1): 4"),
            ("m[3] = m[n];", "key not found in map"),
        ] {
            let (rc, report) = report(entry, mode);
            assert_eq!((rc, report.verdict), (1, Verdict::Bug), "{mode}");
            let bug = report.bug.unwrap();
            assert_eq!(bug.message, message, "{mode}");
            assert_eq!(bug.failing_machine.as_deref(), Some("S(1)"), "{mode}");
            assert_eq!(bug.state.as_deref(), Some("Next"), "{mode}");
            assert_eq!(bug.span.unwrap().line, 8, "{mode}");
            let steps = bug.shrunk_trace_summary.iter();
            let steps: Vec<_> = steps
                .map(|s| (s.kind.as_str(), s.machine.as_str(), s.state.as_deref()))
                .collect();
            let expected = [
                ("create_monitor", "Fine(0)", None),
                ("state_entry", "Fine(0)", Some("Init")),
                ("create_monitor", "S(1)", None),
                ("state_entry", "S(1)", Some("Init")),
                ("goto", "S(1)", Some("Next")),
                ("state_exit", "S(1)", Some("Init")),
                ("state_entry", "S(1)", Some("Next")),
                ("error", "S(1)", Some("Next")),
            ];
            assert_eq!(steps, expected, "{mode}");
        }

        // Neither of these is a bug.
        let (rc, endless) = report("while (true) { n = n + 1; }", mode);
        assert_eq!((rc, endless.verdict), (3, Verdict::Incomplete), "{mode}");
        let detail = endless.limits[0].detail.as_deref();
        let expected = "S(1) was running in state 'Next'";
        assert!(detail.unwrap().contains(expected), "{mode}: {detail:?}");
        let (rc, none) = report("assume n < limit;", mode);
        assert_eq!((rc, none.verdict), (3, Verdict::AllRunsDiscarded), "{mode}");
    }
}
