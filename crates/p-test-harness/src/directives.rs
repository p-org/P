//! Inline `//@` header directive and `//~` line-anchored diagnostic expectation parser.

use p_checker::{BufferKind, BugCategory, LimitKind};

/// Primary execution mode for a directive-driven `.p` test file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TestMode {
    CompilePass,
    CompileFail,
    Lint,
    Check,
    Conformance,
}

impl TestMode {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "compile-pass" => Ok(Self::CompilePass),
            "compile-fail" => Ok(Self::CompileFail),
            "lint" => Ok(Self::Lint),
            "check" => Ok(Self::Check),
            "conformance" => Ok(Self::Conformance),
            other => Err(format!(
                "unknown //@ mode '{other}' (expected compile-pass | compile-fail | lint | check | conformance)"
            )),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::CompilePass => "compile-pass",
            Self::CompileFail => "compile-fail",
            Self::Lint => "lint",
            Self::Check => "check",
            Self::Conformance => "conformance",
        }
    }
}

/// Execution / verification engine selectable via `//@ engines: ...`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EngineKind {
    BugFinding,
    Pex,
    /// `--dpor --no-liveness` (source sets), or `--dpor` if the cycle check is needed.
    PexDpor,
    /// `--dpor` (ample sets), whether or not the model has hot states.
    PexAmple,
    PexSymmetry,
    PexScalarset,
    PexBfs,
    PexIddfs,
    PexExact,
    RustEmit,
    Observe,
}

impl EngineKind {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "bugfinding" => Ok(Self::BugFinding),
            "pex" => Ok(Self::Pex),
            "pex+dpor" => Ok(Self::PexDpor),
            "pex+ample" => Ok(Self::PexAmple),
            "pex+symmetry" => Ok(Self::PexSymmetry),
            "pex+scalarset" => Ok(Self::PexScalarset),
            "pex+bfs" => Ok(Self::PexBfs),
            "pex+iddfs" => Ok(Self::PexIddfs),
            "pex+exact" => Ok(Self::PexExact),
            "rust-emit" => Ok(Self::RustEmit),
            "observe" => Ok(Self::Observe),
            other => Err(format!(
                "unknown engine '{other}' in //@ engines (expected bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact, rust-emit, observe)"
            )),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::BugFinding => "bugfinding",
            Self::Pex => "pex",
            Self::PexDpor => "pex+dpor",
            Self::PexAmple => "pex+ample",
            Self::PexSymmetry => "pex+symmetry",
            Self::PexScalarset => "pex+scalarset",
            Self::PexBfs => "pex+bfs",
            Self::PexIddfs => "pex+iddfs",
            Self::PexExact => "pex+exact",
            Self::RustEmit => "rust-emit",
            Self::Observe => "observe",
        }
    }

    /// Returns `true` if this engine is an explicit `PEx` search configuration.
    pub fn is_explicit(self) -> bool {
        matches!(
            self,
            Self::Pex
                | Self::PexDpor
                | Self::PexAmple
                | Self::PexSymmetry
                | Self::PexScalarset
                | Self::PexBfs
                | Self::PexIddfs
                | Self::PexExact
        )
    }
}

/// Expected bug classification, matching `p_checker::BugCategory`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExpectedBug(pub BugCategory);

impl ExpectedBug {
    pub fn parse(raw: &str) -> Result<Self, String> {
        let trimmed = raw.trim();
        match trimmed {
            "AssertionFailure" | "assertion_failure" => Ok(Self(BugCategory::AssertionFailure)),
            "UnhandledEvent" | "unhandled_event" => Ok(Self(BugCategory::UnhandledEvent)),
            "NullTarget" | "null_target" => Ok(Self(BugCategory::NullTarget)),
            "Deadlock" | "deadlock" => Ok(Self(BugCategory::Deadlock)),
            "LivenessViolation" | "liveness_violation" => Ok(Self(BugCategory::LivenessViolation)),
            "InvariantViolation" => Ok(Self(BugCategory::InvariantViolation)),
            "InitConditionViolation" => Ok(Self(BugCategory::InitConditionViolation)),
            "AxiomViolation" => Ok(Self(BugCategory::AxiomViolation)),
            other => Err(format!(
                "unknown BugCategory '{other}' (expected AssertionFailure | UnhandledEvent | NullTarget | Deadlock | LivenessViolation | InvariantViolation | InitConditionViolation | AxiomViolation)"
            )),
        }
    }

    pub fn matches(self, actual: BugCategory) -> bool {
        self.0 == actual
    }

    pub fn canonical_category(self) -> BugCategory {
        self.0
    }
}

/// Expected verification verdict (`pass`, `bug(<Category>)`, `incomplete(<limit>)` or `discarded`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExpectVerdict {
    Pass,
    Bug(ExpectedBug),
    /// The check stopped at this limit without finding a bug.
    Incomplete(LimitKind),
    /// Every run was discarded by a false `assume`.
    Discarded,
    /// No bug, but some invariant was not checked.
    InvariantsNotChecked,
    /// No bug, but the check got to no state that satisfies some `reachable`.
    NotReached,
    /// The test has `expect violation X;` and the check found it.
    Expected(ExpectedBug),
    /// The test has `expect violation X;` and the check did not find it.
    ExpectedNotFound,
}

impl ExpectVerdict {
    pub fn parse(raw: &str) -> Result<Self, String> {
        let s = raw.trim();
        if s.eq_ignore_ascii_case("pass") {
            return Ok(Self::Pass);
        }
        if let Some(rest) = s.strip_prefix("bug(").and_then(|r| r.strip_suffix(')')) {
            return Ok(Self::Bug(ExpectedBug::parse(rest)?));
        }
        if let Some(rest) = s
            .strip_prefix("expected(")
            .and_then(|r| r.strip_suffix(')'))
        {
            return Ok(Self::Expected(ExpectedBug::parse(rest)?));
        }
        if s.eq_ignore_ascii_case("expected-not-found") {
            return Ok(Self::ExpectedNotFound);
        }
        if s.eq_ignore_ascii_case("discarded") {
            return Ok(Self::Discarded);
        }
        if s.eq_ignore_ascii_case("invariants-not-checked") {
            return Ok(Self::InvariantsNotChecked);
        }
        if s.eq_ignore_ascii_case("not-reached") {
            return Ok(Self::NotReached);
        }
        if let Some(rest) = s
            .strip_prefix("incomplete(")
            .and_then(|r| r.strip_suffix(')'))
        {
            return LimitKind::parse(rest.trim())
                .map(Self::Incomplete)
                .ok_or_else(|| format!("unknown limit '{rest}' in `incomplete(..)`"));
        }
        Err(format!(
            "invalid expectation '{s}' (expected `pass`, `bug(<BugCategory>)`, `incomplete(<limit>)`, `discarded`, `invariants-not-checked`, `not-reached`, `expected(<BugCategory>)` or `expected-not-found`)"
        ))
    }
}

/// Kind of line-anchored `//~` expectation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagExpectKind {
    Error,
    Warn,
    Help,
    /// `p check` reports its bug at this line, or at another one with this annotation.
    Bug,
}

/// A single `//~ ERROR|WARN|HELP|BUG ...` expectation anchored to a 1-based source line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagExpectation {
    /// 1-based line number in the `.p` file to which this expectation applies.
    pub line: u32,
    pub kind: DiagExpectKind,
    /// Optional diagnostic code (e.g. `E0201`, `L0101`, `W0101`).
    pub code: Option<String>,
    /// Optional substring required in diagnostic message (or help for `Help`).
    pub message: Option<String>,
}

/// Complete parsed directives and line-anchored diagnostic expectations for a `.p` test file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestDirectives {
    pub mode: TestMode,
    pub strict_errors: bool,
    pub collecting: bool,
    pub ignore_foreign_files: bool,
    /// Evaluate invariants (`--invariants`).
    pub invariants: bool,
    pub engines: Vec<EngineKind>,
    /// Verdicts by default buffer kind, from `//@ buffer: queue=..., bag=...`.
    pub buffers: Vec<(BufferKind, ExpectVerdict)>,
    pub expect: Option<ExpectVerdict>,
    pub expect_machine: Option<String>,
    pub expect_state: Option<String>,
    pub expect_message: Option<String>,
    /// Substring that one of the report's notes must contain.
    pub expect_note: Option<String>,
    /// Substrings of lines of the report on invariants (repeatable).
    pub expect_properties: Vec<String>,
    pub schedules: usize,
    pub max_steps: usize,
    /// Depth bound of the explicit engines (default: `max-steps`, at most 1000).
    pub max_depth: Option<usize>,
    /// State bound of the explicit engines.
    pub max_states: usize,
    /// Inbox length beyond which the explicit engines cut a run.
    pub max_queue_size: Option<usize>,
    /// `false` turns the cycle check of the explicit engines off (`--no-liveness`).
    pub liveness: bool,
    pub verify_fmt: Option<bool>,
    pub verify_lsp: bool,
    pub verify_replay: bool,
    pub verify_shrink: bool,
    pub diag_expectations: Vec<DiagExpectation>,
}

impl Default for TestDirectives {
    fn default() -> Self {
        Self {
            mode: TestMode::CompilePass,
            strict_errors: false,
            collecting: false,
            ignore_foreign_files: false,
            invariants: false,
            engines: Vec::new(),
            buffers: Vec::new(),
            expect: None,
            expect_machine: None,
            expect_state: None,
            expect_message: None,
            expect_note: None,
            expect_properties: Vec::new(),
            schedules: 40,
            max_steps: 1500,
            max_depth: None,
            max_states: 100_000,
            max_queue_size: None,
            liveness: true,
            verify_fmt: None,
            verify_lsp: false,
            verify_replay: true,
            verify_shrink: true,
            diag_expectations: Vec::new(),
        }
    }
}

/// Parses all `//@` header directives and `//~` diagnostic expectations from a `.p` source string.
pub fn parse_directives(src: &str) -> Result<TestDirectives, String> {
    let mut dirs = TestDirectives::default();
    let mut saw_mode = false;
    let mut last_source_line: Option<u32> = None;

    for (idx, raw_line) in src.lines().enumerate() {
        let line_no = (idx + 1) as u32;
        let trimmed = raw_line.trim_start();

        if let Some(rest) = trimmed.strip_prefix("//@") {
            parse_header_directive(rest.trim(), line_no, &mut dirs, &mut saw_mode)?;
            continue;
        }

        if let Some(rest) = trimmed.strip_prefix("//~") {
            let target_line = last_source_line.ok_or_else(|| {
                format!(
                    "line {line_no}: comment-only `//~` expectation has no preceding source line"
                )
            })?;
            let exp = parse_diag_expectation(rest.trim(), target_line, line_no)?;
            dirs.diag_expectations.push(exp);
            continue;
        }

        // Normal source line (or non-directive comment).
        if !trimmed.is_empty() && !trimmed.starts_with("//") {
            last_source_line = Some(line_no);
        }

        // Check for an inline `//~ ...` annotation outside string literals.
        if let Some(rest) = find_inline_tilde_comment(raw_line) {
            let exp = parse_diag_expectation(rest.trim(), line_no, line_no)?;
            dirs.diag_expectations.push(exp);
        }
    }

    if !saw_mode {
        return Err("missing required `//@ mode: ...` directive".to_string());
    }

    if dirs.strict_errors && dirs.collecting {
        return Err(
            "conflicting `//@ flags`: cannot specify both --strict-errors and --collecting"
                .to_string(),
        );
    }

    Ok(dirs)
}

fn parse_header_directive(
    body: &str,
    line_no: u32,
    dirs: &mut TestDirectives,
    saw_mode: &mut bool,
) -> Result<(), String> {
    let Some((raw_key, raw_val)) = body.split_once(':') else {
        return Err(format!(
            "line {line_no}: malformed `//@` directive `{body}` (expected `//@ key: value`)"
        ));
    };
    let key = raw_key.trim().to_ascii_lowercase();
    let val = raw_val.trim();

    match key.as_str() {
        "mode" => {
            dirs.mode = TestMode::parse(val).map_err(|e| format!("line {line_no}: {e}"))?;
            *saw_mode = true;
        }
        "flags" => {
            for tok in val.split_whitespace() {
                match tok {
                    "--strict-errors" => dirs.strict_errors = true,
                    "--collecting" => dirs.collecting = true,
                    "--ignore-foreign-files" => dirs.ignore_foreign_files = true,
                    "--invariants" => dirs.invariants = true,
                    other => {
                        return Err(format!(
                            "line {line_no}: unknown flag '{other}' in //@ flags (expected --strict-errors | --collecting | --ignore-foreign-files | --invariants)"
                        ));
                    }
                }
            }
        }
        "engines" => {
            for item in val.split(',') {
                let item = item.trim();
                if item.is_empty() {
                    continue;
                }
                let eng = EngineKind::parse(item).map_err(|e| format!("line {line_no}: {e}"))?;
                if !dirs.engines.contains(&eng) {
                    dirs.engines.push(eng);
                }
            }
        }
        "buffer" => {
            for item in val.split(',').map(str::trim).filter(|i| !i.is_empty()) {
                let parsed = item
                    .split_once('=')
                    .and_then(|(k, v)| Some((BufferKind::from_name(k.trim())?, v)));
                let Some((kind, verdict)) = parsed else {
                    return Err(format!(
                        "line {line_no}: malformed //@ buffer entry '{item}' (expected queue=<verdict>, perSender=<verdict> or bag=<verdict>)"
                    ));
                };
                let verdict =
                    ExpectVerdict::parse(verdict).map_err(|e| format!("line {line_no}: {e}"))?;
                dirs.buffers.push((kind, verdict));
            }
        }
        "expect" => {
            dirs.expect =
                Some(ExpectVerdict::parse(val).map_err(|e| format!("line {line_no}: {e}"))?);
        }
        "expect-machine" => {
            if val.is_empty() {
                return Err(format!("line {line_no}: empty //@ expect-machine"));
            }
            dirs.expect_machine = Some(val.to_string());
        }
        "expect-state" => {
            if val.is_empty() {
                return Err(format!("line {line_no}: empty //@ expect-state"));
            }
            dirs.expect_state = Some(val.to_string());
        }
        "expect-message" => {
            if val.is_empty() {
                return Err(format!("line {line_no}: empty //@ expect-message"));
            }
            dirs.expect_message = Some(val.to_string());
        }
        "expect-note" => {
            if val.is_empty() {
                return Err(format!("line {line_no}: empty //@ expect-note"));
            }
            dirs.expect_note = Some(val.to_string());
        }
        "expect-property" => {
            if val.is_empty() {
                return Err(format!("line {line_no}: empty //@ expect-property"));
            }
            dirs.expect_properties.push(val.to_string());
        }
        "max-depth" => dirs.max_depth = Some(parse_count(val, line_no, "max-depth")?),
        "max-states" => dirs.max_states = parse_count(val, line_no, "max-states")?,
        "max-queue-size" => {
            dirs.max_queue_size = Some(parse_count(val, line_no, "max-queue-size")?);
        }
        "liveness" => dirs.liveness = parse_bool(val, line_no, "liveness")?,
        "schedules" => {
            let n = val.parse::<usize>().map_err(|_| {
                format!("line {line_no}: invalid //@ schedules '{val}' (expected positive integer)")
            })?;
            dirs.schedules = n.max(1);
        }
        "max-steps" => {
            let n = val.parse::<usize>().map_err(|_| {
                format!("line {line_no}: invalid //@ max-steps '{val}' (expected positive integer)")
            })?;
            dirs.max_steps = n.max(1);
        }
        "verify-fmt" => {
            dirs.verify_fmt = Some(parse_bool(val, line_no, "verify-fmt")?);
        }
        "verify-lsp" => {
            dirs.verify_lsp = parse_bool(val, line_no, "verify-lsp")?;
        }
        "verify-replay" => {
            dirs.verify_replay = parse_bool(val, line_no, "verify-replay")?;
        }
        "verify-shrink" => {
            dirs.verify_shrink = parse_bool(val, line_no, "verify-shrink")?;
        }
        other => {
            return Err(format!("line {line_no}: unknown `//@` directive `{other}`"));
        }
    }

    Ok(())
}

fn parse_count(val: &str, line_no: u32, key: &str) -> Result<usize, String> {
    match val.parse::<usize>() {
        Ok(n) if n > 0 => Ok(n),
        _ => Err(format!(
            "line {line_no}: invalid //@ {key} '{val}' (expected positive integer)"
        )),
    }
}

fn parse_bool(val: &str, line_no: u32, key: &str) -> Result<bool, String> {
    match val.trim().to_ascii_lowercase().as_str() {
        "true" => Ok(true),
        "false" => Ok(false),
        other => Err(format!(
            "line {line_no}: invalid //@ {key} '{other}' (expected true | false)"
        )),
    }
}

fn parse_diag_expectation(
    body: &str,
    target_line: u32,
    raw_line_no: u32,
) -> Result<DiagExpectation, String> {
    let mut parts = body.splitn(2, char::is_whitespace);
    let head = parts.next().unwrap_or("");
    let rest = parts.next().unwrap_or("").trim();

    // Allow `ERROR: msg` or `WARN: msg` or `HELP: msg` as well as `ERROR E0201: msg`.
    let (head_clean, attached_colon) = match head.strip_suffix(':') {
        Some(h) => (h, true),
        None => (head, false),
    };

    let kind = match head_clean.to_ascii_uppercase().as_str() {
        "ERROR" => DiagExpectKind::Error,
        "WARN" => DiagExpectKind::Warn,
        "HELP" => DiagExpectKind::Help,
        "BUG" if rest.is_empty() => DiagExpectKind::Bug,
        other => {
            return Err(format!(
                "line {raw_line_no}: invalid `//~` directive kind '{other}' (expected ERROR | WARN | HELP, or BUG alone)"
            ));
        }
    };

    if kind == DiagExpectKind::Help {
        let msg = rest.strip_prefix(':').unwrap_or(rest).trim();
        if msg.is_empty() {
            return Err(format!(
                "line {raw_line_no}: `//~ HELP` requires a non-empty substring"
            ));
        }
        return Ok(DiagExpectation {
            line: target_line,
            kind,
            code: None,
            message: Some(msg.to_string()),
        });
    }

    if rest.is_empty() {
        return Ok(DiagExpectation {
            line: target_line,
            kind,
            code: None,
            message: None,
        });
    }

    if attached_colon {
        return Ok(DiagExpectation {
            line: target_line,
            kind,
            code: None,
            message: Some(rest.to_string()),
        });
    }

    // Check if the first token is a P 4.0 diagnostic code (`E0201`, `L0101`, `W0101`, `P0001`, `V0101`).
    let mut rest_parts = rest.splitn(2, char::is_whitespace);
    let first_tok = rest_parts.next().unwrap_or("");
    let tail = rest_parts.next().unwrap_or("").trim();
    let code_cand = first_tok.trim_end_matches(':');

    if is_p4_diag_code(code_cand) {
        let msg = tail.strip_prefix(':').unwrap_or(tail).trim();
        let message = if msg.is_empty() {
            None
        } else {
            Some(msg.to_string())
        };
        Ok(DiagExpectation {
            line: target_line,
            kind,
            code: Some(code_cand.to_string()),
            message,
        })
    } else {
        let msg = rest.strip_prefix(':').unwrap_or(rest).trim();
        Ok(DiagExpectation {
            line: target_line,
            kind,
            code: None,
            message: if msg.is_empty() {
                None
            } else {
                Some(msg.to_string())
            },
        })
    }
}

fn is_p4_diag_code(tok: &str) -> bool {
    let bytes = tok.as_bytes();
    bytes.len() == 5
        && matches!(bytes[0], b'E' | b'L' | b'W' | b'P' | b'V')
        && bytes[1..].iter().all(u8::is_ascii_digit)
}

/// Scans a source line for an inline `//~` comment outside double-quoted string literals.
fn find_inline_tilde_comment(line: &str) -> Option<&str> {
    let bytes = line.as_bytes();
    let mut in_str = false;
    let mut escaped = false;
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if in_str {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if b == b'"' {
            in_str = true;
            i += 1;
            continue;
        }
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            if i + 2 < bytes.len() && bytes[i + 2] == b'~' {
                return Some(&line[i + 3..]);
            }
            // Normal line comment — nothing after it can be code.
            return None;
        }
        i += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_header_and_line_anchored_expectations() {
        let src = r#"
//@ mode: compile-fail
//@ flags: --collecting
//@ verify-lsp: true
//@ verify-fmt: false
event ePing: int;
machine M {
    var x: int;
    start state S {
        on ePogn do { //~ ERROR E0103: undefined event
            //~ HELP did you mean 'ePing'
            x = true; //~ ERROR E0201
        }
    }
}
"#;
        let d = parse_directives(src).expect("directives parse");
        assert_eq!(d.mode, TestMode::CompileFail);
        assert!(d.collecting);
        assert!(!d.strict_errors);
        assert!(d.verify_lsp);
        assert_eq!(d.verify_fmt, Some(false));
        assert_eq!(d.diag_expectations.len(), 3);
        assert_eq!(d.diag_expectations[0].line, 10);
        assert_eq!(d.diag_expectations[0].kind, DiagExpectKind::Error);
        assert_eq!(d.diag_expectations[0].code.as_deref(), Some("E0103"));
        assert_eq!(
            d.diag_expectations[0].message.as_deref(),
            Some("undefined event")
        );
        assert_eq!(d.diag_expectations[1].line, 10);
        assert_eq!(d.diag_expectations[1].kind, DiagExpectKind::Help);
        assert_eq!(
            d.diag_expectations[1].message.as_deref(),
            Some("did you mean 'ePing'")
        );
        assert_eq!(d.diag_expectations[2].line, 12);
        assert_eq!(d.diag_expectations[2].code.as_deref(), Some("E0201"));
    }

    #[test]
    fn parses_runtime_engines_and_buffers() {
        let src = r#"
//@ mode: check
//@ engines: bugfinding, pex, pex+dpor, pex+scalarset, pex+exact
//@ buffer: queue=pass, bag=bug(AssertionFailure)
//@ expect: bug(AssertionFailure)
//@ expect-machine: Server
//@ expect-state: Check
//@ expect-message: invariant broken
//@ schedules: 25
//@ max-steps: 800
//@ verify-replay: true
//@ verify-shrink: true
machine Main { start state S {} }
"#;
        let d = parse_directives(src).expect("runtime directives");
        assert_eq!(d.mode, TestMode::Check);
        assert_eq!(d.engines.len(), 5);
        assert_eq!(
            d.buffers,
            [
                (BufferKind::Queue, ExpectVerdict::Pass),
                (
                    BufferKind::Bag,
                    ExpectVerdict::Bug(ExpectedBug(BugCategory::AssertionFailure))
                ),
            ]
        );
        assert_eq!(d.expect_machine.as_deref(), Some("Server"));
        assert_eq!(d.expect_state.as_deref(), Some("Check"));
        assert_eq!(d.expect_message.as_deref(), Some("invariant broken"));
        assert_eq!(d.schedules, 25);
        assert_eq!(d.max_steps, 800);
    }

    #[test]
    fn parses_limits_and_inconclusive_verdicts() {
        let src = "//@ mode: check\n//@ buffer: queue=incomplete(queue), perSender=pass, bag=discarded\n\
                   //@ max-depth: 7\n//@ max-states: 9\n//@ max-queue-size: 2\n\
                   //@ liveness: false\n//@ expect-note: where runs end\n";
        let d = parse_directives(src).expect("limit directives");
        assert_eq!(
            d.buffers,
            [
                (
                    BufferKind::Queue,
                    ExpectVerdict::Incomplete(LimitKind::Queue)
                ),
                (BufferKind::PerSender, ExpectVerdict::Pass),
                (BufferKind::Bag, ExpectVerdict::Discarded),
            ]
        );
        assert_eq!((d.max_depth, d.max_states), (Some(7), 9));
        assert_eq!(d.max_queue_size, Some(2));
        assert!(!d.liveness);
        assert_eq!(d.expect_note.as_deref(), Some("where runs end"));
        let d = parse_directives("//@ mode: check\n\nassert x; //~ BUG\n").expect("parses");
        assert_eq!(d.diag_expectations[0].kind, DiagExpectKind::Bug);
        assert_eq!(d.diag_expectations[0].line, 3);

        assert!(parse_directives("//@ mode: check\n//@ expect: incomplete(patience)\n").is_err());
        assert!(parse_directives("//@ mode: check\n//@ max-depth: 0\n").is_err());
        assert!(parse_directives("//@ mode: check\n//@ buffer: fifo=pass\n").is_err());
        assert!(parse_directives("//@ mode: check\n//@ buffer: bag\n").is_err());
        assert!(parse_directives("//@ mode: check\nx; //~ BUG E0201\n").is_err());
    }

    #[test]
    fn rejects_unknown_directive_and_string_tilde() {
        let bad = "//@ mode: compile-pass\n//@ bogus-key: 1\nmachine M { start state S {} }\n";
        assert!(parse_directives(bad).is_err());

        let with_str = "//@ mode: compile-pass\nmachine M { start state S { entry { print \"//~ ERROR\"; } } }\n";
        let d = parse_directives(with_str).expect("string literal not treated as //~");
        assert!(d.diag_expectations.is_empty());
    }
}
