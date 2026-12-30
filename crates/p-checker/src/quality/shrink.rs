//! Deterministic post-bug counterexample trace shrinking (prefix binary search + ddmin).

use std::sync::Arc;

use p_ir::p_sema::Temperature;
use p_span::Span;
use p_vm::code::Code;
use p_vm::replay::TraceRecorder;
use p_vm::runtime::{Runtime, RuntimeConfig};
use p_vm::{ForeignRegistry, MachineInstanceId, StepAction, VmError, VmStepper};

use crate::limits::LimitKind;
use crate::quality::trace_convert::{
    deadlock_message, failing_machine, find_deadlocked_machine_info, find_hot_monitor_info,
    format_vm_error, instance_state_and_span,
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

        fn test_candidate(&mut self, cand: &[StepAction]) -> bool {
            if !self.has_budget() {
                return false;
            }
            self.attempts += 1;
            self.steps += cand.len();
            replay_signature(
                Arc::clone(&self.code),
                self.plan_idx,
                Arc::clone(&self.registry),
                self.runtime_config.clone(),
                self.liveness_threshold,
                cand,
            )
            .is_some_and(|found| found == self.target)
        }
    }

    let Some(target) = replay_signature(
        Arc::clone(&code),
        plan_idx,
        Arc::clone(&registry),
        runtime_config.clone(),
        liveness_threshold,
        original_actions,
    )
    .filter(|sig| sig.category == target_category) else {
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

    let mut best = original_actions.to_vec();

    // Phase 1: Quick prefix binary search (handles bugs reproducible on a strict prefix).
    if best.len() > 2 && ctx.test_candidate(&best[..best.len() / 2]) {
        let mut lo = 0usize;
        let mut hi = best.len() / 2;
        while lo < hi && ctx.has_budget() {
            let mid = lo + (hi - lo) / 2;
            if ctx.test_candidate(&best[..mid]) {
                hi = mid;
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

            if ctx.test_candidate(&candidate) {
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
/// A step that leaves the spec hot adds one, one that leaves it cold starts again from zero, and
/// warm changes nothing. This is P 3's liveness temperature. No step runs a spec twice, because a
/// handler pauses before every further send of an observed event, so nothing is missed in between.
#[derive(Debug, Clone)]
pub struct LivenessTracker {
    hot_steps_since_cold: Vec<usize>,
}

impl LivenessTracker {
    /// Starts at the initial configuration of `rt`, with every count at zero.
    pub fn new(rt: &Runtime) -> Self {
        Self {
            hot_steps_since_cold: vec![0; rt.spec_monitor_temperatures().len()],
        }
    }

    /// Accounts for the step `rt` just took. Returns the spec with the highest count, if any.
    pub fn observe(&mut self, rt: &Runtime) -> Option<(MachineInstanceId, usize)> {
        let mut worst: Option<(MachineInstanceId, usize)> = None;
        for ((mon_id, temp), count) in rt
            .spec_monitor_temperatures()
            .into_iter()
            .zip(&mut self.hot_steps_since_cold)
        {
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

/// Replays `candidate` and returns the bug it ends in, or `None` if it is not a feasible
/// schedule or shows no bug.
fn replay_signature(
    code: Arc<Code>,
    plan_idx: usize,
    registry: Arc<ForeignRegistry>,
    runtime_config: RuntimeConfig,
    liveness_threshold: usize,
    candidate: &[StepAction],
) -> Option<BugSignature> {
    let mut rt =
        match Runtime::new_with_config(Arc::clone(&code), plan_idx, registry, runtime_config) {
            Ok(rt) => rt,
            Err(err) => {
                return classify_vm_error(&err).bug().map(|category| BugSignature {
                    category,
                    message: format_vm_error(&code, None, &err),
                    state: None,
                    span: None,
                });
            }
        };

    let mut liveness = LivenessTracker::new(&rt);

    for &action in candidate {
        if !rt.enabled_actions().contains(&action) {
            return None;
        }
        // Tracing the step costs little and gives the source position of a failure.
        rt.attach_trace(TraceRecorder::new(""));
        match rt.step(action) {
            Ok(_) => {
                rt.take_trace();
                if let Some((mon_id, streak)) = liveness.observe(&rt)
                    && streak > liveness_threshold
                {
                    return Some(BugSignature {
                        category: BugCategory::LivenessViolation,
                        message: format!("monitor {} stays hot", mon_id.0),
                        state: None,
                        span: None,
                    });
                }
            }
            Err(err) => {
                let category = classify_vm_error(&err).bug()?;
                let span = rt
                    .take_trace()
                    .and_then(|t| t.into_trace().events.last().and_then(|e| e.span));
                return Some(BugSignature {
                    category,
                    message: format_vm_error(&code, Some(&rt), &err),
                    state: failing_machine(&err)
                        .and_then(|id| instance_state_and_span(&code, &rt, id).0),
                    span,
                });
            }
        }
    }

    if !rt.enabled_actions().is_empty() {
        return None;
    }
    if rt.has_hot_monitor() {
        let (machine, state, span) = find_hot_monitor_info(&code, &rt);
        Some(BugSignature {
            category: BugCategory::LivenessViolation,
            message: format!("{} at the end of the run", machine.unwrap_or_default()),
            state,
            span,
        })
    } else if rt.is_deadlocked() {
        let (_, state, span) = find_deadlocked_machine_info(&code, &rt);
        Some(BugSignature {
            category: BugCategory::Deadlock,
            message: deadlock_message(&code, &rt),
            state,
            span,
        })
    } else {
        None
    }
}
