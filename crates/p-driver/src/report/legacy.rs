//! Pure legacy PChecker output renderer (`<tc>_0_0.txt`, `<tc>_0_0.trace.json`,
//! `<tc>.coverage.txt`) matching `Tst/CorrectLogs/` conventions for backward compatibility.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

use p_checker::{CheckReport, CoverageSummary, ExecutionTrace, TraceStep};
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
    render_legacy_outputs_with_strategy(report, trace, None)
}

/// Renders legacy `.txt`, `.trace.json`, and `.coverage.txt` artifacts using an explicit
/// strategy label (matching `Tst/CorrectLogs/` `'random' strategy.` conventions).
pub fn render_legacy_outputs_with_strategy(
    report: &CheckReport,
    trace: Option<&ExecutionTrace>,
    strategy: Option<&str>,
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

    let strategy_label = strategy.unwrap_or(report.mode.as_str());
    let txt = render_legacy_txt(report, steps, strategy_label);
    let trace_json = render_legacy_trace_json(report, steps);
    let coverage_txt = render_legacy_coverage_txt(report, steps);

    LegacyCheckArtifacts {
        txt,
        trace_json,
        coverage_txt,
    }
}

fn render_legacy_txt(report: &CheckReport, steps: &[TraceStep], strategy_label: &str) -> String {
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
        let _ = writeln!(
            out,
            "<StrategyLog> Found bug using '{}' strategy.",
            strategy_label
        );
    }
    let _ = writeln!(out, "<StrategyLog> Checking statistics:");
    let _ = writeln!(
        out,
        "<StrategyLog> Found {} bug{}.",
        report.bugs_found,
        if report.bugs_found == 1 { "" } else { "s" }
    );
    let _ = writeln!(out, "<StrategyLog> Scheduling statistics:");
    if let Some(states) = report.exploration.states {
        let _ = writeln!(
            out,
            "<StrategyLog> Explored {states} state{}",
            plural(states)
        );
    }
    let schedules = report.schedules_explored;
    if schedules > 0 || report.exploration.states.is_none() {
        let s = plural(schedules);
        let _ = writeln!(out, "<StrategyLog> Explored {schedules} schedule{s}");
        let _ = writeln!(out, "<StrategyLog> Explored {schedules} timeline{s}");
    }
    if report.schedules_explored > 0 && report.bugs_found > 0 {
        let pct = ((report.bugs_found as f64) * 100.0 / (report.schedules_explored as f64))
            .clamp(0.0, 100.0);
        let _ = writeln!(out, "<StrategyLog> Found {:.2}% buggy schedules.", pct);
    }
    if report.bug.is_none() {
        for note in report.notes() {
            let _ = writeln!(out, "<StrategyLog> {note}");
        }
    }

    out
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

fn encode_legacy_payload(payload: Option<&str>) -> Value {
    let Some(raw) = payload else {
        return Value::String("null".to_string());
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "null" {
        return Value::String("null".to_string());
    }
    if trimmed == "true" {
        return Value::Bool(true);
    }
    if trimmed == "false" {
        return Value::Bool(false);
    }
    if let Ok(i) = trimmed.parse::<i64>() {
        return json!(i);
    }
    if let Ok(f) = trimmed.parse::<f64>()
        && f.is_finite()
    {
        return json!(f);
    }
    Value::String(raw.to_string())
}

fn render_legacy_trace_json(report: &CheckReport, steps: &[TraceStep]) -> String {
    let mut entries: Vec<Value> = Vec::with_capacity(steps.len() + 1);
    let mut clocks: BTreeMap<String, usize> = BTreeMap::new();

    for step in steps {
        let tick = clocks.entry(step.machine.clone()).or_insert(0);
        *tick += 1;
        let clock_val = json!(clocks);
        let payload_val = encode_legacy_payload(step.payload.as_deref());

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
                    "payload": payload_val,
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
                        "payload": payload_val,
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
                        "payload": payload_val,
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
                        "payload": payload_val,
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
                        "payload": payload_val,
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
                        "payload": payload_val,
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
                        "payload": payload_val,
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
                        "payload": payload_val,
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

    if let Some(bug) = &report.bug
        && !steps.iter().any(|s| s.kind == "error")
    {
        entries.push(json!({
            "type": "AssertionFailure",
            "details": {
                "log": bug.message,
                "error": bug.message,
                "payload": "null",
            },
        }));
    }

    serde_json::to_string_pretty(&entries).expect("legacy trace JSON serialization cannot fail")
}

#[derive(Default)]
struct StateEventCov {
    received: BTreeSet<String>,
    sent: BTreeSet<String>,
}

fn machine_base_name(label: &str) -> &str {
    label.split('(').next().unwrap_or(label).trim()
}

fn render_legacy_coverage_txt(report: &CheckReport, steps: &[TraceStep]) -> String {
    let unmeasured = CoverageSummary::default();
    let cov = report.coverage.as_ref().unwrap_or(&unmeasured);
    let mut out = String::new();

    // Collect per-machine, per-state received/sent events from the trace steps.
    let mut current_state: BTreeMap<String, String> = BTreeMap::new();
    let mut machine_states: BTreeMap<String, BTreeMap<String, StateEventCov>> = BTreeMap::new();

    for step in steps {
        let m_name = machine_base_name(&step.machine).to_string();
        if m_name.is_empty() {
            continue;
        }
        if let Some(st) = step.state.as_deref().filter(|s| !s.is_empty()) {
            current_state.insert(step.machine.clone(), st.to_string());
            machine_states
                .entry(m_name.clone())
                .or_default()
                .entry(st.to_string())
                .or_default();
        }
        let active_state = step
            .state
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| current_state.get(&step.machine).cloned());

        match step.kind.as_str() {
            "dequeue" | "receive" | "monitor_transition" => {
                if let (Some(st), Some(ev)) = (active_state, step.event.as_deref()) {
                    machine_states
                        .entry(m_name)
                        .or_default()
                        .entry(st)
                        .or_default()
                        .received
                        .insert(ev.to_string());
                }
            }
            "send" | "raise" | "announce" => {
                if let (Some(st), Some(ev)) = (active_state, step.event.as_deref()) {
                    machine_states
                        .entry(m_name)
                        .or_default()
                        .entry(st)
                        .or_default()
                        .sent
                        .insert(ev.to_string());
                }
            }
            _ => {}
        }
    }

    let covered_events: usize = machine_states
        .values()
        .flat_map(|states| states.values())
        .map(|s| s.received.len() + s.sent.len())
        .sum();
    let uncovered_handlers = cov.uncovered_handlers.len();
    let event_cov_pct = if covered_events + uncovered_handlers == 0 {
        cov.statements_pct
    } else {
        (covered_events as f64) * 100.0 / ((covered_events + uncovered_handlers) as f64)
    };

    let _ = writeln!(out, "Total event coverage: {:.1}%", event_cov_pct);
    let _ = writeln!(out, "Total statement coverage: {:.1}%", cov.statements_pct);
    let _ = writeln!(out, "Total branch coverage: {:.1}%", cov.branches_pct);
    let _ = writeln!(out, "============================");

    for (machine_name, states) in &machine_states {
        let _ = writeln!(out, "StateMachine: {machine_name}");
        let _ = writeln!(out, "==================");
        let m_uncov = cov
            .uncovered_handlers
            .iter()
            .filter(|h| h.starts_with(&format!("{machine_name}.")))
            .count();
        let m_cov: usize = states
            .values()
            .map(|s| s.received.len() + s.sent.len())
            .sum();
        let m_pct = if m_cov + m_uncov == 0 {
            100.0
        } else {
            (m_cov as f64) * 100.0 / ((m_cov + m_uncov) as f64)
        };
        let _ = writeln!(out, "Event coverage: {:.1}%", m_pct);
        let _ = writeln!(out);
        for (state_name, ec) in states {
            let s_uncov = cov
                .uncovered_handlers
                .iter()
                .filter(|h| h.starts_with(&format!("{machine_name}.{state_name}.")))
                .count();
            let s_cov = ec.received.len() + ec.sent.len();
            let s_pct = if s_cov + s_uncov == 0 {
                100.0
            } else {
                (s_cov as f64) * 100.0 / ((s_cov + s_uncov) as f64)
            };
            let _ = writeln!(out, "\tState: {state_name}");
            let _ = writeln!(out, "\t\tState event coverage: {:.1}%", s_pct);
            if !ec.received.is_empty() {
                let list: Vec<&str> = ec.received.iter().map(String::as_str).collect();
                let _ = writeln!(out, "\t\tEvents received: {}", list.join(", "));
            }
            if !ec.sent.is_empty() {
                let list: Vec<&str> = ec.sent.iter().map(String::as_str).collect();
                let _ = writeln!(out, "\t\tEvents sent: {}", list.join(", "));
            }
            let _ = writeln!(out);
        }
    }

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
