//! Human-readable text view over canonical [`CheckReport`] and [`ExecutionTrace`].

use std::fmt::Write;

use p_checker::{BugCategory, CheckReport, ExecutionTrace, TraceStep};

/// Renders a concise, human-readable summary of a `p check` run.
pub fn render_check_text(report: &CheckReport, trace: Option<&ExecutionTrace>) -> String {
    let mut out = String::new();
    let status = if report.ok { "PASS" } else { "FAIL" };
    let _ = writeln!(
        out,
        "[{status}] {} (mode: {}, schedules: {}, bugs: {})",
        report.test_case, report.mode, report.schedules_explored, report.bugs_found
    );

    if !report.lints.is_empty() {
        let _ = writeln!(out, "Lints ({}):", report.lints.len());
        for lint in &report.lints {
            let code = lint.code.as_deref().unwrap_or("LINT");
            let loc = lint
                .span
                .as_ref()
                .map(|s| format!(" [{}:{}:{}]", s.file, s.line, s.col))
                .unwrap_or_default();
            let _ = writeln!(out, "  - [{code}]{loc} {}", lint.message);
        }
    }

    if let Some(bug) = &report.bug {
        let _ = writeln!(
            out,
            "Bug ({}): {}",
            category_label(bug.category),
            bug.message
        );
        if let Some(m) = &bug.failing_machine {
            match &bug.state {
                Some(st) => {
                    let _ = writeln!(out, "  Machine:  {m} (state: {st})");
                }
                None => {
                    let _ = writeln!(out, "  Machine:  {m}");
                }
            }
        }
        if let Some(ev) = &bug.event {
            match &bug.sender {
                Some(sender) => {
                    let _ = writeln!(out, "  Event:    {ev} (sender: {sender})");
                }
                None => {
                    let _ = writeln!(out, "  Event:    {ev}");
                }
            }
        }
        if let Some(sp) = &bug.span {
            let _ = writeln!(out, "  Location: {}:{}:{}", sp.file, sp.line, sp.col);
        }
        let _ = writeln!(
            out,
            "  Trace:    {} shrunk step(s) (original: {} step(s))",
            bug.shrunk_steps, bug.original_steps
        );
        if let Some(path) = &bug.full_trace_path {
            let _ = writeln!(out, "  Saved to: {path}");
        }

        let steps: &[TraceStep] = trace
            .map(|t| t.steps.as_slice())
            .filter(|s| !s.is_empty())
            .unwrap_or(&bug.shrunk_trace_summary);
        if !steps.is_empty() {
            let _ = writeln!(out, "  Counterexample excerpt:");
            let max_show = 20usize;
            let start = steps.len().saturating_sub(max_show);
            if start > 0 {
                let _ = writeln!(out, "    ... ({start} earlier trace event(s) omitted)");
            }
            for step in &steps[start..] {
                let _ = writeln!(out, "    {}", format_step_line(step));
            }
        }
    }

    let cov = &report.coverage;
    let _ = writeln!(
        out,
        "Coverage: statements {:.1}%, branches {:.1}% (uncovered states: {}, uncovered handlers: {})",
        cov.statements_pct,
        cov.branches_pct,
        cov.uncovered_states.len(),
        cov.uncovered_handlers.len()
    );

    out
}

fn category_label(cat: BugCategory) -> &'static str {
    match cat {
        BugCategory::NullTarget => "null_target",
        BugCategory::UnhandledEvent => "unhandled_event",
        BugCategory::AssertionFailure => "assertion_failure",
        BugCategory::Deadlock => "deadlock",
        BugCategory::LivenessViolation => "liveness_violation",
        BugCategory::QueueOverflow => "queue_overflow",
    }
}

fn format_step_line(step: &TraceStep) -> String {
    let mut parts = vec![format!("[{}] {} {}", step.step, step.kind, step.machine)];
    if let Some(st) = &step.state {
        parts.push(format!("state={st}"));
    }
    if let Some(ev) = &step.event {
        parts.push(format!("event={ev}"));
    }
    if let Some(tgt) = &step.target {
        parts.push(format!("-> {tgt}"));
    }
    if let Some(payload) = &step.payload {
        parts.push(format!("payload={payload}"));
    }
    if let Some(detail) = &step.detail {
        parts.push(format!("({detail})"));
    }
    parts.join(" ")
}
