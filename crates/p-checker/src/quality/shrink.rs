//! Deterministic post-bug counterexample trace shrinking (prefix binary search + ddmin)
//! and unified per-`spec`-monitor P temperature liveness tracking.

use std::sync::Arc;

use p_ir::p_sema::{MachineKind, Temperature};
use p_span::Span;
use p_vm::code::Code;
use p_vm::runtime::{MachineStage, Runtime, RuntimeConfig};
use p_vm::{ForeignRegistry, MachineInstanceId, StepAction, VmError, VmStepper};

use crate::report::BugCategory;

/// Default replay budget for trace shrinking so shrinking stays fast even on long traces.
pub const DEFAULT_MAX_SHRINK_REPLAYS: usize = 128;

/// Outcome of post-bug trace shrinking.
#[derive(Clone, Debug)]
pub struct ShrinkResult {
    pub actions: Vec<StepAction>,
    pub replay_attempts: usize,
}

/// Structured fingerprint of a concrete failure so trace shrinking (`shrink_bug_trace`) preserves
/// the exact original failure mechanism and never substitutes an unrelated crash or assertion.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BugSignature {
    AssertionFailed {
        machine_def: Option<u32>,
        state: Option<u32>,
        span: Option<Span>,
        message: String,
    },
    InvalidOperation {
        kind: String,
    },
    UnhandledEvent {
        machine_def: Option<u32>,
        state: String,
        event: String,
    },
    NullTarget {
        machine_def: Option<u32>,
        state: Option<u32>,
    },
    QueueOverflow {
        machine_def: Option<u32>,
    },
    Deadlock {
        machine_def: Option<u32>,
        state: Option<u32>,
    },
    LivenessHotTerminal {
        monitor_def: Option<u32>,
        state: Option<u32>,
    },
    LivenessThreshold {
        monitor_def: Option<u32>,
        state: Option<u32>,
    },
}

impl BugSignature {
    /// Returns the coarse [`BugCategory`] corresponding to this structured bug signature.
    pub fn category(&self) -> BugCategory {
        match self {
            Self::AssertionFailed { .. } | Self::InvalidOperation { .. } => {
                BugCategory::AssertionFailure
            }
            Self::UnhandledEvent { .. } => BugCategory::UnhandledEvent,
            Self::NullTarget { .. } => BugCategory::NullTarget,
            Self::QueueOverflow { .. } => BugCategory::QueueOverflow,
            Self::Deadlock { .. } => BugCategory::Deadlock,
            Self::LivenessHotTerminal { .. } | Self::LivenessThreshold { .. } => {
                BugCategory::LivenessViolation
            }
        }
    }

    fn from_vm_error(code: &Code, rt: Option<&Runtime>, err: &VmError) -> Option<Self> {
        match err {
            VmError::AssertionFailed { machine, message } => {
                let (machine_def, state, span) = rt
                    .map(|r| lookup_instance_def_state_span(code, r, *machine))
                    .unwrap_or((None, None, None));
                Some(Self::AssertionFailed {
                    machine_def,
                    state,
                    span,
                    message: message.clone(),
                })
            }
            VmError::InvalidOperation(msg) => {
                if Runtime::is_assumption_failure(err) {
                    None
                } else {
                    let kind = msg.split(':').next().unwrap_or(msg).trim().to_string();
                    Some(Self::InvalidOperation { kind })
                }
            }
            VmError::UnhandledEvent {
                machine,
                state,
                event,
            } => {
                let (machine_def, _, _) = rt
                    .map(|r| lookup_instance_def_state_span(code, r, *machine))
                    .unwrap_or((None, None, None));
                Some(Self::UnhandledEvent {
                    machine_def,
                    state: state.clone(),
                    event: event.clone(),
                })
            }
            VmError::NullTarget { machine } => {
                let (machine_def, state, _) = rt
                    .map(|r| lookup_instance_def_state_span(code, r, *machine))
                    .unwrap_or((None, None, None));
                Some(Self::NullTarget { machine_def, state })
            }
            VmError::QueueOverflow { machine } => {
                let (machine_def, _, _) = rt
                    .map(|r| lookup_instance_def_state_span(code, r, *machine))
                    .unwrap_or((None, None, None));
                Some(Self::QueueOverflow { machine_def })
            }
            VmError::Deadlock => Some(Self::Deadlock {
                machine_def: None,
                state: None,
            }),
        }
    }
}

fn lookup_instance_def_state_span(
    code: &Code,
    rt: &Runtime,
    id: MachineInstanceId,
) -> (Option<u32>, Option<u32>, Option<Span>) {
    let raw = id.0 as usize;
    if raw < rt.monitors().len() {
        let mon = &rt.monitors()[raw];
        let span = code
            .machines
            .get(mon.machine_id as usize)
            .and_then(|mdef| mdef.states.get(mon.state as usize))
            .map(|st| st.span);
        return (Some(mon.machine_id), Some(mon.state), span);
    }
    let idx = raw - rt.monitors().len();
    if let Some(m) = rt.machines().get(idx) {
        let span = code
            .machines
            .get(m.machine_id as usize)
            .and_then(|mdef| mdef.states.get(m.state as usize))
            .map(|st| st.span);
        return (Some(m.machine_id), Some(m.state), span);
    }
    (None, None, None)
}

fn find_hot_monitor_def_state(code: &Code, rt: &Runtime) -> (Option<u32>, Option<u32>) {
    for mon in rt.monitors() {
        let mdef = &code.machines[mon.machine_id as usize];
        if mdef.kind == MachineKind::Scenario {
            continue;
        }
        if mdef.states[mon.state as usize].temperature == Temperature::Hot {
            return (Some(mon.machine_id), Some(mon.state));
        }
    }
    (None, None)
}

fn find_deadlocked_def_state(rt: &Runtime) -> (Option<u32>, Option<u32>) {
    for m in rt.machines() {
        if !m.halted && matches!(m.stage, MachineStage::WaitingReceive { .. }) {
            return (Some(m.machine_id), Some(m.state));
        }
    }
    (None, None)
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

/// Deterministically shrinks `original_actions` while preserving the exact [`BugSignature`]
/// (distinguishing `AssertionFailed` vs `InvalidOperation`, failing machine/state/span/message,
/// unhandled event, etc.) under exact valid-action replay, and truncating trailing dead steps
/// whenever the target bug triggers early.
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

    // Capture the exact structured `BugSignature` and trigger prefix length of `original_actions`.
    let Some((target_sig, initial_trigger_len)) = replay_for_signature(
        Arc::clone(&code),
        plan_idx,
        Arc::clone(&registry),
        runtime_config.clone(),
        liveness_threshold,
        original_actions,
        target_category,
    ) else {
        return ShrinkResult {
            actions: original_actions.to_vec(),
            replay_attempts: 0,
        };
    };

    if target_sig.category() != target_category {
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
        target_sig: BugSignature,
        max_replay_attempts: usize,
        attempts: usize,
    }

    impl ShrinkCtx {
        fn has_budget(&self) -> bool {
            self.attempts < self.max_replay_attempts
        }

        fn test_candidate(&mut self, cand: &[StepAction]) -> Option<usize> {
            if !self.has_budget() {
                return None;
            }
            self.attempts += 1;
            let (sig, trig_len) = replay_for_signature(
                Arc::clone(&self.code),
                self.plan_idx,
                Arc::clone(&self.registry),
                self.runtime_config.clone(),
                self.liveness_threshold,
                cand,
                self.target_category,
            )?;
            (sig == self.target_sig).then_some(trig_len)
        }
    }

    let mut ctx = ShrinkCtx {
        code,
        plan_idx,
        registry,
        runtime_config,
        liveness_threshold,
        target_category,
        target_sig,
        max_replay_attempts,
        attempts: 0,
    };

    // Immediately drop any trailing dead steps after the step where the bug triggered.
    let mut best = original_actions[..initial_trigger_len.min(original_actions.len())].to_vec();

    // Phase 1: Quick prefix binary search (handles bugs reproducible on a strict prefix).
    if best.len() > 2
        && let Some(trig) = ctx.test_candidate(&best[..best.len() / 2])
    {
        let mut lo = 0usize;
        let mut hi = trig.min(best.len() / 2);
        while lo < hi && ctx.has_budget() {
            let mid = lo + (hi - lo) / 2;
            if let Some(mid_trig) = ctx.test_candidate(&best[..mid]) {
                hi = mid_trig.min(mid);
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

            if let Some(trig) = ctx.test_candidate(&candidate) {
                candidate.truncate(trig.min(candidate.len()));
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

/// Unified per-`spec`-monitor P temperature liveness tracker (strictly excluding
/// `MachineKind::Scenario` monitors):
/// - Initialized to `0` for every `spec` monitor (eliminating `threshold = 1` off-by-one).
/// - On each executed step:
///   1. If monitor `i` visited a `Cold` state at any point during the step (including transient
///      mid-step `Hot -> Cold -> Hot` visits recorded in `cold_visited_monitors`) OR ends the
///      step in `Cold`, its counter resets to `0`.
///   2. If its post-step temperature is `Hot`, its counter increments by `1`.
///   3. `Warm` neither resets nor increments the counter, and NEVER triggers while in `Warm`.
/// - Returns the worst `(monitor_id, count)` among monitors currently in `Hot`, so callers
///   trigger iff `Hot && count >= threshold`.
pub(crate) struct LivenessTracker {
    hot_steps_since_cold: Vec<usize>,
}

impl LivenessTracker {
    pub(crate) fn new(rt: &Runtime) -> Self {
        let count = rt.spec_monitor_temperatures().len();
        Self {
            hot_steps_since_cold: vec![0; count],
        }
    }

    /// Updates monitor hot-step counts after one executed step using
    /// `TransitionMeta::cold_visited_monitors` and returns the worst `(monitor_id, count)`
    /// among `spec` monitors whose post-step temperature is `Hot`.
    pub(crate) fn observe(
        &mut self,
        rt: &Runtime,
        cold_visited_monitors: &[MachineInstanceId],
    ) -> Option<(MachineInstanceId, usize)> {
        let temps = rt.spec_monitor_temperatures();
        if self.hot_steps_since_cold.len() < temps.len() {
            self.hot_steps_since_cold.resize(temps.len(), 0);
        }
        let mut worst: Option<(MachineInstanceId, usize)> = None;
        for (i, (mon_id, t)) in temps.into_iter().enumerate() {
            if cold_visited_monitors.contains(&mon_id) || t == Temperature::Cold {
                self.hot_steps_since_cold[i] = 0;
            }
            if t == Temperature::Hot {
                self.hot_steps_since_cold[i] += 1;
                let s = self.hot_steps_since_cold[i];
                if worst.is_none_or(|(_, cur)| s > cur) {
                    worst = Some((mon_id, s));
                }
            }
        }
        worst
    }
}

/// Replays `candidate` verifying 100% action feasibility and returning the concrete
/// `(BugSignature, steps_executed)` if a bug triggers, or `None` if no bug occurs.
fn replay_for_signature(
    code: Arc<Code>,
    plan_idx: usize,
    registry: Arc<ForeignRegistry>,
    runtime_config: RuntimeConfig,
    liveness_threshold: usize,
    candidate: &[StepAction],
    target_category: BugCategory,
) -> Option<(BugSignature, usize)> {
    let mut rt =
        match Runtime::new_with_config(Arc::clone(&code), plan_idx, registry, runtime_config) {
            Ok(rt) => rt,
            Err(err) => return BugSignature::from_vm_error(&code, None, &err).map(|sig| (sig, 0)),
        };

    let mut liveness = LivenessTracker::new(&rt);

    for (idx, &action) in candidate.iter().enumerate() {
        let enabled = rt.enabled_actions();
        if !enabled.contains(&action) {
            return None;
        }
        match rt.step(action) {
            Ok(meta) => {
                if let Some((mon_id, streak)) = liveness.observe(&rt, &meta.cold_visited_monitors)
                    && streak >= liveness_threshold
                {
                    let (monitor_def, state, _) =
                        lookup_instance_def_state_span(&code, &rt, mon_id);
                    return Some((
                        BugSignature::LivenessThreshold { monitor_def, state },
                        idx + 1,
                    ));
                }
            }
            Err(err) => {
                return BugSignature::from_vm_error(&code, Some(&rt), &err)
                    .map(|sig| (sig, idx + 1));
            }
        }
    }

    // Check quiescence at the end of the candidate action sequence.
    if rt.enabled_actions().is_empty() {
        if target_category != BugCategory::Deadlock && rt.has_hot_monitor() {
            let (monitor_def, state) = find_hot_monitor_def_state(&code, &rt);
            return Some((
                BugSignature::LivenessHotTerminal { monitor_def, state },
                candidate.len(),
            ));
        }
        if rt.is_deadlocked() {
            let (machine_def, state) = find_deadlocked_def_state(&rt);
            return Some((
                BugSignature::Deadlock { machine_def, state },
                candidate.len(),
            ));
        }
    }

    None
}
