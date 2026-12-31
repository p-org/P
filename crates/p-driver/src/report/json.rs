//! Pure JSON (`--json`) and streaming NDJSON (`--ndjson`) views over [`CheckReport`] and
//! [`ProgressEvent`] (Contract 2, `schema_version = 3`).

use p_checker::{CHECK_SCHEMA_VERSION, CheckReport, CheckRunReport, ProgressEvent};
use serde::Serialize;

/// Renders the reports of all selected tests as one pretty JSON document.
pub fn render_check_json(reports: Vec<CheckReport>) -> String {
    serde_json::to_string_pretty(&CheckRunReport::new(reports))
        .expect("CheckReport serialization cannot fail")
}

#[derive(Serialize)]
struct NdjsonProgressLine<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    schema_version: u32,
    #[serde(flatten)]
    progress: &'a ProgressEvent,
}

#[derive(Serialize)]
struct NdjsonResultLine<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    #[serde(flatten)]
    report: &'a CheckReport,
}

/// Renders a single-line NDJSON progress update (`"type": "progress"`).
pub fn render_ndjson_progress(event: &ProgressEvent) -> String {
    let line = NdjsonProgressLine {
        kind: "progress",
        schema_version: CHECK_SCHEMA_VERSION,
        progress: event,
    };
    serde_json::to_string(&line).expect("ProgressEvent NDJSON serialization cannot fail")
}

/// Renders the final single-line NDJSON result (`"type": "result"` + flattened `CheckReport`).
pub fn render_ndjson_final(report: &CheckReport) -> String {
    let line = NdjsonResultLine {
        kind: "result",
        report,
    };
    serde_json::to_string(&line).expect("CheckReport NDJSON serialization cannot fail")
}
