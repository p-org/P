//! Deterministic post-bug counterexample trace shrinking (prefix binary search + ddmin).

use std::sync::Arc;

use p_vm::code::Code;
use p_vm::runtime::{Runtime, RuntimeConfig};
use p_vm::{ForeignRegistry, StepAction, VmError, VmStepper};

use crate::report::BugCategory;

/// Default replay budget for trace shrinking so shrinking stays fast even on long traces.
pub const DEFAULT_MAX_SHRINK_REPLAYS: usize = 128;

/// Outcome of post-bug trace shrinking.
#[derive(Clone, Debug)]
pub struct ShrinkResult {
    pub actions: Vec<StepAction>,
    pub replay_attempts: usize,
}

/// Classifies a [`VmError`] into its canonical [`BugCategory`], returning `None` for pruned
/// `assume false` paths.
pub fn classify_vm_error(err: &VmError) -> Option<BugCategory> {
    match err {
        VmError::AssertionFailed { .. } => Some(BugCategory::AssertionFailure),
        VmError::UnhandledEvent { .. } => Some(BugCategory::UnhandledEvent),
        VmError::NullTarget { .. } => Some(BugCategory::NullTarget),
        VmError::Deadlock => Some(BugCategory::Deadlock),
        VmError::QueueOverflow { .. } => Some(BugCategory::QueueOverflow),
        VmError::InvalidOperation(_) => {
            if Runtime::is_assumption_failure(err) {
                None
            } else {
                Some(BugCategory::AssertionFailure)
            }
        }
    }
}

/// Deterministically shrinks `original_actions` while preserving `target_category` under exact
/// valid-action replay.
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
        target_category: BugCategory,
        max_replay_attempts: usize,
        attempts: usize,
    }

    impl ShrinkCtx {
        fn has_budget(&self) -> bool {
            self.attempts < self.max_replay_attempts
        }

        fn test_candidate(&mut self, cand: &[StepAction]) -> bool {
            if !self.has_budget() {
                return false;
            }
            self.attempts += 1;
            reproduces_category(
                Arc::clone(&self.code),
                self.plan_idx,
                Arc::clone(&self.registry),
                self.runtime_config.clone(),
                self.liveness_threshold,
                cand,
                self.target_category,
            )
        }
    }

    let mut ctx = ShrinkCtx {
        code,
        plan_idx,
        registry,
        runtime_config,
        liveness_threshold,
        target_category,
        max_replay_attempts,
        attempts: 0,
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

/// Per-`spec`-monitor P temperature liveness tracker:
/// entering `Cold` resets the counter to 0; each step in `Hot` increments it; `Warm` neither
/// resets nor increments it (matching PChecker's Büchi hot-temperature semantics).
pub(crate) struct LivenessTracker {
    hot_steps_since_cold: Vec<usize>,
}

impl LivenessTracker {
    pub(crate) fn new(rt: &Runtime) -> Self {
        let temps = rt.spec_monitor_temperatures();
        let mut hot_steps_since_cold = Vec::with_capacity(temps.len());
        for (_, t) in temps {
            hot_steps_since_cold.push(usize::from(t == p_ir::p_sema::Temperature::Hot));
        }
        Self {
            hot_steps_since_cold,
        }
    }

    /// Updates monitor hot-step counts after one step and returns the worst `(monitor_id, count)`
    /// among `spec` monitors that have visited `Hot` since their last `Cold` state.
    pub(crate) fn observe(&mut self, rt: &Runtime) -> Option<(p_vm::MachineInstanceId, usize)> {
        let temps = rt.spec_monitor_temperatures();
        if self.hot_steps_since_cold.len() < temps.len() {
            self.hot_steps_since_cold.resize(temps.len(), 0);
        }
        let mut worst: Option<(p_vm::MachineInstanceId, usize)> = None;
        for (i, (mon_id, t)) in temps.into_iter().enumerate() {
            match t {
                p_ir::p_sema::Temperature::Cold => {
                    self.hot_steps_since_cold[i] = 0;
                }
                p_ir::p_sema::Temperature::Hot => {
                    self.hot_steps_since_cold[i] += 1;
                }
                p_ir::p_sema::Temperature::Warm => {}
            }
            let s = self.hot_steps_since_cold[i];
            if s > 0 && worst.is_none_or(|(_, cur)| s > cur) {
                worst = Some((mon_id, s));
            }
        }
        worst
    }
}

/// Checks whether `candidate` is a 100% feasible schedule that reproduces `target_category`.
fn reproduces_category(
    code: Arc<Code>,
    plan_idx: usize,
    registry: Arc<ForeignRegistry>,
    runtime_config: RuntimeConfig,
    liveness_threshold: usize,
    candidate: &[StepAction],
    target_category: BugCategory,
) -> bool {
    let mut rt = match Runtime::new_with_config(code, plan_idx, registry, runtime_config) {
        Ok(rt) => rt,
        Err(err) => return classify_vm_error(&err) == Some(target_category),
    };

    let mut liveness = LivenessTracker::new(&rt);

    for &action in candidate {
        let enabled = rt.enabled_actions();
        if !enabled.contains(&action) {
            return false;
        }
        match rt.step(action) {
            Ok(_) => {
                if let Some((_, streak)) = liveness.observe(&rt)
                    && streak >= liveness_threshold
                {
                    return target_category == BugCategory::LivenessViolation;
                }
            }
            Err(err) => {
                return classify_vm_error(&err) == Some(target_category);
            }
        }
    }

    // Check quiescence at the end of the candidate action sequence.
    if rt.enabled_actions().is_empty() {
        if rt.has_hot_monitor() {
            return target_category == BugCategory::LivenessViolation;
        }
        if rt.is_deadlocked() {
            return target_category == BugCategory::Deadlock;
        }
    }

    false
}
