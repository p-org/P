//! Deterministic 4-space indentation-aware Rust source writer (strictly zero I/O).

pub(crate) struct RustWriter {
    buf: String,
    indent: usize,
}

impl RustWriter {
    pub(crate) fn new() -> Self {
        Self {
            buf: String::with_capacity(4096),
            indent: 0,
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
            return;
        }
        for _ in 0..self.indent {
            self.buf.push_str("    ");
        }
        self.buf.push_str(text);
        self.buf.push('\n');
    }

    /// Appends the output of another writer.
    pub(crate) fn raw(&mut self, text: &str) {
        self.buf.push_str(text);
    }

    pub(crate) fn blank(&mut self) {
        if !self.buf.ends_with("\n\n") && !self.buf.is_empty() {
            self.buf.push('\n');
        }
    }

    pub(crate) fn block(&mut self, header: &str, f: impl FnOnce(&mut Self)) {
        self.writeln(&format!("{header} {{"));
        self.indent();
        f(self);
        self.dedent();
        self.writeln("}");
    }

    pub(crate) fn finish(self) -> String {
        self.buf
    }
}
