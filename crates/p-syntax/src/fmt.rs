//! Idempotent, lossless comment-preserving canonical P formatter over `Ast` and `TriviaMap`
//! (Specialist `W4-B`).

use p_diag::Diagnostic;

/// Canonical formatting options for `p fmt`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FormatOptions {
    pub indent_width: usize,
    pub max_width: usize,
}

impl Default for FormatOptions {
    fn default() -> Self {
        Self {
            indent_width: 4,
            max_width: 100,
        }
    }
}

/// Formats P source code losslessly (stub to be implemented by `W4-B`).
pub fn format_p(src: &str, _opts: &FormatOptions) -> Result<String, Vec<Diagnostic>> {
    Ok(src.to_string())
}
