//! Pure zero-I/O `p observe` report formatting & in-memory observation helpers (Specialist `W3-C`).

use std::fmt::Write as _;

use p_observe_core::{MonitorVerdict, ObserveReport};

/// Renders an [`ObserveReport`] as pretty JSON (`schema_version = 1`).
pub fn render_observe_json(report: &ObserveReport) -> String {
    serde_json::to_string_pretty(report).unwrap_or_else(|_| "{}".to_string())
}

/// Renders an [`ObserveReport`] as a clean human-readable CLI summary.
pub fn render_observe_text(report: &ObserveReport) -> String {
    let mut out = String::new();
    let status = if report.ok { "PASSED" } else { "FAILED" };
    let _ = writeln!(out, "PObserve {status}");
    let _ = writeln!(out, "  events processed : {}", report.events_processed);
    let _ = writeln!(out, "  partitions       : {}", report.partitions);
    let _ = writeln!(
        out,
        "  monitors         : {}",
        if report.monitors.is_empty() {
            "<none>".to_string()
        } else {
            report.monitors.join(", ")
        }
    );

    if !report.verdicts.is_empty() {
        let mut ok_count = 0usize;
        let mut hot = Vec::new();
        let mut satisfied = Vec::new();
        let mut unsatisfied = Vec::new();

        for v in &report.verdicts {
            match v {
                MonitorVerdict::Ok { .. } => ok_count += 1,
                MonitorVerdict::HotAtEnd {
                    monitor,
                    state,
                    partition,
                } => hot.push((monitor, state, partition.as_deref())),
                MonitorVerdict::ScenarioSatisfied {
                    monitor,
                    state,
                    partition,
                } => satisfied.push((monitor, state, partition.as_deref())),
                MonitorVerdict::ScenarioUnsatisfied {
                    monitor,
                    state,
                    partition,
                } => unsatisfied.push((monitor, state, partition.as_deref())),
            }
        }

        let _ = writeln!(
            out,
            "  verdicts         : {} ok, {} hot-at-end, {} scenario-satisfied, {} scenario-unsatisfied",
            ok_count,
            hot.len(),
            satisfied.len(),
            unsatisfied.len()
        );

        for (monitor, state, part) in hot {
            match part {
                Some(p) => {
                    let _ = writeln!(
                        out,
                        "  [LIVENESS] monitor '{monitor}' (partition '{p}') ended in hot state '{state}'"
                    );
                }
                None => {
                    let _ = writeln!(
                        out,
                        "  [LIVENESS] monitor '{monitor}' ended in hot state '{state}'"
                    );
                }
            }
        }
        for (monitor, state, part) in satisfied {
            match part {
                Some(p) => {
                    let _ = writeln!(
                        out,
                        "  [SCENARIO OK] '{monitor}' (partition '{p}') reached cold state '{state}'"
                    );
                }
                None => {
                    let _ = writeln!(
                        out,
                        "  [SCENARIO OK] '{monitor}' reached cold state '{state}'"
                    );
                }
            }
        }
        for (monitor, state, part) in unsatisfied {
            match part {
                Some(p) => {
                    let _ = writeln!(
                        out,
                        "  [SCENARIO UNSATISFIED] '{monitor}' (partition '{p}') ended in state '{state}'"
                    );
                }
                None => {
                    let _ = writeln!(
                        out,
                        "  [SCENARIO UNSATISFIED] '{monitor}' ended in state '{state}'"
                    );
                }
            }
        }
    }

    if !report.errors.is_empty() {
        let _ = writeln!(out, "Violations ({}):", report.errors.len());
        for (i, err) in report.errors.iter().enumerate() {
            let _ = write!(
                out,
                "  {}. [{} @ {}] on event '{}' (index {})",
                i + 1,
                err.monitor,
                err.state,
                err.event,
                err.event_index
            );
            if let Some(ref p) = err.partition {
                let _ = write!(out, " [partition={p}]");
            }
            if let Some(ts) = err.timestamp_ns {
                let _ = write!(out, " [ts={ts}]");
            }
            let _ = writeln!(out, ": {}", err.message);
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use p_observe_core::{MonitorError, OBSERVE_SCHEMA_VERSION};

    #[test]
    fn renders_text_and_json_observe_reports() {
        let report = ObserveReport {
            schema_version: OBSERVE_SCHEMA_VERSION,
            ok: false,
            events_processed: 42,
            partitions: 4,
            monitors: vec!["BankBalanceIsAlwaysCorrect".to_string()],
            errors: vec![MonitorError {
                monitor: "BankBalanceIsAlwaysCorrect".to_string(),
                state: "WaitForWithDrawReqAndResp".to_string(),
                event: "eWithDrawResp".to_string(),
                message: "Bank is lying!".to_string(),
                partition: Some("acct-1".to_string()),
                event_index: 17,
                timestamp_ns: Some(123456),
            }],
            verdicts: vec![MonitorVerdict::HotAtEnd {
                monitor: "GuaranteedWithDrawProgress".to_string(),
                state: "PendingReqs".to_string(),
                partition: Some("acct-2".to_string()),
            }],
        };

        let text = render_observe_text(&report);
        assert!(text.contains("PObserve FAILED"));
        assert!(text.contains("events processed : 42"));
        assert!(text.contains("Bank is lying!"));
        assert!(text.contains("[partition=acct-1]"));
        assert!(text.contains("[LIVENESS]"));

        let json = render_observe_json(&report);
        let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed["schema_version"], 1);
        assert_eq!(parsed["ok"], false);
    }
}
