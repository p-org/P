#![forbid(unsafe_code)]
//! Auto-discovering integration test runner for the three first-class P 4.0 directive-driven
//! test suites: `Tst/ui/`, `Tst/runtime/`, and `Tst/conformance/`.

use std::path::{Path, PathBuf};
use std::time::Instant;

use p_test_harness::runner::{run_p_file, run_p_source};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates/")
        .parent()
        .expect("repo root")
        .to_path_buf()
}

fn discover_p_files(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let entries = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("failed to read suite dir '{}': {e}", dir.display()));
    for entry in entries {
        let entry = entry.expect("dir entry");
        let path = entry.path();
        if path.is_dir() {
            files.extend(discover_p_files(&path));
        } else if path.extension().and_then(|e| e.to_str()) == Some("p") {
            files.push(path);
        }
    }
    files.sort();
    files
}

fn run_suite(rel_dir: &str, min_expected: usize) {
    let start = Instant::now();
    let dir = repo_root().join(rel_dir);
    let files = discover_p_files(&dir);
    assert!(
        files.len() >= min_expected,
        "expected at least {min_expected} .p files in '{rel_dir}', found {}",
        files.len()
    );

    let mut failures = Vec::new();
    for path in &files {
        let rel = path
            .strip_prefix(repo_root())
            .unwrap_or(path)
            .display()
            .to_string();
        let t0 = Instant::now();
        match run_p_file(path) {
            Ok(rep) => {
                println!(
                    "  [PASS] {rel} (mode={}, fmt={}, lsp={}, vm_inv={}, replay={}, shrink={}, engines=[{}], {:.1}ms)",
                    rep.mode.as_str(),
                    rep.fmt_verified,
                    rep.lsp_verified,
                    rep.vm_invariants_verified,
                    rep.replay_verified,
                    rep.shrink_verified,
                    rep.engines_run.join(", "),
                    t0.elapsed().as_secs_f64() * 1000.0,
                );
            }
            Err(err) => {
                println!("  [FAIL] {rel}: {err}");
                failures.push(format!("{rel}: {err}"));
            }
        }
    }

    println!(
        "Suite {rel_dir}: {}/{} passed in {:.2}s",
        files.len() - failures.len(),
        files.len(),
        start.elapsed().as_secs_f64()
    );

    assert!(
        failures.is_empty(),
        "Suite '{rel_dir}' had {} failure(s):\n{}",
        failures.len(),
        failures.join("\n\n")
    );
}

#[test]
fn suite_tst_ui() {
    run_suite("Tst/ui", 10);
}

#[test]
fn suite_tst_runtime() {
    run_suite("Tst/runtime", 8);
}

#[test]
fn suite_tst_conformance() {
    run_suite("Tst/conformance", 4);
}

#[test]
fn a_bug_has_to_be_reported_at_the_marked_line() {
    let src = |mode: &str, header: &str, first: &str, second: &str| {
        format!(
            "//@ mode: {mode}\n{header}\nevent eGo;\nmachine M {{\n    entry {{\n        \
             send this, eGo;{first}\n        assert false;{second}\n    }}\n    ignore eGo;\n}}\n\
             test tc {{\n    system {{ M }};\n    main M;\n}}\n"
        )
    };
    let bug = "//@ expect: bug(AssertionFailure)\n//@ engines: bugfinding, pex, pex+dpor, \
               pex+bfs, pex+iddfs, pex+exact, pex+ample, pex+symmetry, pex+scalarset\n";
    let run = |src: String| run_p_source("bug.p", &src).map(|_| ());
    assert_eq!(run(src("check", bug, "", " //~ BUG")), Ok(()));
    let elsewhere = run(src("check", bug, " //~ BUG", "")).unwrap_err();
    assert!(
        elsewhere.contains("expected the bug in line [8], got Some(9)"),
        "{elsewhere}"
    );
    let only_one = run(src("check", bug, " //~ BUG", " //~ BUG")).unwrap_err();
    assert!(only_one.contains("expected a bug in line 8"), "{only_one}");
    let not_run = run(src("compile-pass", "", "", " //~ BUG")).unwrap_err();
    assert!(not_run.contains("its mode is 'compile-pass'"), "{not_run}");
}
