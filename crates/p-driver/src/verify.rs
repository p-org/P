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

impl ObligationStatus {
    pub fn is_failure(&self) -> bool {
        matches!(
            self,
            Self::Counterexample | Self::ReconstructFailed | Self::Unknown | Self::Error
        )
    }

    pub fn as_label(&self) -> &'static str {
        match self {
            Self::Proved => "proved",
            Self::Manual => "manual",
            Self::Counterexample => "counterexample",
            Self::ReconstructFailed => "reconstruct-failed",
            Self::Unknown => "unknown",
            Self::Error => "error",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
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

    /// Renders a concise, deterministic human-readable summary of this verification report.
    pub fn render_text(&self) -> String {
        use std::fmt::Write as _;

        let mut out = String::new();
        let status = if self.ok { "PASS" } else { "FAIL" };
        let checker = if self.leanchecker_ok { "ok" } else { "failed" };
        let _ = writeln!(
            out,
            "p verify [{}] module={} mode={} leanchecker={}",
            status, self.module, self.mode, checker
        );
        let _ = writeln!(
            out,
            "  obligations: {} proved, {} manual, {} failed ({} trusting solver / crushSorry)",
            self.proved_count, self.manual_count, self.failed_count, self.crush_sorry_count
        );
        let _ = writeln!(
            out,
            "  assumptions: integer_semantics={}, transport={}",
            self.assumptions.integer_semantics, self.assumptions.transport
        );
        for ob in &self.obligations {
            let mark = if ob.status.is_failure() { "x" } else { "ok" };
            let loc = match (&ob.source_file, ob.source_line) {
                (Some(file), Some(line)) => format!(" [{file}:{line}]"),
                (Some(file), None) => format!(" [{file}]"),
                _ => String::new(),
            };
            let _ = writeln!(
                out,
                "  [{} {}] {}{}",
                mark,
                ob.status.as_label(),
                ob.name,
                loc
            );
            if let Some(ref detail) = ob.detail
                && !detail.is_empty()
            {
                for line in detail.lines() {
                    let _ = writeln!(out, "      {line}");
                }
            }
        }
        for diag in &self.diagnostics {
            let code = diag.code.as_deref().unwrap_or("V0103");
            if let Some(ref sp) = diag.span {
                let _ = writeln!(
                    out,
                    "  {}[{}] {}:{}:{}: {}",
                    diag.severity.as_str(),
                    code,
                    sp.file,
                    sp.line,
                    sp.col,
                    diag.message
                );
            } else {
                let _ = writeln!(
                    out,
                    "  {}[{}]: {}",
                    diag.severity.as_str(),
                    code,
                    diag.message
                );
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verify_report_json_has_schema_and_assumptions() {
        let mut report = VerifyReport::new("DistributedLock");
        report.ok = true;
        report.leanchecker_ok = true;
        report.proved_count = 1;
        report.obligations.push(VerifyObligation {
            name: "base_safety".to_string(),
            status: ObligationStatus::Proved,
            detail: Some("[norm]".to_string()),
            source_file: Some("PSrc/Lock.p".to_string()),
            source_line: Some(12),
        });

        let json = report.to_json_pretty();
        let val: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(val["schema_version"], 1);
        assert_eq!(val["ok"], true);
        assert_eq!(val["leanchecker_ok"], true);
        assert_eq!(val["assumptions"]["integer_semantics"], "unbounded_Z");
        assert_eq!(val["assumptions"]["transport"], "fifo");
        assert_eq!(val["obligations"][0]["status"], "proved");
        assert_eq!(val["obligations"][0]["source_file"], "PSrc/Lock.p");
        assert_eq!(val["obligations"][0]["source_line"], 12);

        let text = report.render_text();
        assert!(text.contains("PASS"));
        assert!(text.contains("unbounded_Z"));
        assert!(text.contains("PSrc/Lock.p:12"));
    }
}
