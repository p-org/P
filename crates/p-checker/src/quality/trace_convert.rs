//! Converts traced `p-vm` replay into canonical [`ExecutionTrace`] and [`BugSummary`] (Contract 2).

use std::sync::Arc;

use p_diag::JsonSpan;
use p_ir::p_sema::Temperature;
use p_span::{SourceMap, Span};
use p_vm::code::Code;
use p_vm::replay::{CoverageSnapshot, CoverageTracker, TraceEvent, TraceEventKind, TraceRecorder};
use p_vm::runtime::{FailedStart, MachineStage, Runtime, RuntimeConfig};
use p_vm::{ForeignRegistry, MachineInstanceId, StepAction, VmError, VmStepper};

use crate::expectation::{expected, is_instance};
use crate::quality::shrink::{LivenessTracker, classify_vm_error};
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
    let begun = Runtime::begin(
        Arc::clone(&code),
        plan_idx,
        Arc::clone(&registry),
        runtime_config.for_replay(actions.len()),
        Some(TraceRecorder::new(test_case)),
        Some(CoverageTracker::new()),
    );
    let (mut rt, mut triggered_err) = match begun {
        Ok(rt) => (rt, None),
        Err(failed) => match *failed {
            FailedStart {
                error,
                run: Some(rt),
            } => (rt, Some(error)),
            FailedStart { error, run: None } => {
                let category = classify_vm_error(&error).bug().unwrap_or(expected_category);
                let message = format_vm_error(&code, None, &error);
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
                    property: None,
                };
                return (trace, summary, CoverageSnapshot::default());
            }
        },
    };

    let mut liveness = LivenessTracker::new(&rt);
    let mut stuck: Option<(MachineInstanceId, usize)> = None;
    let mut executed_steps = 0usize;
    // Nothing follows a failed start.
    let actions = if triggered_err.is_some() {
        &[]
    } else {
        actions
    };

    for &action in actions {
        match rt.step(action) {
            Ok(meta) => {
                executed_steps += 1;
                stuck = liveness
                    .observe(&rt, &meta)
                    .filter(|&(_, streak)| streak > liveness_threshold);
                if stuck.is_some() {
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
    let may_end = rt.may_end(&rt.enabled_actions());

    let (category, message, failing_machine, state, event, sender, raw_span) =
        if let Some(ref err) = triggered_err {
            extract_vm_error_details(&code, &rt, &recorded.events, err, expected_category)
        } else if stuck.is_some() || (may_end && rt.has_hot_monitor()) {
            let (m_label, st_name, sp) = match stuck {
                Some((id, _)) => {
                    let (st, sp) = instance_state_and_span(&code, &rt, id);
                    (Some(format_instance(&rt, id)), st, sp)
                }
                None => find_hot_monitor_info(&code, &rt),
            };
            let msg = if let Some((_, streak)) = stuck {
                stuck_hot_message(
                    m_label.as_deref(),
                    st_name.as_deref(),
                    streak,
                    liveness_threshold,
                )
            } else {
                hot_at_end_message(&code, &rt)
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
        } else if rt.is_deadlocked() {
            let (m_label, st_name, sp) = find_deadlocked_machine_info(&code, &rt);
            let msg = deadlock_message(&code, &rt);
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
        property: match &triggered_err {
            Some(VmError::PropertyViolated(violation)) => Some((&**violation).into()),
            _ => None,
        },
    };

    (trace, summary, cov)
}

/// Message for a spec that a fair schedule left hot for more than `threshold` steps.
pub(crate) fn stuck_hot_message(
    monitor: Option<&str>,
    state: Option<&str>,
    streak: usize,
    threshold: usize,
) -> String {
    let monitor = monitor.map(|m| format!(" {m}")).unwrap_or_default();
    let state = state
        .map(|s| format!(" (currently in '{s}')"))
        .unwrap_or_default();
    format!(
        "Liveness violation: monitor{monitor} was hot for {streak} steps without reaching a cold state{state}; the threshold is {threshold}"
    )
}

/// Describes where a run hit a limit: the error, and the machine that was running with its state.
pub(crate) fn limit_detail(
    code: &Code,
    rt: Option<&Runtime>,
    running: Option<MachineInstanceId>,
    err: &VmError,
) -> String {
    let what = format_vm_error(code, rt, err);
    // Before there is a machine, the last spec is starting.
    let spec = || rt.filter(|rt| rt.machines().is_empty())?.monitors().last();
    let running = running.or_else(|| Some(spec()?.id));
    match (rt, failing_machine(err), running) {
        (Some(rt), None, Some(id)) => match instance_state_and_span(code, rt, id).0 {
            Some(state) => {
                format!("{} was running in state '{state}'", format_instance(rt, id))
            }
            None => what,
        },
        _ => what,
    }
}

/// The machine that an error is about, if it names one.
pub(crate) fn failing_machine(err: &VmError) -> Option<MachineInstanceId> {
    match err {
        VmError::AssertionFailed { machine, .. }
        | VmError::UnhandledEvent { machine, .. }
        | VmError::NullTarget { machine }
        | VmError::QueueOverflow { machine } => Some(*machine),
        VmError::Deadlock | VmError::InvalidOperation(_) | VmError::PropertyViolated(_) => None,
    }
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

pub(crate) fn span_to_json(span: Span, sm: Option<&SourceMap>) -> Option<JsonSpan> {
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

pub(crate) fn format_instance(rt: &Runtime, id: MachineInstanceId) -> String {
    match rt.machine_name(id) {
        Some(name) => format!("{name}({})", id.0),
        None => format!("Machine({})", id.0),
    }
}

pub(crate) fn instance_state_and_span(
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
    // The one that the test expects comes first.
    let expected = expected(code, rt.plan_idx());
    let is_other = |m: MachineInstanceId| !expected.is_some_and(|it| is_instance(it, rt, m));
    let mut monitors: Vec<_> = rt.monitors().iter().collect();
    monitors.sort_by_key(|mon| is_other(mon.id));
    for mon in monitors {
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

/// Describes a run that ends while a spec is hot.
pub(crate) fn hot_at_end_message(code: &Code, rt: &Runtime) -> String {
    let mut text = match find_hot_monitor_info(code, rt) {
        (Some(m), Some(s), _) => {
            format!("Liveness violation: monitor {m} ended in hot state '{s}' at termination")
        }
        _ => "Liveness violation: monitor ended in hot state at termination".to_string(),
    };
    push_optional_steps(&mut text, rt);
    text
}

/// Names the plain actions that could still happen at the end of a run. One of them may be what
/// the run waited for.
fn push_optional_steps(text: &mut String, rt: &Runtime) {
    let mut names: Vec<String> = Vec::new();
    for action in rt.enabled_actions() {
        if let Some((_, code)) = rt.action_code(action) {
            let name = format!("`{}` of {}", code.name, format_instance(rt, action.actor()));
            if !names.contains(&name) {
                names.push(name);
            }
        }
    }
    if names.is_empty() {
        return;
    }
    let more = names.len().saturating_sub(3);
    names.truncate(3);
    text.push_str("; the run may stop here, because a plain action never has to happen: ");
    text.push_str(&names.join(", "));
    if more > 0 {
        text.push_str(&format!(" and {more} more"));
    }
    text.push_str(". Write `fair action` for one that must");
}

/// Describes a deadlock: which machine is stuck, what it waits for, and which steps could have
/// helped (SEMANTICS 9.3).
pub(crate) fn deadlock_message(code: &Code, rt: &Runtime) -> String {
    let mut text = stuck_message(code, rt);
    push_optional_steps(&mut text, rt);
    text
}

/// The part of [`deadlock_message`] that a shorter run with the same bug must have too.
pub(crate) fn stuck_message(code: &Code, rt: &Runtime) -> String {
    let (Some(machine), Some(state), _) = find_deadlocked_machine_info(code, rt) else {
        return "Deadlock detected: no enabled actions remain".to_string();
    };
    let mut text = format!("Deadlock detected: machine {machine} is stuck in state '{state}'");
    let cases = rt.machines().iter().find_map(|m| match &m.stage {
        MachineStage::WaitingReceive { cases, .. } if !m.halted => Some(cases),
        _ => None,
    });
    let mut events: Vec<&str> = Vec::new();
    for &event in cases.into_iter().flatten().flat_map(|case| &case.events) {
        let name = code.event_name(event);
        if !events.contains(&name) {
            events.push(name);
        }
    }
    if let Some((last, others)) = events.split_last() {
        text.push_str(", waiting in `receive` for ");
        if !others.is_empty() {
            text.push_str(&others.join(", "));
            text.push_str(" or ");
        }
        text.push_str(last);
    }
    text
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
    let category = classify_vm_error(err).bug().unwrap_or(fallback_category);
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
        VmError::PropertyViolated(violation) => {
            let none = || None;
            return (
                category,
                message,
                none(),
                none(),
                none(),
                none(),
                Some(violation.span),
            );
        }
        VmError::Deadlock | VmError::InvalidOperation(_) => (None, None, None),
    };
    // The place of the statement that failed. Without one, no code failed, for example because a
    // state has no handler for an event.
    let (at_fault, fault) = match events.last() {
        Some(TraceEvent {
            kind: TraceEventKind::Error { machine, .. },
            span,
            ..
        }) => (*machine, span.filter(|s| !s.is_dummy())),
        _ => (None, None),
    };
    let machine_id = machine_id.or(at_fault);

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
        fault.or(span),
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
        VmError::PropertyViolated(violation) => violation.message(),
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
                payload,
            } => TraceStep {
                step,
                kind: "create_monitor".to_string(),
                machine: format!("{monitor_name}({})", monitor_id.0),
                state: None,
                event: None,
                target: None,
                payload: non_null_payload(payload),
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
            TraceEventKind::Act {
                machine_name,
                machine_id,
                state_name,
                action_name,
            } => TraceStep {
                step,
                kind: "action".to_string(),
                machine: format!("{machine_name}({})", machine_id.0),
                state: Some(state_name.clone()),
                event: None,
                target: None,
                payload: None,
                detail: Some(action_name.clone()),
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
            TraceEventKind::Error {
                error,
                machine: at_fault,
            } => {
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
                    VmError::Deadlock | VmError::InvalidOperation(_) => match at_fault {
                        Some(id) => {
                            let (st, _) = instance_state_and_span(code, rt, *id);
                            (format_instance(rt, *id), st, None)
                        }
                        None => ("System".to_string(), None, None),
                    },
                    VmError::PropertyViolated(_) => ("System".to_string(), None, None),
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
