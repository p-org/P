//! Pure zero-I/O `p observe` report formatting & in-memory observation helpers (Specialist `W3-C`).

use p_observe_core::ObserveReport;

/// Renders an [`ObserveReport`] as pretty JSON (`schema_version = 1`).
pub fn render_observe_json(report: &ObserveReport) -> String {
    serde_json::to_string_pretty(report).unwrap_or_else(|_| "{}".to_string())
}
