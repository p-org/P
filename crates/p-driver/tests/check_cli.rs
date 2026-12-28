//! End-to-end integration tests for `p check` CLI, all 4 report views, `--list-tests`,
//! `Tutorial/1_ClientServer`, and `Tutorial/6_Raft`.

use std::path::{Path, PathBuf};

use p_checker::{BugCategory, CHECK_SCHEMA_VERSION, CheckReport};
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

#[test]
fn list_tests_via_memhost_text_and_json() {
    let mut host = MemHost::new();
    host.add_file(
        "/work/Tests.p",
        r#"
        machine Main {
            start state S { entry {} }
        }
        test tcAlpha [main=Main]: { Main };
        test tcBeta [main=Main]: { Main };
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
fn all_four_report_views_on_buggy_program_via_memhost() {
    let src = r#"
        event eCancel;
        machine Server {
            start state Wait {}
        }
        machine Client {
            var s: Server;
            start state Init {
                entry {
                    s = new Server();
                    send s, eCancel;
                }
            }
        }
        test tcBug [main=Client]: { Client, Server };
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

    // 2. JSON view (Contract 2 CheckReport v1) + `--legacy-output`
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
    let report: CheckReport = serde_json::from_str(&host.stdout).expect("valid CheckReport v1");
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
fn cli_exit_codes_for_usage_error_and_compile_error() {
    let mut host = MemHost::new();
    let rc_usage = run_cli(args(&["check", "--unknown-flag"]), &mut host);
    assert_eq!(rc_usage, 2);

    host.stdout.clear();
    host.stderr.clear();
    host.add_file("/work/Bad.p", "machine Broken { invalid syntax !!! }");
    let rc_compile = run_cli(args(&["check", "--json", "-pf", "/work/Bad.p"]), &mut host);
    assert_eq!(rc_compile, 1);
    let rep: CheckReport = serde_json::from_str(&host.stdout).expect("valid JSON on compile error");
    assert!(!rep.ok);
    assert!(!rep.lints.is_empty());
}

#[test]
fn tutorial_1_client_server_single_passes_and_abstract_finds_bug() {
    let pproj = repo_root()
        .join("Tutorial/1_ClientServer/ClientServer.pproj")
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
    let rep_ok: CheckReport = serde_json::from_str(&host.stdout).expect("valid CheckReport");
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
    let rep_bug: CheckReport = serde_json::from_str(&host.stdout).expect("valid CheckReport");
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
        .join("Tutorial/6_Raft/Raft.pproj")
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
    let rep: CheckReport = serde_json::from_str(&host.stdout).expect("valid CheckReport");
    assert!(rep.ok);
    assert_eq!(rep.bugs_found, 0);
    assert_eq!(rep.schedules_explored, 5);
}
