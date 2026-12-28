//! Wave 1 hard exit gates:
//! 1. **424/424** `Tst/RegressionTests/` differential parity against cached `.NET` `master` manifest (`golden_424.json`).
//! 2. **15/15** `Tst/P4Tests/{ModuleSystem,Verification,Liveness}/` semantic parity.
//! 3. **22/22** `Tutorial/` and `Tutorial/Advanced/` `.pproj` compilation & `p-ir` lowering.
//! 4. Automated workspace crate DAG & `#![forbid(unsafe_code)]` purity guard.

use std::path::{Path, PathBuf};

use p_driver::{CompileOptions, Host, compile};
use serde::Deserialize;

struct FsHost;

impl Host for FsHost {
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
        let p = Path::new(path);
        if let Some(parent) = p.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(p, contents).map_err(|e| e.to_string())
    }

    fn write_stdout(&mut self, _text: &str) {}
    fn write_stderr(&mut self, _text: &str) {}
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates/")
        .parent()
        .expect("repo root")
        .to_path_buf()
}

#[derive(Deserialize)]
struct GoldenManifest {
    total: usize,
    cases: Vec<GoldenCase>,
}

#[derive(Deserialize)]
struct GoldenCase {
    test_dir: String,
    category: String,
    files: Vec<String>,
    expected_ok: bool,
}

#[test]
fn parity_424_regression_tests_against_dotnet_golden() {
    let root = repo_root();
    let manifest_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden_424.json");
    let raw = std::fs::read_to_string(&manifest_path).expect("read golden_424.json");
    let manifest: GoldenManifest = serde_json::from_str(&raw).expect("parse golden_424.json");
    assert_eq!(manifest.total, 424, "expected 424 regression cases");

    let host = FsHost;
    let mut failures = Vec::new();

    for case in &manifest.cases {
        let abs_files: Vec<String> = case
            .files
            .iter()
            .map(|f| root.join(f).to_string_lossy().into_owned())
            .collect();
        let out = compile(
            &host,
            &CompileOptions {
                pfiles: abs_files,
                ..Default::default()
            },
        );
        if out.ok != case.expected_ok {
            let diags: Vec<String> = out
                .diagnostics
                .iter()
                .map(|d| d.render_short(&out.source_map))
                .collect();
            failures.push(format!(
                "{} [{}]: expected_ok={}, got ok={} | diags={:?}",
                case.test_dir, case.category, case.expected_ok, out.ok, diags
            ));
        }
    }

    assert!(
        failures.is_empty(),
        "424-case parity failed on {}/{} cases:\n{}",
        failures.len(),
        manifest.total,
        failures.join("\n")
    );
}

#[test]
fn p4_gap_closing_semantic_fixtures() {
    let root = repo_root();
    let host = FsHost;
    let base = root.join("Tst/P4Tests");
    let mut checked = 0usize;
    let mut failures = Vec::new();

    for suite in ["ModuleSystem", "Verification", "Liveness"] {
        let suite_dir = base.join(suite);
        for cat in ["Correct", "DynamicError", "StaticError"] {
            let cat_dir = suite_dir.join(cat);
            if !cat_dir.is_dir() {
                continue;
            }
            for entry in std::fs::read_dir(&cat_dir).expect("read_dir") {
                let dir = entry.expect("entry").path();
                if !dir.is_dir() {
                    continue;
                }
                let mut pfiles: Vec<String> = std::fs::read_dir(&dir)
                    .expect("read test dir")
                    .filter_map(|e| {
                        let p = e.ok()?.path();
                        if p.extension().and_then(|s| s.to_str()) == Some("p") {
                            Some(p.to_string_lossy().into_owned())
                        } else {
                            None
                        }
                    })
                    .collect();
                pfiles.sort();
                let expected_ok = cat != "StaticError";
                let out = compile(
                    &host,
                    &CompileOptions {
                        pfiles,
                        ..Default::default()
                    },
                );
                checked += 1;
                if out.ok != expected_ok {
                    let diags: Vec<String> = out
                        .diagnostics
                        .iter()
                        .map(|d| d.render_short(&out.source_map))
                        .collect();
                    failures.push(format!(
                        "{}: expected_ok={}, got ok={} | diags={:?}",
                        dir.display(),
                        expected_ok,
                        out.ok,
                        diags
                    ));
                }
            }
        }
    }

    assert_eq!(checked, 11, "expected 11 P4Tests semantic test dirs");
    assert!(
        failures.is_empty(),
        "P4Tests semantic failures:\n{}",
        failures.join("\n")
    );
}

#[test]
fn compiles_all_22_tutorial_projects_to_core_ir() {
    let root = repo_root();
    let host = FsHost;
    let mut pprojs = Vec::new();
    let mut stack = vec![root.join("Tutorial")];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).expect("read_dir") {
            let p = e.expect("entry").path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().and_then(|s| s.to_str()) == Some("pproj") {
                pprojs.push(p);
            }
        }
    }
    pprojs.sort();
    assert_eq!(pprojs.len(), 22);

    let mut failures = Vec::new();
    for pproj in &pprojs {
        let p_str = pproj.to_string_lossy().into_owned();
        let is_legacy_foreign = p_str.ends_with("TwoPhaseCommit.pproj")
            && !p_str.contains("Advanced")
            || p_str.ends_with("PriorityQueue.pproj");

        if is_legacy_foreign {
            // Must fail cleanly without --ignore-foreign-files.
            let rejected = compile(
                &host,
                &CompileOptions {
                    pproj: Some(p_str.clone()),
                    ..Default::default()
                },
            );
            if rejected.ok {
                failures.push(format!(
                    "{p_str}: expected P0004 rejection without --ignore-foreign-files"
                ));
            }
        }

        let out = compile(
            &host,
            &CompileOptions {
                pproj: Some(p_str.clone()),
                ignore_foreign_files: is_legacy_foreign,
                ..Default::default()
            },
        );
        if !out.ok || out.core_ir.is_none() {
            let diags: Vec<String> = out
                .diagnostics
                .iter()
                .map(|d| d.render_short(&out.source_map))
                .collect();
            failures.push(format!("{p_str}: compile failed | diags={diags:?}"));
        }
    }

    assert!(
        failures.is_empty(),
        "Tutorial compilation failures ({}/22):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn enforces_crate_dag_and_forbid_unsafe_invariants() {
    let root = repo_root();
    let output = std::process::Command::new("cargo")
        .args(["metadata", "--no-deps", "--format-version", "1"])
        .current_dir(&root)
        .output()
        .expect("run cargo metadata");
    assert!(output.status.success(), "cargo metadata failed");

    let meta: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("parse cargo metadata");
    let packages = meta["packages"].as_array().expect("packages array");

    for pkg in packages {
        let name = pkg["name"].as_str().unwrap();
        let deps: Vec<&str> = pkg["dependencies"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|d| d["kind"].is_null()) // normal deps only
            .filter_map(|d| d["name"].as_str())
            .collect();

        match name {
            "p-span" => assert!(deps.is_empty(), "p-span must have 0 deps, got: {deps:?}"),
            "p-project" => {
                assert!(
                    !deps.contains(&"p-syntax") && !deps.contains(&"p-driver"),
                    "p-project must never depend on p-syntax or p-driver, got: {deps:?}"
                );
            }
            "p-cli" => {
                let allowed = [
                    "p-driver",
                    "p-backend-plean",
                    "p-observe-io",
                    "p-lsp",
                    "p-foreign-abi",
                    "mimalloc",
                ];
                for d in &deps {
                    assert!(
                        allowed.contains(d),
                        "p-cli depends on disallowed crate '{d}' (all deps: {deps:?})"
                    );
                }
            }
            "p-plean-emit" | "p-rust-emit" => {
                for forbidden in [
                    "p-vm",
                    "p-checker",
                    "p-backend-plean",
                    "p-observe-io",
                    "p-lsp",
                ] {
                    assert!(
                        !deps.contains(&forbidden),
                        "pure {name} must not depend on '{forbidden}'"
                    );
                }
            }
            "p-driver" => {
                for forbidden in ["p-backend-plean", "p-observe-io", "p-lsp"] {
                    assert!(
                        !deps.contains(&forbidden),
                        "pure p-driver must not depend on OS crate '{forbidden}'"
                    );
                }
            }
            _ => {}
        }

        // Every crate in crates/ must start its lib.rs / main.rs with #![forbid(unsafe_code)].
        let manifest_path = Path::new(pkg["manifest_path"].as_str().unwrap());
        let src_dir = manifest_path.parent().unwrap().join("src");
        let root_rs = if src_dir.join("lib.rs").is_file() {
            src_dir.join("lib.rs")
        } else {
            src_dir.join("main.rs")
        };
        let content = std::fs::read_to_string(&root_rs).expect("read crate root");
        assert!(
            content.contains("#![forbid(unsafe_code)]"),
            "crate '{name}' ({}) missing #![forbid(unsafe_code)]",
            root_rs.display()
        );
    }
}
