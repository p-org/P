//! Bounded `lake build` + `lake env leanchecker` process runner with solver `PATH` pinning.

use std::env;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use p_diag::{JsonDiagnostic, Severity, codes};
use p_driver::verify::VerifyReport;
use p_plean_emit::EmittedLean;

use crate::PLeanBackendOptions;
use crate::parser::build_verify_report;
use crate::workspace::{PreparedWorkspace, prepare_workspace};

/// Builds a pinned `PATH` for `PLean` execution:
/// 1. `<plean_root>/.lake/build/bin` is ALWAYS prepended FIRST so `lean-crush` finds the pinned
///    bundled `z3 4.15.4` and `cvc5 1.3.4` binaries.
/// 2. `$ELAN_HOME/bin` (or `$HOME/.elan/bin`) is ensured on `PATH` so `lake` and `leanchecker`
///    are always resolvable.
/// 3. All existing `PATH` entries follow in original order.
pub fn build_plean_path(plean_root: &Path, existing_path: Option<&OsStr>) -> OsString {
    let resolved_root = fs::canonicalize(plean_root).unwrap_or_else(|_| plean_root.to_path_buf());
    let solver_bin = resolved_root.join(".lake").join("build").join("bin");

    let mut entries: Vec<PathBuf> = vec![solver_bin];

    if let Some(elan_bin) = find_elan_bin_dir()
        && !entries.contains(&elan_bin)
    {
        entries.push(elan_bin);
    }

    if let Some(existing) = existing_path {
        for p in env::split_paths(existing) {
            if !entries.contains(&p) {
                entries.push(p);
            }
        }
    }

    env::join_paths(entries).unwrap_or_else(|_| OsString::from(existing_path.unwrap_or_default()))
}

/// Resolves the `lake` executable path, preferring `$ELAN_HOME/bin/lake` / `$HOME/.elan/bin/lake`.
pub fn resolve_lake_binary() -> PathBuf {
    if let Some(elan_bin) = find_elan_bin_dir() {
        let candidate = elan_bin.join("lake");
        if candidate.is_file() {
            return candidate;
        }
    }
    PathBuf::from("lake")
}

/// Runs full end-to-end `PLean` verification on an [`EmittedLean`] payload:
/// 1. Prepares the standalone Lake workspace (`Protocol.lean`, `lean-toolchain`, `lakefile.lean`,
///    and `AutoVerify.lean` in `--auto` mode or existing user-owned `Verify.lean` in companion
///    mode).
/// 2. Runs bounded `PVERIFY_JOBS=<jobs> lake build <TargetModule>` with `<plean_root>/.lake/build/bin`
///    pinned FIRST on `PATH` (never passing `-Dweak.pverify.jobs=...` to `lake build`).
/// 3. Runs `lake env leanchecker <TargetModule>` on successful builds to verify kernel soundness.
/// 4. Parses `.lake/pverify/<Mod>.txt` and Lean output into [`VerifyReport`] with `.p` span
///    back-mapping and explicit `unbounded_Z` / `fifo` assumptions.
pub fn verify_emitted_lean(emitted: &EmittedLean, opts: &PLeanBackendOptions) -> VerifyReport {
    let module_name = emitted.module_name.clone();

    let ws = match prepare_workspace(emitted, opts) {
        Ok(ws) => ws,
        Err(err) => return toolchain_error_report(&module_name, opts.auto_verify, err),
    };

    run_prepared_workspace(&ws, &emitted.protocol_lean, opts)
}

/// Runs `lake build` and `lake env leanchecker` inside an already-prepared [`PreparedWorkspace`].
pub fn run_prepared_workspace(
    ws: &PreparedWorkspace,
    protocol_lean: &str,
    opts: &PLeanBackendOptions,
) -> VerifyReport {
    if !opts.plean_root.is_dir() {
        return toolchain_error_report(
            &ws.module_name,
            opts.auto_verify,
            format!(
                "PLean root directory '{}' does not exist",
                opts.plean_root.display()
            ),
        );
    }

    let pinned_path = build_plean_path(&opts.plean_root, env::var_os("PATH").as_deref());
    let lake_bin = resolve_lake_binary();
    let jobs = opts.jobs.max(1);

    // Clear any stale `.lake/pverify/<Mod>.txt` from an earlier run so a pre-`#pverify` build
    // failure never reads outdated verdicts, while keeping a snapshot in memory so a true
    // incremental no-op `lake build` (identical `.olean` fingerprint) retains its report.
    let report_path = ws
        .out_dir
        .join(".lake")
        .join("pverify")
        .join(format!("{}.txt", ws.module_name));
    let olean_path = ws
        .out_dir
        .join(".lake")
        .join("build")
        .join("lib")
        .join("lean")
        .join(format!("{}.olean", ws.target_module));
    let olean_fp_before = OleanFingerprint::capture(&olean_path);
    let cached_pverify_text = fs::read_to_string(&report_path).ok();
    let _ = fs::remove_file(&report_path);

    let build_out = match Command::new(&lake_bin)
        .current_dir(&ws.out_dir)
        .env("PATH", &pinned_path)
        .env("PVERIFY_JOBS", jobs.to_string())
        .args(["build", &ws.target_module])
        .output()
    {
        Ok(out) => out,
        Err(err) => {
            return toolchain_error_report(
                &ws.module_name,
                opts.auto_verify,
                format!(
                    "failed to invoke '{}' in '{}': {err}",
                    lake_bin.display(),
                    ws.out_dir.display()
                ),
            );
        }
    };

    let build_ok = build_out.status.success();
    let build_combined = combine_output(&build_out.stdout, &build_out.stderr);

    let (leanchecker_ok, checker_err) = if build_ok {
        match Command::new(&lake_bin)
            .current_dir(&ws.out_dir)
            .env("PATH", &pinned_path)
            .args(["env", "leanchecker", &ws.target_module])
            .output()
        {
            Ok(out) if out.status.success() => (true, None),
            Ok(out) => {
                let msg = combine_output(&out.stdout, &out.stderr);
                (
                    false,
                    Some(format!(
                        "leanchecker failed for module '{}' (exit {:?}): {}",
                        ws.target_module,
                        out.status.code(),
                        msg.trim()
                    )),
                )
            }
            Err(err) => (
                false,
                Some(format!(
                    "failed to invoke '{} env leanchecker {}': {err}",
                    lake_bin.display(),
                    ws.target_module
                )),
            ),
        }
    } else {
        (false, None)
    };

    let olean_fp_after = OleanFingerprint::capture(&olean_path);
    let pverify_text = match fs::read_to_string(&report_path) {
        Ok(fresh) => Some(fresh),
        Err(_)
            if build_ok
                && olean_fp_before.is_some()
                && olean_fp_before == olean_fp_after
                && !build_combined.contains("Building ") =>
        {
            if let Some(ref prev) = cached_pverify_text {
                let _ = fs::write(&report_path, prev);
            }
            cached_pverify_text
        }
        Err(_) => None,
    };
    let mut report = build_verify_report(
        &ws.module_name,
        opts.auto_verify,
        pverify_text.as_deref(),
        &build_combined,
        protocol_lean,
        build_ok,
        leanchecker_ok,
    );

    if let Some(err_msg) = checker_err {
        report.diagnostics.push(JsonDiagnostic {
            severity: Severity::Error,
            code: Some(codes::V_VERIFY_FAILED.to_string()),
            message: err_msg,
            span: None,
            labels: Vec::new(),
            help: None,
        });
    }

    // If `lake build` failed without producing any parsed failed obligation or diagnostic, attach
    // the trimmed lake stderr/stdout so the caller always receives actionable context.
    if !build_ok && report.failed_count == 0 && report.diagnostics.is_empty() {
        let snippet = excerpt_output(&build_combined, 1200);
        report.diagnostics.push(JsonDiagnostic {
            severity: Severity::Error,
            code: Some(codes::V_TOOLCHAIN_ERROR.to_string()),
            message: format!(
                "lake build {} failed (exit {:?}): {}",
                ws.target_module,
                build_out.status.code(),
                snippet
            ),
            span: None,
            labels: Vec::new(),
            help: None,
        });
    }

    report
}

fn find_elan_bin_dir() -> Option<PathBuf> {
    if let Some(elan_home) = env::var_os("ELAN_HOME") {
        let bin = PathBuf::from(elan_home).join("bin");
        if bin.is_dir() {
            return Some(bin);
        }
    }
    if let Some(home) = env::var_os("HOME") {
        let bin = PathBuf::from(home).join(".elan").join("bin");
        if bin.is_dir() {
            return Some(bin);
        }
    }
    None
}

fn combine_output(stdout: &[u8], stderr: &[u8]) -> String {
    let s_out = String::from_utf8_lossy(stdout);
    let s_err = String::from_utf8_lossy(stderr);
    match (s_out.is_empty(), s_err.is_empty()) {
        (true, true) => String::new(),
        (false, true) => s_out.into_owned(),
        (true, false) => s_err.into_owned(),
        (false, false) => format!("{s_out}\n{s_err}"),
    }
}

fn excerpt_output(s: &str, max_chars: usize) -> String {
    let trimmed = s.trim();
    if trimmed.chars().count() <= max_chars {
        trimmed.to_string()
    } else {
        let head: String = trimmed.chars().take(max_chars).collect();
        format!("{head}...")
    }
}

#[derive(Debug, PartialEq, Eq)]
struct OleanFingerprint {
    mtime: Option<std::time::SystemTime>,
    len: u64,
    bytes: Option<Vec<u8>>,
}

impl OleanFingerprint {
    const MAX_HASH_BYTES: u64 = 8 * 1024 * 1024;

    fn capture(path: &Path) -> Option<Self> {
        let meta = fs::metadata(path).ok()?;
        let len = meta.len();
        let mtime = meta.modified().ok();
        let bytes = if len <= Self::MAX_HASH_BYTES {
            fs::read(path).ok()
        } else {
            None
        };
        Some(Self { mtime, len, bytes })
    }
}

fn toolchain_error_report(module: &str, auto_verify: bool, message: String) -> VerifyReport {
    let mut report = VerifyReport::new(module);
    report.mode = if auto_verify {
        "auto".to_string()
    } else {
        "companion".to_string()
    };
    report.ok = false;
    report.leanchecker_ok = false;
    report.diagnostics.push(JsonDiagnostic {
        severity: Severity::Error,
        code: Some(codes::V_TOOLCHAIN_ERROR.to_string()),
        message,
        span: None,
        labels: Vec::new(),
        help: None,
    });
    report
}
