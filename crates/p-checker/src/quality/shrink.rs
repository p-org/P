//! Deterministic post-bug counterexample trace shrinking (prefix binary search + ddmin).

use std::sync::Arc;

use p_ir::p_sema::Temperature;
use p_span::Span;
use p_vm::code::Code;
use p_vm::property::PropertyKind;
use p_vm::replay::TraceRecorder;
use p_vm::runtime::{Runtime, RuntimeConfig};
use p_vm::{ForeignRegistry, MachineInstanceId, StepAction, TransitionMeta, VmError, VmStepper};

use crate::expectation::{expected, is_instance};
use crate::limits::LimitKind;
use crate::quality::trace_convert::{
    failing_machine, find_deadlocked_machine_info, find_hot_monitor_info, format_vm_error,
    instance_state_and_span, stuck_message,
};
use crate::report::BugCategory;

/// Default replay budget for trace shrinking so shrinking stays fast even on long traces.
pub const DEFAULT_MAX_SHRINK_REPLAYS: usize = 128;

/// Outcome of post-bug trace shrinking.
#[derive(Clone, Debug)]
pub struct ShrinkResult {
    pub actions: Vec<StepAction>,
    pub replay_attempts: usize,
}

/// Bound on the total number of steps replayed while shrinking. Runs that show a spec stuck hot
/// are tens of thousands of steps long and barely shrink, so the replay count alone is no bound.
const MAX_SHRINK_STEPS: usize = 1_000_000;

/// What an error returned by one VM step means for the run that took the step.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RunEnd {
    /// A bug.
    Bug(BugCategory),
    /// `assume` was false: the run ends without a verdict (SEMANTICS 2.9).
    Discarded,
    /// A bound cut the run short: neither a bug nor the end of the run (SEMANTICS 9.4).
    Limit(LimitKind),
}

impl RunEnd {
    /// The bug category, if this is a bug.
    pub fn bug(self) -> Option<BugCategory> {
        match self {
            Self::Bug(category) => Some(category),
            Self::Discarded | Self::Limit(_) => None,
        }
    }
}

/// Classifies a [`VmError`].
pub fn classify_vm_error(err: &VmError) -> RunEnd {
    match err {
        VmError::AssertionFailed { .. } => RunEnd::Bug(BugCategory::AssertionFailure),
        VmError::UnhandledEvent { .. } => RunEnd::Bug(BugCategory::UnhandledEvent),
        VmError::NullTarget { .. } => RunEnd::Bug(BugCategory::NullTarget),
        VmError::Deadlock => RunEnd::Bug(BugCategory::Deadlock),
        VmError::QueueOverflow { .. } => RunEnd::Limit(LimitKind::Queue),
        VmError::InvalidOperation(_) if Runtime::is_assumption_failure(err) => RunEnd::Discarded,
        VmError::InvalidOperation(_) if Runtime::is_instruction_budget_failure(err) => {
            RunEnd::Limit(LimitKind::Instructions)
        }
        VmError::InvalidOperation(_) => RunEnd::Bug(BugCategory::AssertionFailure),
        VmError::PropertyViolated(violation) => RunEnd::Bug(match violation.kind {
            PropertyKind::Invariant => BugCategory::InvariantViolation,
            PropertyKind::InitCondition => BugCategory::InitConditionViolation,
            PropertyKind::Axiom => BugCategory::AxiomViolation,
            PropertyKind::Reachable => unreachable!("a run never fails on a `reachable`"),
        }),
    }
}

/// Identity of a bug: two runs show the same bug if they agree on all of this.
#[derive(Clone, Debug, Eq, PartialEq)]
struct BugSignature {
    category: BugCategory,
    message: String,
    /// State of the failing machine or spec.
    state: Option<String>,
    span: Option<Span>,
}

/// Deterministically shrinks `original_actions` under exact valid-action replay, keeping the same
/// bug: the same category, message, state and source position. If `original_actions` does not
/// replay to a `target_category` bug, it is returned unchanged.
#[allow(clippy::too_many_arguments)]
pub fn shrink_bug_trace(
    code: Arc<Code>,
    plan_idx: usize,
    registry: Arc<ForeignRegistry>,
    runtime_config: RuntimeConfig,
    liveness_threshold: usize,
    original_actions: &[StepAction],
    target_category: BugCategory,
    max_replay_attempts: usize,
) -> ShrinkResult {
    if original_actions.len() <= 1 || max_replay_attempts == 0 {
        return ShrinkResult {
            actions: original_actions.to_vec(),
            replay_attempts: 0,
        };
    }

    struct ShrinkCtx {
        code: Arc<Code>,
        plan_idx: usize,
        registry: Arc<ForeignRegistry>,
        runtime_config: RuntimeConfig,
        liveness_threshold: usize,
        target: BugSignature,
        max_replay_attempts: usize,
        attempts: usize,
        steps: usize,
    }

    impl ShrinkCtx {
        fn has_budget(&self) -> bool {
            self.attempts < self.max_replay_attempts && self.steps < MAX_SHRINK_STEPS
        }

        /// The number of steps after which `cand` shows the target bug, if it does.
        fn test_candidate(&mut self, cand: &[StepAction]) -> Option<usize> {
            if !self.has_budget() {
                return None;
            }
            self.attempts += 1;
            self.steps += cand.len();
            let (found, steps) = replay_signature(
                Arc::clone(&self.code),
                self.plan_idx,
                Arc::clone(&self.registry),
                self.runtime_config.clone(),
                self.liveness_threshold,
                cand,
            )?;
            (found == self.target).then_some(steps)
        }
    }

    let Some((target, steps_to_bug)) = replay_signature(
        Arc::clone(&code),
        plan_idx,
        Arc::clone(&registry),
        runtime_config.clone(),
        liveness_threshold,
        original_actions,
    )
    .filter(|(sig, _)| sig.category == target_category) else {
        return ShrinkResult {
            actions: original_actions.to_vec(),
            replay_attempts: 0,
        };
    };

    let mut ctx = ShrinkCtx {
        code,
        plan_idx,
        registry,
        runtime_config,
        liveness_threshold,
        target,
        max_replay_attempts,
        attempts: 0,
        steps: 0,
    };

    // What follows the step that shows the bug plays no part in it.
    let mut best = original_actions[..steps_to_bug].to_vec();

    // Phase 1: Quick prefix binary search (handles bugs reproducible on a strict prefix).
    if best.len() > 2
        && let Some(steps) = ctx.test_candidate(&best[..best.len() / 2])
    {
        let mut lo = 0usize;
        let mut hi = steps;
        while lo < hi && ctx.has_budget() {
            let mid = lo + (hi - lo) / 2;
            if let Some(steps) = ctx.test_candidate(&best[..mid]) {
                hi = steps;
            } else {
                lo = mid + 1;
            }
        }
        best.truncate(hi);
    }

    // Phase 2: Coarse-to-fine ddmin chunk deletion.
    let mut n = 2usize;
    while best.len() > 1 && ctx.has_budget() {
        let chunk_size = best.len().div_ceil(n);
        let mut reduced = false;
        let mut start = 0usize;

        while start < best.len() && ctx.has_budget() {
            let end = (start + chunk_size).min(best.len());
            if start == 0 && end == best.len() {
                break;
            }
            let mut candidate = Vec::with_capacity(best.len() - (end - start));
            candidate.extend_from_slice(&best[..start]);
            candidate.extend_from_slice(&best[end..]);

            if let Some(steps) = ctx.test_candidate(&candidate) {
                candidate.truncate(steps);
                best = candidate;
                reduced = true;
                n = (n.saturating_sub(1)).max(2).min(best.len().max(1));
                break;
            }
            start = end;
        }

        if !reduced {
            if n >= best.len() {
                break;
            }
            n = (n * 2).min(best.len());
        }
    }

    ShrinkResult {
        actions: best,
        replay_attempts: ctx.attempts,
    }
}

/// Counts, for each `spec`, the steps it has been hot since it was last cold.
///
/// A step that leaves the spec hot adds one, one in which it was cold at any moment starts again
/// from zero, and warm changes nothing. This is P 3's liveness temperature. A spec can be cold for
/// a moment inside a step, when the entry of a cold state goes on to another state.
///
/// Steps of the setup do not count while other machines wait for it to end (SEMANTICS 2.1a). They
/// would run in a fair run, so a setup that goes on for ever is not one.
#[derive(Debug, Clone)]
pub struct LivenessTracker {
    hot_steps_since_cold: Vec<usize>,
    /// The specs whose count matters.
    watched: Vec<bool>,
}

impl LivenessTracker {
    /// Starts at the initial configuration of `rt`, with every count at zero. If the test expects
    /// a violation, only its spec matters.
    pub fn new(rt: &Runtime) -> Self {
        let expected = expected(rt.code(), rt.plan_idx());
        Self::watching(rt, |m| expected.is_none_or(|it| is_instance(it, rt, m)))
    }

    /// For the specs that [`Self::new`] leaves out.
    pub(crate) fn of_other_specs(rt: &Runtime) -> Option<Self> {
        let expected = expected(rt.code(), rt.plan_idx())?;
        Some(Self::watching(rt, |m| !is_instance(expected, rt, m)))
    }

    fn watching(rt: &Runtime, watched: impl Fn(MachineInstanceId) -> bool) -> Self {
        let specs = rt.spec_monitor_temperatures();
        Self {
            hot_steps_since_cold: vec![0; specs.len()],
            watched: specs.into_iter().map(|(m, _)| watched(m)).collect(),
        }
    }

    /// Accounts for the step `meta` that `rt` just took. Returns the spec with the highest count,
    /// if any.
    pub fn observe(
        &mut self,
        rt: &Runtime,
        meta: &TransitionMeta,
    ) -> Option<(MachineInstanceId, usize)> {
        if rt.held_back_by_setup().next().is_some() {
            return None;
        }
        let mut worst: Option<(MachineInstanceId, usize)> = None;
        let counts = self.hot_steps_since_cold.iter_mut().zip(&self.watched);
        for ((mon_id, temp), (count, watched)) in
            rt.spec_monitor_temperatures().into_iter().zip(counts)
        {
            if !watched {
                continue;
            }
            if meta.cold_visited_monitors.contains(&mon_id) {
                *count = 0;
            }
            match temp {
                Temperature::Hot => *count += 1,
                Temperature::Warm => {}
                Temperature::Cold => *count = 0,
            }
            if *count > 0 && worst.is_none_or(|(_, cur)| *count > cur) {
                worst = Some((mon_id, *count));
            }
        }
        worst
    }
}

/// Replays `candidate` and returns the bug it shows and the number of steps to it, or `None` if it
/// is not a feasible schedule or shows no bug.
fn replay_signature(
    code: Arc<Code>,
    plan_idx: usize,
    registry: Arc<ForeignRegistry>,
    runtime_config: RuntimeConfig,
    liveness_threshold: usize,
    candidate: &[StepAction],
) -> Option<(BugSignature, usize)> {
    let runtime_config = runtime_config.for_replay(candidate.len());
    // Tracing a step costs little and gives the source position of a failure.
    let failed = |rt: &mut Runtime, err: &VmError| {
        let span = rt
            .take_trace()
            .and_then(|t| t.into_trace().events.last().and_then(|e| e.span));
        Some(BugSignature {
            category: classify_vm_error(err).bug()?,
            message: match err {
                // A shorter run may show it with other values.
                VmError::PropertyViolated(v) => {
                    let failed = v.failure.is_some();
                    format!("{} {}, failed: {failed}", v.kind.keyword(), v.name)
                }
                _ => format_vm_error(&code, Some(rt), err),
            },
            state: failing_machine(err).and_then(|id| instance_state_and_span(&code, rt, id).0),
            span,
        })
    };
    let begun = Runtime::begin(
        Arc::clone(&code),
        plan_idx,
        registry,
        runtime_config,
        Some(TraceRecorder::new("")),
        None,
    );
    let mut rt = match begun {
        Ok(rt) => rt,
        Err(mut start) => return Some((failed(start.run.as_mut()?, &start.error)?, 0)),
    };

    let mut liveness = LivenessTracker::new(&rt);

    for (i, &action) in candidate.iter().enumerate() {
        if !rt.enabled_actions().contains(&action) {
            return None;
        }
        rt.attach_trace(TraceRecorder::new(""));
        match rt.step(action) {
            Ok(meta) => {
                rt.take_trace();
                if let Some((mon_id, streak)) = liveness.observe(&rt, &meta)
                    && streak > liveness_threshold
                {
                    let sig = BugSignature {
                        category: BugCategory::LivenessViolation,
                        message: format!("monitor {} stays hot", mon_id.0),
                        state: None,
                        span: None,
                    };
                    return Some((sig, i + 1));
                }
            }
            Err(err) => return Some((failed(&mut rt, &err)?, i + 1)),
        }
    }

    if !rt.may_end(&rt.enabled_actions()) {
        return None;
    }
    let sig = if rt.has_hot_monitor() {
        let (machine, state, span) = find_hot_monitor_info(&code, &rt);
        BugSignature {
            category: BugCategory::LivenessViolation,
            message: format!("{} at the end of the run", machine.unwrap_or_default()),
            state,
            span,
        }
    } else if rt.is_deadlocked() {
        let (_, state, span) = find_deadlocked_machine_info(&code, &rt);
        BugSignature {
            category: BugCategory::Deadlock,
            message: stuck_message(&code, &rt),
            state,
            span,
        }
    } else {
        return None;
    };
    Some((sig, candidate.len()))
}
