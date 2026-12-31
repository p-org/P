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
    #[serde(skip_serializing_if = "Option::is_none")]
    project: Option<&'a str>,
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

/// Renders a single-line NDJSON progress update (`"type": "progress"`). `project` is the name of a
/// project with a `p.toml`.
pub fn render_ndjson_progress(event: &ProgressEvent, project: Option<&str>) -> String {
    let line = NdjsonProgressLine {
        kind: "progress",
        schema_version: CHECK_SCHEMA_VERSION,
        project,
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
