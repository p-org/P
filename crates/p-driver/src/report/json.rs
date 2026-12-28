//! Pure JSON (`--json`) and streaming NDJSON (`--ndjson`) views over [`CheckReport`] and
//! [`ProgressEvent`] (Contract 2, `schema_version = 1`).

use p_checker::{CHECK_SCHEMA_VERSION, CheckReport, ProgressEvent};
use serde::Serialize;

/// Renders canonical Contract 2 `CheckReport` v1 as pretty JSON.
pub fn render_check_json(report: &CheckReport) -> String {
    serde_json::to_string_pretty(report).expect("CheckReport serialization cannot fail")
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

/// Renders the final single-line NDJSON result (`"type": "result"` + flattened `CheckReport` v1).
pub fn render_ndjson_final(report: &CheckReport) -> String {
    let line = NdjsonResultLine {
        kind: "result",
        report,
    };
    serde_json::to_string(&line).expect("CheckReport NDJSON serialization cannot fail")
}
