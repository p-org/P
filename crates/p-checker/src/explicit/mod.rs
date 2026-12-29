//! Unified `PEx` explicit-state model checker, Emerson-Lei liveness, Receiver-FIFO Actor DPOR,
//! `choose(n)` value-class symmetry, `Unhashed` dead-field projection, and `Auto` hybrid handoff.

pub mod auto;
pub mod dpor;
pub mod engine;
pub mod liveness;
pub mod scalarset;
pub mod symmetry;
pub mod unhashed;

use p_vm::{StepAction, TransitionMeta, TransportMode};

use crate::bugfinding::CheckOutcome;
pub use crate::explicit::scalarset::{
    IneligibilityReason, ScalarsetConfig, ScalarsetPoolReport, ScalarsetSymmetry,
};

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
