#![forbid(unsafe_code)]
//! Security gate, XDG/[workspace] isolation, content-addressed caching, and live compile-and-run
//! tests for the hardened `--allow-foreign` CLI `.rs` runner.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use p_foreign_abi::{
    ForeignRunRequest, ForeignRunnerOptions, compute_content_hash, prepare_isolated_runner_crate,
    require_allow_foreign, resolve_cache_dir_with_env, run_with_foreign_rs,
};

static NEXT_TMP_ID: AtomicU64 = AtomicU64::new(1);

fn unique_test_dir(label: &str) -> PathBuf {
    let id = NEXT_TMP_ID.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("p4-foreign-abi-test-{label}-{pid}-{id}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create test temp dir");
    dir
}

struct TempCleanup(PathBuf);

impl Drop for TempCleanup {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn default_deny_security_gate_blocks_without_touching_cache_dir() {
    let work = unique_test_dir("deny");
    let _guard = TempCleanup(work.clone());

    let p_file = work.join("Double.p");
    let rs_file = work.join("double_foreign.rs");
    let cache_dir = work.join("must-not-be-created-cache");

    std::fs::write(
        &p_file,
        "fun DoubleInt(x: int): int;\nmachine Main { start state S { entry { assert DoubleInt(21) == 42; } } }\ntest tcDouble [main = Main] : { Main };\n",
    )
    .unwrap();
    std::fs::write(
        &rs_file,
        "use p_foreign_abi::{ForeignSdkBuilder, args};\npub fn register_foreign(b: ForeignSdkBuilder) -> ForeignSdkBuilder { b.register_fn(\"DoubleInt\", |a| Ok(args::wrap_int(args::arg_int(a, 0)? * 2))) }\n",
    )
    .unwrap();

    let req = ForeignRunRequest {
        p_files: vec![p_file],
        foreign_rs_files: vec![rs_file],
        ..ForeignRunRequest::default()
    };
    let denied_opts = ForeignRunnerOptions {
        allow_foreign: false,
        cache_dir: Some(cache_dir.clone()),
    };

    // Frozen gate helper must reject.
    let gate_err = require_allow_foreign(&denied_opts).unwrap_err();
    assert!(
        gate_err.contains("--allow-foreign"),
        "expected `--allow-foreign` guidance in error: {gate_err}"
    );

    // `prepare_isolated_runner_crate` must reject and leave cache_dir nonexistent.
    let prep_err = prepare_isolated_runner_crate(&req, &denied_opts).unwrap_err();
    assert!(
        prep_err.contains("--allow-foreign"),
        "expected `--allow-foreign` error from prepare: {prep_err}"
    );
    assert!(
        !cache_dir.exists(),
        "default-deny gate MUST NOT create cache_dir: {}",
        cache_dir.display()
    );

    // `run_with_foreign_rs` must reject and leave cache_dir nonexistent.
    let run_err = run_with_foreign_rs(&req, &denied_opts).unwrap_err();
    assert!(
        run_err.contains("--allow-foreign"),
        "expected `--allow-foreign` error from run: {run_err}"
    );
    assert!(
        !cache_dir.exists(),
        "default-deny gate MUST NOT create any files in cache_dir: {}",
        cache_dir.display()
    );
}

#[test]
fn cache_dir_resolution_follows_explicit_xdg_home_temp_precedence() {
    let temp = Path::new("/tmp/fallback");

    // 1. Explicit cache_dir wins over everything.
    let d1 = resolve_cache_dir_with_env(
        Some(Path::new("/custom/cache")),
        Some(OsStr::new("/xdg")),
        Some(OsStr::new("/home/alice")),
        temp,
    );
    assert_eq!(d1, PathBuf::from("/custom/cache"));

    // 2. $XDG_CACHE_HOME/p4/foreign wins over $HOME.
    let d2 = resolve_cache_dir_with_env(
        None,
        Some(OsStr::new("/xdg")),
        Some(OsStr::new("/home/alice")),
        temp,
    );
    assert_eq!(d2, PathBuf::from("/xdg/p4/foreign"));

    // 3. $HOME/.cache/p4/foreign used when $XDG_CACHE_HOME is unset or empty.
    let d3 = resolve_cache_dir_with_env(
        None,
        Some(OsStr::new("")),
        Some(OsStr::new("/home/alice")),
        temp,
    );
    assert_eq!(d3, PathBuf::from("/home/alice/.cache/p4/foreign"));

    // 4. Temp dir fallback when both XDG and HOME are absent.
    let d4 = resolve_cache_dir_with_env(None, None, None, temp);
    assert_eq!(d4, PathBuf::from("/tmp/fallback/p4-foreign-cache"));
}

#[test]
fn prepare_isolated_crate_emits_workspace_header_and_deterministic_content_hash() {
    let work = unique_test_dir("prep");
    let _guard = TempCleanup(work.clone());

    let p_file = work.join("Calc.p");
    let rs_file = work.join("calc_foreign.rs");
    let bad_cs_file = work.join("Legacy.cs");
    let cache_dir = work.join("xdg-cache");

    std::fs::write(
        &p_file,
        "fun Triple(x: int): int;\nmachine Main { start state S { entry { assert Triple(7) == 21; } } }\ntest tcTriple [main = Main] : { Main };\n",
    )
    .unwrap();
    std::fs::write(
        &rs_file,
        "use p_foreign_abi::{ForeignSdkBuilder, args};\npub fn register_foreign(b: ForeignSdkBuilder) -> ForeignSdkBuilder { b.register_fn(\"Triple\", |a| Ok(args::wrap_int(args::arg_int(a, 0)? * 3))) }\n",
    )
    .unwrap();
    std::fs::write(&bad_cs_file, "class Legacy {}").unwrap();

    let opts = ForeignRunnerOptions {
        allow_foreign: true,
        cache_dir: Some(cache_dir.clone()),
    };

    // Reject non-.rs legacy foreign files cleanly.
    let bad_req = ForeignRunRequest {
        p_files: vec![p_file.clone()],
        foreign_rs_files: vec![bad_cs_file],
        ..ForeignRunRequest::default()
    };
    let bad_err = prepare_isolated_runner_crate(&bad_req, &opts).unwrap_err();
    assert!(
        bad_err.contains(".rs"),
        "expected .rs extension rejection error: {bad_err}"
    );

    let req = ForeignRunRequest {
        p_files: vec![p_file.clone()],
        foreign_rs_files: vec![rs_file.clone()],
        ..ForeignRunRequest::default()
    };
    let prep1 = prepare_isolated_runner_crate(&req, &opts).expect("prepare first time");
    assert!(!prep1.cache_hit);
    assert_eq!(prep1.content_hash.len(), 32);
    assert!(
        prep1.crate_dir.starts_with(&cache_dir),
        "crate_dir {} must live strictly inside cache_dir {}",
        prep1.crate_dir.display(),
        cache_dir.display()
    );
    assert!(
        prep1.target_dir.starts_with(&cache_dir),
        "target_dir {} must live strictly inside cache_dir {}",
        prep1.target_dir.display(),
        cache_dir.display()
    );

    // Manifest MUST contain explicit empty `[workspace]` header so Cargo never walks upward.
    let manifest = std::fs::read_to_string(&prep1.manifest_path).unwrap();
    assert!(
        manifest.lines().any(|l| l.trim() == "[workspace]"),
        "generated Cargo.toml MUST contain explicit `[workspace]` header:\n{manifest}"
    );

    // Identical inputs produce identical deterministic hash and report cache_hit == true.
    let prep2 = prepare_isolated_runner_crate(&req, &opts).expect("prepare second time");
    assert!(prep2.cache_hit);
    assert_eq!(prep1.content_hash, prep2.content_hash);
    assert_eq!(prep1.crate_dir, prep2.crate_dir);

    // Mutating the foreign `.rs` source produces a distinct content hash.
    std::fs::write(
        &rs_file,
        "use p_foreign_abi::{ForeignSdkBuilder, args};\npub fn register_foreign(b: ForeignSdkBuilder) -> ForeignSdkBuilder { b.register_fn(\"Triple\", |a| Ok(args::wrap_int(args::arg_int(a, 0)? * 3 + 0))) }\n",
    )
    .unwrap();
    let prep3 = prepare_isolated_runner_crate(&req, &opts).expect("prepare mutated");
    assert_ne!(prep1.content_hash, prep3.content_hash);
    assert!(!prep3.cache_hit);

    // Standalone content hash helper is deterministic and order-independent.
    let h_a = compute_content_hash(
        &[
            ("a.rs".into(), "fn a() {}".into()),
            ("b.rs".into(), "fn b() {}".into()),
        ],
        &[("Main.p".into(), "machine Main {}".into())],
        &["/path/to/p-foreign-abi".into()],
    );
    let h_b = compute_content_hash(
        &[
            ("b.rs".into(), "fn b() {}".into()),
            ("a.rs".into(), "fn a() {}".into()),
        ],
        &[("Main.p".into(), "machine Main {}".into())],
        &["/path/to/p-foreign-abi".into()],
    );
    assert_eq!(h_a, h_b);
    assert_eq!(h_a.len(), 32);
}

#[test]
fn live_allow_foreign_compile_run_and_cache_reuse() {
    let work = unique_test_dir("live");
    let _guard = TempCleanup(work.clone());

    let p_pass = work.join("DoublePass.p");
    let p_fail = work.join("DoubleFail.p");
    let rs_file = work.join("double_impl.rs");
    let cache_dir = work.join("isolated-xdg-cache");

    std::fs::write(
        &p_pass,
        r#"
fun DoubleInt(x: int): int;

machine Main {
    start state Init {
        entry {
            var y: int;
            y = DoubleInt(21);
            assert y == 42, format("expected 42, got {0}", y);
        }
    }
}

test tcDoublePass [main = Main] : { Main };
"#,
    )
    .unwrap();

    std::fs::write(
        &p_fail,
        r#"
fun DoubleInt(x: int): int;

machine Main {
    start state Init {
        entry {
            assert DoubleInt(21) == 99, "intentional mismatch";
        }
    }
}

test tcDoubleFail [main = Main] : { Main };
"#,
    )
    .unwrap();

    std::fs::write(
        &rs_file,
        r#"
use p_foreign_abi::{ForeignSdkBuilder, args};

pub fn register_foreign(builder: ForeignSdkBuilder) -> ForeignSdkBuilder {
    builder.register_fn("DoubleInt", |a| {
        args::expect_arity(a, 1, "DoubleInt")?;
        let x = args::arg_int(a, 0)?;
        Ok(args::wrap_int(x * 2))
    })
}
"#,
    )
    .unwrap();

    let opts = ForeignRunnerOptions {
        allow_foreign: true,
        cache_dir: Some(cache_dir.clone()),
    };

    // 1. First live compile + execute with `--allow-foreign`: asserts DoubleInt(21) == 42 and exits ok == true.
    let req_pass = ForeignRunRequest {
        p_files: vec![p_pass],
        foreign_rs_files: vec![rs_file.clone()],
        schedules: 5,
        max_steps: 500,
        seed: 1,
        ..ForeignRunRequest::default()
    };
    let res1 = run_with_foreign_rs(&req_pass, &opts)
        .expect("live --allow-foreign compile and run should succeed");
    assert!(
        res1.ok,
        "expected DoubleInt(21) == 42 to pass; report:\n{}\nstderr:\n{}",
        res1.report_json, res1.stderr
    );
    assert_eq!(res1.bugs_found, 0);
    assert_eq!(res1.test_case, "tcDoublePass");
    assert_eq!(res1.schedules_explored, 5);
    assert!(!res1.reused_cached_binary);
    assert!(res1.crate_dir.starts_with(&cache_dir));

    // 2. Second run with identical inputs reuses the compiled runner binary instantaneously!
    let res2 =
        run_with_foreign_rs(&req_pass, &opts).expect("cached --allow-foreign run should succeed");
    assert!(res2.ok);
    assert_eq!(res2.bugs_found, 0);
    assert_eq!(res2.content_hash, res1.content_hash);
    assert!(
        res2.reused_cached_binary,
        "second run with identical inputs must reuse the cached binary without recompiling"
    );

    // 3. Failing assertion inside P is faithfully caught and reported (`ok == false`, `bugs_found == 1`),
    // reusing `<cache_dir>/target` so incremental compilation is fast!
    let req_fail = ForeignRunRequest {
        p_files: vec![p_fail],
        foreign_rs_files: vec![rs_file],
        schedules: 5,
        max_steps: 500,
        seed: 1,
        ..ForeignRunRequest::default()
    };
    let res_fail = run_with_foreign_rs(&req_fail, &opts)
        .expect("failing assertion run should still return structured ForeignRunResult");
    assert!(!res_fail.ok, "expected DoubleInt(21) == 99 to fail");
    assert_eq!(res_fail.bugs_found, 1);
    assert_eq!(res_fail.test_case, "tcDoubleFail");
}
