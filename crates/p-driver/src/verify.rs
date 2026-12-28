//! Pure zero-I/O `p verify` report data model (Contract 3, `schema_version = 1`).
//!
//! Must NEVER import `p-backend-plean` or any OS I/O crate.

use p_diag::JsonDiagnostic;
use serde::{Deserialize, Serialize};

use crate::JSON_SCHEMA_VERSION;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct VerifyAssumptions {
    pub integer_semantics: String,
    pub transport: String,
}

impl Default for VerifyAssumptions {
    fn default() -> Self {
        Self {
            integer_semantics: "unbounded_Z".to_string(),
            transport: "fifo".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ObligationStatus {
    Proved,
    Manual,
    Counterexample,
    ReconstructFailed,
    Unknown,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerifyObligation {
    pub name: String,
    pub status: ObligationStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_file: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_line: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerifyReport {
    pub schema_version: u32,
    pub ok: bool,
    pub module: String,
    pub mode: String,
    pub leanchecker_ok: bool,
    pub proved_count: usize,
    pub manual_count: usize,
    pub failed_count: usize,
    pub crush_sorry_count: usize,
    pub assumptions: VerifyAssumptions,
    pub obligations: Vec<VerifyObligation>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub diagnostics: Vec<JsonDiagnostic>,
}

impl VerifyReport {
    pub fn new(module: impl Into<String>) -> Self {
        Self {
            schema_version: JSON_SCHEMA_VERSION,
            ok: false,
            module: module.into(),
            mode: "auto".to_string(),
            leanchecker_ok: false,
            proved_count: 0,
            manual_count: 0,
            failed_count: 0,
            crush_sorry_count: 0,
            assumptions: VerifyAssumptions::default(),
            obligations: Vec::new(),
            diagnostics: Vec::new(),
        }
    }

    pub fn to_json_pretty(&self) -> String {
        serde_json::to_string_pretty(self).expect("VerifyReport serialization cannot fail")
    }
}
