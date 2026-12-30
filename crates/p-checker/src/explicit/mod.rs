//! Unified `PEx` explicit-state model checker, Emerson-Lei liveness, Receiver-FIFO Actor DPOR,
//! `choose(n)` value-class symmetry, `Unhashed` dead-field projection, and `Auto` hybrid handoff.

pub mod auto;
pub mod dpor;
pub mod engine;
pub mod liveness;
pub mod scalarset;
pub mod symmetry;
pub mod unhashed;

use p_vm::code::Code;
use p_vm::replay::CoverageTracker;
use p_vm::runtime::Runtime;
use p_vm::transport_bag::{BagAction, BagRuntime};
use p_vm::{MachineInstanceId, StepAction, TransitionMeta, TransportMode, VmError, VmStepper};

use crate::bugfinding::CheckOutcome;
pub use crate::explicit::scalarset::{
    IneligibilityReason, ScalarsetConfig, ScalarsetPoolReport, ScalarsetSymmetry,
};
use crate::limits::LimitLog;
use crate::quality::shrink::{RunEnd, classify_vm_error};
use crate::quality::trace_convert::limit_detail;
use crate::report::BugCategory;

/// Explicit state-space exploration strategy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExplicitMode {
    /// Depth-first explicit search (supports full safety + Emerson-Lei liveness + DPOR).
    Dfs,
    /// Memory-capped breadth-first search (shortest safety counterexamples).
    Bfs,
    /// Iterative-deepening depth-first search (shortest counterexample without BFS memory blowup).
    Iddfs,
    /// Hybrid `Auto` mode: exhaustive up to state/time budget, then hands off to BugFinding.
    Auto,
}

/// Visited-set state representation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StateKeyMode {
    /// Default 128-bit incremental state hash (`O(k)` per step, negligible collision probability).
    Hash128,
    /// Exact canonical `Box<[u8]>` state bytes (`--exact-state`, zero hash-collision risk).
    ExactBytes,
}

/// Configuration for unified `PEx` explicit-state exploration.
#[derive(Debug, Clone)]
pub struct ExplicitConfig {
    pub mode: ExplicitMode,
    pub state_key_mode: StateKeyMode,
    pub max_states: usize,
    pub max_depth: usize,
    pub max_memory_bytes: usize,
    pub timeout_ms: Option<u64>,
    pub enable_dpor: bool,
    pub enable_symmetry: bool,
    pub enable_unhashed: bool,
    /// Opt-in scalarset-gated machine-ID symmetry quotienting (default `false`).
    ///
    /// When `true`, `ExplicitEngine` statically validates scalarset eligibility and quotients the
    /// visited state set by canonical machine-ID permutation representatives (achieving up to `N!`
    /// collapse on homogeneous worker/client/replica pools while preserving 100% of safety and
    /// deadlock bugs).
    pub enable_scalarset: bool,
    /// Message transport ordering semantics (default [`TransportMode::ReceiverFifo`]).
    ///
    /// When set to [`TransportMode::UnorderedBag`], exploration runs in **safety-only** unordered
    /// bag mode (matching `PLean .bag`): receiver-FIFO DPOR assumptions and FIFO weak-fairness
    /// liveness checks are automatically disabled.
    pub transport_mode: TransportMode,
    pub check_liveness: bool,
    pub workers: usize,
    pub max_queue_size: Option<usize>,
    pub shrink_bug_trace: bool,
    pub expect_bug: bool,
    /// When `true`, fail immediately if blocking static lints (`L0100+`) are present.
    pub fail_on_blocking_lints: bool,
    /// Optional total schedule budget for `ExplicitMode::Auto` BugFinding handoff (defaults to 102 across 3 arms).
    pub auto_handoff_schedules: Option<usize>,
    /// Optional per-schedule step cap for `ExplicitMode::Auto` BugFinding handoff.
    pub auto_handoff_max_steps: Option<usize>,
    /// Optional per-schedule step cap for the fair part of that handoff.
    pub auto_handoff_max_fair_steps: Option<usize>,
    /// Base deterministic PRNG seed for `ExplicitMode::Auto` BugFinding handoff.
    pub auto_handoff_seed: u64,
}

impl Default for ExplicitConfig {
    fn default() -> Self {
        Self {
            mode: ExplicitMode::Dfs,
            state_key_mode: StateKeyMode::Hash128,
            max_states: 250_000,
            max_depth: 500,
            max_memory_bytes: 512 * 1024 * 1024,
            timeout_ms: None,
            enable_dpor: false,
            enable_symmetry: false,
            enable_unhashed: true,
            enable_scalarset: false,
            transport_mode: TransportMode::ReceiverFifo,
            check_liveness: true,
            workers: 1,
            max_queue_size: None,
            shrink_bug_trace: true,
            expect_bug: false,
            fail_on_blocking_lints: false,
            auto_handoff_schedules: None,
            auto_handoff_max_steps: None,
            auto_handoff_max_fair_steps: None,
            auto_handoff_seed: 0,
        }
    }
}

/// Exploration statistics reported by [`ExplicitOutcome`].
#[derive(Debug, Clone, Default)]
pub struct ExplicitStats {
    pub states_visited: usize,
    pub transitions_explored: usize,
    pub max_depth_reached: usize,
    pub exhaustive_completed: bool,
    pub dpor_pruned_actions: usize,
    pub symmetry_pruned_actions: usize,
    pub handed_off_to_bugfinding: bool,
    pub liveness_sccs_checked: usize,
    /// `true` if the state graph was recorded and searched for hot cycles.
    pub cycles_checked: bool,
    /// Limits that kept the search from finishing. Empty if and only if every behaviour was
    /// explored or a bug ended the search.
    pub limits: LimitLog,
    /// Steps ended by a false `assume`.
    pub discarded_by_assume: usize,
    /// Distinct final configurations reached.
    pub final_states: usize,
    pub(crate) coverage: CoverageTracker,
}

impl ExplicitStats {
    /// Takes one step in `rt`, measuring coverage.
    pub(crate) fn step(
        &mut self,
        rt: &mut Runtime,
        action: StepAction,
    ) -> Result<TransitionMeta, VmError> {
        self.transitions_explored += 1;
        rt.attach_coverage(std::mem::take(&mut self.coverage));
        let result = rt.step(action);
        self.coverage = rt.take_coverage().unwrap_or_default();
        result
    }

    /// [`Self::step`] for a bag transport.
    pub(crate) fn step_bag(
        &mut self,
        rt: &mut BagRuntime,
        action: BagAction,
    ) -> Result<TransitionMeta, VmError> {
        self.transitions_explored += 1;
        rt.runtime_mut()
            .attach_coverage(std::mem::take(&mut self.coverage));
        let result = rt.step(action);
        self.coverage = rt.runtime_mut().take_coverage().unwrap_or_default();
        result
    }

    /// Accounts for a step of `actor` that failed. Returns the category if that is a bug;
    /// otherwise the run was discarded or cut short, and the search goes on without it.
    pub(crate) fn end_run(
        &mut self,
        code: &Code,
        rt: Option<&Runtime>,
        actor: Option<MachineInstanceId>,
        err: &VmError,
    ) -> Option<BugCategory> {
        match classify_vm_error(err) {
            RunEnd::Bug(category) => return Some(category),
            RunEnd::Discarded => self.discarded_by_assume += 1,
            RunEnd::Limit(kind) => self
                .limits
                .hit_at(kind, || limit_detail(code, rt, actor, err)),
        }
        None
    }

    /// Adds what a parallel worker counted.
    pub(crate) fn absorb(&mut self, other: Self) {
        self.transitions_explored += other.transitions_explored;
        self.discarded_by_assume += other.discarded_by_assume;
        self.final_states += other.final_states;
        self.symmetry_pruned_actions += other.symmetry_pruned_actions;
        self.max_depth_reached = self.max_depth_reached.max(other.max_depth_reached);
        self.limits.merge(&other.limits);
        self.coverage.merge(&other.coverage);
    }
}

/// Result of an explicit `PEx` / `Auto` run.
#[derive(Debug, Clone)]
pub struct ExplicitOutcome {
    pub check: CheckOutcome,
    pub stats: ExplicitStats,
}

/// Frozen reduction contract shared between `W3-A1` (`engine.rs`) and `W3-A2` (`dpor.rs`,
/// `symmetry.rs`, `unhashed.rs`).
pub trait Reduction {
    /// Filters or orders the enabled action set at a state given the current search path.
    fn select_actions(&mut self, state_hash: u128, enabled: &[StepAction]) -> Vec<StepAction>;

    /// Selects from the same state again, now without leaving out independent actors.
    ///
    /// The engine asks for this when the actions from [`Self::select_actions`] are not enough on
    /// their own: a step closed a cycle, so the actions left out could be postponed forever, or a
    /// step ended the run, so they would never be seen. Duplicate values may still be merged.
    fn select_unreduced(&mut self, _state_hash: u128, enabled: &[StepAction]) -> Vec<StepAction> {
        enabled.to_vec()
    }

    /// Notifies the reduction that `action` executed from `state_hash` producing `meta`.
    fn on_transition(&mut self, state_hash: u128, action: StepAction, meta: &TransitionMeta);

    /// Notifies the reduction that DFS is backtracking out of a state.
    fn on_backtrack(&mut self, _state_hash: u128) {}

    /// Resets per-search traversal stack state (e.g. between IDDFS depth iterations).
    fn reset(&mut self) {}

    /// Total number of actions pruned by this reduction.
    fn pruned_count(&self) -> usize {
        0
    }
}

/// No-op identity reduction (used as the baseline oracle in the CI Reduction Soundness Oracle).
#[derive(Debug, Default)]
pub struct NoReduction;

impl Reduction for NoReduction {
    fn select_actions(&mut self, _state_hash: u128, enabled: &[StepAction]) -> Vec<StepAction> {
        enabled.to_vec()
    }

    fn on_transition(&mut self, _state_hash: u128, _action: StepAction, _meta: &TransitionMeta) {}
}
