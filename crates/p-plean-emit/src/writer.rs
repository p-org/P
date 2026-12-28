//! Line-tracking deterministic Lean 4 source writer with `-- @p-span` marker recording.

use p_span::{SourceMap, Span};

use crate::SpanMarker;

/// Deterministic indentation-aware writer that tracks 1-indexed Lean line numbers
/// and records [`SpanMarker`] entries for `-- @p-span <file>:<line>:<col>` comments.
pub(crate) struct LeanWriter<'a> {
    sm: &'a SourceMap,
    emit_span_markers: bool,
    buf: String,
    indent: usize,
    line: u32,
    markers: Vec<SpanMarker>,
}

impl<'a> LeanWriter<'a> {
    pub(crate) fn new(sm: &'a SourceMap, emit_span_markers: bool) -> Self {
        Self {
            sm,
            emit_span_markers,
            buf: String::with_capacity(4096),
            indent: 0,
            line: 1,
            markers: Vec::new(),
        }
    }

    pub(crate) fn indent(&mut self) {
        self.indent += 1;
    }

    pub(crate) fn dedent(&mut self) {
        self.indent = self.indent.saturating_sub(1);
    }

    pub(crate) fn writeln(&mut self, text: &str) {
        if text.is_empty() {
            self.buf.push('\n');
            self.line += 1;
            return;
        }
        for _ in 0..self.indent {
            self.buf.push_str("  ");
        }
        self.buf.push_str(text);
        self.buf.push('\n');
        self.line += 1;
    }

    pub(crate) fn blank(&mut self) {
        if !self.buf.ends_with("\n\n") && !self.buf.is_empty() {
            self.buf.push('\n');
            self.line += 1;
        }
    }

    /// Emits a `-- @p-span <file>:<line>:<col>` marker comment and records its Lean line.
    pub(crate) fn span_marker(&mut self, label: impl Into<String>, span: Span) {
        if !self.emit_span_markers || span.is_dummy() {
            return;
        }
        let Some(loc) = self.sm.location(span) else {
            return;
        };
        let lean_line = self.line;
        self.markers.push(SpanMarker {
            lean_line,
            label: label.into(),
            span,
        });
        self.writeln(&format!("-- @p-span {}:{}:{}", loc.file, loc.line, loc.col));
    }

    pub(crate) fn finish(self) -> (String, Vec<SpanMarker>) {
        (self.buf, self.markers)
    }
}
