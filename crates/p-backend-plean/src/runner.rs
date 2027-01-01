//! Bounded `lake build` + `lake env leanchecker` process runner with solver `PATH` pinning.

use std::env;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use p_diag::{JsonDiagnostic, Severity, codes};
use p_driver::verify::{VerifyClaim, VerifyReport, VerifyVerdict};
use p_plean_emit::EmittedLean;

use crate::PLeanBackendOptions;
use crate::check::{
    BASE_MODULE, CHECK_MODULE, CheckFacts, parse_check_output, render_base_lean, render_check_lean,
};
use crate::parser::build_verify_report;
use crate::workspace::{PreparedWorkspace, prepare_workspace, write_if_changed};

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
///    back-mapping and explicit `unbounded_Z` / `any_order` assumptions.
pub fn verify_emitted_lean(emitted: &EmittedLean, opts: &PLeanBackendOptions) -> VerifyReport {
    let module_name = emitted.module_name.clone();

    let ws = match prepare_workspace(emitted, opts) {
        Ok(ws) => ws,
        Err(err) => return toolchain_error_report(&module_name, opts.auto_verify, err),
    };

    run_prepared_workspace(&ws, emitted, opts)
}

/// Runs `lake build` and `lake env leanchecker` inside an already-prepared [`PreparedWorkspace`],
/// then inspects the finished proof ([`crate::check`]) and decides the verdict.
pub fn run_prepared_workspace(
    ws: &PreparedWorkspace,
    emitted: &EmittedLean,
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

    let checker_errors = if build_ok {
        run_leanchecker(ws, &lake_bin, &pinned_path)
    } else {
        Vec::new()
    };
    let leanchecker_ok = build_ok && checker_errors.is_empty();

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
        &emitted.protocol_lean,
        build_ok,
        leanchecker_ok,
    );

    for err_msg in checker_errors {
        report
            .diagnostics
            .push(backend_error(codes::V_VERIFY_FAILED, err_msg));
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

    let facts = if build_ok {
        inspect_proof(ws, emitted, &lake_bin, &pinned_path, &mut report)
    } else {
        ProofFacts::default()
    };
    decide_verdict(&mut report, emitted, &ws.module_name, &facts);
    report
}

/// Replays every module of the proof through Lean's kernel, returning what went wrong.
///
/// `leanchecker` looks only at the modules it is given, and overflows its stack when it is given
/// several, so each module gets a process of its own.
fn run_leanchecker(ws: &PreparedWorkspace, lake_bin: &Path, path_env: &OsStr) -> Vec<String> {
    const AT_ONCE: usize = 4;
    let lib_dir = ws
        .out_dir
        .join(".lake")
        .join("build")
        .join("lib")
        .join("lean");
    // A companion file that nothing imports has not been built and is not part of the proof.
    let built: Vec<&String> = (ws.proof_modules.iter())
        .filter(|m| {
            **m == ws.target_module
                || lib_dir
                    .join(format!("{}.olean", m.replace('.', "/")))
                    .is_file()
        })
        .collect();
    let check = |module: &str| -> Option<String> {
        match Command::new(lake_bin)
            .current_dir(&ws.out_dir)
            .env("PATH", path_env)
            .args(["env", "leanchecker", module])
            .output()
        {
            Ok(out) if out.status.success() => None,
            Ok(out) => Some(format!(
                "leanchecker failed for module '{module}' (exit {:?}): {}",
                out.status.code(),
                combine_output(&out.stdout, &out.stderr).trim()
            )),
            Err(err) => Some(format!(
                "failed to invoke '{} env leanchecker {module}': {err}",
                lake_bin.display()
            )),
        }
    };
    let mut errors = Vec::new();
    for chunk in built.chunks(AT_ONCE) {
        std::thread::scope(|scope| {
            let running: Vec<_> = (chunk.iter())
                .map(|m| scope.spawn(|| check(m.as_str())))
                .collect();
            for (module, handle) in chunk.iter().zip(running) {
                match handle.join() {
                    Ok(result) => errors.extend(result),
                    Err(_) => errors.push(format!("leanchecker did not finish for '{module}'")),
                }
            }
        });
    }
    errors
}

/// What the generated check files found.
#[derive(Debug, Clone, Default)]
pub struct ProofFacts {
    pub check: CheckFacts,
    /// Definitions that differ between the proof and the emitted module.
    pub changed: Vec<String>,
}

fn inspect_proof(
    ws: &PreparedWorkspace,
    emitted: &EmittedLean,
    lake_bin: &Path,
    path_env: &OsStr,
    report: &mut VerifyReport,
) -> ProofFacts {
    let names: Vec<&str> = emitted
        .claims
        .iter()
        .map(|c| c.lean_name.as_str())
        .collect();
    let mut run = |module: &str, text: String| -> CheckFacts {
        let file = ws.out_dir.join(format!("{module}.lean"));
        let outcome = write_if_changed(&file, &text)
            .and_then(|()| {
                Command::new(lake_bin)
                    .current_dir(&ws.out_dir)
                    .env("PATH", path_env)
                    .args(["env", "lean", &format!("{module}.lean")])
                    .output()
            })
            .map(|out| combine_output(&out.stdout, &out.stderr));
        let (facts, detail) = match outcome {
            Ok(text) => (parse_check_output(&text), excerpt_output(&text, 600)),
            Err(e) => (CheckFacts::default(), e.to_string()),
        };
        if !facts.complete {
            report.diagnostics.push(backend_error(
                codes::V_TOOLCHAIN_ERROR,
                format!("could not inspect the finished proof ({module}.lean): {detail}"),
            ));
        }
        facts
    };

    let check = run(
        CHECK_MODULE,
        render_check_lean(&ws.module_name, &ws.target_module, &names),
    );
    // `--auto` has no companion file that could change the module.
    let mut changed = Vec::new();
    if !ws.auto_verify && check.complete {
        let base = run(BASE_MODULE, render_base_lean(&ws.module_name, &names));
        changed.extend(
            (base.digests.iter())
                .filter(|(name, digest)| check.digests.get(*name) != Some(*digest))
                .map(|(name, _)| name.clone()),
        );
        if !base.complete {
            changed.push("(could not be compared)".to_string());
        }
    }
    ProofFacts { check, changed }
}

const NO_PROOF: &str = "no proof covers it";
const NEEDS_VALUES: &str = "It also says that everything in it has a value, which `m[k]` has only \
                            if the key is there. Say when it is, as in `k in m ==> m[k] > 0`";

/// Turns an `Incomplete` report into a PASS if the finished proof covers everything the model
/// states, and otherwise says what is missing.
pub fn decide_verdict(
    report: &mut VerifyReport,
    emitted: &EmittedLean,
    module: &str,
    facts: &ProofFacts,
) {
    let check = &facts.check;
    let mut complete = check.complete && check.safe && facts.changed.is_empty();
    complete &= check.specs || !emitted.has_specs;

    report.claims = (emitted.claims.iter())
        .map(|c| {
            let covered = check.safe && check.covered.contains(&c.lean_name);
            let reason = match (&c.meaningless, covered) {
                (Some(why), _) => Some(why.clone()),
                (None, false) if c.needs_values => Some(format!("{NO_PROOF}. {NEEDS_VALUES}")),
                (None, false) => Some(NO_PROOF.to_string()),
                (None, true) if !facts.changed.is_empty() => {
                    Some("the proof is about a changed system".to_string())
                }
                (None, true) => None,
            };
            VerifyClaim {
                name: c.name.clone(),
                proved: reason.is_none(),
                reason,
                source_file: None,
                source_line: None,
            }
        })
        .collect();
    complete &= report.claims.iter().all(|c| c.proved);
    complete &= !emitted.not_covered.iter().any(|n| n.blocks_pass);
    report.not_covered = (emitted.not_covered.iter())
        .map(|n| n.what.clone())
        .collect();

    report.assumptions.existing_machines = emitted.assumed_machines.clone();

    let mut trusting = report.crush_sorry_count > 0;
    let mut problems = Vec::new();
    for ax in &check.axioms {
        let local = ax.strip_prefix(&format!("{module}."));
        match ax.as_str() {
            "propext" | "Classical.choice" | "Quot.sound" => {}
            "Crush.crushSorry" => trusting = true,
            _ if local.is_some_and(|l| emitted.axioms.iter().any(|a| a == l)) => {
                report
                    .assumptions
                    .axioms
                    .push(local.unwrap_or(ax).to_string());
            }
            _ => problems.push(format!(
                "the proof assumes '{ax}', which the P model does not state"
            )),
        }
    }
    if check.complete && !check.safe {
        problems.push(format!(
            "the proof files do not prove '{module}.safe', the safety theorem of the whole model \
             (is 'pverify.only' set, or another module verified?)"
        ));
    }
    if !facts.changed.is_empty() {
        problems.push(format!(
            "the proof files change the system being verified: {} differ from what 'p' emitted",
            facts.changed.join(", ")
        ));
    }
    complete &= problems.is_empty();
    for p in problems {
        report
            .diagnostics
            .push(backend_error(codes::V_VERIFY_FAILED, p));
    }

    if report.verdict == VerifyVerdict::Incomplete && complete {
        report.set_verdict(if trusting {
            VerifyVerdict::ProvedTrustingSolver
        } else {
            VerifyVerdict::Proved
        });
    }
}

fn backend_error(code: &str, message: String) -> JsonDiagnostic {
    JsonDiagnostic {
        severity: Severity::Error,
        code: Some(code.to_string()),
        message,
        span: None,
        labels: Vec::new(),
        help: None,
    }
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
