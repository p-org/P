//! Integration tests for `p-project` against `Tst/P4Tests/Project/`, all 22 projects of `Tutorial/`,
//! `Tst/PortfolioTests/`, and `Tst/ObserveFixtures/`.

use std::path::{Path, PathBuf};

use p_diag::codes;
use p_project::{LoadOptions, ProjectFs, load_project};

struct StdFs;

impl ProjectFs for StdFs {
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
        let mut entries = Vec::new();
        for entry in std::fs::read_dir(dir).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            entries.push(entry.path().to_string_lossy().into_owned());
        }
        entries.sort();
        Ok(entries)
    }

    fn canonicalize(&self, path: &str) -> Result<String, String> {
        std::fs::canonicalize(path)
            .map(|p| p.to_string_lossy().into_owned())
            .map_err(|e| e.to_string())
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

fn find_projects(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for entry in std::fs::read_dir(&d).expect("read_dir") {
            let entry = entry.expect("entry");
            let p = entry.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.ends_with("p.toml") {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

#[test]
fn p4tests_include_cycle_rejected_with_p0003() {
    let path = repo_root().join("Tst/P4Tests/Project/IncludeCycle/A.pproj");
    let errs = load_project(&StdFs, path.to_str().unwrap(), &LoadOptions::default())
        .unwrap_err()
        .diagnostics;
    assert!(
        errs.iter().any(|e| e.code == Some(codes::P_INCLUDE_CYCLE)),
        "expected P0003 cycle error, got: {errs:?}"
    );
}

#[test]
fn p4tests_foreign_csharp_rejected_unless_ignored() {
    let path = repo_root().join("Tst/P4Tests/Project/ForeignCSharpRejected/ForeignCSharp.pproj");
    let errs = load_project(&StdFs, path.to_str().unwrap(), &LoadOptions::default())
        .unwrap_err()
        .diagnostics;
    assert!(
        errs.iter()
            .any(|e| e.code == Some(codes::P_UNSUPPORTED_FOREIGN)),
        "expected P0004 foreign error, got: {errs:?}"
    );

    let proj = load_project(
        &StdFs,
        path.to_str().unwrap(),
        &LoadOptions {
            ignore_foreign_files: true,
        },
    )
    .expect("should load with --ignore-foreign-files");
    assert_eq!(proj.p_files.len(), 1);
    assert_eq!(proj.ignored_foreign_files.len(), 1);
}

#[test]
fn p4tests_relative_include_precedence() {
    let path = repo_root().join("Tst/P4Tests/Project/RelativeIncludePrecedence/Sub/Child.pproj");
    let proj = load_project(&StdFs, path.to_str().unwrap(), &LoadOptions::default())
        .expect("relative include should resolve cleanly");
    assert_eq!(proj.p_files.len(), 2);
    assert!(proj.p_files.iter().any(|p| p.ends_with("Child.p")));
    assert!(proj.p_files.iter().any(|p| p.ends_with("Shared.p")));
}

fn loads(project: &Path) {
    let path = project.to_str().unwrap();
    let loaded = load_project(&StdFs, path, &LoadOptions::default());
    let loaded = loaded.unwrap_or_else(|e| panic!("{path}: {e:?}"));
    assert!(!loaded.p_files.is_empty(), "{path}");
    assert!(loaded.ignored_foreign_files.is_empty(), "{path}");
}

#[test]
fn loads_all_22_tutorials() {
    let projects = find_projects(&repo_root().join("Tutorial"));
    assert_eq!(projects.len(), 22);
    projects.iter().for_each(|project| loads(project));
}

#[test]
fn loads_portfolio_and_observe_projects() {
    for (dir, count) in [("Tst/PortfolioTests", 3), ("Tst/ObserveFixtures", 2)] {
        let projects = find_projects(&repo_root().join(dir));
        assert_eq!(projects.len(), count, "{dir}");
        projects.iter().for_each(|project| loads(project));
    }
}
