//! Runs `p verify` and `p check` on every model in `Tst/verify/` and compares both verdicts with
//! the file's header:
//!
//! ```text
//! //@ verify: pass | fail | incomplete | unsupported
//! //@ check: pass | fail | skip [options of p check]
//! ```
//!
//! `fail` means that a proof obligation failed, not that Lean rejected the generated file.
//! `incomplete` means that every obligation holds but something in the model has none.
//! `unsupported` means a V0101 error. A model that the checker finds a bug in must never verify.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, mpsc};

use p_backend_plean::{
    DEFAULT_TSTACK_KB, PLeanBackendOptions, discover_plean_root, plean_required_in_env,
    verify_p_project,
};
use p_driver::verify::{VerifyReport, VerifyVerdict};
use p_driver::{CompileOptions, MemHost, run_cli};
use serde_json::Value;

/// Each verification runs several Lean processes.
const AT_ONCE: usize = 4;

struct Case {
    name: String,
    src: String,
    verify: String,
    check: String,
    check_options: Vec<String>,
}

fn cases() -> Vec<Case> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Tst/verify");
    let mut paths: Vec<PathBuf> = fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "p"))
        .collect();
    paths.sort();
    let header = |src: &str, key: &str, path: &Path| -> String {
        let prefix = format!("//@ {key}:");
        src.lines()
            .find_map(|l| l.strip_prefix(&prefix))
            .unwrap_or_else(|| panic!("{}: no '{prefix}' line", path.display()))
            .trim()
            .to_string()
    };
    paths
        .iter()
        .map(|p| {
            let src = fs::read_to_string(p).unwrap();
            let check = header(&src, "check", p);
            let mut words = check.split_whitespace().map(String::from);
            Case {
                name: p.file_stem().unwrap().to_string_lossy().into_owned(),
                verify: header(&src, "verify", p),
                check: words.next().unwrap_or_default(),
                check_options: words.collect(),
                src,
            }
        })
        .collect()
}

fn verify(case: &Case, plean_root: &Path) -> VerifyReport {
    // Not the system's temporary directory: two checkouts that test at once would share it.
    let out_dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("p4_verify_suite")
        .join(&case.name);
    let _ = fs::remove_dir_all(&out_dir);
    fs::create_dir_all(&out_dir).unwrap();
    let mut host = MemHost::new();
    host.add_file("/work/M.p", case.src.as_str());
    let compile_opts = CompileOptions {
        pfiles: vec!["/work/M.p".to_string()],
        ..CompileOptions::default()
    };
    let opts = PLeanBackendOptions {
        plean_root: plean_root.to_path_buf(),
        out_dir,
        module_name: Some("Mod".to_string()),
        auto_verify: true,
        jobs: 2,
        tstack_kb: Some(DEFAULT_TSTACK_KB),
        json: true,
    };
    verify_p_project(&host, &compile_opts, &opts)
}

fn verify_problem(case: &Case, report: &VerifyReport) -> Option<String> {
    let unsupported = (report.diagnostics.iter())
        .any(|d| d.code.as_deref() == Some("V0101") && d.severity.as_str() == "error");
    let as_expected = match case.verify.as_str() {
        "pass" => report.verdict == VerifyVerdict::Proved,
        "fail" => report.verdict == VerifyVerdict::Failed && report.failed_count > 0,
        "incomplete" => report.verdict == VerifyVerdict::Incomplete && report.failed_count == 0,
        "unsupported" => unsupported && !report.ok,
        other => panic!("{}: unknown verdict '{other}'", case.name),
    };
    (!as_expected).then(|| {
        format!(
            "{}: expected '{}', got\n{}",
            case.name,
            case.verify,
            report.render_text()
        )
    })
}

#[test]
fn checker_verdicts_match_the_headers() {
    let mut problems = Vec::new();
    for case in cases() {
        assert!(
            !(case.verify == "pass" && case.check == "fail"),
            "{}: a model with a bug must not verify",
            case.name
        );
        let expected = match case.check.as_str() {
            "pass" => 0,
            "fail" => 1,
            "skip" => continue,
            other => panic!("{}: unknown verdict '{other}'", case.name),
        };
        let (code, _) = check(&case, &case.check_options);
        if code != expected {
            problems.push(format!("{}: exit code {code}, not {expected}", case.name));
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// The exit code of `p check` and what it prints.
fn check(case: &Case, options: &[String]) -> (i32, String) {
    let mut host = MemHost::new();
    host.add_file("/work/M.p", case.src.as_str());
    let args = ["check", "-pf", "/work/M.p", "-tc", "tc", "-s", "100"].map(String::from);
    let code = run_cli(args.into_iter().chain(options.iter().cloned()), &mut host);
    (code, host.stdout.clone())
}

/// A proof says that an invariant has a value in every state and is true.
#[test]
fn checker_finds_no_fault_in_proved_invariants() {
    let (mut evaluated, mut problems) = (0, Vec::new());
    for case in (cases().iter()).filter(|c| c.verify == "pass" && c.check != "skip") {
        let options = ["--invariants", "--json"].map(String::from);
        let report: Value = serde_json::from_str(&check(case, &options).1).unwrap();
        for p in report["reports"][0]["properties"]
            .as_array()
            .into_iter()
            .flatten()
        {
            if p["kind"] != "invariant" {
                continue;
            }
            match p["status"].as_str() {
                Some("held") => evaluated += 1,
                Some("not_checked") => {}
                other => problems.push(format!("{}: {}: {other:?}", case.name, p["name"])),
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    assert!(evaluated > 80, "only {evaluated} invariants were evaluated");
}

#[test]
fn live_lean_verdicts_match_the_headers() {
    let root =
        discover_plean_root().filter(|r| r.join(".lake/build/lib/lean/PLean.olean").exists());
    let Some(root) = root else {
        assert!(
            !plean_required_in_env(),
            "PLEAN_REQUIRED=1, but there is no built PLean"
        );
        eprintln!("SKIPPED live_lean_verdicts_match_the_headers: no built PLean");
        return;
    };
    let cases = cases();
    let next = AtomicUsize::new(0);
    let problems = Mutex::new(Vec::new());
    let (tx, rx) = mpsc::channel::<()>();
    std::thread::scope(|scope| {
        for _ in 0..AT_ONCE {
            let tx = tx.clone();
            let (cases, next, problems, root) = (&cases, &next, &problems, &root);
            scope.spawn(move || {
                while let Some(case) = cases.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let report = verify(case, root);
                    if let Some(p) = verify_problem(case, &report) {
                        problems.lock().unwrap().push(p);
                    }
                    let _ = tx.send(());
                }
            });
        }
    });
    drop(tx);
    assert_eq!(rx.iter().count(), cases.len());
    let problems = problems.into_inner().unwrap();
    assert!(problems.is_empty(), "{}", problems.join("\n\n"));
}
