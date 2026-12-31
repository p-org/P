#![forbid(unsafe_code)]
//! Multi-label diagnostics, rustc-style snippet rendering, and structured JSON output.

pub mod codes;
mod suggest;

pub use suggest::did_you_mean;

/// The library that comes with `p`. Every file can use its names, such as `std.Timer`.
pub const STD: &str = "std";

use p_span::{SourceMap, Span};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Error,
    Warning,
    Note,
}

impl Severity {
    pub fn as_str(self) -> &'static str {
        match self {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Note => "note",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LabelStyle {
    Primary,
    Secondary,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Label {
    pub span: Span,
    pub style: LabelStyle,
    pub message: Option<String>,
}

impl Label {
    pub fn primary(span: Span) -> Self {
        Self {
            span,
            style: LabelStyle::Primary,
            message: None,
        }
    }

    pub fn primary_with(span: Span, msg: impl Into<String>) -> Self {
        Self {
            span,
            style: LabelStyle::Primary,
            message: Some(msg.into()),
        }
    }

    pub fn secondary(span: Span, msg: impl Into<String>) -> Self {
        Self {
            span,
            style: LabelStyle::Secondary,
            message: Some(msg.into()),
        }
    }
}

/// A structured compiler or checker diagnostic with primary/secondary spans and actionable help.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub severity: Severity,
    pub code: Option<&'static str>,
    pub message: String,
    pub labels: Vec<Label>,
    pub help: Option<String>,
}

impl Diagnostic {
    pub fn error(span: Span, message: impl Into<String>) -> Self {
        let mut labels = Vec::new();
        if !span.is_dummy() {
            labels.push(Label::primary(span));
        }
        Self {
            severity: Severity::Error,
            code: None,
            message: message.into(),
            labels,
            help: None,
        }
    }

    pub fn bare_error(message: impl Into<String>) -> Self {
        Self {
            severity: Severity::Error,
            code: None,
            message: message.into(),
            labels: Vec::new(),
            help: None,
        }
    }

    pub fn bare_warning(message: impl Into<String>) -> Self {
        Self {
            severity: Severity::Warning,
            ..Self::bare_error(message)
        }
    }

    pub fn warning(span: Span, message: impl Into<String>) -> Self {
        let mut labels = Vec::new();
        if !span.is_dummy() {
            labels.push(Label::primary(span));
        }
        Self {
            severity: Severity::Warning,
            code: None,
            message: message.into(),
            labels,
            help: None,
        }
    }

    pub fn with_code(mut self, code: &'static str) -> Self {
        self.code = Some(code);
        self
    }

    pub fn with_label(mut self, label: Label) -> Self {
        if !label.span.is_dummy() {
            self.labels.push(label);
        }
        self
    }

    pub fn with_secondary(self, span: Span, msg: impl Into<String>) -> Self {
        self.with_label(Label::secondary(span, msg))
    }

    pub fn with_help(mut self, help: impl Into<String>) -> Self {
        self.help = Some(help.into());
        self
    }

    /// `with_help`, if there is something to say.
    pub fn with_hint(self, hint: Option<impl Into<String>>) -> Self {
        match hint {
            Some(hint) => self.with_help(hint),
            None => self,
        }
    }

    pub fn primary_span(&self) -> Option<Span> {
        self.labels
            .iter()
            .find(|l| l.style == LabelStyle::Primary && !l.span.is_dummy())
            .or_else(|| self.labels.iter().find(|l| !l.span.is_dummy()))
            .map(|l| l.span)
    }

    /// Renders a concise one-line diagnostic (`[file:line:col] message`).
    pub fn render_short(&self, sm: &SourceMap) -> String {
        match self.primary_span().and_then(|s| sm.location(s)) {
            Some(loc) => format!("[{loc}] {}", self.message),
            None => self.message.clone(),
        }
    }

    /// Renders a multi-label rustc-style annotated snippet.
    pub fn render_pretty(&self, sm: &SourceMap) -> String {
        let mut out = match self.code {
            Some(c) => format!("{}[{c}]: {}\n", self.severity.as_str(), self.message),
            None => format!("{}: {}\n", self.severity.as_str(), self.message),
        };

        let valid_labels: Vec<&Label> = self
            .labels
            .iter()
            .filter(|l| !l.span.is_dummy() && sm.get(l.span.file).is_some())
            .collect();

        if valid_labels.is_empty() {
            if let Some(h) = &self.help {
                out.push_str(&format!("  = help: {h}\n"));
            }
            return out;
        }

        // Compute gutter width across all labeled lines.
        let mut max_line = 1u32;
        for l in &valid_labels {
            let f = sm.file(l.span.file);
            let (line, _) = f.line_col(l.span.start);
            max_line = max_line.max((line + 1).min(f.line_count()));
        }
        let width = max_line.to_string().len();
        let pad = " ".repeat(width);

        for (idx, label) in valid_labels.iter().enumerate() {
            let f = sm.file(label.span.file);
            let (line, col) = f.line_col(label.span.start);
            let arrow = if idx == 0 { "-->" } else { ":::" };
            out.push_str(&format!("{pad} {arrow} {}:{line}:{col}\n", f.name));
            out.push_str(&format!("{pad} |\n"));

            let first = if idx == 0 {
                line.saturating_sub(1).max(1)
            } else {
                line
            };
            let last = if idx == 0 {
                (line + 1).min(f.line_count())
            } else {
                line
            };

            for n in first..=last {
                let text = f.line_text(n);
                out.push_str(&format!("{n:>width$} | {text}\n"));
                if n == line {
                    let line_start = f.line_start_offset(n);
                    let from = (label.span.start as usize)
                        .saturating_sub(line_start)
                        .min(text.len());
                    let to = (label.span.end as usize)
                        .saturating_sub(line_start)
                        .clamp(from, text.len());
                    let indent: String = text[..from]
                        .chars()
                        .map(|c| if c == '\t' { '\t' } else { ' ' })
                        .collect();
                    let count = text[from..to].chars().count().max(1);
                    let ch = match label.style {
                        LabelStyle::Primary => '^',
                        LabelStyle::Secondary => '-',
                    };
                    let underline: String = std::iter::repeat_n(ch, count).collect();
                    match &label.message {
                        Some(msg) => out.push_str(&format!("{pad} | {indent}{underline} {msg}\n")),
                        None => out.push_str(&format!("{pad} | {indent}{underline}\n")),
                    }
                }
            }
        }

        if let Some(h) = &self.help {
            out.push_str(&format!("{pad} |\n{pad} = help: {h}\n"));
        }
        out
    }

    pub fn to_json(&self, sm: &SourceMap) -> JsonDiagnostic {
        let primary = self.primary_span().and_then(|sp| {
            let start = sm.location(sp)?;
            let end = sm.end_location(sp)?;
            Some(JsonSpan {
                file: start.file,
                line: start.line,
                col: start.col,
                end_line: end.line,
                end_col: end.col,
            })
        });
        let labels = self
            .labels
            .iter()
            .filter_map(|l| {
                let start = sm.location(l.span)?;
                let end = sm.end_location(l.span)?;
                Some(JsonLabel {
                    style: l.style,
                    file: start.file,
                    line: start.line,
                    col: start.col,
                    end_line: end.line,
                    end_col: end.col,
                    message: l.message.clone(),
                })
            })
            .collect();

        JsonDiagnostic {
            severity: self.severity,
            code: self.code.map(String::from),
            message: self.message.clone(),
            span: primary,
            labels,
            help: self.help.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonSpan {
    pub file: String,
    pub line: u32,
    pub col: u32,
    pub end_line: u32,
    pub end_col: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonLabel {
    pub style: LabelStyle,
    pub file: String,
    pub line: u32,
    pub col: u32,
    pub end_line: u32,
    pub end_col: u32,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonDiagnostic {
    pub severity: Severity,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub code: Option<String>,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub span: Option<JsonSpan>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub labels: Vec<JsonLabel>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub help: Option<String>,
}

/// Returned by [`DiagnosticBag::report`] in strict mode (`--strict-errors`) to abort early.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StrictAbort;

/// Multi-error diagnostic sink supporting both P 3.0+ collecting mode (default) and `--strict-errors`.
#[derive(Debug, Default)]
pub struct DiagnosticBag {
    pub diagnostics: Vec<Diagnostic>,
    pub continue_on_error: bool,
}

impl DiagnosticBag {
    pub fn new(continue_on_error: bool) -> Self {
        Self {
            diagnostics: Vec::new(),
            continue_on_error,
        }
    }

    pub fn has_errors(&self) -> bool {
        self.diagnostics
            .iter()
            .any(|d| d.severity == Severity::Error)
    }

    pub fn error_count(&self) -> usize {
        self.diagnostics
            .iter()
            .filter(|d| d.severity == Severity::Error)
            .count()
    }

    /// Records a diagnostic. Returns `Err(StrictAbort)` in strict mode to abort immediately.
    pub fn report(&mut self, diag: Diagnostic) -> Result<(), StrictAbort> {
        let is_err = diag.severity == Severity::Error;
        self.diagnostics.push(diag);
        if is_err && !self.continue_on_error {
            Err(StrictAbort)
        } else {
            Ok(())
        }
    }

    pub fn warn(&mut self, diag: Diagnostic) {
        self.diagnostics.push(diag);
    }

    /// Returns errors sorted stably by `(file, line, col)` with unlocated errors last.
    pub fn sorted_errors(&self, sm: &SourceMap) -> Vec<&Diagnostic> {
        let mut items: Vec<(usize, &Diagnostic)> = self
            .diagnostics
            .iter()
            .filter(|d| d.severity == Severity::Error)
            .enumerate()
            .collect();
        items.sort_by(|(ia, a), (ib, b)| {
            let ka = sort_key(a, sm);
            let kb = sort_key(b, sm);
            ka.cmp(&kb).then(ia.cmp(ib))
        });
        items.into_iter().map(|(_, d)| d).collect()
    }
}

fn sort_key(d: &Diagnostic, sm: &SourceMap) -> (String, u32, u32) {
    match d.primary_span().and_then(|s| sm.location(s)) {
        Some(loc) => (loc.file, loc.line, loc.col),
        None => ("\u{ffff}".to_string(), 0, 0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strict_mode_aborts_immediately_on_first_error() {
        let mut bag = DiagnosticBag::new(false);
        assert!(!bag.continue_on_error);
        assert!(!bag.has_errors());
        let res = bag.report(Diagnostic::bare_error("boom").with_code(codes::E_TYPE_MISMATCH));
        assert_eq!(res, Err(StrictAbort));
        assert!(bag.has_errors());
        assert_eq!(bag.error_count(), 1);
    }

    #[test]
    fn collecting_mode_appends_in_order() {
        let mut bag = DiagnosticBag::new(true);
        assert!(bag.continue_on_error);
        assert_eq!(bag.report(Diagnostic::bare_error("first")), Ok(()));
        assert_eq!(bag.report(Diagnostic::bare_error("second")), Ok(()));
        assert_eq!(bag.error_count(), 2);
        assert_eq!(bag.diagnostics[0].message, "first");
        assert_eq!(bag.diagnostics[1].message, "second");
    }
}
