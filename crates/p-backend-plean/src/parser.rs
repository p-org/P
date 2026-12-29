//! Parsers for `PLean` `.lake/pverify/<Mod>.txt` reports, Lean stdout/stderr, and
//! `-- @p-span <file>:<line>:<col>` back-mapping markers (Contract 3).

use std::collections::BTreeMap;

use p_diag::{JsonDiagnostic, JsonSpan, Severity, codes};
use p_driver::verify::{ObligationStatus, VerifyAssumptions, VerifyObligation, VerifyReport};

/// A single `-- @p-span <file>:<line>:<col>` marker extracted from `Protocol.lean`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeanSpanMarker {
    /// 1-indexed line number in `Protocol.lean` where this marker appears.
    pub lean_line: u32,
    pub source_file: String,
    pub source_line: u32,
    pub source_col: u32,
    pub label: Option<String>,
}

/// Index mapping generated `Protocol.lean` lines and obligation/declaration names back to `.p` spans.
#[derive(Debug, Clone, Default)]
pub struct SpanIndex {
    pub markers: Vec<LeanSpanMarker>,
    /// Semantic lookup keys (e.g. `Machine.State.ev`, `Machine.State.entry`, `Machine.State`,
    /// `Machine`, `Target`, `inv:name`, `init-holds`, or explicit marker labels).
    pub by_key: BTreeMap<String, LeanSpanMarker>,
}

impl SpanIndex {
    /// Parses `-- @p-span <file>:<line>:<col>` markers and declaration structure from `Protocol.lean`.
    pub fn from_protocol_lean(protocol_lean: &str) -> Self {
        let mut index = Self::default();
        let mut pending: Option<LeanSpanMarker> = None;

        let mut brace_depth: i32 = 0;
        let mut current_machine: Option<(String, i32)> = None;
        let mut current_state: Option<(String, i32)> = None;
        let mut current_theorem: Option<(String, i32)> = None;

        for (idx, raw_line) in protocol_lean.lines().enumerate() {
            let lean_line = (idx + 1) as u32;
            let trimmed = raw_line.trim();

            if let Some(marker) = parse_span_marker_line(lean_line, trimmed) {
                if let Some(ref label) = marker.label {
                    index.by_key.insert(label.clone(), marker.clone());
                }
                index.markers.push(marker.clone());
                pending = Some(marker);
                continue;
            }

            if trimmed.is_empty() || trimmed.starts_with("--") {
                continue;
            }

            // Record semantic associations for the declaration following a pending `-- @p-span`.
            if let Some(name) =
                parse_decl_ident(trimmed, "machine ").or_else(|| parse_decl_ident(trimmed, "spec "))
            {
                let start_depth = brace_depth;
                if let Some(ref m) = pending {
                    index.by_key.insert(name.clone(), m.clone());
                    pending = None;
                }
                current_machine = Some((name, start_depth));
                current_state = None;
            } else if let Some(state_name) = parse_state_decl(trimmed) {
                let start_depth = brace_depth;
                if let Some(ref m) = pending {
                    if let Some((ref mach, _)) = current_machine {
                        index
                            .by_key
                            .insert(format!("{mach}.{state_name}"), m.clone());
                    } else {
                        index.by_key.insert(state_name.clone(), m.clone());
                    }
                    pending = None;
                }
                current_state = Some((state_name, start_depth));
            } else if trimmed == "entry"
                || trimmed.starts_with("entry ")
                || trimmed.starts_with("entry(")
                || trimmed.starts_with("entry{")
            {
                if let Some(ref m) = pending {
                    if let (Some((mach, _)), Some((st, _))) = (&current_machine, &current_state) {
                        index.by_key.insert(format!("{mach}.{st}.entry"), m.clone());
                    }
                    pending = None;
                }
            } else if let Some(ev) = parse_handler_event(trimmed) {
                if let Some(ref m) = pending {
                    if let (Some((mach, _)), Some((st, _))) = (&current_machine, &current_state) {
                        index.by_key.insert(format!("{mach}.{st}.{ev}"), m.clone());
                    } else {
                        index.by_key.insert(ev, m.clone());
                    }
                    pending = None;
                }
            } else if let Some(name) = parse_decl_ident(trimmed, "Theorem ")
                .or_else(|| parse_decl_ident(trimmed, "Lemma "))
            {
                let start_depth = brace_depth;
                if let Some(ref m) = pending {
                    index.by_key.insert(name.clone(), m.clone());
                    pending = None;
                }
                current_theorem = Some((name, start_depth));
            } else if let Some(inv_name) = parse_decl_ident(trimmed, "invariant ") {
                if let Some(ref m) = pending {
                    index.by_key.insert(format!("inv:{inv_name}"), m.clone());
                    index.by_key.entry(inv_name).or_insert_with(|| m.clone());
                    if let Some((ref thm, _)) = current_theorem {
                        index.by_key.entry(thm.clone()).or_insert_with(|| m.clone());
                    }
                    pending = None;
                }
            } else if trimmed.starts_with("init-holds") {
                if let Some(ref m) = pending {
                    index
                        .by_key
                        .entry("init-holds".to_string())
                        .or_insert_with(|| m.clone());
                    pending = None;
                }
            } else if let Some(ax_name) = parse_decl_ident(trimmed, "paxiom ")
                && let Some(ref m) = pending
            {
                index.by_key.insert(format!("paxiom:{ax_name}"), m.clone());
                pending = None;
            }

            // Update brace nesting (ignoring characters inside line comments).
            let code_part = raw_line.split("--").next().unwrap_or(raw_line);
            for ch in code_part.chars() {
                match ch {
                    '{' => brace_depth += 1,
                    '}' => brace_depth -= 1,
                    _ => {}
                }
            }
            if let Some((_, d)) = &current_state
                && brace_depth <= *d
            {
                current_state = None;
            }
            if let Some((_, d)) = &current_machine
                && brace_depth <= *d
            {
                current_machine = None;
                current_state = None;
            }
            if let Some((_, d)) = &current_theorem
                && brace_depth <= *d
            {
                current_theorem = None;
            }
        }

        index
    }

    /// Finds the nearest `-- @p-span` marker at or preceding `lean_line` in `Protocol.lean`.
    pub fn nearest_for_lean_line(&self, lean_line: u32) -> Option<&LeanSpanMarker> {
        let mut best: Option<&LeanSpanMarker> = None;
        for marker in &self.markers {
            if marker.lean_line <= lean_line {
                best = Some(marker);
            } else {
                break;
            }
        }
        best
    }

    /// Resolves a `#pverify` obligation name (and optional counterexample detail) to a `.p` span.
    pub fn lookup_obligation(
        &self,
        ob_name: &str,
        detail: Option<&str>,
    ) -> Option<&LeanSpanMarker> {
        // 1. Direct exact label match.
        if let Some(m) = self.by_key.get(ob_name) {
            return Some(m);
        }

        // 2. Base / drop obligations: try invariant named in counterexample, then target, then init-holds.
        if let Some(target) = ob_name.strip_prefix("base_") {
            if let Some(inv) = detail.and_then(extract_counterexample_invariant)
                && let Some(m) = self.by_key.get(&format!("inv:{inv}"))
            {
                return Some(m);
            }
            if let Some(m) = self.by_key.get(target) {
                return Some(m);
            }
            if let Some(m) = self.by_key.get("init-holds") {
                return Some(m);
            }
            return None;
        }
        if let Some(target) = ob_name.strip_prefix("drop_correct_") {
            if let Some(inv) = detail.and_then(extract_counterexample_invariant)
                && let Some(m) = self.by_key.get(&format!("inv:{inv}"))
            {
                return Some(m);
            }
            return self.by_key.get(target);
        }

        // 3. Handler obligations: `<Machine>.<State>.<handler_suffix>`.
        let parts: Vec<&str> = ob_name.split('.').collect();
        if parts.len() >= 3 {
            let mach = parts[0];
            let state = parts[1];
            let rest = parts[2..].join(".");

            let (handler_key, target_opt) = split_obligation_handler(&rest);

            // Try `<Machine>.<State>.<handler>`.
            if let Some(m) = self.by_key.get(&format!("{mach}.{state}.{handler_key}")) {
                return Some(m);
            }
            // For `recv<k>_<ev>`, also try `<Machine>.<State>.<ev>`.
            if let Some(ev) = strip_recv_prefix(handler_key)
                && let Some(m) = self.by_key.get(&format!("{mach}.{state}.{ev}"))
            {
                return Some(m);
            }
            // Fallback: `<Machine>.<State>`.
            if let Some(m) = self.by_key.get(&format!("{mach}.{state}")) {
                return Some(m);
            }
            // Fallback: invariant named in counterexample or target theorem/lemma.
            if let Some(inv) = detail.and_then(extract_counterexample_invariant)
                && let Some(m) = self.by_key.get(&format!("inv:{inv}"))
            {
                return Some(m);
            }
            if let Some(target) = target_opt
                && let Some(m) = self.by_key.get(target)
            {
                return Some(m);
            }
            // Fallback: `<Machine>`.
            if let Some(m) = self.by_key.get(mach) {
                return Some(m);
            }
        }

        // 4. Last resort: invariant mentioned in counterexample detail.
        if let Some(inv) = detail.and_then(extract_counterexample_invariant) {
            return self.by_key.get(&format!("inv:{inv}"));
        }

        None
    }
}

/// Extracts all `-- @p-span <file>:<line>:<col>` markers from `Protocol.lean`.
pub fn parse_span_markers(protocol_lean: &str) -> Vec<LeanSpanMarker> {
    SpanIndex::from_protocol_lean(protocol_lean).markers
}

/// Intermediate result produced by parsing `.lake/pverify/<Mod>.txt` or `#pverify` stdout/stderr.
#[derive(Debug, Clone)]
pub struct ParsedPVerifyOutput {
    pub found_report: bool,
    pub reported_module: Option<String>,
    pub obligations: Vec<VerifyObligation>,
    pub proved_count: usize,
    pub manual_count: usize,
    pub failed_count: usize,
    pub crush_sorry_count: usize,
    pub has_assembly_error: bool,
    pub vacuous: bool,
    pub assumes_sorry: bool,
    pub has_undeclared_axiom: bool,
    pub diagnostics: Vec<JsonDiagnostic>,
}

/// Returns `true` for `PLean` aside helper lemmas (`*.keeps_*` frame parts and `*.loop<k>_spec`
/// loop specs) that `#pverify` excludes from its main obligation counts.
pub fn is_aside_obligation_name(name: &str) -> bool {
    let Some(last) = name.rsplit('.').next() else {
        return false;
    };
    if last.starts_with("keeps_") {
        return true;
    }
    if let Some(mid) = last
        .strip_prefix("loop")
        .and_then(|s| s.strip_suffix("_spec"))
        && !mid.is_empty()
        && mid.bytes().all(|b| b.is_ascii_digit())
    {
        return true;
    }
    false
}

/// Parses `#pverify` output from `.lake/pverify/<Mod>.txt` (or Lean stdout/stderr) into structured
/// obligation verdicts, counts, `crushSorry` counts, and `.p` source locations.
pub fn parse_pverify_text(text: &str, spans: &SpanIndex) -> ParsedPVerifyOutput {
    let mut obligations: Vec<VerifyObligation> = Vec::new();
    let mut diagnostics: Vec<JsonDiagnostic> = Vec::new();
    let mut found_report = false;
    let mut reported_module: Option<String> = None;
    let mut header_trusted: usize = 0;
    let mut trusted_obligations: usize = 0;
    let mut assumes_crush_sorry = false;
    let mut assumes_sorry = false;
    let mut has_undeclared_axiom = false;
    let mut has_assembly_error = false;
    let mut vacuous = false;

    let mut active_cex_ob: Option<usize> = None;

    for raw_line in text.lines() {
        // Stop parsing summary obligation lines once `.lake/pverify/<Mod>.txt` reaches its
        // per-obligation verbose appendix (`--- <obligation>`).
        if raw_line.starts_with("--- ") {
            break;
        }

        // Preserve leading indentation for counterexample lines (`      ...`) in both raw report
        // files and Lean stdout/stderr fallback (`info: File.lean:line:col:       ...`).
        let unprefixed = strip_lean_message_prefix(raw_line);
        if let Some(idx) = active_cex_ob
            && let Some(cex_body) = raw_line
                .strip_prefix("      ")
                .or_else(|| unprefixed.strip_prefix("      "))
        {
            let ob = &mut obligations[idx];
            match &mut ob.detail {
                Some(existing) if !existing.is_empty() => {
                    existing.push('\n');
                    existing.push_str(cex_body);
                }
                slot => {
                    *slot = Some(cex_body.to_string());
                }
            }
            continue;
        }

        let trimmed = unprefixed.trim();

        if let Some(after_pverify) = trimmed.strip_prefix("#pverify ") {
            found_report = true;
            active_cex_ob = None;
            if let Some((mod_part, _)) = after_pverify.split_once(':') {
                let m = mod_part.trim();
                if !m.is_empty() {
                    reported_module = Some(m.to_string());
                }
            }
            if let Some(trusted) = parse_header_trusted_count(trimmed) {
                header_trusted = header_trusted.max(trusted);
            }
            continue;
        }

        if let Some(parsed) = parse_verdict_line(trimmed) {
            found_report = true;
            active_cex_ob = None;

            if parsed.aside || is_aside_obligation_name(&parsed.name) {
                continue;
            }

            if parsed.trusted {
                trusted_obligations += 1;
            }

            let detail = match (parsed.trusted, parsed.detail) {
                (true, Some(d)) if !d.is_empty() => Some(format!("trusted (Crush.crushSorry) {d}")),
                (true, _) => Some("trusted (Crush.crushSorry)".to_string()),
                (false, d) => d,
            };

            let ob_idx = obligations.len();
            obligations.push(VerifyObligation {
                name: parsed.name,
                status: parsed.status.clone(),
                detail,
                source_file: None,
                source_line: None,
            });

            if matches!(parsed.status, ObligationStatus::Counterexample) {
                active_cex_ob = Some(ob_idx);
            }
            continue;
        }

        active_cex_ob = None;

        if let Some(asm_err) = trimmed.strip_prefix("assembly error:") {
            found_report = true;
            has_assembly_error = true;
            diagnostics.push(JsonDiagnostic {
                severity: Severity::Error,
                code: Some(codes::V_VERIFY_FAILED.to_string()),
                message: format!("PLean assembly error: {}", asm_err.trim()),
                span: None,
                labels: Vec::new(),
                help: None,
            });
            continue;
        }

        if trimmed.starts_with("warning: no world satisfies ") {
            vacuous = true;
            diagnostics.push(JsonDiagnostic {
                severity: Severity::Warning,
                code: Some(codes::V_VERIFY_FAILED.to_string()),
                message: trimmed.to_string(),
                span: None,
                labels: Vec::new(),
                help: Some("check init-holds / paxiom constraints for contradictions".to_string()),
            });
            continue;
        }

        if trimmed.starts_with("`@[pverifyProof]` theorem ")
            && trimmed.ends_with("is not an obligation")
        {
            diagnostics.push(JsonDiagnostic {
                severity: Severity::Warning,
                code: Some(codes::V_VERIFY_FAILED.to_string()),
                message: trimmed.to_string(),
                span: None,
                labels: Vec::new(),
                help: Some(
                    "check manual @[pverifyProof] theorem names against Protocol.lean obligations"
                        .to_string(),
                ),
            });
            continue;
        }

        if let Some((mod_prefix, assumes_part)) = trimmed.split_once(".safe assumes:") {
            for raw_item in assumes_part.split(", ") {
                let item = raw_item.trim();
                if item.is_empty() {
                    continue;
                }
                if item == "`sorry`" || item.contains("sorryAx") {
                    assumes_sorry = true;
                } else if item.contains("Crush.crushSorry") {
                    assumes_crush_sorry = true;
                } else if item.starts_with("paxiom `") || item.starts_with("pinstance `") {
                    // Explicitly declared module axiom / typeclass instance.
                } else {
                    has_undeclared_axiom = true;
                    diagnostics.push(JsonDiagnostic {
                        severity: Severity::Error,
                        code: Some(codes::V_VERIFY_FAILED.to_string()),
                        message: format!(
                            "proof of '{}.safe' relies on undeclared Lean axiom {}",
                            mod_prefix.trim(),
                            item
                        ),
                        span: None,
                        labels: Vec::new(),
                        help: Some(
                            "remove ad-hoc Lean `axiom` declarations or declare assumptions as P `axiom`/`paxiom`"
                                .to_string(),
                        ),
                    });
                }
            }
        }
    }

    // Back-map each obligation to its `.p` source file and line using `SpanIndex`.
    for ob in &mut obligations {
        if let Some(marker) = spans.lookup_obligation(&ob.name, ob.detail.as_deref()) {
            ob.source_file = Some(marker.source_file.clone());
            ob.source_line = Some(marker.source_line);
        }
    }

    let mut proved_count = 0usize;
    let mut manual_count = 0usize;
    let mut failed_count = 0usize;
    for ob in &obligations {
        match ob.status {
            ObligationStatus::Proved => proved_count += 1,
            ObligationStatus::Manual => manual_count += 1,
            ObligationStatus::Counterexample
            | ObligationStatus::ReconstructFailed
            | ObligationStatus::Unknown
            | ObligationStatus::Error => failed_count += 1,
        }
    }

    let mut crush_sorry_count = trusted_obligations.max(header_trusted);
    if assumes_crush_sorry && crush_sorry_count == 0 {
        crush_sorry_count = 1;
    }

    ParsedPVerifyOutput {
        found_report,
        reported_module,
        obligations,
        proved_count,
        manual_count,
        failed_count,
        crush_sorry_count,
        has_assembly_error,
        vacuous,
        assumes_sorry,
        has_undeclared_axiom,
        diagnostics,
    }
}

/// Builds a complete [`VerifyReport`] from parsed `#pverify` text, Lean stdout/stderr, and execution
/// flags.
pub fn build_verify_report(
    module: &str,
    auto_verify: bool,
    pverify_text: Option<&str>,
    lean_output: &str,
    protocol_lean: &str,
    build_ok: bool,
    leanchecker_ok: bool,
) -> VerifyReport {
    let spans = SpanIndex::from_protocol_lean(protocol_lean);

    // Prefer `.lake/pverify/<Mod>.txt` when present; fall back to parsing Lean stdout/stderr.
    let parsed = match pverify_text {
        Some(txt) => {
            let p = parse_pverify_text(txt, &spans);
            if p.found_report {
                p
            } else {
                parse_pverify_text(lean_output, &spans)
            }
        }
        None => parse_pverify_text(lean_output, &spans),
    };

    let mut report = VerifyReport::new(module);
    report.mode = if auto_verify {
        "auto".to_string()
    } else {
        "companion".to_string()
    };
    report.assumptions = VerifyAssumptions::default();
    report.leanchecker_ok = leanchecker_ok;
    report.proved_count = parsed.proved_count;
    report.manual_count = parsed.manual_count;
    report.failed_count = parsed.failed_count;
    report.crush_sorry_count = parsed.crush_sorry_count;
    report.obligations = parsed.obligations;
    report.diagnostics = parsed.diagnostics;

    let module_matches = match parsed.reported_module.as_deref() {
        Some(found_mod) if found_mod == module => true,
        Some(found_mod) => {
            report.diagnostics.push(JsonDiagnostic {
                severity: Severity::Error,
                code: Some(codes::V_VERIFY_FAILED.to_string()),
                message: format!(
                    "expected `#pverify {module}` report, but found `#pverify {found_mod}`"
                ),
                span: None,
                labels: Vec::new(),
                help: None,
            });
            false
        }
        None => true,
    };

    // Detect Lean `declaration uses 'sorry'` warnings in stdout/stderr even when not reported
    // on `.safe assumes:` (e.g., helper theorems in companion `Verify.lean`).
    let lean_uses_sorry = lean_output.contains("declaration uses 'sorry'");
    if lean_uses_sorry && !parsed.assumes_sorry {
        report.diagnostics.push(JsonDiagnostic {
            severity: Severity::Error,
            code: Some(codes::V_VERIFY_FAILED.to_string()),
            message: "Lean reported `declaration uses 'sorry'` during verification".to_string(),
            span: None,
            labels: Vec::new(),
            help: None,
        });
    }

    // Extract Lean compiler / elaborator errors (mapping `Protocol.lean:<line>` back to `.p`).
    let lean_diags = parse_lean_error_diagnostics(lean_output, &spans);
    report.diagnostics.extend(lean_diags);

    report.ok = build_ok
        && leanchecker_ok
        && parsed.found_report
        && module_matches
        && report.failed_count == 0
        && !parsed.has_assembly_error
        && !parsed.vacuous
        && !parsed.assumes_sorry
        && !parsed.has_undeclared_axiom
        && !lean_uses_sorry;

    report
}

/// Extracts Lean compiler / elaborator error lines from `lake build` output and back-maps
/// `Protocol.lean:<line>:<col>` diagnostics to `.p` spans via `-- @p-span` markers.
pub fn parse_lean_error_diagnostics(output: &str, spans: &SpanIndex) -> Vec<JsonDiagnostic> {
    let mut diags = Vec::new();
    for raw_line in output.lines() {
        let trimmed = raw_line.trim();
        let Some((file, line_no, col_no, msg)) = parse_lean_error_line(trimmed) else {
            continue;
        };
        // Skip the top-level `#pverify <Mod>: ...` summary error line since its individual
        // obligations are already parsed into `report.obligations`.
        if msg.starts_with("#pverify ") {
            continue;
        }
        let span = if file.ends_with("Protocol.lean") {
            spans
                .nearest_for_lean_line(line_no)
                .map(|m| JsonSpan {
                    file: m.source_file.clone(),
                    line: m.source_line,
                    col: m.source_col,
                    end_line: m.source_line,
                    end_col: m.source_col,
                })
                .or_else(|| {
                    Some(JsonSpan {
                        file: file.to_string(),
                        line: line_no,
                        col: col_no,
                        end_line: line_no,
                        end_col: col_no,
                    })
                })
        } else {
            Some(JsonSpan {
                file: file.to_string(),
                line: line_no,
                col: col_no,
                end_line: line_no,
                end_col: col_no,
            })
        };

        diags.push(JsonDiagnostic {
            severity: Severity::Error,
            code: Some(codes::V_VERIFY_FAILED.to_string()),
            message: msg.to_string(),
            span,
            labels: Vec::new(),
            help: None,
        });
    }
    diags
}

// ---- Internal parsing helpers ----

struct ParsedVerdictLine {
    name: String,
    status: ObligationStatus,
    trusted: bool,
    aside: bool,
    detail: Option<String>,
}

fn parse_verdict_line(trimmed: &str) -> Option<ParsedVerdictLine> {
    let (status, trusted, aside, rest) =
        if let Some(r) = trimmed.strip_prefix("✓ (manual, trusted) ") {
            (ObligationStatus::Manual, true, false, r)
        } else if let Some(r) = trimmed.strip_prefix("✓ (manual) ") {
            (ObligationStatus::Manual, false, false, r)
        } else if let Some(r) = trimmed.strip_prefix("✓ (trusted) ") {
            (ObligationStatus::Proved, true, false, r)
        } else if let Some(r) = trimmed.strip_prefix("✓ ") {
            (ObligationStatus::Proved, false, false, r)
        } else if let Some(r) = trimmed.strip_prefix("✗ [counterexample] ") {
            (ObligationStatus::Counterexample, false, false, r)
        } else if let Some(r) = trimmed.strip_prefix("✗ [reconstruct-failed] ") {
            (ObligationStatus::ReconstructFailed, false, false, r)
        } else if let Some(r) = trimmed.strip_prefix("✗ [unknown] ") {
            (ObligationStatus::Unknown, false, false, r)
        } else if let Some(r) = trimmed.strip_prefix("✗ [error] ") {
            (ObligationStatus::Error, false, false, r)
        } else if let Some(r) = trimmed.strip_prefix("✗ (inline) ") {
            (ObligationStatus::Unknown, false, true, r)
        } else {
            let r = trimmed.strip_prefix("✗ (no frame) ")?;
            (ObligationStatus::Unknown, false, true, r)
        };

    let (raw_name, tail) = match rest.find(char::is_whitespace) {
        Some(idx) => (&rest[..idx], rest[idx..].trim()),
        None => (rest, ""),
    };

    // When `pverify.showTimes` is false and an obligation fails with a message (no cex),
    // `ObResult.line` formats `{verdict} {name}: {msg}` so `raw_name` ends with `:`.
    let (name, after_name) = if let Some(stripped) = raw_name.strip_suffix(':') {
        (stripped.to_string(), tail)
    } else {
        (raw_name.to_string(), tail)
    };

    if name.is_empty() {
        return None;
    }

    // Strip optional `(<ms> ms)` timing parenthetical and optional leading `: `.
    let after_time = strip_timing_prefix(after_name);
    let clean_detail = after_time
        .strip_prefix(':')
        .map(str::trim)
        .unwrap_or(after_time)
        .trim();

    let detail = if clean_detail.is_empty() {
        None
    } else {
        Some(clean_detail.to_string())
    };

    Some(ParsedVerdictLine {
        name,
        status,
        trusted,
        aside,
        detail,
    })
}

fn strip_timing_prefix(s: &str) -> &str {
    let trimmed = s.trim_start();
    if let Some(after_open) = trimmed.strip_prefix('(')
        && let Some(close_idx) = after_open.find(')')
    {
        let inside = &after_open[..close_idx];
        if let Some(num) = inside.strip_suffix(" ms")
            && !num.is_empty()
            && num.bytes().all(|b| b.is_ascii_digit())
        {
            return after_open[close_idx + 1..].trim_start();
        }
    }
    trimmed
}

fn parse_header_trusted_count(trimmed: &str) -> Option<usize> {
    let idx = trimmed.find(" trusting the solver)")?;
    let before = &trimmed[..idx];
    let open = before.rfind('(')?;
    before[open + 1..].trim().parse::<usize>().ok()
}

/// Splits `<file>:<line>:<col>: <rest>` into `(file, line, col, rest)`, preserving colons inside
/// `<file>` (such as Windows drive letters `C:\...`).
fn split_file_line_col_msg(s: &str) -> Option<(&str, u32, u32, &str)> {
    let bytes = s.as_bytes();
    for i in 0..bytes.len() {
        if bytes[i] != b':' {
            continue;
        }
        let after_first = &s[i + 1..];
        let Some((line_s, after_line)) = after_first.split_once(':') else {
            break;
        };
        if line_s.is_empty() || !line_s.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let Some((col_s, msg)) = after_line.split_once(':') else {
            continue;
        };
        if col_s.is_empty() || !col_s.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let file = s[..i].trim();
        if file.is_empty() {
            continue;
        }
        if let (Ok(line_no), Ok(col_no)) = (line_s.parse::<u32>(), col_s.parse::<u32>()) {
            return Some((file, line_no, col_no, msg));
        }
    }
    None
}

fn strip_lean_message_prefix(line: &str) -> &str {
    let rest = if let Some(r) = line.strip_prefix("info: ") {
        r
    } else if let Some(r) = line.strip_prefix("warning: ") {
        r
    } else if let Some(r) = line.strip_prefix("error: ") {
        r
    } else {
        return line;
    };

    if let Some((_, _, _, msg)) = split_file_line_col_msg(rest) {
        msg.strip_prefix(' ').unwrap_or(msg)
    } else {
        line
    }
}

fn parse_lean_error_line(trimmed: &str) -> Option<(&str, u32, u32, &str)> {
    // Format 1 (Lake 5 / Lean 4.36): `error: Protocol.lean:12:4: message`
    if let Some(rest) = trimmed.strip_prefix("error: ")
        && let Some((file, line_no, col_no, msg)) = split_file_line_col_msg(rest)
    {
        return Some((file, line_no, col_no, msg.trim()));
    }

    // Format 2 (direct `lean`): `Protocol.lean:12:4: error: message`
    if let Some((file, line_no, col_no, rest)) = split_file_line_col_msg(trimmed)
        && let Some(msg) = rest.trim_start().strip_prefix("error:")
    {
        return Some((file, line_no, col_no, msg.trim()));
    }

    None
}

fn parse_file_line_col(spec: &str) -> Option<(&str, u32, u32)> {
    let mut parts = spec.rsplitn(3, ':');
    let last = parts.next()?;
    let mid = parts.next()?;
    if let Some(file_part) = parts.next() {
        if !file_part.is_empty()
            && let (Ok(line_num), Ok(col_num)) = (mid.parse::<u32>(), last.parse::<u32>())
        {
            return Some((file_part, line_num, col_num));
        }
        // Fall back to `<file>:<line>` when `<file>` itself contains a colon (e.g. Windows drive).
        let (file_part, line_s) = spec.rsplit_once(':')?;
        if !file_part.is_empty()
            && let Ok(line_num) = line_s.parse::<u32>()
        {
            return Some((file_part, line_num, 1));
        }
        return None;
    }
    if !mid.is_empty()
        && let Ok(line_num) = last.parse::<u32>()
    {
        return Some((mid, line_num, 1));
    }
    None
}

fn parse_span_marker_line(lean_line: u32, trimmed: &str) -> Option<LeanSpanMarker> {
    let rest = trimmed.strip_prefix("-- @p-span ")?.trim();
    if rest.is_empty() {
        return None;
    }

    // 1. Parse `<path>:<line>:<col>` (or `<path>:<line>`) from the right first so `.p` paths
    //    containing spaces (and/or colons) are preserved verbatim without splitting on whitespace.
    if let Some((file_part, source_line, source_col)) = parse_file_line_col(rest) {
        return Some(LeanSpanMarker {
            lean_line,
            source_file: file_part.to_string(),
            source_line,
            source_col,
            label: None,
        });
    }

    // 2. Otherwise support an optional trailing whitespace-delimited label after `<path>:<line>:<col>`.
    if let Some((before_ws, lbl)) = rest.rsplit_once(char::is_whitespace) {
        let spec = before_ws.trim_end();
        let lbl = lbl.trim();
        if let Some((file_part, source_line, source_col)) = parse_file_line_col(spec) {
            return Some(LeanSpanMarker {
                lean_line,
                source_file: file_part.to_string(),
                source_line,
                source_col,
                label: (!lbl.is_empty()).then(|| lbl.to_string()),
            });
        }
    }

    None
}

fn parse_decl_ident(trimmed: &str, keyword: &str) -> Option<String> {
    let rest = trimmed.strip_prefix(keyword)?.trim_start();
    let ident: String = rest
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    if ident.is_empty() { None } else { Some(ident) }
}

fn parse_state_decl(trimmed: &str) -> Option<String> {
    for prefix in [
        "start state ",
        "start hot state ",
        "start cold state ",
        "hot state ",
        "cold state ",
        "state ",
    ] {
        if let Some(ident) = parse_decl_ident(trimmed, prefix) {
            return Some(ident);
        }
    }
    None
}

fn parse_handler_event(trimmed: &str) -> Option<String> {
    for prefix in ["on ", "ignore ", "defer ", "case "] {
        if let Some(ident) = parse_decl_ident(trimmed, prefix) {
            return Some(ident);
        }
    }
    None
}

fn split_obligation_handler(rest: &str) -> (&str, Option<&str>) {
    if let Some((h, target)) = rest.split_once("_correct_") {
        return (h, Some(target));
    }
    if let Some(h) = rest.strip_suffix("_safe") {
        return (h, None);
    }
    if let Some(h) = rest.strip_suffix("_never") {
        return (h, None);
    }
    (rest, None)
}

fn strip_recv_prefix(handler: &str) -> Option<&str> {
    let rest = handler.strip_prefix("recv")?;
    let idx = rest.find('_')?;
    let digits = &rest[..idx];
    if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
        Some(&rest[idx + 1..])
    } else {
        None
    }
}

fn extract_counterexample_invariant(detail: &str) -> Option<&str> {
    let after = detail.split_once("invariant `")?.1;
    let end = after.find('`')?;
    Some(&after[..end])
}
