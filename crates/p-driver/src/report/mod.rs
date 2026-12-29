//! Pure view renderers over canonical `p_checker::CheckReport` & `ExecutionTrace`.
//!
//! All 4 views (text, JSON/NDJSON, Mermaid `sequenceDiagram`, and legacy PChecker logs)
//! are 100% pure functions with zero filesystem or console I/O.

pub mod json;
pub mod legacy;
pub mod mermaid;
pub mod text;

pub use crate::report::json::{render_check_json, render_ndjson_final, render_ndjson_progress};
pub use crate::report::legacy::{
    LegacyCheckArtifacts, render_legacy_outputs, render_legacy_outputs_with_strategy,
};
pub use crate::report::mermaid::{render_mermaid_sequence, sanitize_mermaid_label};
pub use crate::report::text::render_check_text;
