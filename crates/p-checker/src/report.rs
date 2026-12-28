//! Canonical `CheckReport` and `ExecutionTrace` IR (Contract 2, `schema_version = 1`).
//!
//! Single data model rendered by 4 pure views (text, `--json`/`--ndjson`, Mermaid, `--legacy-output`).

use p_diag::{JsonDiagnostic, JsonSpan};
use serde::{Deserialize, Serialize};

pub const CHECK_SCHEMA_VERSION: u32 = 1;

/// Exact bug categories aligned with `Src/PeasyAI` (no regex scraping).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BugCategory {
    NullTarget,
    UnhandledEvent,
    AssertionFailure,
    Deadlock,
    LivenessViolation,
    QueueOverflow,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TraceStep {
    pub step: usize,
    pub kind: String,
    pub machine: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub state: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub event: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub target: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub payload: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ExecutionTrace {
    pub test_case: String,
    pub seed: u64,
    pub steps: Vec<TraceStep>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BugSummary {
    pub category: BugCategory,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub failing_machine: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub state: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub event: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub sender: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub span: Option<JsonSpan>,
    pub shrunk_steps: usize,
    pub original_steps: usize,
    pub shrunk_trace_summary: Vec<TraceStep>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub full_trace_path: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CoverageSummary {
    pub statements_pct: f64,
    pub branches_pct: f64,
    pub uncovered_handlers: Vec<String>,
    pub uncovered_states: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckReport {
    pub schema_version: u32,
    pub ok: bool,
    pub test_case: String,
    pub mode: String,
    pub schedules_explored: usize,
    pub bugs_found: usize,
    pub lints: Vec<JsonDiagnostic>,
    pub bug: Option<BugSummary>,
    pub coverage: CoverageSummary,
    pub scenarios: Option<serde_json::Value>,
}

impl CheckReport {
    pub fn passed(test_case: impl Into<String>, schedules_explored: usize) -> Self {
        Self {
            schema_version: CHECK_SCHEMA_VERSION,
            ok: true,
            test_case: test_case.into(),
            mode: "bugfinding".to_string(),
            schedules_explored,
            bugs_found: 0,
            lints: Vec::new(),
            bug: None,
            coverage: CoverageSummary::default(),
            scenarios: None,
        }
    }
}
