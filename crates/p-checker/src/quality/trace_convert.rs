//! Converts traced `p-vm` replay into canonical [`ExecutionTrace`] and [`BugSummary`] (Contract 2).

use std::sync::Arc;

use p_diag::JsonSpan;
use p_ir::p_sema::Temperature;
use p_span::{SourceMap, Span};
use p_vm::code::Code;
use p_vm::replay::{CoverageSnapshot, CoverageTracker, TraceEvent, TraceEventKind, TraceRecorder};
use p_vm::runtime::{MachineStage, Runtime, RuntimeConfig};
use p_vm::{ForeignRegistry, MachineInstanceId, StepAction, VmError, VmStepper};

use crate::quality::shrink::classify_vm_error;
use crate::report::{BugCategory, BugSummary, ExecutionTrace, TraceStep};

/// Maximum number of trace steps embedded directly in `BugSummary::shrunk_trace_summary`.
const MAX_SUMMARY_STEPS: usize = 50;

/// Replays `actions` with tracing and coverage enabled, returning the canonical
/// [`ExecutionTrace`], [`BugSummary`], and [`CoverageSnapshot`].
#[allow(clippy::too_many_arguments)]
pub fn replay_for_bug_report(
    code: Arc<Code>,
    plan_idx: usize,
    registry: Arc<ForeignRegistry>,
    runtime_config: RuntimeConfig,
    liveness_threshold: usize,
    test_case: &str,
    seed: u64,
    actions: &[StepAction],
    original_steps: usize,
    expected_category: BugCategory,
    fallback_message: &str,
    sm: Option<&SourceMap>,
) -> (ExecutionTrace, BugSummary, CoverageSnapshot) {
    let mut rt = match Runtime::new_with_observers(
        Arc::clone(&code),
        plan_idx,
        Arc::clone(&registry),
        runtime_config,
        Some(TraceRecorder::new(test_case)),
        Some(CoverageTracker::new()),
    ) {
        Ok(rt) => rt,
        Err(err) => {
            let category = classify_vm_error(&err).unwrap_or(expected_category);
            let message = format_vm_error(&code, None, &err);
            let step = TraceStep {
                step: 0,
                kind: "error".to_string(),
                machine: "Runtime".to_string(),
                state: None,
                event: None,
                target: None,
                payload: None,
                detail: Some(message.clone()),
            };
            let trace = ExecutionTrace {
                test_case: test_case.to_string(),
                seed,
                steps: vec![step.clone()],
            };
            let summary = BugSummary {
                category,
                message,
                failing_machine: None,
                state: None,
                event: None,
                sender: None,
                span: None,
                shrunk_steps: 0,
                original_steps,
                shrunk_trace_summary: vec![step],
                full_trace_path: None,
            };
            return (trace, summary, CoverageSnapshot::default());
        }
    };

    let mut liveness = crate::quality::shrink::LivenessTracker::new(&rt);
    let mut triggered_err: Option<VmError> = None;
    let mut liveness_by_threshold: Option<(MachineInstanceId, usize)> = None;
    let mut executed_steps = 0usize;

    for &action in actions {
        match rt.step(action) {
            Ok(meta) => {
                executed_steps += 1;
                if let Some((mon_id, streak)) = liveness.observe(&rt, &meta.cold_visited_monitors)
                    && streak >= liveness_threshold
                {
                    liveness_by_threshold = Some((mon_id, streak));
                    break;
                }
            }
            Err(err) => {
                executed_steps += 1;
                triggered_err = Some(err);
                break;
            }
        }
    }

    let recorded = rt
        .take_trace()
        .map(TraceRecorder::into_trace)
        .unwrap_or_default();
    let cov = rt.take_coverage().map(|c| c.snapshot()).unwrap_or_default();

    let mut steps = convert_recorded_events(&code, &rt, &recorded.events);

    let (category, message, failing_machine, state, event, sender, raw_span) = if let Some(
        ref err,
    ) = triggered_err
    {
        extract_vm_error_details(&code, &rt, &recorded.events, err, expected_category)
    } else if liveness_by_threshold.is_some()
        || (expected_category != BugCategory::Deadlock
            && rt.enabled_actions().is_empty()
            && rt.has_hot_monitor())
    {
        let (m_label, st_name, sp) = if let Some((mon_id, _)) = liveness_by_threshold {
            let (st, span) = instance_state_and_span(&code, &rt, mon_id);
            (Some(format_instance(&rt, mon_id)), st, span)
        } else {
            find_hot_monitor_info(&code, &rt)
        };
        let msg = if let Some((_, hot_streak)) = liveness_by_threshold {
            match (&m_label, &st_name) {
                (Some(m), Some(s)) => format!(
                    "Liveness violation: monitor {m} remained in hot state '{s}' for {hot_streak} consecutive steps (threshold {liveness_threshold})"
                ),
                _ => format!(
                    "Liveness violation: monitor remained in hot state for {hot_streak} consecutive steps (threshold {liveness_threshold})"
                ),
            }
        } else {
            match (&m_label, &st_name) {
                (Some(m), Some(s)) => format!(
                    "Liveness violation: monitor {m} ended in hot state '{s}' at termination"
                ),
                _ => "Liveness violation: monitor ended in hot state at termination".to_string(),
            }
        };
        steps.push(TraceStep {
            step: executed_steps,
            kind: "error".to_string(),
            machine: m_label.clone().unwrap_or_else(|| "Monitor".to_string()),
            state: st_name.clone(),
            event: None,
            target: None,
            payload: None,
            detail: Some(msg.clone()),
        });
        (
            BugCategory::LivenessViolation,
            msg,
            m_label,
            st_name,
            None,
            None,
            sp,
        )
    } else if rt.enabled_actions().is_empty() && rt.is_deadlocked() {
        let (m_label, st_name, sp) = find_deadlocked_machine_info(&code, &rt);
        let msg = match (&m_label, &st_name) {
            (Some(m), Some(s)) => {
                format!("Deadlock detected: machine {m} is stuck in state '{s}'")
            }
            _ => "Deadlock detected: no enabled actions remain".to_string(),
        };
        steps.push(TraceStep {
            step: executed_steps,
            kind: "error".to_string(),
            machine: m_label.clone().unwrap_or_else(|| "System".to_string()),
            state: st_name.clone(),
            event: None,
            target: None,
            payload: None,
            detail: Some(msg.clone()),
        });
        (BugCategory::Deadlock, msg, m_label, st_name, None, None, sp)
    } else {
        let msg = fallback_message.to_string();
        steps.push(TraceStep {
            step: executed_steps,
            kind: "error".to_string(),
            machine: "System".to_string(),
            state: None,
            event: None,
            target: None,
            payload: None,
            detail: Some(msg.clone()),
        });
        (expected_category, msg, None, None, None, None, None)
    };

    let json_span = raw_span.and_then(|sp| span_to_json(sp, sm));
    let summary_steps = compact_summary_steps(&steps);

    let trace = ExecutionTrace {
        test_case: test_case.to_string(),
        seed,
        steps,
    };
    let summary = BugSummary {
        category,
        message,
        failing_machine,
        state,
        event,
        sender,
        span: json_span,
        shrunk_steps: actions.len(),
        original_steps,
        shrunk_trace_summary: summary_steps,
        full_trace_path: None,
    };

    (trace, summary, cov)
}

fn compact_summary_steps(steps: &[TraceStep]) -> Vec<TraceStep> {
    if steps.len() <= MAX_SUMMARY_STEPS {
        return steps.to_vec();
    }
    let head = 10usize;
    let tail = MAX_SUMMARY_STEPS - head;
    let mut out = Vec::with_capacity(MAX_SUMMARY_STEPS);
    out.extend_from_slice(&steps[..head]);
    out.extend_from_slice(&steps[steps.len() - tail..]);
    out
}

fn span_to_json(span: Span, sm: Option<&SourceMap>) -> Option<JsonSpan> {
    if span.is_dummy() {
        return None;
    }
    let sm = sm?;
    let start = sm.location(span)?;
    let end = sm.end_location(span)?;
    Some(JsonSpan {
        file: start.file,
        line: start.line,
        col: start.col,
        end_line: end.line,
        end_col: end.col,
    })
}

fn format_instance(rt: &Runtime, id: MachineInstanceId) -> String {
    match rt.machine_name(id) {
        Some(name) => format!("{name}({})", id.0),
        None => format!("Machine({})", id.0),
    }
}

fn instance_state_and_span(
    code: &Code,
    rt: &Runtime,
    id: MachineInstanceId,
) -> (Option<String>, Option<Span>) {
    let raw = id.0 as usize;
    if raw < rt.monitors().len() {
        let mon = &rt.monitors()[raw];
        let mdef = &code.machines[mon.machine_id as usize];
        let st = &mdef.states[mon.state as usize];
        return (Some(st.name.to_string()), Some(st.span));
    }
    let idx = raw - rt.monitors().len();
    if let Some(m) = rt.machines().get(idx) {
        let mdef = &code.machines[m.machine_id as usize];
        let st = &mdef.states[m.state as usize];
        return (Some(st.name.to_string()), Some(st.span));
    }
    (None, None)
}

pub fn find_hot_monitor_info(
    code: &Code,
    rt: &Runtime,
) -> (Option<String>, Option<String>, Option<Span>) {
    for mon in rt.monitors() {
        let mdef = &code.machines[mon.machine_id as usize];
        if mdef.kind == p_ir::p_sema::MachineKind::Scenario {
            continue;
        }
        let st = &mdef.states[mon.state as usize];
        if st.temperature == Temperature::Hot {
            return (
                Some(format!("{}({})", mdef.name, mon.id.0)),
                Some(st.name.to_string()),
                Some(st.span),
            );
        }
    }
    (None, None, None)
}

pub fn find_deadlocked_machine_info(
    code: &Code,
    rt: &Runtime,
) -> (Option<String>, Option<String>, Option<Span>) {
    for m in rt.machines() {
        if m.halted {
            continue;
        }
        let blocked = matches!(m.stage, MachineStage::WaitingReceive { .. });
        if blocked {
            let mdef = &code.machines[m.machine_id as usize];
            let st = &mdef.states[m.state as usize];
            return (
                Some(format!("{}({})", mdef.name, m.id.0)),
                Some(st.name.to_string()),
                Some(st.span),
            );
        }
    }
    (None, None, None)
}

#[allow(clippy::type_complexity)]
fn extract_vm_error_details(
    code: &Code,
    rt: &Runtime,
    events: &[TraceEvent],
    err: &VmError,
    fallback_category: BugCategory,
) -> (
    BugCategory,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<Span>,
) {
    let category = classify_vm_error(err).unwrap_or(fallback_category);
    let message = format_vm_error(code, Some(rt), err);

    let (machine_id, mut state, mut event) = match err {
        VmError::AssertionFailed { machine, .. } => (Some(*machine), None, None),
        VmError::UnhandledEvent {
            machine,
            state,
            event,
        } => (Some(*machine), Some(state.clone()), Some(event.clone())),
        VmError::NullTarget { machine } => (Some(*machine), None, None),
        VmError::QueueOverflow { machine } => (Some(*machine), None, None),
        VmError::Deadlock | VmError::InvalidOperation(_) => (None, None, None),
    };

    let failing_machine = machine_id.map(|id| format_instance(rt, id));
    let mut span = None;
    if let Some(id) = machine_id {
        let (st, sp) = instance_state_and_span(code, rt, id);
        if state.is_none() {
            state = st;
        }
        span = sp;
    }

    // Look back through recent trace events for sender, event, and most specific span.
    let mut sender: Option<String> = None;
    for ev in events.iter().rev() {
        if span.is_none() && ev.span.is_some_and(|s| !s.is_dummy()) {
            span = ev.span;
        }
        match &ev.kind {
            TraceEventKind::DequeueEvent {
                machine_id: mid,
                sender: s,
                event_name,
                ..
            }
            | TraceEventKind::ReceiveEvent {
                machine_id: mid,
                sender: s,
                event_name,
                ..
            } if machine_id.is_none() || machine_id == Some(*mid) => {
                if event.is_none() {
                    event = Some(event_name.clone());
                }
                if sender.is_none() {
                    sender = s.map(|sid| format_instance(rt, sid));
                }
                if ev.span.is_some_and(|sp| !sp.is_dummy()) {
                    span = ev.span;
                }
                break;
            }
            TraceEventKind::SendEvent {
                sender: s,
                target,
                event_name,
                ..
            } if machine_id == Some(*target) => {
                if event.is_none() {
                    event = Some(event_name.clone());
                }
                if sender.is_none() {
                    sender = Some(format_instance(rt, *s));
                }
                if ev.span.is_some_and(|sp| !sp.is_dummy()) {
                    span = ev.span;
                }
                break;
            }
            TraceEventKind::RaiseEvent {
                machine_id: mid,
                event_name,
                ..
            } if machine_id == Some(*mid) => {
                if event.is_none() {
                    event = Some(event_name.clone());
                }
                if ev.span.is_some_and(|sp| !sp.is_dummy()) {
                    span = ev.span;
                }
                break;
            }
            _ => {}
        }
    }

    (
        category,
        message,
        failing_machine,
        state,
        event,
        sender,
        span,
    )
}

pub fn format_vm_error(code: &Code, rt: Option<&Runtime>, err: &VmError) -> String {
    let fmt_m = |id: MachineInstanceId| -> String {
        if let Some(r) = rt {
            format_instance(r, id)
        } else {
            let _ = code;
            format!("Machine({})", id.0)
        }
    };
    match err {
        VmError::AssertionFailed { machine, message } => {
            if message.is_empty() {
                format!("Assertion failed in {}", fmt_m(*machine))
            } else {
                format!("Assertion failed in {}: {message}", fmt_m(*machine))
            }
        }
        VmError::UnhandledEvent {
            machine,
            state,
            event,
        } => {
            format!(
                "Machine {} in state {state} received unhandled event {event}",
                fmt_m(*machine)
            )
        }
        VmError::NullTarget { machine } => {
            format!(
                "Machine {} attempted to send an event to a null target",
                fmt_m(*machine)
            )
        }
        VmError::Deadlock => "Deadlock detected: no enabled actions remain".to_string(),
        VmError::QueueOverflow { machine } => {
            format!("Event queue overflow in machine {}", fmt_m(*machine))
        }
        VmError::InvalidOperation(msg) => msg.clone(),
    }
}

fn non_null_payload(p: &str) -> Option<String> {
    if p.is_empty() || p == "null" {
        None
    } else {
        Some(p.to_string())
    }
}

fn convert_recorded_events(code: &Code, rt: &Runtime, events: &[TraceEvent]) -> Vec<TraceStep> {
    let mut out = Vec::with_capacity(events.len());
    for ev in events {
        let step = ev.step as usize;
        let ts = match &ev.kind {
            TraceEventKind::CreateMonitor {
                monitor_name,
                monitor_id,
            } => TraceStep {
                step,
                kind: "create_monitor".to_string(),
                machine: format!("{monitor_name}({})", monitor_id.0),
                state: None,
                event: None,
                target: None,
                payload: None,
                detail: None,
            },
            TraceEventKind::CreateMachine {
                creator,
                machine_name,
                machine_id,
                payload,
            } => TraceStep {
                step,
                kind: "create".to_string(),
                machine: format!("{machine_name}({})", machine_id.0),
                state: None,
                event: None,
                target: None,
                payload: non_null_payload(payload),
                detail: creator.map(|c| format!("created by {}", format_instance(rt, c))),
            },
            TraceEventKind::StateEntry {
                machine_name,
                machine_id,
                state_name,
                payload,
            } => TraceStep {
                step,
                kind: "state_entry".to_string(),
                machine: format!("{machine_name}({})", machine_id.0),
                state: Some(state_name.clone()),
                event: None,
                target: None,
                payload: payload.as_deref().and_then(non_null_payload),
                detail: None,
            },
            TraceEventKind::StateExit {
                machine_name,
                machine_id,
                state_name,
            } => TraceStep {
                step,
                kind: "state_exit".to_string(),
                machine: format!("{machine_name}({})", machine_id.0),
                state: Some(state_name.clone()),
                event: None,
                target: None,
                payload: None,
                detail: None,
            },
            TraceEventKind::SendEvent {
                sender,
                sender_name,
                target,
                target_name,
                event_name,
                payload,
            } => TraceStep {
                step,
                kind: "send".to_string(),
                machine: format!("{sender_name}({})", sender.0),
                state: None,
                event: Some(event_name.clone()),
                target: Some(format!("{target_name}({})", target.0)),
                payload: non_null_payload(payload),
                detail: None,
            },
            TraceEventKind::DequeueEvent {
                machine_name,
                machine_id,
                sender,
                event_name,
                payload,
            } => TraceStep {
                step,
                kind: "dequeue".to_string(),
                machine: format!("{machine_name}({})", machine_id.0),
                state: None,
                event: Some(event_name.clone()),
                target: None,
                payload: non_null_payload(payload),
                detail: sender.map(|s| format!("from {}", format_instance(rt, s))),
            },
            TraceEventKind::ReceiveEvent {
                machine_name,
                machine_id,
                sender,
                event_name,
                payload,
            } => TraceStep {
                step,
                kind: "receive".to_string(),
                machine: format!("{machine_name}({})", machine_id.0),
                state: None,
                event: Some(event_name.clone()),
                target: None,
                payload: non_null_payload(payload),
                detail: sender.map(|s| format!("from {}", format_instance(rt, s))),
            },
            TraceEventKind::RaiseEvent {
                machine_name,
                machine_id,
                event_name,
                payload,
            } => TraceStep {
                step,
                kind: "raise".to_string(),
                machine: format!("{machine_name}({})", machine_id.0),
                state: None,
                event: Some(event_name.clone()),
                target: None,
                payload: non_null_payload(payload),
                detail: None,
            },
            TraceEventKind::GotoState {
                machine_name,
                machine_id,
                from_state,
                to_state,
                payload,
            } => TraceStep {
                step,
                kind: "goto".to_string(),
                machine: format!("{machine_name}({})", machine_id.0),
                state: Some(to_state.clone()),
                event: None,
                target: None,
                payload: payload.as_deref().and_then(non_null_payload),
                detail: Some(format!("from {from_state}")),
            },
            TraceEventKind::Announce {
                sender,
                sender_name,
                event_name,
                payload,
            } => TraceStep {
                step,
                kind: "announce".to_string(),
                machine: format!("{sender_name}({})", sender.0),
                state: None,
                event: Some(event_name.clone()),
                target: None,
                payload: non_null_payload(payload),
                detail: None,
            },
            TraceEventKind::MonitorTransition {
                monitor_name,
                monitor_id,
                event_name,
                from_state,
                to_state,
                payload,
            } => TraceStep {
                step,
                kind: "monitor_transition".to_string(),
                machine: format!("{monitor_name}({})", monitor_id.0),
                state: Some(to_state.clone()),
                event: Some(event_name.clone()),
                target: None,
                payload: non_null_payload(payload),
                detail: Some(format!("from {from_state}")),
            },
            TraceEventKind::Choose {
                machine_name,
                machine_id,
                bound,
                chosen,
                value,
            } => TraceStep {
                step,
                kind: "choose".to_string(),
                machine: format!("{machine_name}({})", machine_id.0),
                state: None,
                event: None,
                target: None,
                payload: Some(value.clone()),
                detail: Some(format!("choice {chosen}/{bound}")),
            },
            TraceEventKind::Print {
                machine_name,
                machine_id,
                message,
            } => TraceStep {
                step,
                kind: "print".to_string(),
                machine: format!("{machine_name}({})", machine_id.0),
                state: None,
                event: None,
                target: None,
                payload: None,
                detail: Some(message.clone()),
            },
            TraceEventKind::Halt {
                machine_name,
                machine_id,
            } => TraceStep {
                step,
                kind: "halt".to_string(),
                machine: format!("{machine_name}({})", machine_id.0),
                state: None,
                event: None,
                target: None,
                payload: None,
                detail: None,
            },
            TraceEventKind::Error { error } => {
                let (m_label, st_name, ev_name) = match error {
                    VmError::AssertionFailed { machine, .. }
                    | VmError::NullTarget { machine }
                    | VmError::QueueOverflow { machine } => {
                        let (st, _) = instance_state_and_span(code, rt, *machine);
                        (format_instance(rt, *machine), st, None)
                    }
                    VmError::UnhandledEvent {
                        machine,
                        state,
                        event,
                    } => (
                        format_instance(rt, *machine),
                        Some(state.clone()),
                        Some(event.clone()),
                    ),
                    VmError::Deadlock | VmError::InvalidOperation(_) => {
                        ("System".to_string(), None, None)
                    }
                };
                TraceStep {
                    step,
                    kind: "error".to_string(),
                    machine: m_label,
                    state: st_name,
                    event: ev_name,
                    target: None,
                    payload: None,
                    detail: Some(format_vm_error(code, Some(rt), error)),
                }
            }
        };
        out.push(ts);
    }
    out
}
