//! Pure legacy PChecker output renderer (`<tc>_0_0.txt`, `<tc>_0_0.trace.json`,
//! `<tc>.coverage.txt`) matching `Tst/CorrectLogs/` conventions for backward compatibility.

use std::collections::BTreeMap;
use std::fmt::Write;

use p_checker::{CheckReport, ExecutionTrace, TraceStep};
use serde_json::{Value, json};

/// Pure in-memory legacy PChecker artifacts written only when `--legacy-output` is requested.
#[derive(Debug, Clone)]
pub struct LegacyCheckArtifacts {
    pub txt: String,
    pub trace_json: String,
    pub coverage_txt: String,
}

/// Renders legacy `.txt`, `.trace.json`, and `.coverage.txt` artifacts from canonical IR.
pub fn render_legacy_outputs(
    report: &CheckReport,
    trace: Option<&ExecutionTrace>,
) -> LegacyCheckArtifacts {
    let steps: &[TraceStep] = trace
        .map(|t| t.steps.as_slice())
        .or_else(|| {
            report
                .bug
                .as_ref()
                .map(|b| b.shrunk_trace_summary.as_slice())
        })
        .unwrap_or(&[]);

    let txt = render_legacy_txt(report, steps);
    let trace_json = render_legacy_trace_json(steps);
    let coverage_txt = render_legacy_coverage_txt(report);

    LegacyCheckArtifacts {
        txt,
        trace_json,
        coverage_txt,
    }
}

fn render_legacy_txt(report: &CheckReport, steps: &[TraceStep]) -> String {
    let mut out = String::new();
    for step in steps {
        match step.kind.as_str() {
            "create_monitor" => {
                let _ = writeln!(out, "<CreateLog> Monitor '{}' was created.", step.machine);
            }
            "create" => {
                let _ = writeln!(out, "<CreateLog> '{}' was created.", step.machine);
            }
            "state_entry" => {
                let st = step.state.as_deref().unwrap_or("?");
                let _ = writeln!(out, "<StateLog> {} enters state '{}'.", step.machine, st);
            }
            "state_exit" => {
                let st = step.state.as_deref().unwrap_or("?");
                let _ = writeln!(out, "<StateLog> {} exits state '{}'.", step.machine, st);
            }
            "send" => {
                let ev = step.event.as_deref().unwrap_or("?");
                let tgt = step.target.as_deref().unwrap_or("?");
                match &step.payload {
                    Some(p) => {
                        let _ = writeln!(
                            out,
                            "<SendLog> '{}' sent event '{} with payload ({})' to '{}'.",
                            step.machine, ev, p, tgt
                        );
                    }
                    None => {
                        let _ = writeln!(
                            out,
                            "<SendLog> '{}' sent event '{}' to '{}'.",
                            step.machine, ev, tgt
                        );
                    }
                }
            }
            "dequeue" | "receive" => {
                let ev = step.event.as_deref().unwrap_or("?");
                match &step.payload {
                    Some(p) => {
                        let _ = writeln!(
                            out,
                            "<DequeueLog> '{}' dequeued event '{} with payload ({})'.",
                            step.machine, ev, p
                        );
                    }
                    None => {
                        let _ = writeln!(
                            out,
                            "<DequeueLog> '{}' dequeued event '{}'.",
                            step.machine, ev
                        );
                    }
                }
            }
            "raise" => {
                let ev = step.event.as_deref().unwrap_or("?");
                let st = step.state.as_deref().unwrap_or("");
                match &step.payload {
                    Some(p) => {
                        let _ = writeln!(
                            out,
                            "<RaiseLog> '{}' raised event '{} with payload ({})' in state '{}'.",
                            step.machine, ev, p, st
                        );
                    }
                    None => {
                        let _ = writeln!(
                            out,
                            "<RaiseLog> '{}' raised event '{}' in state '{}'.",
                            step.machine, ev, st
                        );
                    }
                }
            }
            "goto" => {
                let st = step.state.as_deref().unwrap_or("?");
                let _ = writeln!(
                    out,
                    "<GotoLog> {} is transitioning to state '{}'.",
                    step.machine, st
                );
            }
            "announce" => {
                let ev = step.event.as_deref().unwrap_or("?");
                let _ = writeln!(
                    out,
                    "<AnnounceLog> '{}' announced event '{}'.",
                    step.machine, ev
                );
            }
            "monitor_transition" => {
                let ev = step.event.as_deref().unwrap_or("?");
                let st = step.state.as_deref().unwrap_or("?");
                let _ = writeln!(
                    out,
                    "<MonitorLog> {} processed event '{}' and moved to state '{}'.",
                    step.machine, ev, st
                );
            }
            "print" => {
                let msg = step.detail.as_deref().unwrap_or("");
                let _ = writeln!(out, "<PrintLog> {msg}");
            }
            "halt" => {
                let _ = writeln!(out, "<HaltLog> {} halted.", step.machine);
            }
            "error" => {
                let msg = step.detail.as_deref().unwrap_or("error");
                let _ = writeln!(out, "<ErrorLog> {msg}");
            }
            _ => {}
        }
    }

    if let Some(bug) = &report.bug {
        if !steps.iter().any(|s| s.kind == "error") {
            let _ = writeln!(out, "<ErrorLog> {}", bug.message);
        }
        let _ = writeln!(out, "<StrategyLog> Found bug using '{}' mode.", report.mode);
    }
    let _ = writeln!(out, "<StrategyLog> Checking statistics:");
    let _ = writeln!(
        out,
        "<StrategyLog> Found {} bug{}.",
        report.bugs_found,
        if report.bugs_found == 1 { "" } else { "s" }
    );
    let _ = writeln!(out, "<StrategyLog> Scheduling statistics:");
    let _ = writeln!(
        out,
        "<StrategyLog> Explored {} schedule{}",
        report.schedules_explored,
        if report.schedules_explored == 1 {
            ""
        } else {
            "s"
        }
    );

    out
}

fn render_legacy_trace_json(steps: &[TraceStep]) -> String {
    let mut entries: Vec<Value> = Vec::with_capacity(steps.len());
    let mut clocks: BTreeMap<String, usize> = BTreeMap::new();

    for step in steps {
        let tick = clocks.entry(step.machine.clone()).or_insert(0);
        *tick += 1;
        let clock_val = json!(clocks);

        let (entry_type, details) = match step.kind.as_str() {
            "create_monitor" => (
                "CreateMonitor",
                json!({
                    "log": format!("Monitor '{}' was created.", step.machine),
                    "id": step.machine,
                    "clock": clock_val,
                }),
            ),
            "create" => (
                "CreateStateMachine",
                json!({
                    "log": format!("'{}' was created.", step.machine),
                    "id": step.machine,
                    "payload": step.payload.as_deref().unwrap_or("null"),
                    "clock": clock_val,
                }),
            ),
            "state_entry" => {
                let st = step.state.as_deref().unwrap_or("");
                (
                    "StateTransition",
                    json!({
                        "log": format!("{} enters state '{}'.", step.machine, st),
                        "id": step.machine,
                        "state": st,
                        "payload": step.payload.as_deref().unwrap_or("null"),
                        "isEntry": true,
                        "clock": clock_val,
                    }),
                )
            }
            "state_exit" => {
                let st = step.state.as_deref().unwrap_or("");
                (
                    "StateTransition",
                    json!({
                        "log": format!("{} exits state '{}'.", step.machine, st),
                        "id": step.machine,
                        "state": st,
                        "payload": "null",
                        "isEntry": false,
                        "clock": clock_val,
                    }),
                )
            }
            "send" => {
                let ev = step.event.as_deref().unwrap_or("");
                let tgt = step.target.as_deref().unwrap_or("");
                (
                    "SendEvent",
                    json!({
                        "log": format!("'{}' sent event '{}' to '{}'.", step.machine, ev, tgt),
                        "sender": step.machine,
                        "target": tgt,
                        "event": ev,
                        "payload": step.payload.as_deref().unwrap_or("null"),
                        "clock": clock_val,
                    }),
                )
            }
            "dequeue" | "receive" => {
                let ev = step.event.as_deref().unwrap_or("");
                (
                    "DequeueEvent",
                    json!({
                        "log": format!("'{}' dequeued event '{}'.", step.machine, ev),
                        "id": step.machine,
                        "event": ev,
                        "payload": step.payload.as_deref().unwrap_or("null"),
                        "clock": clock_val,
                    }),
                )
            }
            "raise" => {
                let ev = step.event.as_deref().unwrap_or("");
                (
                    "RaiseEvent",
                    json!({
                        "log": format!("'{}' raised event '{}'.", step.machine, ev),
                        "id": step.machine,
                        "event": ev,
                        "state": step.state.as_deref().unwrap_or(""),
                        "payload": step.payload.as_deref().unwrap_or("null"),
                        "clock": clock_val,
                    }),
                )
            }
            "goto" => {
                let st = step.state.as_deref().unwrap_or("");
                (
                    "GotoState",
                    json!({
                        "log": format!("{} is transitioning to state '{}'.", step.machine, st),
                        "id": step.machine,
                        "state": st,
                        "payload": step.payload.as_deref().unwrap_or("null"),
                        "clock": clock_val,
                    }),
                )
            }
            "announce" => {
                let ev = step.event.as_deref().unwrap_or("");
                (
                    "Announce",
                    json!({
                        "log": format!("'{}' announced event '{}'.", step.machine, ev),
                        "id": step.machine,
                        "event": ev,
                        "payload": step.payload.as_deref().unwrap_or("null"),
                        "clock": clock_val,
                    }),
                )
            }
            "monitor_transition" => {
                let ev = step.event.as_deref().unwrap_or("");
                let st = step.state.as_deref().unwrap_or("");
                (
                    "MonitorProcessEvent",
                    json!({
                        "log": format!("{} processed '{}' -> '{}'.", step.machine, ev, st),
                        "id": step.machine,
                        "event": ev,
                        "state": st,
                        "payload": step.payload.as_deref().unwrap_or("null"),
                        "clock": clock_val,
                    }),
                )
            }
            "print" => (
                "Print",
                json!({
                    "log": step.detail.as_deref().unwrap_or(""),
                    "id": step.machine,
                    "clock": clock_val,
                }),
            ),
            "halt" => (
                "Halt",
                json!({
                    "log": format!("{} halted.", step.machine),
                    "id": step.machine,
                    "clock": clock_val,
                }),
            ),
            "error" => {
                let msg = step.detail.as_deref().unwrap_or("error");
                (
                    "AssertionFailure",
                    json!({
                        "log": msg,
                        "error": msg,
                        "id": step.machine,
                        "state": step.state.as_deref().unwrap_or(""),
                        "event": step.event.as_deref().unwrap_or(""),
                        "payload": "null",
                    }),
                )
            }
            other => (
                "Step",
                json!({
                    "log": format!("{other}: {}", step.machine),
                    "id": step.machine,
                    "detail": step.detail.as_deref().unwrap_or(""),
                    "clock": clock_val,
                }),
            ),
        };

        entries.push(json!({
            "type": entry_type,
            "details": details,
        }));
    }

    serde_json::to_string_pretty(&entries).expect("legacy trace JSON serialization cannot fail")
}

fn render_legacy_coverage_txt(report: &CheckReport) -> String {
    let cov = &report.coverage;
    let mut out = String::new();
    let _ = writeln!(out, "Total statement coverage: {:.1}%", cov.statements_pct);
    let _ = writeln!(out, "Total branch coverage: {:.1}%", cov.branches_pct);
    let _ = writeln!(out, "============================");
    let _ = writeln!(out, "TestCase: {}", report.test_case);
    let _ = writeln!(out, "==================");
    if cov.uncovered_states.is_empty() {
        let _ = writeln!(out, "Uncovered states: (none)");
    } else {
        let _ = writeln!(out, "Uncovered states:");
        for s in &cov.uncovered_states {
            let _ = writeln!(out, "\t{s}");
        }
    }
    if cov.uncovered_handlers.is_empty() {
        let _ = writeln!(out, "Uncovered handlers: (none)");
    } else {
        let _ = writeln!(out, "Uncovered handlers:");
        for h in &cov.uncovered_handlers {
            let _ = writeln!(out, "\t{h}");
        }
    }
    out
}
