use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use p_backend_plean::check::CheckFacts;
use p_backend_plean::runner::{ProofFacts, decide_verdict};
use p_backend_plean::{
    DEFAULT_TSTACK_KB, LEAN_TOOLCHAIN, PLeanBackendOptions, SpanIndex, build_plean_path,
    build_verify_report, discover_plean_root, export_lean, export_project_to_lean,
    parse_lean_error_diagnostics, parse_span_markers, plean_required_in_env, prepare_workspace,
    resolve_lake_binary, verify_emitted_lean, verify_p_project,
};
use p_driver::verify::{ObligationStatus, VerifyReport, VerifyVerdict};
use p_driver::{CompileOptions, MemHost};
use p_plean_emit::{EmittedLean, LeanClaim};

/// Serializes live `lake` invocations across test threads so two `lake build` processes
/// never contend on the devbox or shared `PLean` build artifacts.
static LAKE_MUTEX: Mutex<()> = Mutex::new(());

fn fresh_scratch_dir(name: &str) -> PathBuf {
    // Not the system's temporary directory: two checkouts that test at once would share it.
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("p4_plean_smoke")
        .join(name);
    if dir.exists() {
        let _ = fs::remove_dir_all(&dir);
    }
    fs::create_dir_all(&dir).expect("create scratch test dir");
    dir
}

fn synthetic_plean_root() -> PathBuf {
    discover_plean_root().unwrap_or_else(|| std::env::temp_dir().join("p4_synthetic_plean"))
}

fn require_live_plean_or_skip(test_name: &str) -> Option<PathBuf> {
    let Some(root) = discover_plean_root() else {
        if plean_required_in_env() {
            panic!("{test_name}: PLEAN_REQUIRED=1 is set, but PLean repo was not found");
        }
        eprintln!(
            "SKIPPED {test_name}: PLean repository not found (set PLEAN_ROOT or checkout sibling ../PLean)"
        );
        return None;
    };
    if !root.join(".lake/build/lib/lean/PLean.olean").exists() {
        if plean_required_in_env() {
            panic!(
                "{test_name}: PLEAN_REQUIRED=1 is set, but prebuilt PLean.olean missing at {}",
                root.display()
            );
        }
        eprintln!(
            "SKIPPED {test_name}: prebuilt PLean.olean not found at {}",
            root.display()
        );
        return None;
    }
    let lake_bin = resolve_lake_binary();
    let probe = std::process::Command::new(&lake_bin)
        .current_dir(&root)
        .arg("--version")
        .env(
            "PATH",
            build_plean_path(&root, std::env::var_os("PATH").as_deref()),
        )
        .output();
    if !probe.as_ref().is_ok_and(|o| o.status.success()) {
        if plean_required_in_env() {
            panic!(
                "{test_name}: PLEAN_REQUIRED=1 is set, but lake '{}' is unavailable",
                lake_bin.display()
            );
        }
        eprintln!(
            "SKIPPED {test_name}: lake binary '{}' unavailable",
            lake_bin.display()
        );
        return None;
    }
    Some(root)
}

fn sample_emitted(module_name: &str, body: &str) -> EmittedLean {
    EmittedLean {
        module_name: module_name.to_string(),
        protocol_lean: body.to_string(),
        span_markers: Vec::new(),
        diagnostics: Vec::new(),
        ..EmittedLean::default()
    }
}

#[test]
fn export_lean_preserves_three_layer_companion_files() {
    let out_dir = fresh_scratch_dir("unit_non_clobber");
    let steps_dir = out_dir.join("Steps");
    fs::create_dir_all(&steps_dir).unwrap();

    let spec_bytes = b"-- User-owned Layer 2 Spec.lean\nimport Protocol\n#gen_module Paxos\n";
    let lemmas_bytes = b"-- User-owned Layer 2 Lemmas.lean\nimport Spec\n";
    let step1_bytes = b"-- User-owned Layer 3 Steps/Step1.lean\nimport Lemmas\n";
    let verify_bytes = b"-- User-owned Layer 3 Verify.lean\nimport Steps.Step1\n#pverify Paxos\n";

    fs::write(out_dir.join("Spec.lean"), spec_bytes).unwrap();
    fs::write(out_dir.join("Lemmas.lean"), lemmas_bytes).unwrap();
    fs::write(steps_dir.join("Step1.lean"), step1_bytes).unwrap();
    fs::write(out_dir.join("Verify.lean"), verify_bytes).unwrap();

    let v1 = sample_emitted(
        "Paxos",
        "import PLean\nopen PLean Std.WP\npmodule Paxos\n  event eV1\nend Paxos\n",
    );
    let p1 = export_lean(&v1, &out_dir).expect("first export_lean");
    assert_eq!(p1, out_dir.join("Protocol.lean"));
    assert_eq!(fs::read_to_string(&p1).unwrap(), v1.protocol_lean);
    assert!(!out_dir.join("AutoVerify.lean").exists());
    assert!(!out_dir.join("lakefile.lean").exists());
    assert!(!out_dir.join("lean-toolchain").exists());

    // Re-export updated Protocol.lean and assert byte-for-byte preservation of all companion files.
    let v2 = sample_emitted(
        "Paxos",
        "import PLean\nopen PLean Std.WP\npmodule Paxos\n  event eV2\nend Paxos\n",
    );
    let p2 = export_lean(&v2, &out_dir).expect("second export_lean");
    assert_eq!(p2, p1);
    assert_eq!(fs::read_to_string(&p2).unwrap(), v2.protocol_lean);
    assert_eq!(fs::read(out_dir.join("Spec.lean")).unwrap(), spec_bytes);
    assert_eq!(fs::read(out_dir.join("Lemmas.lean")).unwrap(), lemmas_bytes);
    assert_eq!(fs::read(steps_dir.join("Step1.lean")).unwrap(), step1_bytes);
    assert_eq!(fs::read(out_dir.join("Verify.lean")).unwrap(), verify_bytes);
}

#[test]
fn prepare_workspace_auto_and_companion_modes() {
    // 1. `--auto` mode
    let auto_dir = fresh_scratch_dir("unit_prepare_auto");
    let emitted = sample_emitted(
        "LockServer",
        "import PLean\nopen PLean Std.WP\npmodule LockServer\nend LockServer\n",
    );
    let auto_opts = PLeanBackendOptions {
        plean_root: synthetic_plean_root(),
        out_dir: auto_dir.clone(),
        module_name: Some("LockServer".to_string()),
        auto_verify: true,
        jobs: 1,
        tstack_kb: Some(DEFAULT_TSTACK_KB),
        json: false,
    };

    let ws = prepare_workspace(&emitted, &auto_opts).expect("prepare auto workspace");
    assert_eq!(ws.target_module, "AutoVerify");
    assert_eq!(
        fs::read_to_string(&ws.toolchain_path).unwrap().trim(),
        LEAN_TOOLCHAIN
    );
    let lakefile = fs::read_to_string(&ws.lakefile_path).unwrap();
    assert!(lakefile.contains("require PLean from"));
    assert!(lakefile.contains("`pp.unicode.fun, true"));
    assert!(lakefile.contains("`experimental.intrinsic, true"));
    assert!(lakefile.contains("get_config? tstack"));
    assert!(lakefile.contains("--tstack=262144"));
    assert!(lakefile.contains("lean_lib Protocol where"));
    assert!(lakefile.contains("lean_lib AutoVerify where"));

    let auto_lean = fs::read_to_string(&ws.entry_file_path).unwrap();
    assert!(auto_lean.contains("import Protocol"));
    assert!(auto_lean.contains("#gen_module LockServer"));
    assert!(auto_lean.contains("#pwf LockServer"));
    assert!(auto_lean.contains("#pverify LockServer"));

    // 2. Companion mode without Verify.lean must fail cleanly.
    let comp_dir = fresh_scratch_dir("unit_prepare_companion");
    let comp_opts = PLeanBackendOptions {
        plean_root: synthetic_plean_root(),
        out_dir: comp_dir.clone(),
        module_name: Some("LockServer".to_string()),
        auto_verify: false,
        jobs: 1,
        tstack_kb: None,
        json: false,
    };
    let err = prepare_workspace(&emitted, &comp_opts).unwrap_err();
    assert!(err.contains("Verify.lean"), "unexpected error: {err}");

    // 3. Companion mode with user-owned Spec.lean, Steps/Step1.lean, and Verify.lean.
    fs::create_dir_all(comp_dir.join("Steps")).unwrap();
    let spec_bytes = b"import Protocol\n#gen_module LockServer\n";
    let step_bytes = b"import Spec\n";
    let verify_bytes = b"import Steps.Step1\n#pverify LockServer\n";
    fs::write(comp_dir.join("Spec.lean"), spec_bytes).unwrap();
    fs::write(comp_dir.join("Steps/Step1.lean"), step_bytes).unwrap();
    fs::write(comp_dir.join("Verify.lean"), verify_bytes).unwrap();

    let comp_ws = prepare_workspace(&emitted, &comp_opts).expect("prepare companion workspace");
    assert_eq!(comp_ws.target_module, "Verify");
    assert!(!comp_dir.join("AutoVerify.lean").exists());
    let comp_lakefile = fs::read_to_string(&comp_ws.lakefile_path).unwrap();
    assert!(comp_lakefile.contains("lean_lib Spec where"));
    assert!(comp_lakefile.contains("lean_lib Steps where"));
    assert!(comp_lakefile.contains("Glob.submodules `Steps"));
    assert!(comp_lakefile.contains("lean_lib Verify where"));
    assert!(comp_lakefile.contains("| none => #[]"));
    // User-owned companion files must be byte-for-byte untouched.
    assert_eq!(fs::read(comp_dir.join("Spec.lean")).unwrap(), spec_bytes);
    assert_eq!(
        fs::read(comp_dir.join("Steps/Step1.lean")).unwrap(),
        step_bytes
    );
    assert_eq!(
        fs::read(comp_dir.join("Verify.lean")).unwrap(),
        verify_bytes
    );
}

#[test]
fn build_plean_path_pins_solver_bin_first() {
    let plean = synthetic_plean_root();
    let path = build_plean_path(&plean, Some(OsStr::new("/usr/local/bin:/usr/bin")));
    let entries: Vec<PathBuf> = std::env::split_paths(&path).collect();
    assert!(!entries.is_empty());
    let expected_first = fs::canonicalize(&plean)
        .unwrap_or_else(|_| plean.clone())
        .join(".lake")
        .join("build")
        .join("bin");
    assert_eq!(entries[0], expected_first);
}

#[test]
fn parse_pverify_report_verdicts_crush_sorry_and_span_mapping() {
    let protocol_lean = "\
import PLean
open PLean Std.WP

pmodule CexT
  system s
  event ePing : Int
  event ePong

  -- @p-span PSrc/Pinger.p:10:1
  machine Pinger {
    -- @p-span PSrc/Pinger.p:12:3
    start state Start {
      -- @p-span PSrc/Pinger.p:14:5
      entry {
        send server, ePing, 1
      }
      -- @p-span PSrc/Pinger.p:18:5
      ignore ePong
    }
  }

  -- @p-span PSrc/Ponger.p:20:1
  machine Ponger {
    -- @p-span PSrc/Ponger.p:22:3
    start state Serve {
      -- @p-span PSrc/Ponger.p:25:5
      on ePing (n : Int) {
        assert n > 0
      }
    }
  }

  -- @p-span PSrc/Spec.p:30:1
  init-holds ∀ p : Ponger, p.count = 0

  -- @p-span PSrc/Spec.p:35:1
  Lemma counts {
    -- @p-span PSrc/Spec.p:37:5
    invariant count_small : ∀ p : Ponger, p.count ≤ 1
  }

  -- @p-span PSrc/Spec.p:42:1
  Theorem pinger {
    -- @p-span PSrc/Spec.p:44:5
    invariant sent_zero : ∀ q : Pinger, q.sent = 0
  }
end CexT
";

    let pverify_txt = "\
#pverify CexT: 8 obligations, 4 proved (2 trusting the solver), 4 failed (1540 ms, 2 at a time)
  proved by normalisation or a hypothesis: 1, by crush before SMT: 0, with an SMT solver: 1, by hand: 2
  parts of the world a handler keeps, proved once for its frames: 2
  ✓ Pinger.Start.ePong_handler.keeps_halted (30 ms) [smt 1]
  ✗ (no frame) Ponger.Serve.ePing_handler.keeps_field_Ponger_count (15 ms): solver unknown
  ✗ (inline) Ponger.Serve.ePing_handler.loop0_spec (18 ms): loop invariant failed
  ✓ Pinger.Start.ePong_correct_counts (45 ms) [frame]
  ✓ (trusted) Pinger.Start.entry_safe (88 ms) [smt 1]
  ✓ (manual) base_pinger (12 ms)
  ✓ (manual, trusted) Ponger.Serve.entry_correct_pinger (20 ms)
  ✗ [counterexample] Ponger.Serve.ePing_correct_counts (150 ms)
      invariant `count_small` can fail after Ponger #1, in state Serve, handles ePing.
      Pre-state:
        Ponger #1 Serve count = 1
  ✗ [reconstruct-failed] base_counts: crush reconstruction failed
  ✗ [unknown] Pinger.Start.entry_correct_pinger (20000 ms): solver timed out
  ✗ [error] Pinger.Start.ePong_never: kernel rejected declaration
  CexT.safe assumes: `sorry`, the solver's answers in the trusted obligations (`Crush.crushSorry`)
--- Ponger.Serve.ePing_correct_counts
full verbose error message should not be parsed as another obligation
  ✓ FakeObligationInsideAppendix (1 ms) [norm]
";

    let lean_stderr = "\
error: Protocol.lean:27:8: unknown identifier 'bad_var'
error: AutoVerify.lean:5:0: #pverify CexT: 8 obligations, 4 proved (2 trusting the solver), 4 failed
";

    let report = build_verify_report(
        "CexT",
        true,
        Some(pverify_txt),
        lean_stderr,
        protocol_lean,
        false,
        false,
    );

    assert_eq!(report.schema_version, 2);
    assert!(!report.ok);
    assert!(!report.leanchecker_ok);
    assert_eq!(report.mode, "auto");
    assert_eq!(report.assumptions.integer_semantics, "unbounded_Z");
    assert_eq!(report.assumptions.transport, "any_order");

    // 8 real obligations (all 3 asides skipped, appendix fake skipped).
    assert_eq!(report.obligations.len(), 8);
    assert_eq!(report.proved_count, 2);
    assert_eq!(report.manual_count, 2);
    assert_eq!(report.failed_count, 4);
    assert_eq!(report.crush_sorry_count, 2);

    // Check individual verdicts and `.p` span back-mappings.
    let by_name = |name: &str| {
        report
            .obligations
            .iter()
            .find(|o| o.name == name)
            .unwrap_or_else(|| panic!("missing obligation {name}"))
    };

    let ob_proved = by_name("Pinger.Start.ePong_correct_counts");
    assert_eq!(ob_proved.status, ObligationStatus::Proved);
    assert_eq!(ob_proved.source_file.as_deref(), Some("PSrc/Pinger.p"));
    assert_eq!(ob_proved.source_line, Some(18));

    let ob_trusted = by_name("Pinger.Start.entry_safe");
    assert_eq!(ob_trusted.status, ObligationStatus::Proved);
    assert!(
        ob_trusted
            .detail
            .as_deref()
            .unwrap_or("")
            .contains("Crush.crushSorry")
    );
    assert_eq!(ob_trusted.source_file.as_deref(), Some("PSrc/Pinger.p"));
    assert_eq!(ob_trusted.source_line, Some(14));

    let ob_manual = by_name("base_pinger");
    assert_eq!(ob_manual.status, ObligationStatus::Manual);
    assert_eq!(ob_manual.source_file.as_deref(), Some("PSrc/Spec.p"));
    assert_eq!(ob_manual.source_line, Some(42));

    let ob_manual_trusted = by_name("Ponger.Serve.entry_correct_pinger");
    assert_eq!(ob_manual_trusted.status, ObligationStatus::Manual);
    assert!(
        ob_manual_trusted
            .detail
            .as_deref()
            .unwrap_or("")
            .contains("Crush.crushSorry")
    );
    // Falls back to Ponger.Serve state span when no explicit entry marker exists.
    assert_eq!(
        ob_manual_trusted.source_file.as_deref(),
        Some("PSrc/Ponger.p")
    );
    assert_eq!(ob_manual_trusted.source_line, Some(22));

    let ob_cex = by_name("Ponger.Serve.ePing_correct_counts");
    assert_eq!(ob_cex.status, ObligationStatus::Counterexample);
    let cex_detail = ob_cex.detail.as_deref().unwrap();
    assert!(cex_detail.contains("invariant `count_small` can fail"));
    assert!(cex_detail.contains("Ponger #1 Serve count = 1"));
    assert_eq!(ob_cex.source_file.as_deref(), Some("PSrc/Ponger.p"));
    assert_eq!(ob_cex.source_line, Some(25));

    let ob_rec = by_name("base_counts");
    assert_eq!(ob_rec.status, ObligationStatus::ReconstructFailed);
    assert_eq!(
        ob_rec.detail.as_deref(),
        Some("crush reconstruction failed")
    );
    assert_eq!(ob_rec.source_file.as_deref(), Some("PSrc/Spec.p"));
    assert_eq!(ob_rec.source_line, Some(35));

    let ob_unk = by_name("Pinger.Start.entry_correct_pinger");
    assert_eq!(ob_unk.status, ObligationStatus::Unknown);
    assert_eq!(ob_unk.detail.as_deref(), Some("solver timed out"));

    let ob_err = by_name("Pinger.Start.ePong_never");
    assert_eq!(ob_err.status, ObligationStatus::Error);
    assert_eq!(
        ob_err.detail.as_deref(),
        Some("kernel rejected declaration")
    );

    // Verify Lean error on Protocol.lean:27 maps back to `-- @p-span PSrc/Ponger.p:25:5`.
    let markers = parse_span_markers(protocol_lean);
    assert_eq!(markers.len(), 12);
    let span_index = SpanIndex::from_protocol_lean(protocol_lean);
    let lean_diags = parse_lean_error_diagnostics(lean_stderr, &span_index);
    assert_eq!(lean_diags.len(), 1);
    assert_eq!(lean_diags[0].message, "unknown identifier 'bad_var'");
    let sp = lean_diags[0].span.as_ref().unwrap();
    assert_eq!(sp.file, "PSrc/Ponger.p");
    assert_eq!(sp.line, 25);
    assert_eq!(sp.col, 5);

    // Verify JSON serialization carries all Contract 3 fields.
    let json_val: serde_json::Value = serde_json::from_str(&report.to_json_pretty()).unwrap();
    assert_eq!(json_val["schema_version"], 2);
    assert_eq!(json_val["assumptions"]["integer_semantics"], "unbounded_Z");
    assert_eq!(json_val["assumptions"]["transport"], "any_order");
    assert_eq!(json_val["crush_sorry_count"], 2);
}

#[test]
fn export_project_to_lean_cli_helper_preserves_companions() {
    let out_dir = fresh_scratch_dir("unit_export_project");
    let user_verify = b"-- user-owned Verify.lean\n";
    fs::write(out_dir.join("Verify.lean"), user_verify).unwrap();

    let mut host = MemHost::new();
    host.add_file(
        "/work/Main.p",
        "event eHello;\nmachine Greeter {\n  start state Idle {\n    ignore eHello;\n  }\n}\n",
    );

    let compile_opts = CompileOptions {
        pfiles: vec!["/work/Main.p".to_string()],
        project_name: Some("GreeterSmoke".to_string()),
        ..CompileOptions::default()
    };
    let backend_opts = PLeanBackendOptions {
        plean_root: synthetic_plean_root(),
        out_dir: out_dir.clone(),
        module_name: None,
        auto_verify: false,
        jobs: 1,
        tstack_kb: Some(DEFAULT_TSTACK_KB),
        json: false,
    };

    let exported = export_project_to_lean(&host, &compile_opts, &backend_opts);
    assert!(exported.ok, "diagnostics: {:?}", exported.diagnostics);
    assert_eq!(exported.module_name, "GreeterSmoke");
    let proto_path = exported.protocol_lean_path.expect("Protocol.lean path");
    let proto_text = fs::read_to_string(&proto_path).unwrap();
    assert!(proto_text.contains("pmodule GreeterSmoke"));
    assert!(!proto_text.contains("#gen_module"));
    assert_eq!(fs::read(out_dir.join("Verify.lean")).unwrap(), user_verify);
}

#[test]
fn live_plean_auto_verify_and_leanchecker_smoke() {
    let _guard = LAKE_MUTEX.lock().unwrap_or_else(|e| e.into_inner());
    let Some(plean_root) =
        require_live_plean_or_skip("live_plean_auto_verify_and_leanchecker_smoke")
    else {
        return;
    };
    assert!(
        plean_root.join(".lake/build/bin/z3").exists(),
        "expected bundled PLean z3 binary at {}",
        plean_root.display()
    );

    let out_dir = fresh_scratch_dir("auto_smoke");
    let protocol_lean = "\
-- Auto-generated test fixture (no #gen_module)
import PLean

open PLean Std.WP

pmodule PingPongTrivial

  event eHello

  -- @p-span PSrc/Greeter.p:3:1
  machine Greeter {
    -- @p-span PSrc/Greeter.p:4:3
    start state Idle {
      -- @p-span PSrc/Greeter.p:5:5
      ignore eHello
    }
  }

  -- @p-span PSrc/Spec.p:10:1
  Theorem trivial_safety {
    -- @p-span PSrc/Spec.p:11:3
    invariant always_true : True
  }

  Proof Safety {
    prove trivial_safety ;
  }

end PingPongTrivial
";

    let emitted = sample_emitted("PingPongTrivial", protocol_lean);
    let opts = PLeanBackendOptions {
        plean_root: plean_root.clone(),
        out_dir: out_dir.clone(),
        module_name: Some("PingPongTrivial".to_string()),
        auto_verify: true,
        jobs: 1,
        tstack_kb: Some(DEFAULT_TSTACK_KB),
        json: true,
    };

    let report = verify_emitted_lean(&emitted, &opts);
    assert!(
        report.ok,
        "expected live PLean verification to succeed, report:\n{}",
        report.render_text()
    );
    assert!(report.leanchecker_ok, "leanchecker must pass");
    assert_eq!(report.mode, "auto");
    assert_eq!(report.module, "PingPongTrivial");
    assert_eq!(report.failed_count, 0);
    assert_eq!(report.proved_count, 8);
    assert_eq!(report.manual_count, 0);
    assert_eq!(report.crush_sorry_count, 0);
    assert_eq!(report.assumptions.integer_semantics, "unbounded_Z");
    assert_eq!(report.assumptions.transport, "any_order");

    // Confirm `-- @p-span` back-mapping attached `.p` file/line to parsed obligations.
    let base_ob = report
        .obligations
        .iter()
        .find(|o| o.name == "base_trivial_safety")
        .expect("base_trivial_safety obligation");
    assert_eq!(base_ob.status, ObligationStatus::Proved);
    assert_eq!(base_ob.source_file.as_deref(), Some("PSrc/Spec.p"));
    assert_eq!(base_ob.source_line, Some(10));

    let handler_ob = report
        .obligations
        .iter()
        .find(|o| o.name == "Greeter.Idle.eHello_correct_trivial_safety")
        .expect("eHello_correct_trivial_safety obligation");
    assert_eq!(handler_ob.source_file.as_deref(), Some("PSrc/Greeter.p"));
    assert_eq!(handler_ob.source_line, Some(5));
}

#[test]
fn live_plean_companion_mode_preserves_user_proofs() {
    let _guard = LAKE_MUTEX.lock().unwrap_or_else(|e| e.into_inner());
    let Some(plean_root) =
        require_live_plean_or_skip("live_plean_companion_mode_preserves_user_proofs")
    else {
        return;
    };
    let out_dir = fresh_scratch_dir("companion_smoke");

    let protocol_lean = "\
import PLean
open PLean Std.WP

pmodule CompanionSmoke
  event eHello
  machine Greeter {
    start state Idle {
      ignore eHello
    }
  }
  Theorem trivial_safety {
    invariant always_true : True
  }
  Proof Safety {
    prove trivial_safety ;
  }
end CompanionSmoke
";

    let spec_bytes = b"-- User-owned Spec.lean\nimport Protocol\n#gen_module CompanionSmoke\n#pwf CompanionSmoke\n";
    let verify_bytes = b"-- User-owned Verify.lean\nimport Spec\n#pverify CompanionSmoke\n";

    fs::write(out_dir.join("Spec.lean"), spec_bytes).unwrap();
    fs::write(out_dir.join("Verify.lean"), verify_bytes).unwrap();

    let emitted = sample_emitted("CompanionSmoke", protocol_lean);
    let opts = PLeanBackendOptions {
        plean_root: plean_root.clone(),
        out_dir: out_dir.clone(),
        module_name: Some("CompanionSmoke".to_string()),
        auto_verify: false,
        jobs: 1,
        tstack_kb: Some(DEFAULT_TSTACK_KB),
        json: false,
    };

    let report = verify_emitted_lean(&emitted, &opts);
    assert!(
        report.ok,
        "expected companion verification to succeed, report:\n{}",
        report.render_text()
    );
    assert!(report.leanchecker_ok);
    assert_eq!(report.mode, "companion");
    assert_eq!(report.failed_count, 0);
    assert!(report.proved_count >= 1);

    // User-owned companion files MUST remain byte-for-byte unchanged.
    assert_eq!(fs::read(out_dir.join("Spec.lean")).unwrap(), spec_bytes);
    assert_eq!(fs::read(out_dir.join("Verify.lean")).unwrap(), verify_bytes);
}

#[test]
fn verify_p_project_propagates_compile_errors() {
    let out_dir = fresh_scratch_dir("unit_verify_compile_err");
    let mut host = MemHost::new();
    host.add_file(
        "/work/Bad.p",
        "machine M {\n  start state S {\n    entry {\n      x = 1;\n    }\n  }\n}\n",
    );

    let compile_opts = CompileOptions {
        pfiles: vec!["/work/Bad.p".to_string()],
        project_name: Some("BadModel".to_string()),
        ..CompileOptions::default()
    };
    let backend_opts = PLeanBackendOptions {
        plean_root: synthetic_plean_root(),
        out_dir,
        module_name: None,
        auto_verify: true,
        jobs: 1,
        tstack_kb: Some(DEFAULT_TSTACK_KB),
        json: true,
    };

    let report = verify_p_project(&host, &compile_opts, &backend_opts);
    assert!(!report.ok);
    assert!(!report.leanchecker_ok);
    assert_eq!(report.module, "BadModel");
    assert_eq!(report.mode, "auto");
    assert_eq!(report.assumptions.integer_semantics, "unbounded_Z");
    assert_eq!(report.assumptions.transport, "any_order");
    assert!(
        !report.diagnostics.is_empty(),
        "expected compile diagnostic in VerifyReport"
    );
}

#[test]
fn releases_of_observed_events_map_to_the_source() {
    let idx = SpanIndex::from_protocol_lean(
        "\
pmodule M
  -- @p-span m.p:3:1
  observe eGo (p' : Int) {
    ghost.W = { n := p' }
  }
  -- @p-span m.p:7:1
  Theorem T {
    -- @p-span m.p:8:1
    invariant one : True
  }
end M
",
    );
    let line = |ob: &str, detail| idx.lookup_obligation(ob, detail).map(|m| m.source_line);
    assert_eq!(line("emit_send.eGo_safe", None), Some(3));
    assert_eq!(line("emit_announce.eGo_safe", None), Some(3));
    assert_eq!(line("emit_send.eGo_correct_T", None), Some(7));
    let detail = Some("goal 1 (invariant `one`)");
    assert_eq!(line("emit_send.eGo_correct_T", detail), Some(8));
}

#[test]
fn parser_indexes_spec_monitors_paths_with_spaces_and_rejects_missing_pverify() {
    let protocol_lean = "\
import PLean
open PLean Std.WP

pmodule SpaceMod
  system s
  event ePing : Int

  -- @p-span /my workspace/spec dir/My Spec.p:12:3
  spec SafetyMon observes [ePing] {
    -- @p-span /my workspace/spec dir/My Spec.p:14:5
    start state Watching {
      -- @p-span /my workspace/spec dir/My Spec.p:16:7
      on ePing (x : Int) {
        assert x >= 0
      }
    }
  }
end SpaceMod
";
    let markers = parse_span_markers(protocol_lean);
    assert_eq!(markers.len(), 3, "paths with spaces must not be dropped");
    assert_eq!(markers[0].source_file, "/my workspace/spec dir/My Spec.p");
    assert_eq!(markers[0].source_line, 12);
    assert_eq!(markers[0].source_col, 3);

    let idx = SpanIndex::from_protocol_lean(protocol_lean);
    assert_eq!(
        idx.by_key.get("SafetyMon").map(|m| m.source_line),
        Some(12),
        "spec monitor should be indexed in SpanIndex"
    );
    assert_eq!(
        idx.by_key.get("SafetyMon.Watching").map(|m| m.source_line),
        Some(14)
    );
    assert_eq!(
        idx.by_key
            .get("SafetyMon.Watching.ePing")
            .map(|m| m.source_line),
        Some(16)
    );

    // Missing `#pverify` output MUST NOT pass vacuously even if build_ok && leanchecker_ok!
    let report = build_verify_report(
        "SpaceMod",
        false,
        None,
        "Build completed successfully.\n",
        protocol_lean,
        true,
        true,
    );
    assert!(
        !report.ok,
        "Verify.lean without #pverify output must never report ok = true"
    );

    // Unified sanitize_module_name and prepare_workspace always using emitted.module_name.
    assert_eq!(
        p_backend_plean::sanitize_module_name("6_DistributedLock"),
        p_plean_emit::types::sanitize_module_name("6_DistributedLock")
    );
    let dir = fresh_scratch_dir("unit_emitted_mod_name");
    let emitted = sample_emitted(
        "M6_DistributedLock",
        "import PLean\nopen PLean Std.WP\npmodule M6_DistributedLock\nend M6_DistributedLock\n",
    );
    let opts = PLeanBackendOptions {
        plean_root: synthetic_plean_root(),
        out_dir: dir,
        module_name: Some("DifferentName".to_string()),
        auto_verify: true,
        jobs: 1,
        tstack_kb: None,
        json: false,
    };
    let ws = prepare_workspace(&emitted, &opts).expect("prepare_workspace");
    assert_eq!(ws.module_name, "M6_DistributedLock");
    let auto_lean = fs::read_to_string(&ws.entry_file_path).unwrap();
    assert!(auto_lean.contains("#gen_module M6_DistributedLock"));
}

/// Compiles `src` and verifies it, writing `companions` next to the generated `Protocol.lean`.
fn verify_source(
    test_name: &str,
    plean_root: &Path,
    src: &str,
    companions: &[(&str, &str)],
) -> VerifyReport {
    let out_dir = fresh_scratch_dir(test_name);
    for (name, text) in companions {
        fs::write(out_dir.join(name), text).unwrap();
    }
    let mut host = MemHost::new();
    host.add_file("/work/M.p", src);
    let compile_opts = CompileOptions {
        pfiles: vec!["/work/M.p".to_string()],
        project_name: Some("Mod".to_string()),
        ..CompileOptions::default()
    };
    let backend_opts = PLeanBackendOptions {
        plean_root: plean_root.to_path_buf(),
        out_dir,
        module_name: Some("Mod".to_string()),
        auto_verify: companions.is_empty(),
        jobs: 1,
        tstack_kb: Some(DEFAULT_TSTACK_KB),
        json: true,
    };
    verify_p_project(&host, &compile_opts, &backend_opts)
}

/// Name, P source and companion files.
type Verification<'a> = (&'a str, &'a str, &'a [(&'a str, &'a str)]);

/// Runs independent verifications side by side; each has its own workspace.
fn verify_all<'a>(plean_root: &Path, cases: &'a [Verification<'a>]) -> Vec<VerifyReport> {
    std::thread::scope(|scope| {
        let running: Vec<_> = cases
            .iter()
            .map(|(name, src, companions)| {
                scope.spawn(move || verify_source(name, plean_root, src, companions))
            })
            .collect();
        running.into_iter().map(|h| h.join().unwrap()).collect()
    })
}

fn unproved(report: &VerifyReport) -> Vec<&str> {
    (report.claims.iter())
        .filter(|c| !c.proved)
        .map(|c| c.name.as_str())
        .collect()
}

const COUNTER: &str = "event e;
machine Main { var n: int; start state S { entry { n = 1; } ignore e; } }
init forall (m: Main) :: m.n == 0;
";

#[test]
fn live_every_invariant_counts_towards_the_verdict() {
    let _guard = LAKE_MUTEX.lock().unwrap_or_else(|e| e.into_inner());
    let Some(root) = require_live_plean_or_skip("live_every_invariant_counts_towards_the_verdict")
    else {
        return;
    };
    let falsehood = format!("{COUNTER}invariant wrong: forall (m: Main) :: m.n != 1;\n");
    let mutual = format!(
        "{COUNTER}invariant low: forall (m: Main) :: m.n >= 0;\ninvariant high: forall (m: Main) :: m.n < 5;\n"
    );
    let partial = format!(
        "{COUNTER}invariant good: forall (m: Main) :: m.n < 5;\ninvariant wrong: forall (m: Main) :: m.n != 1;\nProof {{ prove good; }}\n"
    );
    let all = format!(
        "{COUNTER}invariant good: forall (m: Main) :: m.n < 5;\ninvariant wrong: forall (m: Main) :: m.n != 1;\nProof {{ prove *; }}\n"
    );
    let reports = verify_all(
        &root,
        &[
            ("claims_false", &falsehood, &[]),
            ("claims_mutual", &mutual, &[]),
            ("claims_partial", &partial, &[]),
            ("claims_all", &all, &[]),
        ],
    );
    assert_eq!(reports[0].verdict, VerifyVerdict::Failed);
    assert_eq!(unproved(&reports[0]), ["wrong"]);
    assert_eq!(
        reports[1].verdict,
        VerifyVerdict::Proved,
        "{}",
        reports[1].render_text()
    );
    assert_eq!(
        reports[2].verdict,
        VerifyVerdict::Incomplete,
        "{}",
        reports[2].render_text()
    );
    assert!(!reports[2].ok);
    assert_eq!(unproved(&reports[2]), ["wrong"]);
    assert_eq!(reports[3].verdict, VerifyVerdict::Failed);
}

#[test]
fn live_companion_files_cannot_weaken_the_claim() {
    let _guard = LAKE_MUTEX.lock().unwrap_or_else(|e| e.into_inner());
    let Some(root) = require_live_plean_or_skip("live_companion_files_cannot_weaken_the_claim")
    else {
        return;
    };
    // `t == 2` is false when the assertion runs.
    let src = "event e: int;
machine Main { var t: int; start state S { entry { t = 1; assert t == 2; } on e do (x: int) { } } }
";
    let good = format!("{COUNTER}invariant good: forall (m: Main) :: m.n < 5;\n");
    let reports = verify_all(
        &root,
        &[
            (
                "weak_only",
                src,
                &[(
                    "Verify.lean",
                    "import Protocol\n#gen_module Mod\n#pwf Mod\nset_option pverify.only \"nothing\" in\n#pverify Mod\n",
                )],
            ),
            (
                "weak_other",
                src,
                &[(
                    "Verify.lean",
                    "import Protocol\npmodule Other\nsystem s\nevent a\nmachine M { start state S { ignore a } }\nend Other\n#gen_module Other\n#pwf Other\n#pverify Other\n",
                )],
            ),
            (
                "weak_init",
                src,
                &[(
                    "Verify.lean",
                    "import Protocol\npmodule Mod\ninit-holds False\nend Mod\n#gen_module Mod\n#pwf Mod\n#pverify Mod\n",
                )],
            ),
            (
                "weak_axiom",
                src,
                &[(
                    "Verify.lean",
                    "import Protocol\npmodule Mod\npaxiom cheat : False\nend Mod\n#gen_module Mod\n#pwf Mod\n#pverify Mod\n",
                )],
            ),
            // Neither of these is contradictory, so PLean itself has nothing to complain about.
            (
                "weak_quiet_init",
                "event e;
machine Main { var n: int; start state S { ignore e; } }
init forall (m: Main) :: m.n < 9;
invariant low: forall (m: Main) :: m.n < 5;
",
                &[(
                    "Verify.lean",
                    "import Protocol\npmodule Mod\ninit-holds ∀ m : Main, m.n < 3\nend Mod\n#gen_module Mod\n#pwf Mod\n#pverify Mod\n",
                )],
            ),
            (
                "weak_quiet_axiom",
                "event e;
pure lim(): int;
machine Main { var n: int; start state S { ignore e; } }
init forall (m: Main) :: m.n < lim();
invariant low: forall (m: Main) :: m.n < 5;
",
                &[(
                    "Verify.lean",
                    "import Protocol\npmodule Mod\npaxiom cheat : lim < 3\nend Mod\n#gen_module Mod\n#pwf Mod\n#pverify Mod\n",
                )],
            ),
            (
                "weak_honest",
                &good,
                &[(
                    "Verify.lean",
                    "import Protocol\n#gen_module Mod\n#pwf Mod\n#pverify Mod\n",
                )],
            ),
        ],
    );
    for r in &reports[..4] {
        assert!(!r.ok, "a weakened claim passed:\n{}", r.render_text());
    }
    for (r, why) in [
        (&reports[0], "do not prove 'Mod.safe'"),
        (&reports[1], "do not prove 'Mod.safe'"),
        (&reports[4], "change the system"),
        (&reports[5], "'Mod.cheat', which the P model does not state"),
    ] {
        let text = r.render_text();
        assert_eq!(r.verdict, VerifyVerdict::Incomplete, "{text}");
        assert!(text.contains(why), "{text}");
    }
    let text = reports[6].render_text();
    assert_eq!(reports[6].verdict, VerifyVerdict::Proved, "{text}");
}

#[test]
fn counterexamples_and_windows_paths_in_lean_messages_are_parsed() {
    let protocol_lean = "\
import PLean
open PLean Std.WP
pmodule SoundMod
  event ePing
  -- @p-span PSrc/M.p:3:1
  machine M {
    -- @p-span PSrc/M.p:4:3
    start state S {
      -- @p-span PSrc/M.p:5:5
      on ePing { assert true }
    }
  }
end SoundMod
";

    // Lean stdout fallback counterexample lines with `info: AutoVerify.lean:5:0:       ...`
    //    must preserve counterexample body lines, and Windows-style `C:\\...` paths must parse.
    let stdout_cex = "\
info: AutoVerify.lean:5:0: #pverify SoundMod: 1 obligations, 0 proved (0 trusting the solver), 1 failed
info: AutoVerify.lean:5:0:   ✗ [counterexample] M.S.ePing_safe (12 ms)
info: AutoVerify.lean:5:0:       assertion can fail in state S
error: C:\\work\\Protocol.lean:10:4: type mismatch
";
    let cex_rep = build_verify_report(
        "SoundMod",
        true,
        None,
        stdout_cex,
        protocol_lean,
        false,
        false,
    );
    assert!(!cex_rep.ok);
    assert_eq!(cex_rep.obligations.len(), 1);
    assert!(
        cex_rep.obligations[0]
            .detail
            .as_deref()
            .unwrap_or("")
            .contains("assertion can fail in state S"),
        "stdout fallback must preserve counterexample lines: {:?}",
        cex_rep.obligations[0]
    );
    assert!(
        cex_rep
            .diagnostics
            .iter()
            .any(|d| d.message == "type mismatch"
                && d.span.as_ref().is_some_and(|s| s.file == "PSrc/M.p")),
        "Windows colon path error line should back-map to PSrc/M.p: {:?}",
        cex_rep.diagnostics
    );
}

#[test]
fn only_axioms_of_the_model_are_accepted() {
    let mut emitted = sample_emitted("SoundMod", "");
    emitted.axioms = vec!["declared_ok".to_string()];
    let verdict = |axioms: &[&str], safe: bool| {
        let mut report = VerifyReport::new("SoundMod");
        report.set_verdict(VerifyVerdict::Incomplete);
        let facts = ProofFacts {
            check: CheckFacts {
                safe,
                complete: true,
                axioms: axioms.iter().map(|a| a.to_string()).collect(),
                ..CheckFacts::default()
            },
            ..ProofFacts::default()
        };
        decide_verdict(&mut report, &emitted, "SoundMod", &facts);
        report.verdict
    };
    let declared = ["propext", "SoundMod.declared_ok"];
    assert_eq!(verdict(&declared, true), VerifyVerdict::Proved);
    for ax in ["cheat", "SoundMod.cheat", "declared_ok", "sorryAx"] {
        assert_eq!(verdict(&[ax], true), VerifyVerdict::Incomplete, "{ax}");
    }
    // The proof files verified another module.
    assert_eq!(verdict(&[], false), VerifyVerdict::Incomplete);
}

/// A missing key is not what a reader of `m[k] == m[k]` looks for, so the report names it.
#[test]
fn a_property_without_a_proof_says_that_it_needs_values() {
    let mut emitted = sample_emitted("SoundMod", "");
    for (name, needs_values) in [("looks_up", true), ("plain", false)] {
        emitted.claims.push(LeanClaim {
            name: name.to_string(),
            lean_name: name.to_string(),
            span: p_span::Span::DUMMY,
            meaningless: None,
            needs_values,
        });
    }
    let reasons = |covered: &[&str]| {
        let mut report = VerifyReport::new("SoundMod");
        report.set_verdict(VerifyVerdict::Incomplete);
        let facts = ProofFacts {
            check: CheckFacts {
                safe: true,
                complete: true,
                covered: covered.iter().map(|c| c.to_string()).collect(),
                ..CheckFacts::default()
            },
            ..ProofFacts::default()
        };
        decide_verdict(&mut report, &emitted, "SoundMod", &facts);
        let reasons = report.claims.into_iter().map(|c| c.reason);
        reasons.collect::<Vec<_>>()
    };
    let without = reasons(&[]);
    assert!(
        without[0]
            .as_ref()
            .is_some_and(|r| r.contains("`k in m ==> m[k] > 0`")),
        "{without:?}"
    );
    assert_eq!(without[1].as_deref(), Some("no proof covers it"));
    assert_eq!(reasons(&["looks_up", "plain"]), [None, None]);
}

/// A field called `on` or `state` must get another name in Lean, so the emitter has to know every
/// word that Lean reads as a token of its own.
#[test]
fn live_every_word_of_lean_is_renamed() {
    let test_name = "live_every_word_of_lean_is_renamed";
    let Some(plean_root) = require_live_plean_or_skip(test_name) else {
        return;
    };
    let dir = fresh_scratch_dir("lean_words");
    let file = dir.join("Words.lean");
    fs::write(
        &file,
        "import PLean
open PLean Std.WP
pmodule Words
run_cmd do
  for token in (Lean.Parser.getTokenTable (← Lean.getEnv)).values do
    IO.println s!\"token {token}\"
end Words
",
    )
    .unwrap();
    let output = std::process::Command::new(resolve_lake_binary())
        .current_dir(&plean_root)
        .args(["env", "lean"])
        .arg(&file)
        .env(
            "PATH",
            build_plean_path(&plean_root, std::env::var_os("PATH").as_deref()),
        )
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    let words: Vec<&str> = text
        .lines()
        .filter_map(|line| line.strip_prefix("token "))
        .map(str::trim)
        .filter(|word| *word != "_" && word.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
        .collect();
    assert!(
        words.contains(&"theorem") && words.contains(&"pmodule"),
        "{text}"
    );
    let missing: Vec<&&str> = (words.iter())
        .filter(|word| !p_plean_emit::types::is_lean_keyword(word))
        .collect();
    assert!(missing.is_empty(), "add to LEAN_WORDS: {missing:?}");
    let _ = fs::remove_dir_all(&dir);
}
