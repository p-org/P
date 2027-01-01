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
        "fun DoubleInt(x: int): int;\nmachine Main { start state S { entry { assert DoubleInt(21) == 42; } } }\ntest tcDouble { system { Main }; main Main; }\n",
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
        "fun Triple(x: int): int;\nmachine Main { start state S { entry { assert Triple(7) == 21; } } }\ntest tcTriple { system { Main }; main Main; }\n",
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

    // Standalone content hash helper is deterministic and ORDER-SENSITIVE for foreign `.rs`
    // sources (matching `foreign_0`, `foreign_1`, ... override registration order in `main.rs`).
    let h_a = compute_content_hash(
        &[
            ("a.rs".into(), "fn a() {}".into()),
            ("b.rs".into(), "fn b() {}".into()),
        ],
        &[("Main.p".into(), "machine Main {}".into())],
        &["/path/to/p-foreign-abi".into()],
    );
    let h_a_same = compute_content_hash(
        &[
            ("a.rs".into(), "fn a() {}".into()),
            ("b.rs".into(), "fn b() {}".into()),
        ],
        // `.p` inputs are compiled dynamically at runtime and do NOT invalidate the runner binary hash.
        &[("Other.p".into(), "machine Other {}".into())],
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
    assert_eq!(h_a, h_a_same);
    assert_ne!(
        h_a, h_b,
        "reordering foreign `.rs` modules must produce a distinct content hash"
    );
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
            assert y == 42, f"expected 42, got {y}";
        }
    }
}

test tcDoublePass {
  system { Main };
  main Main;
}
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

test tcDoubleFail {
  system { Main };
  main Main;
}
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
    assert_eq!(res1.reports[0].bugs_found, 0);
    assert_eq!(res1.reports[0].test_case, "tcDoublePass");
    assert_eq!(res1.reports[0].schedules_explored, 5);
    assert!(!res1.reused_cached_binary);
    assert!(res1.crate_dir.starts_with(&cache_dir));

    // 2. Second run with identical inputs reuses the compiled runner binary instantaneously!
    let res2 =
        run_with_foreign_rs(&req_pass, &opts).expect("cached --allow-foreign run should succeed");
    assert!(res2.ok);
    assert_eq!(res2.reports[0].bugs_found, 0);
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
    assert_eq!(res_fail.reports[0].bugs_found, 1);
    assert_eq!(res_fail.reports[0].test_case, "tcDoubleFail");
    assert!(
        res_fail.reused_cached_binary,
        "changing only `.p` inputs must reuse the cached foreign runner binary without recompiling"
    );
}

#[test]
fn fa6_07_portable_value_negative_float_ord_utf8_str_canonicality_and_named_tuple() {
    use std::cmp::Ordering as CmpOrdering;
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};

    use p_foreign_abi::{PortableValue, StringInterner, Value, args};

    fn hash_of<T: Hash>(v: &T) -> u64 {
        let mut h = DefaultHasher::new();
        v.hash(&mut h);
        h.finish()
    }

    // 1. Negative float `Ord` must NOT invert (`-2.5 < -1.0 < -0.0 == +0.0 < +1.0 < +2.5 < NaN`).
    let neg_two = PortableValue::float(-2.5);
    let neg_one = PortableValue::float(-1.0);
    let neg_zero_raw = PortableValue::FloatBits((-0.0_f64).to_bits());
    let pos_zero = PortableValue::float(0.0);
    let pos_one = PortableValue::float(1.0);
    let pos_two = PortableValue::float(2.5);
    let nan_canon = PortableValue::float(f64::NAN);
    let nan_noncanon = PortableValue::FloatBits(0x7ff8_0000_0000_0077);

    assert_eq!(neg_two.cmp(&neg_one), CmpOrdering::Less);
    assert_eq!(neg_one.cmp(&pos_one), CmpOrdering::Less);
    assert_eq!(neg_one.cmp(&pos_zero), CmpOrdering::Less);
    assert_eq!(neg_zero_raw.cmp(&pos_zero), CmpOrdering::Equal);
    assert_eq!(neg_zero_raw, pos_zero);
    assert_eq!(hash_of(&neg_zero_raw), hash_of(&pos_zero));
    assert_eq!(pos_zero.cmp(&pos_one), CmpOrdering::Less);
    assert_eq!(pos_one.cmp(&pos_two), CmpOrdering::Less);
    assert_eq!(pos_two.cmp(&nan_canon), CmpOrdering::Less);
    assert_eq!(nan_canon, nan_noncanon);
    assert_eq!(nan_canon.cmp(&nan_noncanon), CmpOrdering::Equal);
    assert_eq!(hash_of(&nan_canon), hash_of(&nan_noncanon));

    // Raw non-canonical FloatBits must be canonicalized in `to_value()` and `encode_canonical()`.
    assert_eq!(neg_zero_raw.to_value(), Value::float(0.0));
    assert_eq!(nan_noncanon.to_value(), Value::float(f64::NAN));
    let mut enc_neg_zero = Vec::new();
    let mut enc_pos_zero = Vec::new();
    neg_zero_raw.encode_canonical(&mut enc_neg_zero);
    pos_zero.encode_canonical(&mut enc_pos_zero);
    assert_eq!(enc_neg_zero, enc_pos_zero);

    // 2. `PortableValue::Str(String)` canonicality across independent `StringInterner`s with
    //    OPPOSITE `StrId` allocation orders!
    let mut interner_a = StringInterner::new();
    let a_alpha = interner_a.intern("alpha");
    let a_beta = interner_a.intern("beta");

    let mut interner_b = StringInterner::new();
    let b_beta = interner_b.intern("beta");
    let b_alpha = interner_b.intern("alpha");
    assert_ne!(
        a_alpha, b_alpha,
        "precondition: different StrIds across interners"
    );
    assert_ne!(
        a_beta, b_beta,
        "precondition: different StrIds across interners"
    );

    let set_a = Value::set_from_iter_with([Value::Str(a_beta), Value::Str(a_alpha)], &interner_a);
    let set_b = Value::set_from_iter_with([Value::Str(b_alpha), Value::Str(b_beta)], &interner_b);
    let port_a = PortableValue::from_value_with_strings(&set_a, &interner_a);
    let port_b = PortableValue::from_value_with_strings(&set_b, &interner_b);

    assert_eq!(port_a, port_b);
    assert_eq!(hash_of(&port_a), hash_of(&port_b));
    let mut bytes_a = Vec::new();
    let mut bytes_b = Vec::new();
    port_a.encode_canonical(&mut bytes_a);
    port_b.encode_canonical(&mut bytes_b);
    assert_eq!(
        bytes_a, bytes_b,
        "canonical UTF-8 encoding must be 100% independent of StrId allocation order"
    );

    // Round-trip into a brand-new third interner preserves exact string contents.
    let mut interner_c = StringInterner::new();
    let rt_val = port_a.to_value_with_strings(&mut interner_c);
    let rt_port = PortableValue::from_value_with_strings(&rt_val, &interner_c);
    assert_eq!(port_a, rt_port);

    // 3. `Value::NamedTuple` round-trips cleanly in both `PortableValue` and `args::arg_tuple`.
    let nt = Value::named_tuple(7, vec![Value::Int(10), Value::Str(a_alpha)]);
    let nt_slice =
        args::arg_tuple(std::slice::from_ref(&nt), 0).expect("arg_tuple supports NamedTuple");
    assert_eq!(nt_slice.len(), 2);
    let port_nt = PortableValue::from_value_with_strings(&nt, &interner_a);
    let rt_nt = port_nt.to_value_with_strings(&mut interner_c);
    assert_eq!(
        PortableValue::from_value_with_strings(&rt_nt, &interner_c),
        port_nt
    );
}

#[test]
fn fa6_08_toml_control_char_escaping_and_cargo_lock_invalidation() {
    use p_foreign_abi::escape_toml_string;

    // All TOML 1.0 basic-string control characters and injection delimiters must be escaped.
    let payload =
        "path/evil\"\n[dependencies]\npwn = \"1\"\r\t\u{0008}\u{000C}\0\u{001B}\u{007F}\\end";
    let escaped = escape_toml_string(payload);
    assert!(!escaped.contains('\n'), "raw newline leaked: {escaped}");
    assert!(!escaped.contains('\r'), "raw CR leaked: {escaped}");
    assert!(!escaped.contains('\t'), "raw tab leaked: {escaped}");
    assert!(!escaped.contains('\0'), "raw NUL leaked: {escaped}");
    assert!(escaped.contains("\\\""));
    assert!(escaped.contains("\\n"));
    assert!(escaped.contains("\\r"));
    assert!(escaped.contains("\\t"));
    assert!(escaped.contains("\\b"));
    assert!(escaped.contains("\\f"));
    assert!(escaped.contains("\\u0000"));
    assert!(escaped.contains("\\u001B"));
    assert!(escaped.contains("\\u007F"));
    assert!(escaped.contains("\\\\end"));

    // Updating workspace Cargo.lock above `p_foreign_abi_path` must invalidate content hash.
    let work = unique_test_dir("lock-hash");
    let _guard = TempCleanup(work.clone());
    let fake_crate = work.join("crates/p-foreign-abi");
    std::fs::create_dir_all(&fake_crate).unwrap();
    let lock_path = work.join("Cargo.lock");
    std::fs::write(&lock_path, "# lock v1\n").unwrap();

    let rs = vec![(
        "m.rs".to_string(),
        "pub fn register_foreign(b: X) -> X { b }".to_string(),
    )];
    let crates = vec![fake_crate.to_string_lossy().into_owned()];
    let h1 = compute_content_hash(&rs, &[], &crates);

    std::fs::write(&lock_path, "# lock v2\n").unwrap();
    let h2 = compute_content_hash(&rs, &[], &crates);
    assert_ne!(
        h1, h2,
        "changing workspace Cargo.lock must invalidate foreign runner content hash"
    );
}

#[test]
fn fa6_09_has_register_foreign_fn_and_directory_pfiles() {
    use p_foreign_abi::has_register_foreign_fn;

    // Valid public entry points.
    assert!(has_register_foreign_fn(
        "pub fn register_foreign(b: ForeignSdkBuilder) -> ForeignSdkBuilder { b }"
    ));
    assert!(has_register_foreign_fn(
        "pub\n  fn\tregister_foreign (b: ForeignSdkBuilder) -> ForeignSdkBuilder { b }"
    ));
    assert!(has_register_foreign_fn(
        "pub /* comment */ fn register_foreign(b: ForeignSdkBuilder) -> ForeignSdkBuilder { b }"
    ));

    // Must reject comments, nested block comments, strings, raw strings, private fn, and suffix names.
    assert!(!has_register_foreign_fn(
        "// pub fn register_foreign(b: ForeignSdkBuilder) -> ForeignSdkBuilder { b }"
    ));
    assert!(!has_register_foreign_fn(
        "/* pub fn register_foreign(b: ForeignSdkBuilder) -> ForeignSdkBuilder { b } */"
    ));
    assert!(!has_register_foreign_fn(
        "/* outer /* pub fn register_foreign(b: X) -> X { b } */ still commented */"
    ));
    assert!(!has_register_foreign_fn(
        "const S: &str = \"pub fn register_foreign(b: X) -> X { b }\";"
    ));
    assert!(!has_register_foreign_fn(
        "const S: &str = r#\"pub fn register_foreign(b: X) -> X { b }\"#;"
    ));
    assert!(!has_register_foreign_fn(
        "fn register_foreign(b: ForeignSdkBuilder) -> ForeignSdkBuilder { b }"
    ));
    assert!(!has_register_foreign_fn(
        "pub fn register_foreign_extra(b: ForeignSdkBuilder) -> ForeignSdkBuilder { b }"
    ));

    // Passing a DIRECTORY in `req.p_files` must succeed cleanly in `prepare_isolated_runner_crate`.
    let work = unique_test_dir("dir-pfiles");
    let _guard = TempCleanup(work.clone());
    let p_dir = work.join("PSrc");
    std::fs::create_dir_all(&p_dir).unwrap();
    std::fs::write(p_dir.join("M.p"), "machine M { start state S {} }\n").unwrap();
    let rs_helper = work.join("helper_only.rs");
    std::fs::write(
        &rs_helper,
        "// pub fn register_foreign(b: X) -> X { b }\nconst NOTE: &str = \"pub fn register_foreign(\";\nfn register_foreign() {}\n",
    )
    .unwrap();
    let cache_dir = work.join("cache");

    let req = ForeignRunRequest {
        p_files: vec![p_dir],
        foreign_rs_files: vec![rs_helper],
        ..ForeignRunRequest::default()
    };
    let opts = ForeignRunnerOptions {
        allow_foreign: true,
        cache_dir: Some(cache_dir),
    };
    let prepared =
        prepare_isolated_runner_crate(&req, &opts).expect("directory in p_files must succeed");
    let main_rs = std::fs::read_to_string(&prepared.main_rs_path).unwrap();
    assert!(
        !main_rs.contains("foreign_0::register_foreign"),
        "commented/string/private register_foreign must NOT be invoked in main.rs:\n{main_rs}"
    );
}

#[test]
fn fa6_09_live_foreign_println_dir_pfiles_and_multi_plan() {
    let work = unique_test_dir("live-fa6-09");
    let _guard = TempCleanup(work.clone());

    let p_dir = work.join("PModel");
    std::fs::create_dir_all(&p_dir).unwrap();
    std::fs::write(
        p_dir.join("MultiPlan.p"),
        r#"
fun NoisyDouble(x: int): int;

machine PassMain {
    start state Init {
        entry {
            assert NoisyDouble(10) == 20;
        }
    }
}

machine FailMain {
    start state Init {
        entry {
            assert NoisyDouble(10) == 999, "second plan catches mismatch";
        }
    }
}

test tcPlanPass {
  system { PassMain };
  main PassMain;
}
test tcPlanFail {
  system { FailMain };
  main FailMain;
}
"#,
    )
    .unwrap();

    // Foreign function prints arbitrary non-JSON text to stdout!
    let rs_file = work.join("noisy_foreign.rs");
    std::fs::write(
        &rs_file,
        r#"
use p_foreign_abi::{ForeignSdkBuilder, args};

pub fn register_foreign(builder: ForeignSdkBuilder) -> ForeignSdkBuilder {
    builder.register_fn("NoisyDouble", |a| {
        args::expect_arity(a, 1, "NoisyDouble")?;
        let x = args::arg_int(a, 0)?;
        println!("USER FOREIGN STDOUT NOISE: {{{{not valid json}}}} x={x}");
        Ok(args::wrap_int(x * 2))
    })
}
"#,
    )
    .unwrap();

    let cache_dir = work.join("isolated-cache");
    let opts = ForeignRunnerOptions {
        allow_foreign: true,
        cache_dir: Some(cache_dir),
    };

    // 1. With `test_case: None` and a DIRECTORY in `p_files`:
    //    - Foreign `println!` must NOT break CheckReport JSON parsing (`--report-out` channel).
    //    - Runner must check ALL plans and catch `tcPlanFail` (NOT silently stop after plan 0 `tcPlanPass`).
    let req_all = ForeignRunRequest {
        p_files: vec![p_dir.clone()],
        foreign_rs_files: vec![rs_file.clone()],
        test_case: None,
        schedules: 3,
        max_steps: 500,
        seed: 7,
        ..ForeignRunRequest::default()
    };
    let res_all = run_with_foreign_rs(&req_all, &opts)
        .expect("foreign println! and directory p_files must still yield valid CheckReport");
    assert!(
        !res_all.ok,
        "multi-plan run with test_case=None must catch failing second plan `tcPlanFail`"
    );
    let verdicts: Vec<_> = res_all
        .reports
        .iter()
        .map(|r| (r.test_case.as_str(), r.bugs_found))
        .collect();
    assert_eq!(verdicts, [("tcPlanPass", 0), ("tcPlanFail", 1)]);

    // 2. Selecting `tcPlanPass` explicitly reuses the cached binary and passes despite `println!` noise.
    let req_pass = ForeignRunRequest {
        p_files: vec![p_dir],
        foreign_rs_files: vec![rs_file],
        test_case: Some("tcPlanPass".to_string()),
        schedules: 3,
        max_steps: 500,
        seed: 7,
        ..ForeignRunRequest::default()
    };
    let res_pass = run_with_foreign_rs(&req_pass, &opts)
        .expect("explicit tcPlanPass with foreign println! should parse CheckReport cleanly");
    assert!(
        res_pass.ok,
        "expected tcPlanPass to pass: {}",
        res_pass.report_json
    );
    assert_eq!(res_pass.reports[0].bugs_found, 0);
    assert_eq!(res_pass.reports[0].test_case, "tcPlanPass");
    assert!(res_pass.reused_cached_binary);
}
