//! Directive-driven `.p` test runner supporting `compile-pass`, `compile-fail`, `lint`,
//! `check`, and `conformance` modes, automatic `p fmt` verification, live in-memory `p-lsp`
//! parity checks, VM hash/codec round-trip invariants, multi-engine `PEx` equivalence,
//! trace replay/shrinking verification, and live `rust-emit` / `observe` oracles.

use std::collections::{BTreeMap, VecDeque};
use std::io::Cursor;
use std::path::Path;
use std::sync::Arc;

use p_checker::bugfinding::scheduler::Scheduler;
use p_checker::explicit::dpor::{ActorDporReduction, run_source_set_dpor_with_context};
use p_checker::explicit::engine::{ExplicitEngine, dpor_obstacle};
use p_checker::explicit::symmetry::ChooseSymmetryReduction;
use p_checker::quality::shrink::{
    DEFAULT_MAX_SHRINK_REPLAYS, LivenessTracker, classify_vm_error, shrink_bug_trace,
};
use p_checker::{
    BufferKind, BugCategory, BugFindingEngine, CheckConfig, CheckOutcome, ExplicitConfig,
    ExplicitMode, ExplicitOutcome, StateKeyMode, Strategy, Verdict,
};
use p_diag::{Diagnostic, LabelStyle, Severity};
use p_driver::{CompileOptions, MemHost, compile};
use p_ir::CoreProgram;
use p_ir::p_sema::ty::PType;
use p_ir::p_sema::{MachineKind, Temperature};
use p_lsp::protocol::{LspDiagnostic, diagnostic_severity, read_message, span_to_range};
use p_lsp::run_stdio_server;
use p_observe_core::EventRecord;
use p_span::{FileId, SourceMap};
use p_syntax::{FormatOptions, TriviaKind, TriviaMap, format_p, parse};
use p_vm::code::Code;
use p_vm::codec::{decode_canonical, encode_canonical};
use p_vm::compile::compile_program;
use p_vm::hash::{hash_full, incremental_state_hash};
use p_vm::property::{Properties, PropertyWatch};
use p_vm::replay::{ReplayDriver, TraceEventKind, TraceRecorder};
use p_vm::runtime::{Runtime, RuntimeConfig};
use p_vm::{ForeignRegistry, StepAction, VmError, VmStepper};
use serde_json::{Value, json};

use crate::diff_observe::compare_observe;
use crate::diff_rust::{
    LockstepCase, LockstepEvent, LockstepVal, param_types, sanitize_crate_name,
    verify_machine_lockstep_cases, verify_monitor_lockstep, verify_monitor_lockstep_with_args,
};
use crate::directives::{
    DiagExpectKind, DiagExpectation, EngineKind, ExpectVerdict, ExpectedBug, TestDirectives,
    TestMode, parse_directives,
};

/// Summary returned after successfully executing a directive-driven `.p` test.
#[derive(Debug, Clone)]
pub struct TestRunReport {
    pub name: String,
    pub mode: TestMode,
    pub engines_run: Vec<String>,
    pub fmt_verified: bool,
    pub lsp_verified: bool,
    pub vm_invariants_verified: bool,
    pub replay_verified: bool,
    pub shrink_verified: bool,
}

/// Reads and executes a directive-driven `.p` test file from disk.
pub fn run_p_file(path: &Path) -> Result<TestRunReport, String> {
    let src = std::fs::read_to_string(path)
        .map_err(|e| format!("failed to read '{}': {e}", path.display()))?;
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("test.p")
        .to_string();
    run_p_source(&name, &src).map_err(|e| format!("{}:\n{e}", path.display()))
}

/// Executes an in-memory directive-driven `.p` source string.
pub fn run_p_source(name: &str, src: &str) -> Result<TestRunReport, String> {
    let dirs =
        parse_directives(src).map_err(|e| format!("directive parse error in '{name}': {e}"))?;

    let mut report = TestRunReport {
        name: name.to_string(),
        mode: dirs.mode,
        engines_run: Vec::new(),
        fmt_verified: false,
        lsp_verified: false,
        vm_invariants_verified: false,
        replay_verified: false,
        shrink_verified: false,
    };

    // 1. Optional/automatic formatter verification (`p fmt` idempotency + comment + AST invariants).
    let should_verify_fmt = dirs
        .verify_fmt
        .unwrap_or(dirs.mode != TestMode::CompileFail);
    if should_verify_fmt {
        verify_fmt_invariants(name, src)?;
        report.fmt_verified = true;
    }

    match dirs.mode {
        TestMode::CompilePass | TestMode::CompileFail | TestMode::Lint => {
            run_static_mode(name, src, &dirs, &mut report)?;
        }
        TestMode::Check | TestMode::Conformance => {
            run_check_or_conformance_mode(name, src, &dirs, &mut report)?;
        }
    }

    Ok(report)
}

// ============================================================================
// 1. Static modes (`compile-pass`, `compile-fail`, `lint`) + LSP parity
// ============================================================================

pub fn compile_in_mem(
    name: &str,
    src: &str,
    strict_errors: bool,
    ignore_foreign_files: bool,
) -> p_driver::CompileOutput {
    let vpath = virtual_path_for(name);
    let mut host = MemHost::new();
    host.add_file(&vpath, src);
    compile(
        &host,
        &CompileOptions {
            pfiles: vec![vpath],
            strict_errors,
            ignore_foreign_files,
            ..CompileOptions::default()
        },
    )
}

fn run_static_mode(
    name: &str,
    src: &str,
    dirs: &TestDirectives,
    report: &mut TestRunReport,
) -> Result<(), String> {
    let compiled = compile_in_mem(name, src, dirs.strict_errors, dirs.ignore_foreign_files);

    let wants_lints = dirs.mode == TestMode::Lint
        || dirs
            .diag_expectations
            .iter()
            .any(|e| e.kind == DiagExpectKind::Warn);

    let lint_diags: Vec<Diagnostic> = if wants_lints {
        compiled
            .core_ir
            .as_ref()
            .map(p_lint::lint_program)
            .unwrap_or_default()
    } else {
        Vec::new()
    };

    // Optional live in-memory `p-lsp` parity check.
    let mut lsp_help_by_line: BTreeMap<u32, Vec<String>> = BTreeMap::new();
    if dirs.verify_lsp {
        let lsp_diags = verify_lsp_parity(name, src, dirs.ignore_foreign_files)?;
        report.lsp_verified = true;
        for d in &lsp_diags {
            let line = d.range.start.line + 1;
            for l in d.message.lines() {
                if let Some(help) = l.strip_prefix("help:") {
                    lsp_help_by_line
                        .entry(line)
                        .or_default()
                        .push(help.trim().to_string());
                }
            }
        }
    }

    let errors: Vec<ActualDiag> = compiled
        .diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| ActualDiag::from_diag(d, &compiled.source_map))
        .collect();

    let mut warnings: Vec<ActualDiag> = compiled
        .diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Warning)
        .map(|d| ActualDiag::from_diag(d, &compiled.source_map))
        .collect();
    for d in &lint_diags {
        if d.severity == Severity::Warning {
            warnings.push(ActualDiag::from_diag(d, &compiled.source_map));
        }
    }

    if lines_with_bugs(dirs).next().is_some() {
        return Err(format!(
            "'{name}' says where `p check` finds a bug (//~ BUG), but its mode is '{}'",
            dirs.mode.as_str()
        ));
    }
    let err_exps: Vec<&DiagExpectation> = dirs
        .diag_expectations
        .iter()
        .filter(|e| e.kind == DiagExpectKind::Error)
        .collect();
    let warn_exps: Vec<&DiagExpectation> = dirs
        .diag_expectations
        .iter()
        .filter(|e| e.kind == DiagExpectKind::Warn)
        .collect();
    let help_exps: Vec<&DiagExpectation> = dirs
        .diag_expectations
        .iter()
        .filter(|e| e.kind == DiagExpectKind::Help)
        .collect();

    match dirs.mode {
        TestMode::CompilePass => {
            if !err_exps.is_empty() {
                return Err(format!(
                    "compile-pass test '{name}' must not contain //~ ERROR annotations"
                ));
            }
            if !compiled.ok || !errors.is_empty() {
                return Err(format!(
                    "expected compile-pass for '{name}', but got {} error(s):\n{}",
                    errors.len(),
                    format_actual_diags(&errors)
                ));
            }
            if !warn_exps.is_empty() {
                match_diags_exact("WARN", &warnings, &warn_exps)?;
            }
        }
        TestMode::CompileFail => {
            if compiled.ok || errors.is_empty() {
                return Err(format!(
                    "expected compile-fail for '{name}', but compilation succeeded with 0 errors"
                ));
            }
            if dirs.strict_errors && errors.len() != 1 {
                return Err(format!(
                    "--strict-errors test '{name}' expected exactly 1 error, got {}:\n{}",
                    errors.len(),
                    format_actual_diags(&errors)
                ));
            }
            match_diags_exact("ERROR", &errors, &err_exps)?;
            if !warn_exps.is_empty() {
                match_diags_exact("WARN", &warnings, &warn_exps)?;
            }
        }
        TestMode::Lint => {
            if !err_exps.is_empty() {
                return Err(format!(
                    "lint test '{name}' must not contain //~ ERROR annotations"
                ));
            }
            if !compiled.ok || compiled.core_ir.is_none() || !errors.is_empty() {
                return Err(format!(
                    "lint test '{name}' failed to compile cleanly:\n{}",
                    format_actual_diags(&errors)
                ));
            }
            // In `lint` mode, EVERY emitted warning/lint must be annotated 1:1!
            match_diags_exact("WARN", &warnings, &warn_exps)?;
        }
        TestMode::Check | TestMode::Conformance => unreachable!(),
    }

    // Verify all `//~ HELP` expectations against exact-line diagnostic help strings.
    let mut all_actual: Vec<&ActualDiag> = Vec::new();
    all_actual.extend(errors.iter());
    all_actual.extend(warnings.iter());
    for hexp in help_exps {
        let needle = hexp.message.as_deref().unwrap_or("");
        let matched_compiler = all_actual.iter().any(|d| {
            d.line == hexp.line && d.help.as_deref().is_some_and(|h| contains_ci(h, needle))
        });
        let matched_lsp = lsp_help_by_line
            .get(&hexp.line)
            .is_some_and(|hs| hs.iter().any(|h| contains_ci(h, needle)));
        let ok_help = if dirs.verify_lsp {
            matched_compiler && matched_lsp
        } else {
            matched_compiler
        };
        if !ok_help {
            return Err(format!(
                "unmatched `//~ HELP {needle}` on line {} (compiler={matched_compiler}, lsp={matched_lsp}, verify_lsp={}).\nActual diagnostics on line {}:\n{}\nLSP help on line {}: {:?}",
                hexp.line,
                dirs.verify_lsp,
                hexp.line,
                format_actual_diags(
                    &all_actual
                        .iter()
                        .filter(|d| d.line == hexp.line)
                        .cloned()
                        .cloned()
                        .collect::<Vec<_>>()
                ),
                hexp.line,
                lsp_help_by_line.get(&hexp.line)
            ));
        }
    }

    Ok(())
}

#[derive(Debug, Clone)]
struct ActualDiag {
    line: u32,
    code: Option<String>,
    message: String,
    help: Option<String>,
}

impl ActualDiag {
    fn from_diag(d: &Diagnostic, sm: &SourceMap) -> Self {
        let line = d
            .primary_span()
            .and_then(|sp| sm.location(sp))
            .map_or(0, |loc| loc.line);
        Self {
            line,
            code: d.code.map(str::to_string),
            message: d.message.clone(),
            help: d.help.clone(),
        }
    }
}

fn format_actual_diags(diags: &[ActualDiag]) -> String {
    if diags.is_empty() {
        return "  (none)".to_string();
    }
    diags
        .iter()
        .map(|d| {
            let code = d.code.as_deref().unwrap_or("<no-code>");
            let help = d
                .help
                .as_deref()
                .map(|h| format!(" [help: {h}]"))
                .unwrap_or_default();
            format!("  line {}: [{code}] {}{help}", d.line, d.message)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn contains_ci(haystack: &str, needle: &str) -> bool {
    haystack
        .to_ascii_lowercase()
        .contains(&needle.to_ascii_lowercase())
}

fn diag_matches_exp(actual: &ActualDiag, exp: &DiagExpectation) -> bool {
    if actual.line != exp.line {
        return false;
    }
    if let Some(ref exp_code) = exp.code
        && actual.code.as_deref() != Some(exp_code.as_str())
    {
        return false;
    }
    if let Some(ref exp_msg) = exp.message
        && !contains_ci(&actual.message, exp_msg)
    {
        return false;
    }
    true
}

/// Enforces strict 1:1 matching between `actual` diagnostics and `expected` `//~` annotations
/// per line (using exact backtracking bipartite matching on each line).
fn match_diags_exact(
    label: &str,
    actual: &[ActualDiag],
    expected: &[&DiagExpectation],
) -> Result<(), String> {
    let mut by_line_act: BTreeMap<u32, Vec<&ActualDiag>> = BTreeMap::new();
    let mut by_line_exp: BTreeMap<u32, Vec<&DiagExpectation>> = BTreeMap::new();
    let mut all_lines = std::collections::BTreeSet::new();

    for d in actual {
        by_line_act.entry(d.line).or_default().push(d);
        all_lines.insert(d.line);
    }
    for e in expected {
        by_line_exp.entry(e.line).or_default().push(*e);
        all_lines.insert(e.line);
    }

    let mut mismatches = Vec::new();
    for line in all_lines {
        let acts = by_line_act.get(&line).map(Vec::as_slice).unwrap_or(&[]);
        let exps = by_line_exp.get(&line).map(Vec::as_slice).unwrap_or(&[]);
        if acts.len() != exps.len() || !exact_bipartite_match(acts, exps) {
            mismatches.push(format!(
                "line {line}: {label} mismatch (actual={}, expected={})\n  actual:\n{}\n  expected:\n{}",
                acts.len(),
                exps.len(),
                format_actual_diags(&acts.iter().copied().cloned().collect::<Vec<_>>()),
                exps.iter()
                    .map(|e| format!(
                        "  line {}: code={:?} msg={:?}",
                        e.line, e.code, e.message
                    ))
                    .collect::<Vec<_>>()
                    .join("\n")
            ));
        }
    }

    if !mismatches.is_empty() {
        return Err(format!(
            "strict 1:1 {label} expectation check failed:\n{}",
            mismatches.join("\n")
        ));
    }
    Ok(())
}

fn exact_bipartite_match(acts: &[&ActualDiag], exps: &[&DiagExpectation]) -> bool {
    fn dfs(i: usize, acts: &[&ActualDiag], exps: &[&DiagExpectation], used: &mut [bool]) -> bool {
        if i == exps.len() {
            return true;
        }
        for (j, act) in acts.iter().enumerate() {
            if !used[j] && diag_matches_exp(act, exps[i]) {
                used[j] = true;
                if dfs(i + 1, acts, exps, used) {
                    return true;
                }
                used[j] = false;
            }
        }
        false
    }
    let mut used = vec![false; acts.len()];
    dfs(0, acts, exps, &mut used)
}

// ============================================================================
// 2. Formatter Verification (`p fmt`)
// ============================================================================

/// Asserts strict formatter invariants for `src`:
/// 1. Original source parses cleanly,
/// 2. `fmt1 = format_p(src)` parses cleanly with zero errors,
/// 3. `fmt1 == fmt2` (strict idempotency),
/// 4. Lossless ordered `TriviaMap` comment preservation,
/// 5. Exact span-agnostic AST structural equivalence.
pub fn verify_fmt_invariants(name: &str, src: &str) -> Result<(), String> {
    let orig = parse(FileId(0), src);
    if !orig.errors.is_empty() {
        return Err(format!(
            "verify-fmt failed for '{name}': original source has parse errors: {:?}",
            orig.errors
        ));
    }

    let opts = FormatOptions::default();
    let fmt1 = format_p(src, &opts).map_err(|diags| {
        format!("verify-fmt failed for '{name}': format_p pass 1 failed: {diags:?}")
    })?;
    let fmt2 = format_p(&fmt1, &opts).map_err(|diags| {
        format!("verify-fmt failed for '{name}': format_p pass 2 failed: {diags:?}")
    })?;

    if fmt1 != fmt2 {
        return Err(format!(
            "verify-fmt failed for '{name}': formatter is NOT idempotent!\n--- PASS 1 ---\n{fmt1}\n--- PASS 2 ---\n{fmt2}"
        ));
    }

    let reparsed = parse(FileId(0), &fmt1);
    if !reparsed.errors.is_empty() {
        return Err(format!(
            "verify-fmt failed for '{name}': formatted output has parse errors: {:?}\n--- FORMATTED ---\n{fmt1}",
            reparsed.errors
        ));
    }

    let orig_comments = extract_normalized_comments(src, &orig.trivia);
    let fmt_comments = extract_normalized_comments(&fmt1, &reparsed.trivia);
    if orig_comments != fmt_comments {
        return Err(format!(
            "verify-fmt failed for '{name}': comment preservation mismatch!\n--- ORIG ({}) ---\n{orig_comments:#?}\n--- FMT ({}) ---\n{fmt_comments:#?}",
            orig_comments.len(),
            fmt_comments.len()
        ));
    }

    let orig_ast = strip_spans(&format!("{:?}", orig.file));
    let fmt_ast = strip_spans(&format!("{:?}", reparsed.file));
    if orig_ast != fmt_ast {
        return Err(format!(
            "verify-fmt failed for '{name}': span-agnostic AST changed after formatting!\n--- FORMATTED ---\n{fmt1}"
        ));
    }

    Ok(())
}

fn strip_spans(debug_str: &str) -> String {
    let mut out = String::with_capacity(debug_str.len());
    let mut rest = debug_str;
    while let Some(pos) = rest.find("Span {") {
        out.push_str(&rest[..pos]);
        out.push_str("Span");
        let after = &rest[pos + 6..];
        if let Some(close) = after.find('}') {
            rest = &after[close + 1..];
        } else {
            rest = after;
            break;
        }
    }
    out.push_str(rest);
    out
}

fn extract_normalized_comments(src: &str, trivia: &TriviaMap) -> Vec<(TriviaKind, String)> {
    trivia
        .items()
        .iter()
        .map(|t| {
            let raw = &src[(t.span.start as usize)..(t.span.end as usize)];
            let norm = match t.kind {
                TriviaKind::LineComment => raw.trim_end().to_string(),
                TriviaKind::BlockComment => raw
                    .replace("\r\n", "\n")
                    .replace('\r', "\n")
                    .split('\n')
                    .map(str::trim)
                    .collect::<Vec<_>>()
                    .join("\n"),
            };
            (t.kind, norm)
        })
        .collect()
}

// ============================================================================
// 3. Live In-Memory LSP Parity Verification (`p-lsp`)
// ============================================================================

/// Spins up in-memory `p_lsp::run_stdio_server` with framed JSON-RPC `initialize` +
/// `textDocument/didOpen`, collects `textDocument/publishDiagnostics`, and asserts exact
/// `(1-based line, severity, code)` parity with `p compile` (collecting) + `p-lint`.
pub fn verify_lsp_parity(
    name: &str,
    src: &str,
    ignore_foreign_files: bool,
) -> Result<Vec<LspDiagnostic>, String> {
    let safe_file = sanitize_filename_for_uri(name);
    let uri = format!("file:///virtual/p4_harness_lsp/{safe_file}");

    let messages = [
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "rootUri": "file:///virtual/p4_harness_lsp",
                "capabilities": {}
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "method": "initialized",
            "params": {}
        }),
        json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": uri,
                    "languageId": "p",
                    "version": 1,
                    "text": src
                }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "shutdown",
            "params": null
        }),
        json!({
            "jsonrpc": "2.0",
            "method": "exit",
            "params": null
        }),
    ];

    let mut input = Vec::new();
    for msg in &messages {
        let body = serde_json::to_vec(msg).map_err(|e| format!("LSP JSON encode: {e}"))?;
        let header = format!("Content-Length: {}\r\n\r\n", body.len());
        input.extend_from_slice(header.as_bytes());
        input.extend_from_slice(&body);
    }

    let mut output = Vec::new();
    run_stdio_server(Cursor::new(input), &mut output)
        .map_err(|e| format!("p_lsp::run_stdio_server failed for '{name}': {e}"))?;

    let mut reader = Cursor::new(output);
    let mut published: Option<Vec<LspDiagnostic>> = None;
    while let Some(msg) = read_message(&mut reader)
        .map_err(|e| format!("failed reading LSP output message for '{name}': {e}"))?
    {
        if msg.get("method") == Some(&json!("textDocument/publishDiagnostics"))
            && msg.pointer("/params/uri") == Some(&json!(uri))
        {
            let raw_diags = msg
                .pointer("/params/diagnostics")
                .cloned()
                .unwrap_or(Value::Array(Vec::new()));
            let diags: Vec<LspDiagnostic> = serde_json::from_value(raw_diags)
                .map_err(|e| format!("failed decoding LSP diagnostics for '{name}': {e}"))?;
            published = Some(diags);
        }
    }

    let lsp_diags = published.ok_or_else(|| {
        format!("verify-lsp failed for '{name}': missing textDocument/publishDiagnostics for {uri}")
    })?;

    // Compute ground-truth `p compile` (collecting) + `p-lint` full diagnostic signatures:
    // (start_line, start_utf16_col, end_line, end_utf16_col, Some(severity), code, first_line_msg, related_count).
    let compiled = compile_in_mem(name, src, false, ignore_foreign_files);
    let lints = compiled
        .core_ir
        .as_ref()
        .map(p_lint::lint_program)
        .unwrap_or_default();

    type LspParitySig = (
        u32,
        u32,
        u32,
        u32,
        Option<u32>,
        Option<String>,
        String,
        usize,
    );

    let mut expected_sigs: Vec<LspParitySig> = compiled
        .diagnostics
        .iter()
        .chain(lints.iter())
        .map(|d| {
            let (sl, sc, el, ec) = d
                .primary_span()
                .and_then(|sp| span_to_range(&compiled.source_map, sp))
                .map_or((0, 0, 0, 0), |r| {
                    (r.start.line, r.start.character, r.end.line, r.end.character)
                });
            let sev = Some(match d.severity {
                Severity::Error => diagnostic_severity::ERROR,
                Severity::Warning => diagnostic_severity::WARNING,
                Severity::Note => diagnostic_severity::INFORMATION,
            });
            let first_line = d.message.lines().next().unwrap_or("").to_string();
            let related_count = d
                .labels
                .iter()
                .filter(|l| {
                    !l.span.is_dummy()
                        && (l.style == LabelStyle::Secondary || l.message.is_some())
                        && l.message.is_some()
                        && span_to_range(&compiled.source_map, l.span).is_some()
                })
                .count();
            (
                sl,
                sc,
                el,
                ec,
                sev,
                d.code.map(str::to_string),
                first_line,
                related_count,
            )
        })
        .collect();
    expected_sigs.sort();

    let mut lsp_sigs: Vec<LspParitySig> = lsp_diags
        .iter()
        .map(|d| {
            let first_line = d.message.lines().next().unwrap_or("").to_string();
            let related_count = d.related_information.as_ref().map_or(0, Vec::len);
            (
                d.range.start.line,
                d.range.start.character,
                d.range.end.line,
                d.range.end.character,
                d.severity,
                d.code.clone(),
                first_line,
                related_count,
            )
        })
        .collect();
    lsp_sigs.sort();

    if expected_sigs != lsp_sigs {
        return Err(format!(
            "verify-lsp PARITY MISMATCH for '{name}':\n--- p compile + p-lint ---\n{expected_sigs:#?}\n--- p-lsp publishDiagnostics ---\n{lsp_sigs:#?}"
        ));
    }

    Ok(lsp_diags)
}

// ============================================================================
// 4. Runtime `check` & `conformance` Execution + Cross-Engine Equivalence
// ============================================================================

fn run_check_or_conformance_mode(
    name: &str,
    src: &str,
    dirs: &TestDirectives,
    report: &mut TestRunReport,
) -> Result<(), String> {
    let compiled = compile_in_mem(name, src, dirs.strict_errors, dirs.ignore_foreign_files);
    if !compiled.ok || compiled.core_ir.is_none() {
        let errs: Vec<ActualDiag> = compiled
            .diagnostics
            .iter()
            .map(|d| ActualDiag::from_diag(d, &compiled.source_map))
            .collect();
        return Err(format!(
            "{} test '{name}' failed to compile:\n{}",
            dirs.mode.as_str(),
            format_actual_diags(&errs)
        ));
    }

    if dirs.verify_lsp {
        let _ = verify_lsp_parity(name, src, dirs.ignore_foreign_files)?;
        report.lsp_verified = true;
    }

    let core = compiled.core_ir.as_ref().expect("core_ir checked");
    let code = compile_program(core)
        .map_err(|diags| format!("p-vm compile failed for '{name}': {diags:?}"))?;
    if code.plans.iter().all(|p| p.main.is_none()) {
        return Err(format!(
            "{} test '{name}' has no executable test plan or Main machine",
            dirs.mode.as_str()
        ));
    }

    let verdicts = if dirs.buffers.is_empty() {
        vec![(
            BufferKind::Queue,
            dirs.expect.unwrap_or(ExpectVerdict::Pass),
        )]
    } else {
        dirs.buffers.clone()
    };

    let default_engines = vec![EngineKind::BugFinding, EngineKind::Pex];
    let mut bug_lines = std::collections::BTreeSet::new();
    let mut note_line = |outcome: &CheckOutcome| {
        let span = outcome.report.bug.as_ref().and_then(|b| b.span.as_ref());
        bug_lines.extend(span.map(|s| s.line));
    };

    for plan_idx in 0..code.plans.len() {
        // Verify `hash_incremental == hash_full` and `decode(encode(s)) == s` codec round-trip.
        verify_vm_invariants(&code, plan_idx)?;
        if let Some(properties) = Properties::for_test(core, &code, plan_idx, dirs.invariants) {
            verify_vm_invariants_with(&code, plan_idx, Some(&properties))?;
        }
        report.vm_invariants_verified = true;

        let mut ran_rust_emit = false;
        let mut ran_observe = false;

        for &(buffer, expected_verdict) in &verdicts {
            let engines: Vec<EngineKind> = if dirs.engines.is_empty() {
                default_engines.clone()
            } else {
                dirs.engines.clone()
            };

            let mut explicit_verdicts: Vec<(EngineKind, bool, Option<BugCategory>)> = Vec::new();
            let mut winning_bf_seed: Option<(Strategy, u64)> = None;

            for engine in engines {
                match engine {
                    EngineKind::RustEmit => {
                        if buffer == BufferKind::Queue && !ran_rust_emit {
                            run_conformance_rust_emit(name, src, core, &code, plan_idx)?;
                            report.engines_run.push("rust-emit".to_string());
                            ran_rust_emit = true;
                        }
                    }
                    EngineKind::Observe => {
                        if buffer == BufferKind::Queue && !ran_observe {
                            run_conformance_observe(name, src, core, &code, plan_idx)?;
                            report.engines_run.push("observe".to_string());
                            ran_observe = true;
                        }
                    }
                    EngineKind::BugFinding => {
                        let bf_cfg = CheckConfig {
                            schedules: dirs.schedules.max(20),
                            max_steps: dirs.max_steps,
                            seed: 0x5034_5445_5354,
                            workers: 1,
                            default_buffer: buffer,
                            run_lints: false,
                            shrink_bug_trace: dirs.verify_shrink,
                            invariants: dirs.invariants,
                            ..CheckConfig::default()
                        };
                        let outcome = BugFindingEngine::check_with_context(
                            Arc::clone(&code),
                            plan_idx,
                            Arc::new(ForeignRegistry::new()),
                            Some(core),
                            Some(&compiled.source_map),
                            &bf_cfg,
                            None,
                        );
                        note_line(&outcome);
                        verify_outcome_matches(
                            name,
                            "bugfinding",
                            buffer,
                            expected_verdict,
                            dirs,
                            &outcome,
                        )?;
                        if let (Some(seed), Some(found_by)) =
                            (outcome.winning_seed, &outcome.report.replay)
                        {
                            winning_bf_seed = Some((Strategy::parse(found_by)?, seed));
                        }
                        report.engines_run.push("bugfinding".to_string());
                    }
                    eng if eng.is_explicit() => {
                        let limits = ExplicitConfig {
                            max_states: dirs.max_states,
                            max_depth: dirs.max_depth.unwrap_or(dirs.max_steps.min(1000)),
                            max_queue_size: dirs.max_queue_size,
                            default_buffer: buffer,
                            check_liveness: dirs.liveness,
                            shrink_bug_trace: dirs.verify_shrink,
                            invariants: dirs.invariants,
                            ..ExplicitConfig::default()
                        };
                        let exp_out = run_explicit_engine_with(
                            core,
                            Arc::clone(&code),
                            plan_idx,
                            eng,
                            limits,
                            Some(&compiled.source_map),
                        );
                        note_line(&exp_out.check);
                        let eng_label = format!("{}({:?})", eng.as_str(), buffer);
                        verify_outcome_matches(
                            name,
                            &eng_label,
                            buffer,
                            expected_verdict,
                            dirs,
                            &exp_out.check,
                        )?;
                        let cat = exp_out.check.report.bug.as_ref().map(|b| b.category);
                        explicit_verdicts.push((eng, exp_out.check.report.ok, cat));
                        report.engines_run.push(eng_label);
                    }
                    _ => {}
                }
            }

            // Assert 100% verdict equivalence across all explicit `PEx` configurations!
            if explicit_verdicts.len() >= 2 {
                let (base_eng, base_ok, base_cat) = explicit_verdicts[0];
                for &(other_eng, other_ok, other_cat) in &explicit_verdicts[1..] {
                    if base_ok != other_ok || base_cat != other_cat {
                        return Err(format!(
                            "EXPLICIT PEx VERDICT DIVERGENCE in '{name}' (plan {}, {buffer:?}):\n  {} -> ok={base_ok}, bug={base_cat:?}\n  {} -> ok={other_ok}, bug={other_cat:?}",
                            code.plans[plan_idx].name,
                            base_eng.as_str(),
                            other_eng.as_str()
                        ));
                    }
                }
            }

            // Replay & shrink verification for buggy tests.
            if let ExpectVerdict::Bug(expected_bug) | ExpectVerdict::Expected(expected_bug) =
                expected_verdict
                && (dirs.verify_replay || dirs.verify_shrink)
            {
                verify_bug_replay_and_shrink(
                    name,
                    core,
                    &code,
                    plan_idx,
                    expected_bug,
                    dirs,
                    buffer,
                    winning_bf_seed.as_ref(),
                    report,
                )?;
            }
        }
    }

    let missed = lines_with_bugs(dirs).find(|line| !bug_lines.contains(line));
    match missed {
        Some(line) => Err(format!(
            "'{name}' expected a bug in line {line}, but every test finds one elsewhere"
        )),
        None => Ok(()),
    }
}

/// The lines that are marked with `//~ BUG`.
fn lines_with_bugs(dirs: &TestDirectives) -> impl Iterator<Item = u32> + '_ {
    (dirs.diag_expectations.iter())
        .filter(|e| e.kind == DiagExpectKind::Bug)
        .map(|e| e.line)
}

/// Runs a single explicit `PEx` engine variant (`Pex`, `PexDpor`, `PexAmple`, `PexSymmetry`, `PexScalarset`,
/// `PexBfs`, `PexIddfs`, `PexExact`) under `buffer`.
pub fn run_explicit_engine(
    core: &CoreProgram,
    code: Arc<Code>,
    plan_idx: usize,
    engine: EngineKind,
    buffer: BufferKind,
    max_depth: usize,
    shrink: bool,
) -> ExplicitOutcome {
    let limits = ExplicitConfig {
        max_states: 100_000,
        max_depth,
        default_buffer: buffer,
        shrink_bug_trace: shrink,
        ..ExplicitConfig::default()
    };
    run_explicit_engine_with(core, code, plan_idx, engine, limits, None)
}

/// Runs a single explicit `PEx` engine variant. `limits` gives the bounds and the default buffer; its
/// `check_liveness` can only turn the cycle check off.
pub fn run_explicit_engine_with(
    core: &CoreProgram,
    code: Arc<Code>,
    plan_idx: usize,
    engine: EngineKind,
    limits: ExplicitConfig,
    sm: Option<&SourceMap>,
) -> ExplicitOutcome {
    let dpor_works = dpor_obstacle(&code, plan_idx, limits.default_buffer).is_none();
    let has_hot_spec = code.machines.iter().any(|m| {
        m.kind == MachineKind::Spec && m.states.iter().any(|s| s.temperature == Temperature::Hot)
    });
    let check_liveness = limits.check_liveness
        && has_hot_spec
        && matches!(
            engine,
            EngineKind::Pex
                | EngineKind::PexDpor
                | EngineKind::PexAmple
                | EngineKind::PexSymmetry
                | EngineKind::PexExact
        );

    let mut cfg = ExplicitConfig {
        mode: ExplicitMode::Dfs,
        state_key_mode: StateKeyMode::Hash128,
        check_liveness,
        ..limits
    };

    let reg = Arc::new(ForeignRegistry::new());
    match engine {
        EngineKind::Pex => ExplicitEngine::run_with_context(core, code, plan_idx, reg, sm, &cfg),
        EngineKind::PexBfs => {
            cfg.mode = ExplicitMode::Bfs;
            cfg.check_liveness = false;
            ExplicitEngine::run_with_context(core, code, plan_idx, reg, sm, &cfg)
        }
        EngineKind::PexIddfs => {
            cfg.mode = ExplicitMode::Iddfs;
            cfg.check_liveness = false;
            ExplicitEngine::run_with_context(core, code, plan_idx, reg, sm, &cfg)
        }
        EngineKind::PexExact => {
            cfg.state_key_mode = StateKeyMode::ExactBytes;
            ExplicitEngine::run_with_context(core, code, plan_idx, reg, sm, &cfg)
        }
        EngineKind::PexScalarset => {
            cfg.enable_scalarset = true;
            cfg.check_liveness = false;
            ExplicitEngine::run_with_context(core, code, plan_idx, reg, sm, &cfg)
        }
        EngineKind::PexDpor | EngineKind::PexAmple => {
            cfg.enable_dpor = true;
            if Properties::for_test(core, &code, plan_idx, cfg.invariants).is_some() {
                // The engine has to notice by itself that it cannot use the reduction.
                cfg.check_liveness &= engine == EngineKind::PexAmple;
                ExplicitEngine::run_with_context(core, code, plan_idx, reg, sm, &cfg)
            } else if !dpor_works {
                ExplicitEngine::run_with_context(core, code, plan_idx, reg, sm, &cfg)
            } else if !cfg.check_liveness && engine == EngineKind::PexDpor {
                run_source_set_dpor_with_context(core, code, plan_idx, reg, sm, &cfg)
            } else {
                let mut red = ActorDporReduction::for_plan(Arc::clone(&code), plan_idx)
                    .with_queue_bound(cfg.max_queue_size.is_some());
                ExplicitEngine::run_with_reduction_and_context(
                    core, code, plan_idx, reg, sm, &cfg, &mut red,
                )
            }
        }
        EngineKind::PexSymmetry => {
            cfg.enable_symmetry = true;
            let mut red = ChooseSymmetryReduction::for_plan(Arc::clone(&code), plan_idx);
            ExplicitEngine::run_with_reduction_and_context(
                core, code, plan_idx, reg, sm, &cfg, &mut red,
            )
        }
        other => panic!("run_explicit_engine called with non-explicit engine {other:?}"),
    }
}

fn verify_outcome_matches(
    name: &str,
    engine_label: &str,
    buffer: BufferKind,
    expected: ExpectVerdict,
    dirs: &TestDirectives,
    outcome: &CheckOutcome,
) -> Result<(), String> {
    let report = &outcome.report;
    if let Some(note) = &dirs.expect_note {
        let notes = report.notes();
        if !notes.iter().any(|n| contains_ci(n, note)) {
            return Err(format!(
                "'{name}' [{engine_label}, {buffer:?}] expected a note containing '{note}', got {notes:#?}"
            ));
        }
    }
    for wanted in &dirs.expect_properties {
        let lines: Vec<String> = report.properties.iter().map(|p| p.describe()).collect();
        if !lines.iter().any(|line| line.contains(wanted)) {
            return Err(format!(
                "'{name}' [{engine_label}, {buffer:?}] expected a property line containing '{wanted}', got {lines:#?}"
            ));
        }
    }
    match expected {
        ExpectVerdict::Incomplete(_)
        | ExpectVerdict::Discarded
        | ExpectVerdict::InvariantsNotChecked
        | ExpectVerdict::ExpectedNotFound
        | ExpectVerdict::NotReached => {
            let as_expected = match expected {
                ExpectVerdict::Incomplete(limit) => {
                    report.verdict == Verdict::Incomplete
                        && report.limits.iter().any(|hit| hit.limit == limit)
                }
                ExpectVerdict::InvariantsNotChecked => {
                    report.verdict == Verdict::InvariantsNotChecked
                }
                ExpectVerdict::NotReached => report.verdict == Verdict::NotReached,
                ExpectVerdict::ExpectedNotFound => report.verdict == Verdict::ExpectedBugNotFound,
                _ => report.verdict == Verdict::AllRunsDiscarded,
            };
            if !as_expected || report.ok {
                return Err(format!(
                    "'{name}' [{engine_label}, {buffer:?}] expected {expected:?}, got {:?} (limits {:?}, bug {:#?})",
                    report.verdict, report.limits, report.bug
                ));
            }
            Ok(())
        }
        ExpectVerdict::Pass => {
            if !report.ok && report.bug.is_none() {
                return Err(format!(
                    "'{name}' [{engine_label}, {buffer:?}] expected PASS, got {:?}: {:?}",
                    report.verdict,
                    report.notes()
                ));
            }
            if !outcome.report.ok || outcome.report.bug.is_some() {
                return Err(format!(
                    "'{name}' [{engine_label}, {buffer:?}] expected PASS, but found bug: {:#?}",
                    outcome.report.bug
                ));
            }
            Ok(())
        }
        ExpectVerdict::Bug(exp_bug) | ExpectVerdict::Expected(exp_bug) => {
            let Some(ref bug) = outcome.report.bug else {
                return Err(format!(
                    "'{name}' [{engine_label}, {buffer:?}] expected {exp_bug:?}, but PASSED (ok={})",
                    outcome.report.ok
                ));
            };
            let is_fine = matches!(expected, ExpectVerdict::Expected(_));
            if outcome.report.ok != is_fine {
                return Err(format!(
                    "'{name}' [{engine_label}] reported bug {bug:?} with ok={}",
                    outcome.report.ok
                ));
            }
            if !exp_bug.matches(bug.category) {
                return Err(format!(
                    "'{name}' [{engine_label}, {buffer:?}] expected bug {exp_bug:?}, got {:?} ('{}')",
                    bug.category, bug.message
                ));
            }
            if let Some(ref exp_mach) = dirs.expect_machine {
                let matched = bug.failing_machine.as_deref().is_some_and(|actual| {
                    actual == exp_mach.as_str()
                        || actual.split('(').next() == Some(exp_mach.as_str())
                });
                if !matched {
                    return Err(format!(
                        "'{name}' [{engine_label}] expected failing_machine='{exp_mach}', got {:?}",
                        bug.failing_machine
                    ));
                }
            }
            if let Some(ref exp_state) = dirs.expect_state
                && bug.state.as_deref() != Some(exp_state.as_str())
            {
                return Err(format!(
                    "'{name}' [{engine_label}] expected state='{exp_state}', got {:?}",
                    bug.state
                ));
            }
            if let Some(ref exp_msg) = dirs.expect_message
                && !contains_ci(&bug.message, exp_msg)
            {
                return Err(format!(
                    "'{name}' [{engine_label}] expected message containing '{exp_msg}', got '{}'",
                    bug.message
                ));
            }
            let lines: Vec<u32> = lines_with_bugs(dirs).collect();
            let line = bug.span.as_ref().map(|s| s.line);
            if !lines.is_empty() && !line.is_some_and(|l| lines.contains(&l)) {
                return Err(format!(
                    "'{name}' [{engine_label}] expected the bug in line {lines:?}, got {line:?}"
                ));
            }
            if dirs.verify_shrink && bug.shrunk_steps > bug.original_steps {
                return Err(format!(
                    "'{name}' [{engine_label}] shrunk_steps ({}) > original_steps ({})",
                    bug.shrunk_steps, bug.original_steps
                ));
            }
            Ok(())
        }
    }
}

// ============================================================================
// 5. VM Hash (`incremental == full`) & Codec (`decode(encode(s)) == s`) Oracle
// ============================================================================

/// Walks multiple deterministic paths through `Runtime` and asserts after every step:
/// - `incremental_state_hash(&mut rt) == hash_full(&rt)`
/// - `decode_canonical(encode_canonical(&rt))` round-trips byte-identically, preserves both
///   incremental and full hashes, and preserves `enabled_actions()`.
pub fn verify_vm_invariants(code: &Arc<Code>, plan_idx: usize) -> Result<(), String> {
    verify_vm_invariants_with(code, plan_idx, None)
}

/// The same with what `properties` remember about the past as part of the state. The properties
/// themselves are not evaluated.
pub fn verify_vm_invariants_with(
    code: &Arc<Code>,
    plan_idx: usize,
    properties: Option<&Properties>,
) -> Result<(), String> {
    let config = RuntimeConfig {
        properties: properties.map(|p| PropertyWatch::new(Arc::new(p.only(|_| false)))),
        ..RuntimeConfig::default()
    };
    let reg = Arc::new(ForeignRegistry::new());
    for walk in 0u64..3 {
        let mut rt = match Runtime::new_with_config(
            Arc::clone(code),
            plan_idx,
            Arc::clone(&reg),
            config.clone(),
        ) {
            Ok(rt) => rt,
            Err(_) => return Ok(()),
        };
        let mut rng_state = 0x9e37_79b9_7f4a_7c15_u64.wrapping_mul(walk + 1);
        for step_idx in 0..32usize {
            check_single_state_invariants(code, &reg, &mut rt, walk, step_idx)?;
            let enabled = rt.enabled_actions();
            if enabled.is_empty() {
                break;
            }
            rng_state = splitmix64_next(&mut rng_state);
            let act = enabled[(rng_state as usize) % enabled.len()];
            if rt.step(act).is_err() {
                break;
            }
        }
    }
    Ok(())
}

fn check_single_state_invariants(
    code: &Arc<Code>,
    reg: &Arc<ForeignRegistry>,
    rt: &mut Runtime,
    walk: u64,
    step_idx: usize,
) -> Result<(), String> {
    let h_inc = incremental_state_hash(rt);
    let h_full = hash_full(rt);
    if h_inc != h_full {
        return Err(format!(
            "VM HASH MISMATCH (walk={walk}, step={step_idx}): incremental={h_inc:#034x} != full={h_full:#034x}"
        ));
    }

    let encoded = encode_canonical(rt);
    let mut decoded = decode_canonical(Arc::clone(code), Arc::clone(reg), &encoded)
        .map_err(|e| format!("VM CODEC DECODE FAILED (walk={walk}, step={step_idx}): {e}"))?
        .with_properties(rt.config().properties.clone());
    let re_encoded = encode_canonical(&decoded);
    if encoded != re_encoded {
        return Err(format!(
            "VM CODEC ROUND-TRIP BYTE MISMATCH (walk={walk}, step={step_idx}): len {} vs {}",
            encoded.len(),
            re_encoded.len()
        ));
    }
    let dec_inc = incremental_state_hash(&mut decoded);
    let dec_full = hash_full(&decoded);
    if dec_inc != h_full || dec_full != h_full {
        return Err(format!(
            "VM CODEC HASH MISMATCH (walk={walk}, step={step_idx}): orig={h_full:#034x}, dec_inc={dec_inc:#034x}, dec_full={dec_full:#034x}"
        ));
    }
    if decoded.enabled_actions() != rt.enabled_actions() {
        return Err(format!(
            "VM CODEC ENABLED-ACTIONS MISMATCH (walk={walk}, step={step_idx}): orig={:?} vs dec={:?}",
            rt.enabled_actions(),
            decoded.enabled_actions()
        ));
    }
    Ok(())
}

fn splitmix64_next(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

// ============================================================================
// 6. Replay & Shrink Verification
// ============================================================================

struct CapturedBugTrace {
    actions: Vec<StepAction>,
    vm_error: Option<VmError>,
}

#[allow(clippy::too_many_arguments)]
fn verify_bug_replay_and_shrink(
    name: &str,
    core: &CoreProgram,
    code: &Arc<Code>,
    plan_idx: usize,
    expected_bug: ExpectedBug,
    dirs: &TestDirectives,
    buffer: BufferKind,
    winning_bf_seed: Option<&(Strategy, u64)>,
    report: &mut TestRunReport,
) -> Result<(), String> {
    let runtime_config = RuntimeConfig {
        default_buffer: buffer,
        properties: Properties::for_test(core, code, plan_idx, dirs.invariants)
            .map(|p| PropertyWatch::new(Arc::new(p))),
        ..RuntimeConfig::default()
    };
    let reg = Arc::new(ForeignRegistry::new());
    let liveness_threshold = if dirs.max_steps >= 100 {
        (dirs.max_steps / 2).min(1000)
    } else {
        dirs.max_steps.max(1)
    };
    let target_cat = expected_bug.canonical_category();

    let captured = capture_failing_actions(
        code,
        plan_idx,
        &reg,
        target_cat,
        dirs.max_steps,
        liveness_threshold,
        &runtime_config,
        winning_bf_seed,
    )
    .ok_or_else(|| {
        format!(
            "verify-replay/shrink failed for '{name}': unable to capture raw failing StepAction trace for {target_cat:?}"
        )
    })?;

    if dirs.verify_replay {
        let (_trace, _cov, replay_res) = ReplayDriver::replay_with_config(
            Arc::clone(code),
            plan_idx,
            Arc::clone(&reg),
            runtime_config.clone(),
            &captured.actions,
        );
        match (&captured.vm_error, replay_res) {
            (Some(orig_err), Err(rep_err)) => {
                if &rep_err != orig_err {
                    return Err(format!(
                        "verify-replay VmError mismatch for '{name}': orig={orig_err:?}, replay={rep_err:?}"
                    ));
                }
            }
            (Some(orig_err), Ok(())) => {
                return Err(format!(
                    "verify-replay failed for '{name}': expected {orig_err:?}, but replay returned Ok(())"
                ));
            }
            (None, Err(rep_err)) => {
                return Err(format!(
                    "verify-replay unexpected error for '{name}' ({target_cat:?}): {rep_err:?}"
                ));
            }
            (None, Ok(())) => {
                // Deadlock or LivenessViolation — verify end state matches.
                let mut rt = Runtime::new_with_config(
                    Arc::clone(code),
                    plan_idx,
                    Arc::clone(&reg),
                    runtime_config.clone(),
                )
                .map_err(|e| format!("verify-replay init failed: {e:?}"))?;
                let mut liveness = LivenessTracker::new(&rt);
                let mut hot_for_too_long = false;
                for &act in &captured.actions {
                    let meta = rt
                        .step(act)
                        .map_err(|e| format!("verify-replay step failed: {e:?}"))?;
                    hot_for_too_long |= liveness
                        .observe(&rt, &meta)
                        .is_some_and(|(_, n)| n > liveness_threshold);
                }
                match target_cat {
                    BugCategory::Deadlock if !rt.is_deadlocked() => {
                        return Err(format!(
                            "verify-replay failed for '{name}': end state is not deadlocked"
                        ));
                    }
                    BugCategory::LivenessViolation
                        if !(rt.has_hot_monitor() || hot_for_too_long) =>
                    {
                        return Err(format!(
                            "verify-replay failed for '{name}': end state did not exhibit liveness violation"
                        ));
                    }
                    _ => {}
                }
            }
        }
        report.replay_verified = true;
    }

    if dirs.verify_shrink {
        let shrunk = shrink_bug_trace(
            Arc::clone(code),
            plan_idx,
            Arc::clone(&reg),
            runtime_config.clone(),
            liveness_threshold,
            &captured.actions,
            target_cat,
            DEFAULT_MAX_SHRINK_REPLAYS,
        );
        if shrunk.actions.len() > captured.actions.len() {
            return Err(format!(
                "verify-shrink grew trace length for '{name}': {} > {}",
                shrunk.actions.len(),
                captured.actions.len()
            ));
        }

        // Verify shrunk actions are 100% feasible and reproduce the exact same BugCategory!
        let mut rt = match Runtime::new_with_config(
            Arc::clone(code),
            plan_idx,
            Arc::clone(&reg),
            runtime_config.clone(),
        ) {
            Ok(rt) => rt,
            Err(err) => {
                if classify_vm_error(&err).bug() != Some(target_cat) {
                    return Err(format!(
                        "verify-shrink init error mismatch for '{name}': got {err:?}, expected {target_cat:?}"
                    ));
                }
                report.shrink_verified = true;
                return Ok(());
            }
        };

        let mut reproduced = false;
        let mut liveness = LivenessTracker::new(&rt);
        for (i, &act) in shrunk.actions.iter().enumerate() {
            let enabled = rt.enabled_actions();
            if !enabled.contains(&act) {
                return Err(format!(
                    "verify-shrink infeasible action at step {i} for '{name}': {act:?} not in {enabled:?}"
                ));
            }
            match rt.step(act) {
                Ok(meta) => {
                    let hot_for = liveness.observe(&rt, &meta).map_or(0, |(_, n)| n);
                    if target_cat == BugCategory::LivenessViolation && hot_for > liveness_threshold
                    {
                        reproduced = true;
                        break;
                    }
                }
                Err(err) => {
                    if classify_vm_error(&err).bug() != Some(target_cat) {
                        return Err(format!(
                            "verify-shrink wrong bug category for '{name}': got {err:?}, expected {target_cat:?}"
                        ));
                    }
                    if !(captured.vm_error.as_ref()).is_some_and(|e| is_same_bug(e, &err)) {
                        return Err(format!(
                            "verify-shrink replaced the bug for '{name}': got {err:?}, expected {:?}",
                            captured.vm_error
                        ));
                    }
                    reproduced = true;
                    break;
                }
            }
        }
        if !reproduced && rt.may_end(&rt.enabled_actions()) && is_bug_at_end(&rt, target_cat) {
            reproduced = true;
        }
        if !reproduced {
            return Err(format!(
                "verify-shrink failed for '{name}': shrunk trace ({} steps) did not reproduce {target_cat:?}",
                shrunk.actions.len()
            ));
        }
        report.shrink_verified = true;
    }

    Ok(())
}

/// Whether a run that ends in `rt` has a bug of the kind `category`.
fn is_bug_at_end(rt: &Runtime, category: BugCategory) -> bool {
    match category {
        BugCategory::Deadlock => rt.is_deadlocked(),
        BugCategory::LivenessViolation => rt.has_hot_monitor(),
        _ => false,
    }
}

/// A shorter run may break the same invariant with other values.
fn is_same_bug(a: &VmError, b: &VmError) -> bool {
    match (a, b) {
        (VmError::PropertyViolated(a), VmError::PropertyViolated(b)) => {
            (a.kind, &a.name) == (b.kind, &b.name)
        }
        _ => a == b,
    }
}

#[allow(clippy::too_many_arguments)]
fn capture_failing_actions(
    code: &Arc<Code>,
    plan_idx: usize,
    reg: &Arc<ForeignRegistry>,
    target_cat: BugCategory,
    max_steps: usize,
    liveness_threshold: usize,
    runtime_config: &RuntimeConfig,
    winning_bf_seed: Option<&(Strategy, u64)>,
) -> Option<CapturedBugTrace> {
    // 1. Try the exact winning BugFinding seed first if available.
    if let Some((strategy, seed)) = winning_bf_seed
        && let Some(cap) = run_scheduled_capture(
            code,
            plan_idx,
            reg,
            strategy.clone(),
            *seed,
            target_cat,
            max_steps,
            liveness_threshold,
            runtime_config,
        )
    {
        return Some(cap);
    }

    // 2. Try seeded random schedules to quickly locate a failing trace.
    for i in 0u64..40 {
        let seed = 0x5034_5245_504c_4159_u64.wrapping_add(i.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        if let Some(cap) = run_scheduled_capture(
            code,
            plan_idx,
            reg,
            Strategy::Random,
            seed,
            target_cat,
            max_steps,
            liveness_threshold,
            runtime_config,
        ) {
            return Some(cap);
        }
    }

    // 3. Bounded BFS fallback for rare corner-case safety/deadlock bugs.
    bfs_capture_actions(code, plan_idx, reg, target_cat, 4_000, runtime_config)
}

#[allow(clippy::too_many_arguments)]
fn run_scheduled_capture(
    code: &Arc<Code>,
    plan_idx: usize,
    reg: &Arc<ForeignRegistry>,
    strategy: Strategy,
    seed: u64,
    target_cat: BugCategory,
    max_steps: usize,
    liveness_threshold: usize,
    runtime_config: &RuntimeConfig,
) -> Option<CapturedBugTrace> {
    let mut rt = match Runtime::new_with_config(
        Arc::clone(code),
        plan_idx,
        Arc::clone(reg),
        runtime_config.clone(),
    ) {
        Ok(rt) => rt,
        Err(err) => {
            if classify_vm_error(&err).bug() == Some(target_cat) {
                return Some(CapturedBugTrace {
                    actions: Vec::new(),
                    vm_error: Some(err),
                });
            }
            return None;
        }
    };

    let mut sched = Scheduler::new(&strategy, seed, max_steps);
    let mut actions = Vec::new();
    let mut liveness = LivenessTracker::new(&rt);

    for step in 0..max_steps {
        let enabled = rt.enabled_actions();
        if rt.may_end(&enabled) && is_bug_at_end(&rt, target_cat) {
            return Some(CapturedBugTrace {
                actions,
                vm_error: None,
            });
        }
        if enabled.is_empty() {
            return None;
        }
        let act = sched.pick_action(step, &enabled);
        actions.push(act);
        match rt.step(act) {
            Ok(meta) => {
                sched.on_step(&enabled, &meta, rt.is_mid_handler(meta.actor));
                let hot_for = liveness.observe(&rt, &meta).map_or(0, |(_, n)| n);
                if target_cat == BugCategory::LivenessViolation && hot_for > liveness_threshold {
                    return Some(CapturedBugTrace {
                        actions,
                        vm_error: None,
                    });
                }
            }
            Err(err) => {
                if classify_vm_error(&err).bug() == Some(target_cat) {
                    return Some(CapturedBugTrace {
                        actions,
                        vm_error: Some(err),
                    });
                }
                return None;
            }
        }
    }
    None
}

fn bfs_capture_actions(
    code: &Arc<Code>,
    plan_idx: usize,
    reg: &Arc<ForeignRegistry>,
    target_cat: BugCategory,
    max_states: usize,
    runtime_config: &RuntimeConfig,
) -> Option<CapturedBugTrace> {
    let mut root = Runtime::new_with_config(
        Arc::clone(code),
        plan_idx,
        Arc::clone(reg),
        runtime_config.clone(),
    )
    .ok()?;
    let mut visited = std::collections::HashSet::new();
    visited.insert(root.state_hash_u128());
    let mut q: VecDeque<(Box<[u8]>, Vec<StepAction>)> = VecDeque::new();
    q.push_back((encode_canonical(&root), Vec::new()));

    while let Some((bytes, path)) = q.pop_front() {
        let decode = || {
            let rt = decode_canonical(Arc::clone(code), Arc::clone(reg), &bytes).ok()?;
            Some(rt.with_properties(runtime_config.properties.clone()))
        };
        let rt = decode()?;
        let enabled = rt.enabled_actions();
        if rt.may_end(&enabled) && is_bug_at_end(&rt, target_cat) {
            return Some(CapturedBugTrace {
                actions: path,
                vm_error: None,
            });
        }
        for act in enabled {
            let mut next = decode()?;
            let mut next_path = path.clone();
            next_path.push(act);
            match next.step(act) {
                Ok(_) => {
                    let h = next.state_hash_u128();
                    if visited.insert(h) && visited.len() <= max_states {
                        q.push_back((encode_canonical(&next), next_path));
                    }
                }
                Err(err) => {
                    if classify_vm_error(&err).bug() == Some(target_cat) {
                        return Some(CapturedBugTrace {
                            actions: next_path,
                            vm_error: Some(err),
                        });
                    }
                }
            }
        }
    }
    None
}

// ============================================================================
// 7. Conformance `rust-emit` (Oracle A) and `observe` (Oracle B) Drivers
// ============================================================================

fn run_conformance_rust_emit(
    name: &str,
    src: &str,
    core: &CoreProgram,
    code: &Arc<Code>,
    plan_idx: usize,
) -> Result<(), String> {
    let tag = sanitize_crate_name(name);
    let extracted = extract_deterministic_trace_events(core, code, plan_idx)?;

    let mut verified_any = false;

    // 1. Verify any non-Main deterministic machine that received events in lockstep!
    if !extracted.machine_cases.is_empty() {
        verify_machine_lockstep_cases(&tag, src, &extracted.machine_cases)?;
        verified_any = true;
    }

    // 2. Verify any spec/scenario monitor that observed announced events in 3-way lockstep!
    for (i, spec) in specs_with_args(core, code, plan_idx)?.iter().enumerate() {
        if !spec.args.is_empty() && !extracted.announced_events.is_empty() {
            verify_monitor_lockstep_with_args(
                &format!("{tag}_{}_{i}", spec.machine.name),
                src,
                spec.machine.name.as_str(),
                &spec.args,
                &extracted.announced_events,
            )?;
            verified_any = true;
        }
    }
    for mon in core.machines.iter().filter(|m| {
        matches!(m.kind, MachineKind::Spec | MachineKind::Scenario) && m.param_count == 0
    }) {
        if !extracted.announced_events.is_empty() {
            verify_monitor_lockstep(
                &format!("{tag}_{}", mon.name),
                src,
                mon.name.as_str(),
                &extracted.announced_events,
            )?;
            verified_any = true;
        }
    }

    // 3. Fail loudly if zero machines or monitors actually executed lockstep verification (FA6-15).
    if !verified_any {
        return Err(format!(
            "conformance rust-emit engine requested for '{name}', but execution produced 0 machine or monitor events to verify in lockstep"
        ));
    }

    Ok(())
}

fn run_conformance_observe(
    name: &str,
    src: &str,
    core: &CoreProgram,
    code: &Arc<Code>,
    plan_idx: usize,
) -> Result<(), String> {
    let tag = sanitize_crate_name(name);
    let extracted = extract_deterministic_trace_events(core, code, plan_idx)?;
    if extracted.announced_events.is_empty() {
        return Err(format!(
            "conformance observe engine requested for '{name}', but execution announced 0 events"
        ));
    }

    // Replicate the extracted announced stream across 4 distinct partition keys (`k0`..`k3`)
    // interleaved round-robin to thoroughly exercise multi-worker key-partitioned sharding.
    let mut records = Vec::with_capacity(extracted.announced_events.len() * 4);
    let mut seq = 0u64;
    for ev in &extracted.announced_events {
        for part_idx in 0..4usize {
            records.push(EventRecord {
                timestamp_ns: Some((seq + 1) * 1_000),
                seq: Some(seq),
                key: Some(format!("part-{part_idx}")),
                event: ev.event_name.clone(),
                payload: ev.payload.to_json_payload(0),
                source: Some("conformance".to_string()),
            });
            seq += 1;
        }
    }

    // A spec with parameters gets its arguments from the test.
    let test = (specs_with_args(core, code, plan_idx)?.iter())
        .any(|spec| !spec.args.is_empty())
        .then(|| code.plans[plan_idx].name.as_str());
    compare_observe(&tag, src, test, &[], &records)?;
    Ok(())
}

/// A spec that a test checks, with the values of its parameters.
pub(crate) struct SpecWithArgs<'a> {
    pub machine: &'a p_ir::IrMachine,
    pub args: Vec<LockstepVal>,
}

/// The specs of a test, in the order in which they run.
pub(crate) fn specs_with_args<'a>(
    core: &'a CoreProgram,
    code: &Arc<Code>,
    plan_idx: usize,
) -> Result<Vec<SpecWithArgs<'a>>, String> {
    let registry = Arc::new(ForeignRegistry::new());
    let (args, strings) = Runtime::spec_arguments(Arc::clone(code), plan_idx, registry)
        .map_err(|e| format!("no arguments for the specs: {e:?}"))?;
    (code.plans[plan_idx].monitors.iter().zip(&args))
        .map(|(used, args)| {
            let machine = &core.machines[used.machine_id as usize];
            let args = match args {
                p_vm::value::Value::NamedTuple(args) => {
                    (args.1.iter().zip(param_types(core, machine)))
                        .map(|(value, ty)| {
                            let text = value.format_display(&strings, code);
                            parse_display_by_type(core, ty, &text, &mut PeerNames::default())
                        })
                        .collect::<Result<_, _>>()?
                }
                _ => Vec::new(),
            };
            Ok(SpecWithArgs { machine, args })
        })
        .collect()
}

struct ExtractedTraceEvents {
    /// One case for each machine instance other than `Main` that got a message from another one.
    machine_cases: Vec<LockstepCase>,
    announced_events: Vec<LockstepEvent>,
}

/// Turns the machine ids in a trace into the machine values of one lockstep case.
#[derive(Default)]
struct PeerNames {
    target: Option<u32>,
    peers: Vec<u32>,
}

impl PeerNames {
    fn name(&mut self, id: u32) -> LockstepVal {
        if self.target == Some(id) {
            return LockstepVal::MachineSelf;
        }
        let idx = self.peers.iter().position(|p| *p == id).unwrap_or_else(|| {
            self.peers.push(id);
            self.peers.len() - 1
        });
        LockstepVal::MachinePeer(idx)
    }
}

fn extract_deterministic_trace_events(
    core: &CoreProgram,
    code: &Arc<Code>,
    plan_idx: usize,
) -> Result<ExtractedTraceEvents, String> {
    let plan_name = code.plans[plan_idx].name.to_string();
    let mut rt = Runtime::new_with_observers(
        Arc::clone(code),
        plan_idx,
        Arc::new(ForeignRegistry::new()),
        RuntimeConfig::default(),
        Some(TraceRecorder::new(plan_name)),
        None,
    )
    .map_err(|e| format!("failed to init trace extraction runtime: {e:?}"))?;

    for _ in 0..512 {
        let enabled = rt.enabled_actions();
        if enabled.is_empty() {
            break;
        }
        if rt.step(enabled[0]).is_err() {
            break;
        }
    }

    let mut machines: BTreeMap<u32, (PeerNames, LockstepCase)> = BTreeMap::new();
    let mut announced_events: Vec<LockstepEvent> = Vec::new();
    let mut announced_names = PeerNames::default();

    if let Some(trace) = rt.trace() {
        for ev in trace.events() {
            match &ev.kind {
                TraceEventKind::CreateMachine {
                    machine_name,
                    machine_id,
                    payload,
                    ..
                } if machine_name != "Main" => {
                    let mut names = PeerNames {
                        target: Some(machine_id.0),
                        peers: Vec::new(),
                    };
                    let arg_ty = core
                        .machines
                        .iter()
                        .find(|m| m.name == machine_name.as_str())
                        .map_or(PType::Null, |m| m.payload.clone());
                    let arg = parse_display_by_type(core, &arg_ty, payload, &mut names)?;
                    let case = LockstepCase {
                        machine: machine_name.clone(),
                        arg,
                        events: Vec::new(),
                        // An action after every event, whatever the trace does.
                        picks: (0..512).collect(),
                    };
                    machines.insert(machine_id.0, (names, case));
                }
                TraceEventKind::SendEvent {
                    sender,
                    target,
                    event_name,
                    payload,
                    ..
                } if sender != target => {
                    if let Some((names, case)) = machines.get_mut(&target.0) {
                        let val = parse_display_payload(core, event_name, payload, names)?;
                        case.events
                            .push(LockstepEvent::with_payload(event_name.clone(), val));
                    }
                }
                TraceEventKind::Announce {
                    event_name,
                    payload,
                    ..
                } => {
                    let val =
                        parse_display_payload(core, event_name, payload, &mut announced_names)?;
                    announced_events.push(LockstepEvent::with_payload(event_name.clone(), val));
                }
                _ => {}
            }
        }
    }

    Ok(ExtractedTraceEvents {
        machine_cases: machines
            .into_values()
            .map(|(_, case)| case)
            .filter(|case| !case.events.is_empty())
            .collect(),
        announced_events,
    })
}

fn parse_display_payload(
    core: &CoreProgram,
    event_name: &str,
    raw: &str,
    names: &mut PeerNames,
) -> Result<LockstepVal, String> {
    if event_name == "halt" {
        return Ok(LockstepVal::Unit);
    }
    let ir_ev = core
        .events
        .iter()
        .find(|e| e.name == event_name)
        .ok_or_else(|| format!("event '{event_name}' not found in CoreProgram"))?;
    parse_display_by_type(core, &ir_ev.payload, raw, names)
}

/// Reads a value back from the text that a trace shows for it. A string that contains brackets or
/// commas inside a collection cannot be read back. Inside `any` the text decides the type.
fn parse_display_by_type(
    core: &CoreProgram,
    ty: &PType,
    raw: &str,
    names: &mut PeerNames,
) -> Result<LockstepVal, String> {
    let trimmed = raw.trim();
    let items = |open: char, close: char| -> Result<Vec<&str>, String> {
        trimmed
            .strip_prefix(open)
            .and_then(|s| s.strip_suffix(close))
            .map(split_top_level_csv)
            .ok_or_else(|| format!("expected {open}...{close}, got '{trimmed}'"))
    };
    match ty {
        PType::Null => Ok(LockstepVal::Unit),
        PType::Bool => trimmed
            .parse::<bool>()
            .map(LockstepVal::Bool)
            .map_err(|e| format!("bad bool display '{trimmed}': {e}")),
        PType::Int => trimmed
            .parse::<i64>()
            .map(LockstepVal::Int)
            .map_err(|e| format!("bad int display '{trimmed}': {e}")),
        PType::Float => trimmed
            .parse::<f64>()
            .map(|f| LockstepVal::Float(f.to_bits()))
            .map_err(|e| format!("bad float display '{trimmed}': {e}")),
        PType::String => Ok(LockstepVal::String(raw.to_string())),
        PType::Enum(eid) => {
            let en = core
                .enums
                .get(eid.0 as usize)
                .ok_or_else(|| format!("enum {:?} missing", eid))?;
            Ok(LockstepVal::Enum {
                enum_name: en.name.to_string(),
                variant: trimmed.to_string(),
            })
        }
        PType::Option(_)
        | PType::Machine
        | PType::NamedMachine(_)
        | PType::Interface(_)
        | PType::EventSet(_)
        | PType::Event
        | PType::EventInstance(_)
        | PType::Any
        | PType::Data
            if trimmed == "null" =>
        {
            Ok(LockstepVal::Unit)
        }
        PType::Option(inner) => parse_display_by_type(core, inner, raw, names),
        PType::Machine | PType::NamedMachine(_) | PType::Interface(_) | PType::EventSet(_) => {
            let id = trimmed
                .strip_prefix("machine(")
                .and_then(|s| s.strip_suffix(')'))
                .and_then(|s| s.parse::<u32>().ok())
                .ok_or_else(|| format!("bad machine display '{trimmed}'"))?;
            Ok(names.name(id))
        }
        PType::Event | PType::EventInstance(_) => Ok(LockstepVal::Event(trimmed.to_string())),
        PType::Any | PType::Data => {
            for ty in [PType::Bool, PType::Int, PType::Float, PType::Machine] {
                if let Ok(val) = parse_display_by_type(core, &ty, raw, names) {
                    return Ok(val);
                }
            }
            if core.events.iter().any(|e| e.name == trimmed) {
                return Ok(LockstepVal::Event(trimmed.to_string()));
            }
            for en in &core.enums {
                if en.elements.iter().any(|(n, _)| n == trimmed) {
                    return parse_display_by_type(core, &PType::Enum(en.id), raw, names);
                }
            }
            // The trace does not say which type a collection or a tuple has.
            if trimmed.starts_with(['(', '[', '{']) {
                return Err(format!(
                    "cannot send '{trimmed}' inside 'any' again: build it in the machine under test"
                ));
            }
            Ok(LockstepVal::String(raw.to_string()))
        }
        PType::Seq(t) => items('[', ']')?
            .into_iter()
            .map(|part| parse_display_by_type(core, t, part, names))
            .collect::<Result<_, _>>()
            .map(LockstepVal::Seq),
        PType::Set(t) => items('{', '}')?
            .into_iter()
            .map(|part| parse_display_by_type(core, t, part, names))
            .collect::<Result<_, _>>()
            .map(LockstepVal::Set),
        PType::Map(k, v) => {
            let mut out = Vec::new();
            for part in items('{', '}')? {
                let (key, value) = part
                    .split_once(": ")
                    .ok_or_else(|| format!("bad map entry display '{part}'"))?;
                out.push((
                    parse_display_by_type(core, k, key, names)?,
                    parse_display_by_type(core, v, value, names)?,
                ));
            }
            Ok(LockstepVal::Map(out))
        }
        PType::Tuple(ts) => {
            let parts = items('(', ')')?;
            if parts.len() != ts.len() {
                return Err(format!("tuple size mismatch for '{trimmed}'"));
            }
            ts.iter()
                .zip(parts)
                .map(|(t, part)| parse_display_by_type(core, t, part, names))
                .collect::<Result<_, _>>()
                .map(LockstepVal::Tuple)
        }
        PType::NamedTuple(fields) => {
            let parts = items('(', ')')?;
            if parts.len() != fields.len() {
                return Err(format!(
                    "named tuple field count mismatch for '{trimmed}': expected {}, got {}",
                    fields.len(),
                    parts.len()
                ));
            }
            let mut out = Vec::with_capacity(fields.len());
            for ((fname, fty), part) in fields.iter().zip(parts) {
                let value = part
                    .strip_prefix(fname.as_str())
                    .and_then(|s| s.strip_prefix(" = "))
                    .unwrap_or(part);
                out.push((
                    fname.to_string(),
                    parse_display_by_type(core, fty, value, names)?,
                ));
            }
            Ok(LockstepVal::NamedTuple(out))
        }
        PType::Foreign(_) | PType::Error => Err(format!(
            "unsupported display payload type {ty:?} for conformance extraction ('{trimmed}')"
        )),
    }
}

fn split_top_level_csv(s: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    for (idx, ch) in s.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.push(s[start..idx].trim());
                start = idx + 1;
            }
            _ => {}
        }
    }
    let tail = s[start..].trim();
    if !tail.is_empty() {
        parts.push(tail);
    }
    parts
}

fn virtual_path_for(name: &str) -> String {
    let file = sanitize_filename_for_uri(name);
    format!("/p4_harness/{file}")
}

fn sanitize_filename_for_uri(name: &str) -> String {
    let mut out: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if !out.ends_with(".p") {
        out.push_str(".p");
    }
    out
}
