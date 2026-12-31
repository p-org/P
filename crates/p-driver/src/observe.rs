//! Pure zero-I/O `p observe` report formatting & in-memory observation helpers (Specialist `W3-C`).

use std::fmt::Write as _;

use p_observe_core::{MonitorError, MonitorVerdict, ObserveReport, ObserveVerdict};

/// Renders an [`ObserveReport`] as pretty JSON.
pub fn render_observe_json(report: &ObserveReport) -> String {
    serde_json::to_string_pretty(report).unwrap_or_else(|_| "{}".to_string())
}

/// Renders an [`ObserveReport`] as a clean human-readable CLI summary.
pub fn render_observe_text(report: &ObserveReport) -> String {
    let mut out = String::new();
    let status = match report.verdict {
        ObserveVerdict::Pass => "PASSED",
        ObserveVerdict::Violation => "FAILED",
        ObserveVerdict::Inconclusive => "INCONCLUSIVE",
    };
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

    render_violations(&mut out, "Violations", &report.errors);
    render_violations(
        &mut out,
        "Unconfirmed violations, which a problem below may have caused",
        &report.unconfirmed,
    );
    if !report.problems.is_empty() {
        let _ = writeln!(out, "Problems with the log ({}):", report.problems.len());
        for (i, problem) in report.problems.iter().enumerate() {
            let _ = write!(out, "  {}. {}", i + 1, problem.message);
            if problem.count > 1 {
                let _ = write!(out, " [and {} more like this]", problem.count - 1);
            }
            let _ = writeln!(out);
        }
    }
    for note in &report.notes {
        let _ = writeln!(out, "Note: {note}");
    }

    out
}

fn render_violations(out: &mut String, title: &str, violations: &[MonitorError]) {
    if violations.is_empty() {
        return;
    }
    let _ = writeln!(out, "{title} ({}):", violations.len());
    for (i, err) in violations.iter().enumerate() {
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

#[cfg(test)]
mod tests {
    use super::*;
    use p_observe_core::{LogProblem, OBSERVE_SCHEMA_VERSION, ProblemKind};

    fn failing_report() -> ObserveReport {
        ObserveReport {
            schema_version: OBSERVE_SCHEMA_VERSION,
            verdict: ObserveVerdict::Violation,
            ok: false,
            events_processed: 42,
            duplicates_dropped: 0,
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
            unconfirmed: Vec::new(),
            problems: Vec::new(),
            verdicts: vec![MonitorVerdict::HotAtEnd {
                monitor: "GuaranteedWithDrawProgress".to_string(),
                state: "PendingReqs".to_string(),
                partition: Some("acct-2".to_string()),
            }],
            notes: Vec::new(),
        }
    }

    #[test]
    fn renders_text_and_json_observe_reports() {
        let report = failing_report();
        let text = render_observe_text(&report);
        assert!(text.contains("PObserve FAILED"));
        assert!(text.contains("events processed : 42"));
        assert!(text.contains("Bank is lying!"));
        assert!(text.contains("[partition=acct-1]"));
        assert!(text.contains("[LIVENESS]"));

        let json = render_observe_json(&report);
        let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed["schema_version"], 2);
        assert_eq!(parsed["verdict"], "violation");
        assert_eq!(parsed["ok"], false);
    }

    #[test]
    fn a_run_with_a_problem_is_neither_passed_nor_failed() {
        let mut report = failing_report();
        report.verdict = ObserveVerdict::Inconclusive;
        report.unconfirmed = std::mem::take(&mut report.errors);
        report.problems = vec![LogProblem {
            kind: ProblemKind::UnknownEvent,
            message: "the P program does not declare 'eWithdrawl' (bank.jsonl:7)".to_string(),
            count: 3,
            monitor: None,
            input: Some("bank.jsonl".to_string()),
            line: Some(7),
            event_index: Some(6),
        }];
        report.notes = vec!["1 event(s) dropped".to_string()];

        let text = render_observe_text(&report);
        assert!(text.contains("PObserve INCONCLUSIVE"), "{text}");
        assert!(!text.contains("\nViolations"), "{text}");
        assert!(text.contains("Unconfirmed violations"), "{text}");
        assert!(
            text.contains("does not declare 'eWithdrawl' (bank.jsonl:7) [and 2 more like this]"),
            "{text}"
        );
        assert!(text.contains("Note: 1 event(s) dropped"), "{text}");

        let json: serde_json::Value = serde_json::from_str(&render_observe_json(&report)).unwrap();
        assert_eq!(json["verdict"], "inconclusive");
        assert_eq!(json["problems"][0]["kind"], "unknown_event");
    }
}
