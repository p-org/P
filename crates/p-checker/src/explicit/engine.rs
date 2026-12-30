//! Core explicit DFS/BFS/IDDFS exploration engine (Specialist `W3-A1`).
//!
//! Provides unified explicit-state model checking over `p_vm::runtime::Runtime` with:
//! - Dual visited-set representation: [`StateKeyMode::Hash128`] (`u128` incremental hash)
//!   and [`StateKeyMode::ExactBytes`] (canonical step-count-normalized `Box<[u8]>`).
//! - Three explicit search algorithms: iterative DFS (with [`Reduction`] hooks and
//!   Emerson-Lei [`StateGraph`] recording), memory-capped shortest-path BFS, and
//!   iterative-deepening DFS (IDDFS).
//! - Multi-core parallel frontier exploration (`workers > 1` in `Hash128` mode) backed by
//!   `std::thread::scope` and a 16-shard `Mutex<FxHashSet<u128>>` split visited cache.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use p_ir::CoreProgram;
use p_span::SourceMap;
use p_vm::code::Code;
use p_vm::codec::{decode_canonical, encode_canonical, encode_state_key};
use p_vm::hash::hash_full_with_unhashed;
use p_vm::replay::{CoverageSnapshot, CoverageTracker, TraceRecorder};
use p_vm::runtime::{DEFAULT_MAX_INSTRUCTIONS_PER_STEP, Runtime, RuntimeConfig};
use p_vm::transport_bag::{
    BagAction, BagRuntime, TransportMode, bag_canonical_bytes_with_unhashed,
    bag_state_hash_with_unhashed,
};
use p_vm::{ForeignRegistry, MachineInstanceId, StepAction, VmError, VmStepper};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::bugfinding::{CheckOutcome, plan_has_hot_spec};
use crate::explicit::dpor::{ActorDporReduction, run_source_set_dpor_with_context};
use crate::explicit::liveness::{
    GraphEdge, LivenessCounterexample, StateGraph, action_actor, check_liveness,
};
use crate::explicit::scalarset::{ScalarsetConfig, ScalarsetSymmetry, hash128_bytes};
use crate::explicit::symmetry::{ChooseSymmetryReduction, CompositeReduction};
use crate::explicit::{
    ExplicitConfig, ExplicitMode, ExplicitOutcome, ExplicitStats, NoReduction, Reduction,
    StateKeyMode,
};
use crate::limits::{LimitKind, LimitLog};
use crate::quality::coverage::CoverageAggregator;
use crate::quality::lint::run_lints;
use crate::quality::shrink::{DEFAULT_MAX_SHRINK_REPLAYS, classify_vm_error, shrink_bug_trace};
use crate::quality::trace_convert::{
    deadlock_message, failing_machine, find_deadlocked_machine_info, find_hot_monitor_info,
    format_instance, format_vm_error, instance_state_and_span, replay_for_bug_report,
};
use crate::report::{
    BugCategory, BugSummary, CheckReport, ExecutionTrace, Exploration, LivenessSummary, TraceStep,
};

/// Number of lock-striped visited-set shards used during multi-core frontier exploration.
const PARALLEL_CACHE_SHARDS: usize = 16;

/// Approximate per-entry overhead (bytes) for `FxHashMap<u128, usize>` memory capping.
pub(crate) const HASH128_ENTRY_BYTES: usize = 40;

/// Approximate per-entry overhead (bytes) for `FxHashMap<Box<[u8]>, usize>` besides payload bytes.
pub(crate) const EXACT_ENTRY_OVERHEAD_BYTES: usize = 48;

/// Internal representation of a discovered safety or liveness violation prior to replay.
#[derive(Debug, Clone)]
pub(crate) struct FoundExplicitBug {
    pub(crate) category: BugCategory,
    pub(crate) message: String,
    pub(crate) actions: Vec<StepAction>,
    pub(crate) bag_actions: Option<Vec<BagAction>>,
    pub(crate) is_liveness_cycle: bool,
    pub(crate) liveness_ce: Option<LivenessCounterexample>,
}

/// Internal result of running one search algorithm.
pub(crate) struct SearchRunResult {
    pub(crate) found_bug: Option<FoundExplicitBug>,
    pub(crate) stats: ExplicitStats,
}

impl SearchRunResult {
    /// A search that ended without a bug, either finished or cut by the limits in `stats`.
    pub(crate) fn without_bug(mut stats: ExplicitStats) -> Self {
        stats.exhaustive_completed = stats.limits.is_empty();
        Self {
            found_bug: None,
            stats,
        }
    }
}

/// The limit that rules out even the initial state, if any.
pub(crate) fn zero_budget(config: &ExplicitConfig) -> Option<LimitKind> {
    if config.max_states == 0 {
        Some(LimitKind::States)
    } else if config.max_memory_bytes == 0 {
        Some(LimitKind::Memory)
    } else {
        None
    }
}

/// Names the limit that left no room for another state.
pub(crate) fn storage_limit(states: usize, config: &ExplicitConfig) -> LimitKind {
    if states >= config.max_states {
        LimitKind::States
    } else {
        LimitKind::Memory
    }
}

/// State-key canonicalizer supporting zero-overhead standard hashing as well as opt-in
/// scalarset machine-ID symmetry quotienting (both FIFO and `UnorderedBag`), consistently
/// respecting `ExplicitConfig::enable_unhashed`.
pub(crate) struct StateKeyer {
    scalarset: Option<ScalarsetSymmetry>,
    respect_unhashed: bool,
}

impl StateKeyer {
    pub(crate) fn for_config(code: &Code, plan_idx: usize, config: &ExplicitConfig) -> Self {
        let respect_unhashed = config.enable_unhashed;
        let scalarset = if config.enable_scalarset {
            let sc_cfg = ScalarsetConfig {
                bag_mode: config.transport_mode == TransportMode::UnorderedBag,
                respect_unhashed,
                ..ScalarsetConfig::default()
            };
            let sym = ScalarsetSymmetry::analyze(code, plan_idx, &sc_cfg);
            sym.has_eligible_pools().then_some(sym)
        } else {
            None
        };
        Self {
            scalarset,
            respect_unhashed,
        }
    }

    #[inline]
    pub(crate) fn is_scalarset(&self) -> bool {
        self.scalarset.is_some()
    }

    #[inline]
    pub(crate) fn state_hash(&self, rt: &mut Runtime) -> u128 {
        if let Some(ref sym) = self.scalarset {
            sym.canonical_state_hash_with_bag(rt, false)
        } else if self.respect_unhashed {
            rt.state_hash_u128()
        } else {
            hash_full_with_unhashed(rt, false)
        }
    }

    #[inline]
    pub(crate) fn state_key(&self, mode: StateKeyMode, rt: &mut Runtime) -> (u128, StateKey) {
        match (&self.scalarset, mode) {
            (None, StateKeyMode::Hash128) => {
                let h = self.state_hash(rt);
                (h, StateKey::Hash128(h))
            }
            (None, StateKeyMode::ExactBytes) => {
                let h = self.state_hash(rt);
                (
                    h,
                    StateKey::ExactBytes(encode_state_key(rt, self.respect_unhashed)),
                )
            }
            (Some(sym), StateKeyMode::Hash128) => {
                let h = sym.canonical_state_hash_with_bag(rt, false);
                (h, StateKey::Hash128(h))
            }
            (Some(sym), StateKeyMode::ExactBytes) => {
                let bytes = sym.canonical_state_bytes_with_bag(rt, false);
                let h = hash128_bytes(&bytes);
                (h, StateKey::ExactBytes(bytes))
            }
        }
    }

    #[inline]
    fn bag_state_key(&self, mode: StateKeyMode, rt: &Runtime) -> (u128, StateKey) {
        match (&self.scalarset, mode) {
            (None, StateKeyMode::Hash128) => {
                let h = bag_state_hash_with_unhashed(rt, self.respect_unhashed);
                (h, StateKey::Hash128(h))
            }
            (None, StateKeyMode::ExactBytes) => {
                let h = bag_state_hash_with_unhashed(rt, self.respect_unhashed);
                (
                    h,
                    StateKey::ExactBytes(bag_canonical_bytes_with_unhashed(
                        rt,
                        self.respect_unhashed,
                    )),
                )
            }
            (Some(sym), StateKeyMode::Hash128) => {
                let h = sym.canonical_state_hash_with_bag(rt, true);
                (h, StateKey::Hash128(h))
            }
            (Some(sym), StateKeyMode::ExactBytes) => {
                let bytes = sym.canonical_state_bytes_with_bag(rt, true);
                let h = hash128_bytes(&bytes);
                (h, StateKey::ExactBytes(bytes))
            }
        }
    }
}

/// Builds an early-failure [`ExplicitOutcome`] when `config.fail_on_blocking_lints` triggers.
pub(crate) fn check_blocking_lints_early(
    core: &CoreProgram,
    code: &Code,
    plan_idx: usize,
    sm: Option<&SourceMap>,
    config: &ExplicitConfig,
    mode_name: &str,
    start_time: Instant,
) -> Option<ExplicitOutcome> {
    if !config.fail_on_blocking_lints {
        return None;
    }
    let lint_out = run_lints(core, sm);
    if !lint_out.has_blocking {
        return None;
    }
    let test_case = code
        .plans
        .get(plan_idx)
        .map(|p| p.name.to_string())
        .unwrap_or_else(|| format!("plan_{plan_idx}"));
    let report = CheckReport::not_run(test_case, mode_name, lint_out.json_diagnostics);
    Some(ExplicitOutcome {
        check: CheckOutcome {
            report,
            trace: None,
            coverage_snapshot: CoverageSnapshot::default(),
            strategy_name: mode_name.to_string(),
            seed: 0,
            winning_seed: None,
            pruned_schedules: 0,
            timed_out: false,
            elapsed_ms: start_time.elapsed().as_millis() as u64,
        },
        stats: ExplicitStats::default(),
    })
}

/// Unified `PEx` explicit-state model checker.
pub struct ExplicitEngine;

impl ExplicitEngine {
    /// Runs explicit-state exploration honoring `config.enable_dpor`, `config.enable_symmetry`,
    /// `config.enable_scalarset`, `config.transport_mode`, and `config.workers`.
    ///
    /// When `config.transport_mode == TransportMode::UnorderedBag`, exploration runs in
    /// **safety-only unordered bag mode** (matching `PLean .bag`): receiver-FIFO DPOR assumptions
    /// and FIFO weak-fairness liveness checks are automatically disabled.
    ///
    /// When `config.workers > 1`, `config.transport_mode == TransportMode::ReceiverFifo`,
    /// `config.state_key_mode == StateKeyMode::Hash128`, `code.foreign_types.is_empty()`, and
    /// neither DPOR nor choose-symmetry reductions are active, uses multi-core parallel frontier
    /// expansion with a 16-shard `Mutex<FxHashSet<u128>>` cache for BFS and safety-only DFS,
    /// falling back deterministically to single-threaded exploration otherwise.
    pub fn run(
        core: &CoreProgram,
        code: Arc<Code>,
        plan_idx: usize,
        registry: Arc<ForeignRegistry>,
        config: &ExplicitConfig,
    ) -> ExplicitOutcome {
        Self::run_with_context(core, code, plan_idx, registry, None, config)
    }

    /// Runs explicit-state exploration with an optional [`SourceMap`] so bug reports and static
    /// lints include `.p` file/line/column source locations.
    pub fn run_with_context(
        core: &CoreProgram,
        code: Arc<Code>,
        plan_idx: usize,
        registry: Arc<ForeignRegistry>,
        sm: Option<&SourceMap>,
        config: &ExplicitConfig,
    ) -> ExplicitOutcome {
        if config.transport_mode == TransportMode::UnorderedBag {
            let start_time = Instant::now();
            let mode_name = bag_mode_label(config.mode);
            if let Some(early) =
                check_blocking_lints_early(core, &code, plan_idx, sm, config, mode_name, start_time)
            {
                return early;
            }
            let deadline = config
                .timeout_ms
                .map(|ms| start_time + Duration::from_millis(ms));
            let runtime_config = runtime_config_for(config);
            let keyer = StateKeyer::for_config(&code, plan_idx, config);
            let run_res = run_bag_explicit(
                Arc::clone(&code),
                plan_idx,
                Arc::clone(&registry),
                &runtime_config,
                config,
                &keyer,
                deadline,
            );
            return finalize_outcome(
                core,
                code,
                plan_idx,
                registry,
                sm,
                runtime_config,
                config,
                mode_name,
                start_time,
                run_res,
            );
        }

        if config.mode == ExplicitMode::Auto {
            return crate::explicit::auto::run_auto_with_context(
                core, code, plan_idx, registry, sm, config,
            );
        }

        // Wire `enable_dpor` and `enable_symmetry` directly in `ReceiverFifo` mode.
        let has_queue_bound = config.max_queue_size.is_some();
        match (config.enable_dpor, config.enable_symmetry) {
            (true, false) if config.mode == ExplicitMode::Dfs && !config.check_liveness => {
                return run_source_set_dpor_with_context(
                    core, code, plan_idx, registry, sm, config,
                );
            }
            (true, true) => {
                let mut red = CompositeReduction::new(
                    ActorDporReduction::for_plan(Arc::clone(&code), plan_idx)
                        .with_queue_bound(has_queue_bound),
                    ChooseSymmetryReduction::for_plan(Arc::clone(&code), plan_idx),
                );
                let mut out = Self::run_with_reduction_and_context(
                    core, code, plan_idx, registry, sm, config, &mut red,
                );
                out.stats.dpor_pruned_actions = red.first.pruned_count();
                out.stats.symmetry_pruned_actions = red.second.pruned_count();
                return out;
            }
            (true, false) => {
                let mut red = ActorDporReduction::for_plan(Arc::clone(&code), plan_idx)
                    .with_queue_bound(has_queue_bound);
                return Self::run_with_reduction_and_context(
                    core, code, plan_idx, registry, sm, config, &mut red,
                );
            }
            (false, true) => {
                let mut red = ChooseSymmetryReduction::for_plan(Arc::clone(&code), plan_idx);
                return Self::run_with_reduction_and_context(
                    core, code, plan_idx, registry, sm, config, &mut red,
                );
            }
            (false, false) => {}
        }

        let keyer = StateKeyer::for_config(&code, plan_idx, config);
        // Never use cross-thread `encode_canonical`/`decode_canonical` when foreign types are
        // present, because non-default `Value::Foreign` instances cannot be decoded across threads.
        let can_parallel = config.workers > 1
            && config.state_key_mode == StateKeyMode::Hash128
            && code.foreign_types.is_empty()
            && match config.mode {
                ExplicitMode::Bfs => true,
                ExplicitMode::Dfs => !config.check_liveness || keyer.is_scalarset(),
                ExplicitMode::Iddfs | ExplicitMode::Auto => false,
            };

        if can_parallel {
            let start_time = Instant::now();
            let mode_name = mode_label(config.mode);
            if let Some(early) =
                check_blocking_lints_early(core, &code, plan_idx, sm, config, mode_name, start_time)
            {
                return early;
            }
            let deadline = config
                .timeout_ms
                .map(|ms| start_time + Duration::from_millis(ms));
            let runtime_config = runtime_config_for(config);
            let run_res = match config.mode {
                ExplicitMode::Bfs => run_parallel_bfs(
                    Arc::clone(&code),
                    plan_idx,
                    Arc::clone(&registry),
                    &runtime_config,
                    config,
                    &keyer,
                    deadline,
                ),
                ExplicitMode::Dfs => run_parallel_split_dfs(
                    Arc::clone(&code),
                    plan_idx,
                    Arc::clone(&registry),
                    &runtime_config,
                    config,
                    &keyer,
                    deadline,
                ),
                ExplicitMode::Iddfs | ExplicitMode::Auto => unreachable!(),
            };
            return finalize_outcome(
                core,
                code,
                plan_idx,
                registry,
                sm,
                runtime_config,
                config,
                mode_name,
                start_time,
                run_res,
            );
        }

        let mut no_red = NoReduction;
        Self::run_with_reduction_and_context(
            core,
            code,
            plan_idx,
            registry,
            sm,
            config,
            &mut no_red,
        )
    }

    /// Runs explicit-state exploration with a caller-supplied [`Reduction`] (e.g., DPOR,
    /// symmetry reduction, or composite reduction provided by `W3-A2`).
    ///
    /// **Safety-only `UnorderedBag` invariant**: when
    /// `config.transport_mode == TransportMode::UnorderedBag`, receiver-FIFO DPOR pruning and
    /// weak-fairness FIFO liveness checking are automatically disabled because receiver-FIFO
    /// independence does not hold under unordered bag message delivery; transport-independent
    /// `choose(n)` symmetry (`config.enable_symmetry`) remains supported.
    pub fn run_with_reduction<R: Reduction>(
        core: &CoreProgram,
        code: Arc<Code>,
        plan_idx: usize,
        registry: Arc<ForeignRegistry>,
        config: &ExplicitConfig,
        reduction: &mut R,
    ) -> ExplicitOutcome {
        Self::run_with_reduction_and_context(
            core, code, plan_idx, registry, None, config, reduction,
        )
    }

    /// Runs explicit-state exploration with a caller-supplied [`Reduction`] and optional
    /// [`SourceMap`] for `.p` source spans on bugs and static lints.
    pub fn run_with_reduction_and_context<R: Reduction>(
        core: &CoreProgram,
        code: Arc<Code>,
        plan_idx: usize,
        registry: Arc<ForeignRegistry>,
        sm: Option<&SourceMap>,
        config: &ExplicitConfig,
        reduction: &mut R,
    ) -> ExplicitOutcome {
        if config.transport_mode == TransportMode::UnorderedBag {
            let start_time = Instant::now();
            let mode_name = bag_mode_label(config.mode);
            if let Some(early) =
                check_blocking_lints_early(core, &code, plan_idx, sm, config, mode_name, start_time)
            {
                return early;
            }
            let deadline = config
                .timeout_ms
                .map(|ms| start_time + Duration::from_millis(ms));
            let runtime_config = runtime_config_for(config);
            let keyer = StateKeyer::for_config(&code, plan_idx, config);
            // Safety-only invariant: ignore FIFO `reduction` / DPOR under `UnorderedBag`
            // (transport-independent `enable_symmetry` is applied directly inside `run_bag_explicit`).
            let run_res = run_bag_explicit(
                Arc::clone(&code),
                plan_idx,
                Arc::clone(&registry),
                &runtime_config,
                config,
                &keyer,
                deadline,
            );
            return finalize_outcome(
                core,
                code,
                plan_idx,
                registry,
                sm,
                runtime_config,
                config,
                mode_name,
                start_time,
                run_res,
            );
        }

        if config.mode == ExplicitMode::Auto {
            return crate::explicit::auto::run_auto_with_reduction_and_context(
                core, code, plan_idx, registry, sm, config, reduction,
            );
        }

        let start_time = Instant::now();
        let mode_name = mode_label(config.mode);
        if let Some(early) =
            check_blocking_lints_early(core, &code, plan_idx, sm, config, mode_name, start_time)
        {
            return early;
        }
        let deadline = config
            .timeout_ms
            .map(|ms| start_time + Duration::from_millis(ms));
        let runtime_config = runtime_config_for(config);
        let keyer = StateKeyer::for_config(&code, plan_idx, config);

        let mut run_res = match config.mode {
            ExplicitMode::Dfs => run_dfs(
                Arc::clone(&code),
                plan_idx,
                Arc::clone(&registry),
                &runtime_config,
                config,
                &keyer,
                reduction,
                deadline,
            ),
            ExplicitMode::Bfs => run_bfs(
                Arc::clone(&code),
                plan_idx,
                Arc::clone(&registry),
                &runtime_config,
                config,
                &keyer,
                reduction,
                deadline,
            ),
            ExplicitMode::Iddfs => run_iddfs(
                Arc::clone(&code),
                plan_idx,
                Arc::clone(&registry),
                &runtime_config,
                config,
                &keyer,
                reduction,
                deadline,
            ),
            ExplicitMode::Auto => unreachable!(),
        };

        let pruned = reduction.pruned_count();
        if pruned > 0 {
            if config.enable_symmetry && !config.enable_dpor {
                run_res.stats.symmetry_pruned_actions =
                    run_res.stats.symmetry_pruned_actions.saturating_add(pruned);
            } else {
                run_res.stats.dpor_pruned_actions =
                    run_res.stats.dpor_pruned_actions.saturating_add(pruned);
            }
        }

        finalize_outcome(
            core,
            code,
            plan_idx,
            registry,
            sm,
            runtime_config,
            config,
            mode_name,
            start_time,
            run_res,
        )
    }
}

pub(crate) fn runtime_config_for(config: &ExplicitConfig) -> RuntimeConfig {
    RuntimeConfig {
        max_queue_size: config.max_queue_size,
        transport: config.transport_mode,
        ..RuntimeConfig::default()
    }
}

fn mode_label(mode: ExplicitMode) -> &'static str {
    match mode {
        ExplicitMode::Dfs => "explicit-dfs",
        ExplicitMode::Bfs => "explicit-bfs",
        ExplicitMode::Iddfs => "explicit-iddfs",
        ExplicitMode::Auto => "auto",
    }
}

fn bag_mode_label(mode: ExplicitMode) -> &'static str {
    match mode {
        ExplicitMode::Dfs => "explicit-dfs-bag",
        ExplicitMode::Bfs => "explicit-bfs-bag",
        ExplicitMode::Iddfs => "explicit-iddfs-bag",
        ExplicitMode::Auto => "auto-bag",
    }
}

/// Dual-mode visited state table supporting `Hash128` and memory-tracked `ExactBytes`.
enum VisitedMap {
    Hash128(FxHashMap<u128, usize>),
    ExactBytes {
        map: FxHashMap<Box<[u8]>, usize>,
        bytes_used: usize,
    },
}

/// Precomputed key ready to look up or insert into [`VisitedMap`].
#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub(crate) enum StateKey {
    Hash128(u128),
    ExactBytes(Box<[u8]>),
}

impl StateKey {
    #[inline]
    pub(crate) fn approx_bytes(&self) -> usize {
        match self {
            Self::Hash128(_) => HASH128_ENTRY_BYTES,
            Self::ExactBytes(b) => b.len().saturating_add(EXACT_ENTRY_OVERHEAD_BYTES),
        }
    }
}

impl VisitedMap {
    fn new(mode: StateKeyMode) -> Self {
        match mode {
            StateKeyMode::Hash128 => Self::Hash128(FxHashMap::default()),
            StateKeyMode::ExactBytes => Self::ExactBytes {
                map: FxHashMap::default(),
                bytes_used: 0,
            },
        }
    }

    fn get(&self, key: &StateKey) -> Option<usize> {
        match (self, key) {
            (Self::Hash128(m), StateKey::Hash128(h)) => m.get(h).copied(),
            (Self::ExactBytes { map, .. }, StateKey::ExactBytes(b)) => map.get(b).copied(),
            _ => unreachable!("StateKey mode mismatch"),
        }
    }

    fn insert(&mut self, key: StateKey) -> usize {
        let id = self.len();
        match (self, key) {
            (Self::Hash128(m), StateKey::Hash128(h)) => {
                m.insert(h, id);
            }
            (Self::ExactBytes { map, bytes_used }, StateKey::ExactBytes(b)) => {
                *bytes_used = bytes_used.saturating_add(b.len() + EXACT_ENTRY_OVERHEAD_BYTES);
                map.insert(b, id);
            }
            _ => unreachable!("StateKey mode mismatch"),
        }
        id
    }

    #[inline]
    fn len(&self) -> usize {
        match self {
            Self::Hash128(m) => m.len(),
            Self::ExactBytes { map, .. } => map.len(),
        }
    }

    #[inline]
    fn memory_bytes(&self) -> usize {
        match self {
            Self::Hash128(m) => m.len() * HASH128_ENTRY_BYTES,
            Self::ExactBytes { bytes_used, .. } => *bytes_used,
        }
    }
}

/// Depth-tracking visited map for IDDFS (ensures diamonds reached at shallower depths re-expand).
enum DepthVisitedMap {
    Hash128(FxHashMap<u128, usize>),
    ExactBytes {
        map: FxHashMap<Box<[u8]>, usize>,
        bytes_used: usize,
    },
}

impl DepthVisitedMap {
    fn new(mode: StateKeyMode) -> Self {
        match mode {
            StateKeyMode::Hash128 => Self::Hash128(FxHashMap::default()),
            StateKeyMode::ExactBytes => Self::ExactBytes {
                map: FxHashMap::default(),
                bytes_used: 0,
            },
        }
    }

    fn best_depth(&self, key: &StateKey) -> Option<usize> {
        match (self, key) {
            (Self::Hash128(m), StateKey::Hash128(h)) => m.get(h).copied(),
            (Self::ExactBytes { map, .. }, StateKey::ExactBytes(b)) => map.get(b).copied(),
            _ => unreachable!("StateKey mode mismatch"),
        }
    }

    fn record_depth(&mut self, key: StateKey, depth: usize) {
        match (self, key) {
            (Self::Hash128(m), StateKey::Hash128(h)) => {
                m.insert(h, depth);
            }
            (Self::ExactBytes { map, bytes_used }, StateKey::ExactBytes(b)) => {
                if let Some(existing) = map.get_mut(&b) {
                    *existing = depth;
                } else {
                    *bytes_used = bytes_used.saturating_add(b.len() + EXACT_ENTRY_OVERHEAD_BYTES);
                    map.insert(b, depth);
                }
            }
            _ => unreachable!("StateKey mode mismatch"),
        }
    }

    #[inline]
    fn len(&self) -> usize {
        match self {
            Self::Hash128(m) => m.len(),
            Self::ExactBytes { map, .. } => map.len(),
        }
    }

    #[inline]
    fn memory_bytes(&self) -> usize {
        match self {
            Self::Hash128(m) => m.len() * HASH128_ENTRY_BYTES,
            Self::ExactBytes { bytes_used, .. } => *bytes_used,
        }
    }
}

/// 16-shard lock-striped `FxHashSet<u128>` visited cache for multi-core exploration.
struct ShardedVisitedSet {
    shards: Vec<Mutex<FxHashSet<u128>>>,
    count: AtomicUsize,
}

impl ShardedVisitedSet {
    fn new() -> Self {
        let mut shards = Vec::with_capacity(PARALLEL_CACHE_SHARDS);
        for _ in 0..PARALLEL_CACHE_SHARDS {
            shards.push(Mutex::new(FxHashSet::default()));
        }
        Self {
            shards,
            count: AtomicUsize::new(0),
        }
    }

    /// Inserts `hash` if absent and within `max_states` / `max_memory_bytes`.
    /// Returns `InsertStatus::Inserted`, `InsertStatus::AlreadyPresent`, or `InsertStatus::BudgetExceeded`.
    fn try_insert(
        &self,
        hash: u128,
        max_states: usize,
        max_memory_bytes: usize,
    ) -> ShardedInsertStatus {
        let idx = (hash as usize) & (PARALLEL_CACHE_SHARDS - 1);
        let mut guard = self.shards[idx].lock().expect("visited shard poisoned");
        if guard.contains(&hash) {
            return ShardedInsertStatus::AlreadyPresent;
        }
        let cur = self.count.load(Ordering::Relaxed);
        if cur >= max_states || cur.saturating_mul(HASH128_ENTRY_BYTES) >= max_memory_bytes {
            return ShardedInsertStatus::BudgetExceeded;
        }
        guard.insert(hash);
        self.count.fetch_add(1, Ordering::Relaxed);
        ShardedInsertStatus::Inserted
    }

    #[inline]
    fn len(&self) -> usize {
        self.count.load(Ordering::Relaxed)
    }
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
enum ShardedInsertStatus {
    Inserted,
    AlreadyPresent,
    BudgetExceeded,
}

/// Classifies a `StepAction` before stepping `rt` to record exact actor & fair-choice metadata.
fn classify_action(rt: &Runtime, action: StepAction) -> (MachineInstanceId, bool, Option<usize>) {
    match action {
        StepAction::RunActor(actor) => (actor, false, None),
        StepAction::Choose { actor, choice } => {
            let is_fair = rt.is_waiting_fair_choose(actor);
            (actor, is_fair, Some(choice))
        }
    }
}

/// Checks quiescence bugs (hot `spec` monitor or blocked `receive` deadlock) on a terminal state.
pub(crate) fn check_quiescence_bug(
    code: &Code,
    rt: &Runtime,
    actions: &[StepAction],
) -> Option<FoundExplicitBug> {
    if rt.has_hot_monitor() {
        let (m_label, st_name, _) = find_hot_monitor_info(code, rt);
        let message = match (m_label, st_name) {
            (Some(m), Some(s)) => {
                format!("Liveness violation: monitor {m} ended in hot state '{s}' at termination")
            }
            _ => "Liveness violation: monitor ended in hot state at termination".to_string(),
        };
        return Some(FoundExplicitBug {
            category: BugCategory::LivenessViolation,
            message,
            actions: actions.to_vec(),
            bag_actions: None,
            is_liveness_cycle: false,
            liveness_ce: None,
        });
    }
    if rt.is_deadlocked() {
        return Some(FoundExplicitBug {
            category: BugCategory::Deadlock,
            message: deadlock_message(code, rt),
            actions: actions.to_vec(),
            bag_actions: None,
            is_liveness_cycle: false,
            liveness_ce: None,
        });
    }
    None
}

/// Creates the initial configuration, or the final result if initialization already ended the run.
pub(crate) fn init_root_runtime(
    code: &Arc<Code>,
    plan_idx: usize,
    registry: &Arc<ForeignRegistry>,
    runtime_config: &RuntimeConfig,
) -> Result<(Runtime, ExplicitStats), Box<SearchRunResult>> {
    let mut stats = ExplicitStats::default();
    match Runtime::new_with_observers(
        Arc::clone(code),
        plan_idx,
        Arc::clone(registry),
        runtime_config.clone(),
        None,
        Some(CoverageTracker::new()),
    ) {
        Ok(mut rt) => {
            stats.coverage = rt.take_coverage().unwrap_or_default();
            Ok((rt, stats))
        }
        Err(err) => Err(Box::new(match stats.end_run(code, None, None, &err) {
            None => SearchRunResult::without_bug(stats),
            Some(category) => SearchRunResult {
                found_bug: Some(FoundExplicitBug {
                    category,
                    message: format_vm_error(code, None, &err),
                    actions: Vec::new(),
                    bag_actions: None,
                    is_liveness_cycle: false,
                    liveness_ce: None,
                }),
                stats,
            },
        })),
    }
}

/// Searches for a run that goes on forever, ignoring reductions. Used only when an exhaustive
/// search met false assumptions and no final configuration: then an infinite run is all that can
/// be left to check. `None` if a limit left the question open (recorded in `stats`).
#[allow(clippy::too_many_arguments)]
fn has_infinite_run(
    code: &Arc<Code>,
    plan_idx: usize,
    registry: &Arc<ForeignRegistry>,
    runtime_config: &RuntimeConfig,
    config: &ExplicitConfig,
    keyer: &StateKeyer,
    deadline: Option<Instant>,
    limits: &mut LimitLog,
) -> Option<bool> {
    let Ok(root) = Runtime::new_with_config(
        Arc::clone(code),
        plan_idx,
        Arc::clone(registry),
        runtime_config.clone(),
    ) else {
        return Some(false);
    };
    let key_of = |rt: &mut BagRuntime| match config.transport_mode {
        TransportMode::UnorderedBag => keyer.bag_state_key(config.state_key_mode, rt.runtime()).1,
        TransportMode::ReceiverFifo => keyer.state_key(config.state_key_mode, rt.runtime_mut()).1,
    };

    let mut root = BagRuntime::new(root, config.transport_mode);
    let root_key = key_of(&mut root);
    let root_actions = root.enabled_actions();
    // `true` while the state is on the search path.
    let mut on_path: FxHashMap<StateKey, bool> = FxHashMap::default();
    on_path.insert(root_key.clone(), true);
    let mut stack = vec![(root, root_key, root_actions)];

    while let Some((rt, key, actions)) = stack.last_mut() {
        if let Some(dl) = deadline
            && Instant::now() >= dl
        {
            limits.hit(LimitKind::Time);
            return None;
        }
        let Some(action) = actions.pop() else {
            on_path.insert(key.clone(), false);
            stack.pop();
            continue;
        };
        let mut child = rt.clone();
        if child.step(action).is_err() {
            continue;
        }
        let child_key = key_of(&mut child);
        match on_path.get(&child_key) {
            Some(true) => return Some(true),
            Some(false) => {}
            None => {
                if on_path.len() >= config.max_states {
                    limits.hit(LimitKind::States);
                    return None;
                }
                on_path.insert(child_key.clone(), true);
                let child_actions = child.enabled_actions();
                stack.push((child, child_key, child_actions));
            }
        }
    }
    Some(false)
}

struct DfsFrame {
    state_id: usize,
    state_hash: u128,
    rt: Runtime,
    actions: Vec<StepAction>,
    /// All enabled actions, kept only while the reduction leaves some of them out.
    reduced_from: Vec<StepAction>,
    next_idx: usize,
    depth: usize,
}

impl DfsFrame {
    fn new<R: Reduction>(
        reduction: &mut R,
        state_id: usize,
        state_hash: u128,
        rt: Runtime,
        enabled: Vec<StepAction>,
        depth: usize,
    ) -> Self {
        let actions = reduction.select_actions(state_hash, &enabled);
        let reduced_from = if actions.len() < enabled.len() {
            enabled
        } else {
            Vec::new()
        };
        Self {
            state_id,
            state_hash,
            rt,
            actions,
            reduced_from,
            next_idx: 0,
            depth,
        }
    }

    /// Schedules the actions that the reduction left out (see [`Reduction::select_unreduced`]).
    fn expand_fully<R: Reduction>(&mut self, reduction: &mut R) {
        if self.reduced_from.is_empty() {
            return;
        }
        let enabled = std::mem::take(&mut self.reduced_from);
        for action in reduction.select_unreduced(self.state_hash, &enabled) {
            if !self.actions.contains(&action) {
                self.actions.push(action);
            }
        }
    }
}

/// Iterative explicit DFS with [`Reduction`] hooks and optional Emerson-Lei [`StateGraph`].
#[allow(clippy::too_many_arguments)]
fn run_dfs<R: Reduction>(
    code: Arc<Code>,
    plan_idx: usize,
    registry: Arc<ForeignRegistry>,
    runtime_config: &RuntimeConfig,
    config: &ExplicitConfig,
    keyer: &StateKeyer,
    reduction: &mut R,
    deadline: Option<Instant>,
) -> SearchRunResult {
    let (mut root_rt, mut stats) =
        match init_root_runtime(&code, plan_idx, &registry, runtime_config) {
            Ok(root) => root,
            Err(early) => return *early,
        };

    let mut visited = VisitedMap::new(config.state_key_mode);
    // Cyclic Emerson-Lei SCC weak-fairness liveness is disabled under scalarset quotienting
    // because quotient cycles may permute concrete actor identities; terminal hot monitors and
    // all safety/deadlock properties remain active.
    let mut graph =
        (config.check_liveness && !keyer.is_scalarset() && plan_has_hot_spec(&code, plan_idx))
            .then(|| StateGraph::from_runtime(&root_rt));
    stats.cycles_checked = graph.is_some();

    if let Some(limit) = zero_budget(config) {
        stats.limits.hit(limit);
        return SearchRunResult::without_bug(stats);
    }

    let (root_hash, root_key) = keyer.state_key(config.state_key_mode, &mut root_rt);
    let root_id = visited.insert(root_key);
    stats.states_visited = 1;

    let root_enabled = root_rt.enabled_actions();
    if let Some(ref mut g) = graph {
        g.add_node_from_runtime(root_id, root_hash, &root_rt, &root_enabled);
    }

    if root_enabled.is_empty() {
        if let Some(bug) = check_quiescence_bug(&code, &root_rt, &[]) {
            return SearchRunResult {
                found_bug: Some(bug),
                stats,
            };
        }
        if let Some(ref mut g) = graph {
            g.mark_fully_expanded(root_id);
        }
        stats.final_states = 1;
        return SearchRunResult::without_bug(stats);
    }

    if config.max_depth == 0 {
        stats.limits.hit(LimitKind::Depth);
        return SearchRunResult::without_bug(stats);
    }

    let mut stack: Vec<DfsFrame> = vec![DfsFrame::new(
        reduction,
        root_id,
        root_hash,
        root_rt,
        root_enabled,
        0,
    )];
    // Hashes of the states on `stack`. A hash collision would only expand a state needlessly.
    let mut on_stack: FxHashSet<u128> = FxHashSet::default();
    on_stack.insert(root_hash);
    let mut action_path: Vec<StepAction> = Vec::new();
    let mut found_bug: Option<FoundExplicitBug> = None;

    while let Some(frame) = stack.last_mut() {
        if stats.transitions_explored & 0xFF == 0
            && let Some(dl) = deadline
            && Instant::now() >= dl
        {
            stats.limits.hit(LimitKind::Time);
            break;
        }

        if frame.next_idx >= frame.actions.len() {
            let finished = stack.pop().expect("DFS stack non-empty");
            action_path.pop();
            // A cycle through a state whose actions were not all taken says nothing about fairness.
            if finished.reduced_from.is_empty()
                && let Some(ref mut g) = graph
            {
                g.mark_fully_expanded(finished.state_id);
            }
            on_stack.remove(&finished.state_hash);
            reduction.on_backtrack(finished.state_hash);
            continue;
        }

        let action = frame.actions[frame.next_idx];
        frame.next_idx += 1;
        let from_id = frame.state_id;
        let from_hash = frame.state_hash;
        let child_depth = frame.depth + 1;

        let (actor, is_fair_choose, chosen_branch) = classify_action(&frame.rt, action);
        let mut child_rt = frame.rt.clone();

        match stats.step(&mut child_rt, action) {
            Err(err) => match stats.end_run(&code, Some(&child_rt), Some(actor), &err) {
                None => {
                    // Nothing follows this step, so whatever was postponed must start here.
                    frame.expand_fully(reduction);
                    continue;
                }
                Some(category) => {
                    let mut bug_actions = action_path.clone();
                    bug_actions.push(action);
                    found_bug = Some(FoundExplicitBug {
                        category,
                        message: format_vm_error(&code, Some(&child_rt), &err),
                        actions: bug_actions,
                        bag_actions: None,
                        is_liveness_cycle: false,
                        liveness_ce: None,
                    });
                    break;
                }
            },
            Ok(meta) => {
                reduction.on_transition(from_hash, action, &meta);

                let (child_hash, child_key) = keyer.state_key(config.state_key_mode, &mut child_rt);
                if let Some(existing_id) = visited.get(&child_key) {
                    // Cycle proviso: a cycle in which no state is fully expanded could postpone
                    // the left-out actions forever. Every cycle has a step back into the stack.
                    if on_stack.contains(&child_hash) {
                        frame.expand_fully(reduction);
                    }
                    if keyer.is_scalarset() {
                        stats.symmetry_pruned_actions += 1;
                    }
                    if let Some(ref mut g) = graph {
                        g.add_edge(
                            from_id,
                            GraphEdge {
                                to: existing_id,
                                action,
                                actor,
                                is_fair_choose,
                                chosen_branch,
                                visited_cold_monitors: meta.cold_visited_monitors.clone(),
                            },
                        );
                    }
                    continue;
                }

                let child_enabled = child_rt.enabled_actions();
                if child_enabled.is_empty() {
                    let mut candidate_actions = action_path.clone();
                    candidate_actions.push(action);
                    if let Some(bug) = check_quiescence_bug(&code, &child_rt, &candidate_actions) {
                        found_bug = Some(bug);
                        break;
                    }
                }

                // Do NOT insert unexpanded depth-cutoff states into `visited` so a shallower
                // path reaching the same state later can still expand it!
                if !child_enabled.is_empty() && child_depth >= config.max_depth {
                    if child_depth > stats.max_depth_reached {
                        stats.max_depth_reached = child_depth;
                    }
                    stats.limits.hit(LimitKind::Depth);
                    continue;
                }

                let graph_mem = graph.as_ref().map_or(0, StateGraph::estimated_memory_bytes);
                if visited.len() >= config.max_states
                    || visited.memory_bytes().saturating_add(graph_mem) >= config.max_memory_bytes
                {
                    stats.limits.hit(storage_limit(visited.len(), config));
                    break;
                }

                let child_id = visited.insert(child_key);
                stats.states_visited = visited.len();
                if child_depth > stats.max_depth_reached {
                    stats.max_depth_reached = child_depth;
                }

                if let Some(ref mut g) = graph {
                    g.add_node_from_runtime(child_id, child_hash, &child_rt, &child_enabled);
                    g.add_edge(
                        from_id,
                        GraphEdge {
                            to: child_id,
                            action,
                            actor,
                            is_fair_choose,
                            chosen_branch,
                            visited_cold_monitors: meta.cold_visited_monitors.clone(),
                        },
                    );
                }

                if child_enabled.is_empty() {
                    stats.final_states += 1;
                    if let Some(ref mut g) = graph {
                        g.mark_fully_expanded(child_id);
                    }
                    continue;
                }

                action_path.push(action);
                on_stack.insert(child_hash);
                stack.push(DfsFrame::new(
                    reduction,
                    child_id,
                    child_hash,
                    child_rt,
                    child_enabled,
                    child_depth,
                ));
            }
        }
    }

    // Unwind any remaining stack frames cleanly for the reduction callback.
    while let Some(frame) = stack.pop() {
        reduction.on_backtrack(frame.state_hash);
    }

    let safety_stopped_early = found_bug.is_some();

    // Run exact Emerson-Lei SCC fair-cycle liveness check over the recorded `StateGraph`.
    if found_bug.is_none()
        && let Some(ref g) = graph
    {
        let live_res = check_liveness(g);
        stats.liveness_sccs_checked = live_res.sccs_checked;
        if let Some(ce) = live_res.counterexample {
            let msg = format!(
                "Liveness violation: spec monitor {}({}) has a fair accepting cycle avoiding cold states (prefix {} steps, cycle {} steps, SCC size {})",
                ce.monitor_name,
                ce.monitor_id.0,
                ce.prefix_actions.len(),
                ce.cycle_actions.len(),
                ce.scc_size,
            );
            let combined = ce.combined_actions();
            found_bug = Some(FoundExplicitBug {
                category: BugCategory::LivenessViolation,
                message: msg,
                actions: combined,
                bag_actions: None,
                is_liveness_cycle: true,
                liveness_ce: Some(ce),
            });
        }
    }

    stats.exhaustive_completed = stats.limits.is_empty() && !safety_stopped_early;

    SearchRunResult { found_bug, stats }
}

struct BfsNode {
    state_id: usize,
    state_hash: u128,
    rt: Runtime,
    depth: usize,
}

fn reconstruct_bfs_path(
    parents: &[Option<(usize, StepAction)>],
    parent_id: usize,
    final_action: StepAction,
) -> Vec<StepAction> {
    let mut actions = vec![final_action];
    let mut cur = parent_id;
    while let Some((prev, act)) = parents[cur] {
        actions.push(act);
        cur = prev;
    }
    actions.reverse();
    actions
}

/// Memory-capped shortest-path BFS (single-threaded, supports both `Hash128` and `ExactBytes`).
#[allow(clippy::too_many_arguments)]
fn run_bfs<R: Reduction>(
    code: Arc<Code>,
    plan_idx: usize,
    registry: Arc<ForeignRegistry>,
    runtime_config: &RuntimeConfig,
    config: &ExplicitConfig,
    keyer: &StateKeyer,
    reduction: &mut R,
    deadline: Option<Instant>,
) -> SearchRunResult {
    let (mut root_rt, mut stats) =
        match init_root_runtime(&code, plan_idx, &registry, runtime_config) {
            Ok(root) => root,
            Err(early) => return *early,
        };

    if let Some(limit) = zero_budget(config) {
        stats.limits.hit(limit);
        return SearchRunResult::without_bug(stats);
    }

    let mut visited = VisitedMap::new(config.state_key_mode);
    let (root_hash, root_key) = keyer.state_key(config.state_key_mode, &mut root_rt);
    let root_id = visited.insert(root_key);
    stats.states_visited = 1;

    let root_enabled = root_rt.enabled_actions();
    if root_enabled.is_empty() {
        if let Some(bug) = check_quiescence_bug(&code, &root_rt, &[]) {
            return SearchRunResult {
                found_bug: Some(bug),
                stats,
            };
        }
        stats.final_states = 1;
        return SearchRunResult::without_bug(stats);
    }

    if config.max_depth == 0 {
        stats.limits.hit(LimitKind::Depth);
        return SearchRunResult::without_bug(stats);
    }

    let mut parents: Vec<Option<(usize, StepAction)>> = vec![None];
    let mut queue = VecDeque::new();
    queue.push_back(BfsNode {
        state_id: root_id,
        state_hash: root_hash,
        rt: root_rt,
        depth: 0,
    });

    let mut found_bug: Option<FoundExplicitBug> = None;

    'bfs: while let Some(node) = queue.pop_front() {
        if stats.transitions_explored & 0xFF == 0
            && let Some(dl) = deadline
            && Instant::now() >= dl
        {
            stats.limits.hit(LimitKind::Time);
            break;
        }

        let enabled = node.rt.enabled_actions();
        if enabled.is_empty() {
            continue;
        }
        if node.depth >= config.max_depth {
            stats.limits.hit(LimitKind::Depth);
            continue;
        }

        let state_id = node.state_id;
        let state_hash = node.state_hash;
        let child_depth = node.depth + 1;
        let mut node = DfsFrame::new(
            reduction, state_id, state_hash, node.rt, enabled, node.depth,
        );

        while let Some(&action) = node.actions.get(node.next_idx) {
            node.next_idx += 1;
            let mut child_rt = node.rt.clone();

            match stats.step(&mut child_rt, action) {
                Err(err) => {
                    match stats.end_run(&code, Some(&child_rt), Some(action_actor(action)), &err) {
                        None => {
                            node.expand_fully(reduction);
                            continue;
                        }
                        Some(category) => {
                            let path = reconstruct_bfs_path(&parents, node.state_id, action);
                            found_bug = Some(FoundExplicitBug {
                                category,
                                message: format_vm_error(&code, Some(&child_rt), &err),
                                actions: path,
                                bag_actions: None,
                                is_liveness_cycle: false,
                                liveness_ce: None,
                            });
                            break 'bfs;
                        }
                    }
                }
                Ok(meta) => {
                    reduction.on_transition(node.state_hash, action, &meta);

                    let (child_hash, child_key) =
                        keyer.state_key(config.state_key_mode, &mut child_rt);
                    if visited.get(&child_key).is_some() {
                        // Cycle proviso. Breadth-first search has no stack to recognize a cycle
                        // by, but the last step of every cycle leads to a state seen before.
                        node.expand_fully(reduction);
                        if keyer.is_scalarset() {
                            stats.symmetry_pruned_actions += 1;
                        }
                        continue;
                    }

                    let child_enabled = child_rt.enabled_actions();
                    if child_enabled.is_empty() {
                        let path = reconstruct_bfs_path(&parents, node.state_id, action);
                        if let Some(bug) = check_quiescence_bug(&code, &child_rt, &path) {
                            found_bug = Some(bug);
                            reduction.on_backtrack(node.state_hash);
                            break 'bfs;
                        }
                    }

                    let parent_mem =
                        parents.len() * std::mem::size_of::<Option<(usize, StepAction)>>();
                    if visited.len() >= config.max_states
                        || visited.memory_bytes().saturating_add(parent_mem)
                            >= config.max_memory_bytes
                    {
                        stats.limits.hit(storage_limit(visited.len(), config));
                        break 'bfs;
                    }

                    let child_id = visited.insert(child_key);
                    parents.push(Some((node.state_id, action)));
                    stats.states_visited = visited.len();
                    if child_depth > stats.max_depth_reached {
                        stats.max_depth_reached = child_depth;
                    }

                    if child_enabled.is_empty() {
                        stats.final_states += 1;
                    } else {
                        if child_depth >= config.max_depth {
                            stats.limits.hit(LimitKind::Depth);
                        } else {
                            queue.push_back(BfsNode {
                                state_id: child_id,
                                state_hash: child_hash,
                                rt: child_rt,
                                depth: child_depth,
                            });
                        }
                    }
                }
            }
        }
        reduction.on_backtrack(state_hash);
    }

    stats.exhaustive_completed = stats.limits.is_empty() && found_bug.is_none();

    SearchRunResult { found_bug, stats }
}

/// Multi-core parallel frontier BFS using `std::thread::scope` and a 16-shard
/// `Mutex<FxHashSet<u128>>` split visited cache.
fn run_parallel_bfs(
    code: Arc<Code>,
    plan_idx: usize,
    registry: Arc<ForeignRegistry>,
    runtime_config: &RuntimeConfig,
    config: &ExplicitConfig,
    keyer: &StateKeyer,
    deadline: Option<Instant>,
) -> SearchRunResult {
    let (mut root_rt, mut stats) =
        match init_root_runtime(&code, plan_idx, &registry, runtime_config) {
            Ok(root) => root,
            Err(early) => return *early,
        };

    if let Some(limit) = zero_budget(config) {
        stats.limits.hit(limit);
        return SearchRunResult::without_bug(stats);
    }

    let root_hash = keyer.state_hash(&mut root_rt);
    let visited = ShardedVisitedSet::new();
    if visited.try_insert(root_hash, config.max_states, config.max_memory_bytes)
        == ShardedInsertStatus::BudgetExceeded
    {
        return SearchRunResult {
            found_bug: None,
            stats,
        };
    }
    stats.states_visited = 1;

    let root_enabled = root_rt.enabled_actions();
    if root_enabled.is_empty() {
        if let Some(bug) = check_quiescence_bug(&code, &root_rt, &[]) {
            return SearchRunResult {
                found_bug: Some(bug),
                stats,
            };
        }
        stats.final_states = 1;
        return SearchRunResult::without_bug(stats);
    }

    if config.max_depth == 0 {
        stats.limits.hit(LimitKind::Depth);
        return SearchRunResult::without_bug(stats);
    }

    let mut parents: Vec<Option<(usize, StepAction)>> = vec![None];
    let mut frontier: Vec<(usize, Box<[u8]>)> = vec![(0, encode_canonical(&root_rt))];
    let mut depth = 0usize;
    let mut found_bug: Option<FoundExplicitBug> = None;

    let workers = config.workers.max(1);

    while !frontier.is_empty() && depth < config.max_depth {
        if let Some(dl) = deadline
            && Instant::now() >= dl
        {
            stats.limits.hit(LimitKind::Time);
            break;
        }

        let next_depth = depth + 1;
        let stop_flag = AtomicBool::new(false);
        let first_bug: Mutex<Option<(usize, StepAction, BugCategory, String)>> = Mutex::new(None);

        type ParallelBfsChild = (usize, usize, StepAction, Box<[u8]>);

        let chunk_size = frontier.len().div_ceil(workers);
        let level_results: Vec<(Vec<ParallelBfsChild>, ExplicitStats)> = std::thread::scope(|s| {
            let mut handles = Vec::new();
            for chunk in frontier.chunks(chunk_size) {
                let code_c = Arc::clone(&code);
                let reg_c = Arc::clone(&registry);
                let visited_ref = &visited;
                let stop_ref = &stop_flag;
                let bug_ref = &first_bug;

                handles.push(s.spawn(move || {
                    let mut local_next: Vec<ParallelBfsChild> = Vec::new();
                    let mut local = ExplicitStats::default();

                    for &(parent_id, ref state_bytes) in chunk {
                        if stop_ref.load(Ordering::Relaxed) {
                            break;
                        }
                        if let Some(dl) = deadline
                            && Instant::now() >= dl
                        {
                            local.limits.hit(LimitKind::Time);
                            stop_ref.store(true, Ordering::Relaxed);
                            break;
                        }

                        let Ok(rt) =
                            decode_canonical(Arc::clone(&code_c), Arc::clone(&reg_c), state_bytes)
                        else {
                            local.limits.hit(LimitKind::StateRestore);
                            continue;
                        };
                        let enabled = rt.enabled_actions();
                        for (act_idx, action) in enabled.into_iter().enumerate() {
                            if stop_ref.load(Ordering::Relaxed) {
                                break;
                            }
                            let mut child_rt = rt.clone();

                            match local.step(&mut child_rt, action) {
                                Err(err) => match local.end_run(
                                    &code_c,
                                    Some(&child_rt),
                                    Some(action_actor(action)),
                                    &err,
                                ) {
                                    None => continue,
                                    Some(cat) => {
                                        let msg = format_vm_error(&code_c, Some(&child_rt), &err);
                                        let mut guard = bug_ref.lock().expect("bug mutex poisoned");
                                        if guard.as_ref().is_none_or(|cur| parent_id < cur.0) {
                                            *guard = Some((parent_id, action, cat, msg));
                                        }
                                        stop_ref.store(true, Ordering::Relaxed);
                                        break;
                                    }
                                },
                                Ok(_) => {
                                    let child_hash = keyer.state_hash(&mut child_rt);
                                    let child_enabled = child_rt.enabled_actions();
                                    if child_enabled.is_empty()
                                        && let Some(qbug) =
                                            check_quiescence_bug(&code_c, &child_rt, &[])
                                    {
                                        let mut guard = bug_ref.lock().expect("bug mutex poisoned");
                                        if guard.as_ref().is_none_or(|cur| parent_id < cur.0) {
                                            *guard = Some((
                                                parent_id,
                                                action,
                                                qbug.category,
                                                qbug.message,
                                            ));
                                        }
                                        stop_ref.store(true, Ordering::Relaxed);
                                        break;
                                    }

                                    match visited_ref.try_insert(
                                        child_hash,
                                        config.max_states,
                                        config.max_memory_bytes,
                                    ) {
                                        ShardedInsertStatus::AlreadyPresent => continue,
                                        ShardedInsertStatus::BudgetExceeded => {
                                            local
                                                .limits
                                                .hit(storage_limit(visited_ref.len(), config));
                                            stop_ref.store(true, Ordering::Relaxed);
                                            break;
                                        }
                                        ShardedInsertStatus::Inserted => {
                                            local.max_depth_reached =
                                                local.max_depth_reached.max(next_depth);
                                            if child_enabled.is_empty() {
                                                local.final_states += 1;
                                            } else {
                                                if next_depth >= config.max_depth {
                                                    local.limits.hit(LimitKind::Depth);
                                                } else {
                                                    local_next.push((
                                                        parent_id,
                                                        act_idx,
                                                        action,
                                                        encode_canonical(&child_rt),
                                                    ));
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    (local_next, local)
                }));
            }

            handles
                .into_iter()
                .map(|h| h.join().expect("parallel BFS worker panicked"))
                .collect()
        });

        let mut merged: Vec<ParallelBfsChild> = Vec::new();
        for (children, local) in level_results {
            merged.extend(children);
            stats.absorb(local);
        }
        stats.states_visited = visited.len();

        if let Some((parent_id, action, category, message)) =
            first_bug.into_inner().expect("bug mutex poisoned")
        {
            let path = reconstruct_bfs_path(&parents, parent_id, action);
            found_bug = Some(FoundExplicitBug {
                category,
                message,
                actions: path,
                bag_actions: None,
                is_liveness_cycle: false,
                liveness_ce: None,
            });
            break;
        }

        merged.sort_by_key(|(parent_id, act_idx, _, _)| (*parent_id, *act_idx));

        let mut next_frontier = Vec::with_capacity(merged.len());
        for (parent_id, _, action, bytes) in merged {
            let child_id = parents.len();
            parents.push(Some((parent_id, action)));
            next_frontier.push((child_id, bytes));
        }

        frontier = next_frontier;
        depth = next_depth;

        if stop_flag.load(Ordering::Relaxed) {
            break;
        }
    }

    stats.exhaustive_completed = stats.limits.is_empty() && found_bug.is_none();

    SearchRunResult { found_bug, stats }
}

/// Multi-core parallel split-cache DFS: seeds an initial BFS frontier to split across
/// `workers` threads, then runs parallel iterative DFS workers sharing a 16-shard
/// `Mutex<FxHashSet<u128>>` visited cache.
fn run_parallel_split_dfs(
    code: Arc<Code>,
    plan_idx: usize,
    registry: Arc<ForeignRegistry>,
    runtime_config: &RuntimeConfig,
    config: &ExplicitConfig,
    keyer: &StateKeyer,
    deadline: Option<Instant>,
) -> SearchRunResult {
    let (mut root_rt, mut stats) =
        match init_root_runtime(&code, plan_idx, &registry, runtime_config) {
            Ok(root) => root,
            Err(early) => return *early,
        };

    if let Some(limit) = zero_budget(config) {
        stats.limits.hit(limit);
        return SearchRunResult::without_bug(stats);
    }

    let root_hash = keyer.state_hash(&mut root_rt);
    let visited = ShardedVisitedSet::new();
    if visited.try_insert(root_hash, config.max_states, config.max_memory_bytes)
        == ShardedInsertStatus::BudgetExceeded
    {
        return SearchRunResult {
            found_bug: None,
            stats,
        };
    }
    stats.states_visited = 1;

    let root_enabled = root_rt.enabled_actions();
    if root_enabled.is_empty() {
        if let Some(bug) = check_quiescence_bug(&code, &root_rt, &[]) {
            return SearchRunResult {
                found_bug: Some(bug),
                stats,
            };
        }
        stats.final_states = 1;
        return SearchRunResult::without_bug(stats);
    }

    if config.max_depth == 0 {
        stats.limits.hit(LimitKind::Depth);
        return SearchRunResult::without_bug(stats);
    }

    let workers = config.workers.max(1);
    let target_roots = workers * 4;

    // Phase 1: Shallow BFS expansion until we have enough independent roots to distribute.
    // A child at `max_depth` does not stop the loop: its siblings are still expanded.
    let mut frontier: Vec<(Runtime, Vec<StepAction>)> = vec![(root_rt, Vec::new())];
    let mut cur_depth = 0usize;

    'seed: while !frontier.is_empty()
        && frontier.len() < target_roots
        && cur_depth < config.max_depth
        && cur_depth < 4
    {
        if let Some(dl) = deadline
            && Instant::now() >= dl
        {
            stats.limits.hit(LimitKind::Time);
            break;
        }
        let mut next = Vec::new();
        for (rt, path) in std::mem::take(&mut frontier) {
            let enabled = rt.enabled_actions();
            for action in enabled {
                let mut child_rt = rt.clone();
                match stats.step(&mut child_rt, action) {
                    Err(err) => match stats.end_run(
                        &code,
                        Some(&child_rt),
                        Some(action_actor(action)),
                        &err,
                    ) {
                        None => continue,
                        Some(category) => {
                            let mut bug_path = path.clone();
                            bug_path.push(action);
                            return SearchRunResult {
                                found_bug: Some(FoundExplicitBug {
                                    category,
                                    message: format_vm_error(&code, Some(&child_rt), &err),
                                    actions: bug_path,
                                    bag_actions: None,
                                    is_liveness_cycle: false,
                                    liveness_ce: None,
                                }),
                                stats,
                            };
                        }
                    },
                    Ok(_) => {
                        let child_hash = keyer.state_hash(&mut child_rt);
                        let child_enabled = child_rt.enabled_actions();
                        if child_enabled.is_empty() {
                            let mut bug_path = path.clone();
                            bug_path.push(action);
                            if let Some(bug) = check_quiescence_bug(&code, &child_rt, &bug_path) {
                                return SearchRunResult {
                                    found_bug: Some(bug),
                                    stats,
                                };
                            }
                        }
                        match visited.try_insert(
                            child_hash,
                            config.max_states,
                            config.max_memory_bytes,
                        ) {
                            ShardedInsertStatus::AlreadyPresent => continue,
                            ShardedInsertStatus::BudgetExceeded => {
                                stats.limits.hit(storage_limit(visited.len(), config));
                                break 'seed;
                            }
                            ShardedInsertStatus::Inserted => {
                                stats.states_visited = visited.len();
                                if cur_depth + 1 > stats.max_depth_reached {
                                    stats.max_depth_reached = cur_depth + 1;
                                }
                                if child_enabled.is_empty() {
                                    stats.final_states += 1;
                                } else {
                                    if cur_depth + 1 >= config.max_depth {
                                        stats.limits.hit(LimitKind::Depth);
                                    } else {
                                        let mut child_path = path.clone();
                                        child_path.push(action);
                                        next.push((child_rt, child_path));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        frontier = next;
        cur_depth += 1;
    }

    if frontier.is_empty() || !stats.limits.is_empty() {
        return SearchRunResult::without_bug(stats);
    }

    // Encode frontier roots into `Send`-safe canonical byte snapshots.
    let send_roots: Vec<(Box<[u8]>, Vec<StepAction>)> = frontier
        .into_iter()
        .map(|(rt, path)| (encode_canonical(&rt), path))
        .collect();

    let next_root = AtomicUsize::new(0);
    let stop_flag = AtomicBool::new(false);
    let found_bug_mutex: Mutex<Option<FoundExplicitBug>> = Mutex::new(None);

    // Phase 2: Parallel DFS workers sharing the 16-shard visited cache.
    let worker_stats: Vec<ExplicitStats> = std::thread::scope(|s| {
        let mut handles = Vec::with_capacity(workers);
        for _ in 0..workers {
            let code_c = Arc::clone(&code);
            let reg_c = Arc::clone(&registry);
            let roots_ref = &send_roots;
            let next_ref = &next_root;
            let visited_ref = &visited;
            let stop_ref = &stop_flag;
            let bug_ref = &found_bug_mutex;

            handles.push(s.spawn(move || {
                let mut local = ExplicitStats::default();
                loop {
                    if stop_ref.load(Ordering::Relaxed) {
                        break;
                    }
                    let idx = next_ref.fetch_add(1, Ordering::Relaxed);
                    if idx >= roots_ref.len() {
                        break;
                    }
                    let (ref bytes, ref prefix) = roots_ref[idx];
                    let Ok(start_rt) =
                        decode_canonical(Arc::clone(&code_c), Arc::clone(&reg_c), bytes)
                    else {
                        local.limits.hit(LimitKind::StateRestore);
                        continue;
                    };
                    let start_enabled = start_rt.enabled_actions();
                    if start_enabled.is_empty() {
                        continue;
                    }

                    struct LocalFrame {
                        rt: Runtime,
                        actions: Vec<StepAction>,
                        next_idx: usize,
                        depth: usize,
                    }

                    let mut stack = vec![LocalFrame {
                        rt: start_rt,
                        actions: start_enabled,
                        next_idx: 0,
                        depth: prefix.len(),
                    }];
                    let mut path = prefix.clone();

                    while let Some(frame) = stack.last_mut() {
                        if stop_ref.load(Ordering::Relaxed) {
                            break;
                        }
                        if local.transitions_explored & 0xFF == 0
                            && let Some(dl) = deadline
                            && Instant::now() >= dl
                        {
                            local.limits.hit(LimitKind::Time);
                            stop_ref.store(true, Ordering::Relaxed);
                            break;
                        }

                        if frame.next_idx >= frame.actions.len() {
                            stack.pop();
                            if path.len() > prefix.len() {
                                path.pop();
                            }
                            continue;
                        }

                        let action = frame.actions[frame.next_idx];
                        frame.next_idx += 1;
                        let child_depth = frame.depth + 1;
                        let mut child_rt = frame.rt.clone();

                        match local.step(&mut child_rt, action) {
                            Err(err) => match local.end_run(
                                &code_c,
                                Some(&child_rt),
                                Some(action_actor(action)),
                                &err,
                            ) {
                                None => continue,
                                Some(category) => {
                                    let mut bug_path = path.clone();
                                    bug_path.push(action);
                                    let mut guard = bug_ref.lock().expect("bug mutex poisoned");
                                    if guard.is_none() {
                                        *guard = Some(FoundExplicitBug {
                                            category,
                                            message: format_vm_error(
                                                &code_c,
                                                Some(&child_rt),
                                                &err,
                                            ),
                                            actions: bug_path,
                                            bag_actions: None,
                                            is_liveness_cycle: false,
                                            liveness_ce: None,
                                        });
                                    }
                                    stop_ref.store(true, Ordering::Relaxed);
                                    break;
                                }
                            },
                            Ok(_) => {
                                let child_hash = keyer.state_hash(&mut child_rt);
                                let child_enabled = child_rt.enabled_actions();
                                if child_enabled.is_empty() {
                                    let mut bug_path = path.clone();
                                    bug_path.push(action);
                                    if let Some(qbug) =
                                        check_quiescence_bug(&code_c, &child_rt, &bug_path)
                                    {
                                        let mut guard = bug_ref.lock().expect("bug mutex poisoned");
                                        if guard.is_none() {
                                            *guard = Some(qbug);
                                        }
                                        stop_ref.store(true, Ordering::Relaxed);
                                        break;
                                    }
                                }

                                // Do NOT insert unexpanded depth-cutoff states into `visited` so
                                // a shallower path reaching the same state can still expand it!
                                if !child_enabled.is_empty() && child_depth >= config.max_depth {
                                    local.max_depth_reached =
                                        local.max_depth_reached.max(child_depth);
                                    local.limits.hit(LimitKind::Depth);
                                    continue;
                                }

                                match visited_ref.try_insert(
                                    child_hash,
                                    config.max_states,
                                    config.max_memory_bytes,
                                ) {
                                    ShardedInsertStatus::AlreadyPresent => continue,
                                    ShardedInsertStatus::BudgetExceeded => {
                                        local.limits.hit(storage_limit(visited_ref.len(), config));
                                        stop_ref.store(true, Ordering::Relaxed);
                                        break;
                                    }
                                    ShardedInsertStatus::Inserted => {
                                        local.max_depth_reached =
                                            local.max_depth_reached.max(child_depth);
                                        if child_enabled.is_empty() {
                                            local.final_states += 1;
                                            continue;
                                        }
                                        path.push(action);
                                        stack.push(LocalFrame {
                                            rt: child_rt,
                                            actions: child_enabled,
                                            next_idx: 0,
                                            depth: child_depth,
                                        });
                                    }
                                }
                            }
                        }
                    }
                }
                local
            }));
        }

        handles
            .into_iter()
            .map(|h| h.join().expect("parallel split-DFS worker panicked"))
            .collect()
    });

    let found_bug = found_bug_mutex.into_inner().expect("bug mutex poisoned");
    for local in worker_stats {
        stats.absorb(local);
    }
    stats.states_visited = visited.len();
    stats.exhaustive_completed = stats.limits.is_empty() && found_bug.is_none();

    SearchRunResult { found_bug, stats }
}

/// Iterative-deepening DFS (`limit = 1..=config.max_depth`) finding guaranteed shortest
/// safety counterexamples using `O(d)` stack memory.
#[allow(clippy::too_many_arguments)]
fn run_iddfs<R: Reduction>(
    code: Arc<Code>,
    plan_idx: usize,
    registry: Arc<ForeignRegistry>,
    runtime_config: &RuntimeConfig,
    config: &ExplicitConfig,
    keyer: &StateKeyer,
    reduction: &mut R,
    deadline: Option<Instant>,
) -> SearchRunResult {
    let (mut root_rt, mut stats) =
        match init_root_runtime(&code, plan_idx, &registry, runtime_config) {
            Ok(root) => root,
            Err(early) => return *early,
        };

    if let Some(limit) = zero_budget(config) {
        stats.limits.hit(limit);
        return SearchRunResult::without_bug(stats);
    }

    let root_hash = keyer.state_hash(&mut root_rt);
    let root_enabled = root_rt.enabled_actions();
    stats.states_visited = 1;

    if root_enabled.is_empty() {
        if let Some(bug) = check_quiescence_bug(&code, &root_rt, &[]) {
            return SearchRunResult {
                found_bug: Some(bug),
                stats,
            };
        }
        stats.final_states = 1;
        return SearchRunResult::without_bug(stats);
    }

    if config.max_depth == 0 {
        stats.limits.hit(LimitKind::Depth);
        return SearchRunResult::without_bug(stats);
    }

    let mut found_bug: Option<FoundExplicitBug> = None;

    for limit in 1..=config.max_depth {
        if let Some(dl) = deadline
            && Instant::now() >= dl
        {
            stats.limits.hit(LimitKind::Time);
            break;
        }

        let mut best_depth = DepthVisitedMap::new(config.state_key_mode);
        let (_, root_key) = keyer.state_key(config.state_key_mode, &mut root_rt);
        best_depth.record_depth(root_key, 0);

        // Every iteration starts over, so only the last one counts.
        stats.discarded_by_assume = 0;
        stats.final_states = 0;
        let mut stack: Vec<DfsFrame> = vec![DfsFrame::new(
            reduction,
            0,
            root_hash,
            root_rt.clone(),
            root_enabled.clone(),
            0,
        )];
        let mut on_stack: FxHashSet<u128> = FxHashSet::default();
        on_stack.insert(root_hash);
        let mut action_path: Vec<StepAction> = Vec::new();
        let mut hit_depth_cutoff = false;
        let mut budget_hit = false;

        while let Some(frame) = stack.last_mut() {
            if stats.transitions_explored & 0xFF == 0
                && let Some(dl) = deadline
                && Instant::now() >= dl
            {
                stats.limits.hit(LimitKind::Time);
                budget_hit = true;
                break;
            }

            if frame.next_idx >= frame.actions.len() {
                let finished = stack.pop().expect("IDDFS stack non-empty");
                action_path.pop();
                on_stack.remove(&finished.state_hash);
                reduction.on_backtrack(finished.state_hash);
                continue;
            }

            let action = frame.actions[frame.next_idx];
            frame.next_idx += 1;
            let from_hash = frame.state_hash;
            let child_depth = frame.depth + 1;

            let mut child_rt = frame.rt.clone();

            match stats.step(&mut child_rt, action) {
                Err(err) => {
                    match stats.end_run(&code, Some(&child_rt), Some(action_actor(action)), &err) {
                        None => {
                            frame.expand_fully(reduction);
                            continue;
                        }
                        Some(category) => {
                            let mut bug_actions = action_path.clone();
                            bug_actions.push(action);
                            found_bug = Some(FoundExplicitBug {
                                category,
                                message: format_vm_error(&code, Some(&child_rt), &err),
                                actions: bug_actions,
                                bag_actions: None,
                                is_liveness_cycle: false,
                                liveness_ce: None,
                            });
                            break;
                        }
                    }
                }
                Ok(meta) => {
                    reduction.on_transition(from_hash, action, &meta);

                    let (child_hash, child_key) =
                        keyer.state_key(config.state_key_mode, &mut child_rt);
                    if let Some(prev_d) = best_depth.best_depth(&child_key)
                        && prev_d <= child_depth
                    {
                        // Cycle proviso, as in `run_dfs`.
                        if on_stack.contains(&child_hash) {
                            frame.expand_fully(reduction);
                        }
                        if keyer.is_scalarset() {
                            stats.symmetry_pruned_actions += 1;
                        }
                        continue;
                    }

                    let child_enabled = child_rt.enabled_actions();
                    if child_enabled.is_empty() {
                        let mut bug_actions = action_path.clone();
                        bug_actions.push(action);
                        if let Some(bug) = check_quiescence_bug(&code, &child_rt, &bug_actions) {
                            found_bug = Some(bug);
                            break;
                        }
                    }

                    let is_new_state = best_depth.best_depth(&child_key).is_none();
                    if is_new_state
                        && (best_depth.len() >= config.max_states
                            || best_depth.memory_bytes() >= config.max_memory_bytes)
                    {
                        stats.limits.hit(storage_limit(best_depth.len(), config));
                        budget_hit = true;
                        break;
                    }

                    best_depth.record_depth(child_key, child_depth);
                    if best_depth.len() > stats.states_visited {
                        stats.states_visited = best_depth.len();
                    }
                    if child_depth > stats.max_depth_reached {
                        stats.max_depth_reached = child_depth;
                    }

                    if child_enabled.is_empty() {
                        stats.final_states += 1;
                        continue;
                    }

                    if child_depth >= limit {
                        hit_depth_cutoff = true;
                        continue;
                    }

                    action_path.push(action);
                    on_stack.insert(child_hash);
                    stack.push(DfsFrame::new(
                        reduction,
                        0,
                        child_hash,
                        child_rt,
                        child_enabled,
                        child_depth,
                    ));
                }
            }
        }

        // Unwind any remaining stack frames and reset reduction state cleanly between iterations.
        while let Some(frame) = stack.pop() {
            reduction.on_backtrack(frame.state_hash);
        }
        reduction.reset();

        if found_bug.is_some() {
            break;
        }
        if budget_hit || !hit_depth_cutoff {
            // Out of budget, or the entire reachable state space fits within `limit`.
            break;
        }
        if limit == config.max_depth {
            stats.limits.hit(LimitKind::Depth);
        }
    }

    stats.exhaustive_completed = stats.limits.is_empty() && found_bug.is_none();

    SearchRunResult { found_bug, stats }
}

/// [`check_quiescence_bug`] for [`TransportMode::UnorderedBag`]. How a run ends does not depend
/// on fairness, so a spec that ends hot is a bug here too (SEMANTICS 9.2).
fn check_bag_quiescence_bug(
    code: &Code,
    bag_rt: &BagRuntime,
    bag_actions: &[BagAction],
) -> Option<FoundExplicitBug> {
    if !bag_rt.enabled_actions().is_empty() {
        return None;
    }
    check_quiescence_bug(code, bag_rt.runtime(), &[]).map(|bug| FoundExplicitBug {
        bag_actions: Some(bag_actions.to_vec()),
        ..bug
    })
}

/// Safety-only explicit explorer for [`TransportMode::UnorderedBag`].
///
/// Enforces the safety-only invariant:
/// - Receiver-FIFO DPOR assumptions are never applied.
/// - Weak-fairness FIFO liveness checks are disabled.
/// - Uses arrival-order-independent canonical bag multiset keys (composing cleanly with
///   `enable_scalarset` when both are enabled).
fn run_bag_explicit(
    code: Arc<Code>,
    plan_idx: usize,
    registry: Arc<ForeignRegistry>,
    runtime_config: &RuntimeConfig,
    config: &ExplicitConfig,
    keyer: &StateKeyer,
    deadline: Option<Instant>,
) -> SearchRunResult {
    let (root_rt, mut stats) = match init_root_runtime(&code, plan_idx, &registry, runtime_config) {
        Ok(root) => root,
        Err(early) => return *early,
    };

    if let Some(limit) = zero_budget(config) {
        stats.limits.hit(limit);
        return SearchRunResult::without_bug(stats);
    }

    let root = BagRuntime::new(root_rt, TransportMode::UnorderedBag);
    let mut visited = VisitedMap::new(config.state_key_mode);
    let (_, root_key) = keyer.bag_state_key(config.state_key_mode, root.runtime());
    let root_id = visited.insert(root_key);
    stats.states_visited = 1;

    let mut choose_sym = config
        .enable_symmetry
        .then(|| ChooseSymmetryReduction::for_plan(Arc::clone(&code), plan_idx));

    let root_enabled = root.enabled_actions();
    if root_enabled.is_empty() {
        if let Some(bug) = check_bag_quiescence_bug(&code, &root, &[]) {
            return SearchRunResult {
                found_bug: Some(bug),
                stats,
            };
        }
        stats.final_states = 1;
        return SearchRunResult::without_bug(stats);
    }

    if config.max_depth == 0 {
        stats.limits.hit(LimitKind::Depth);
        return SearchRunResult::without_bug(stats);
    }

    let mut found_bug: Option<FoundExplicitBug> = None;

    if config.mode == ExplicitMode::Bfs {
        let mut parents: Vec<Option<(usize, BagAction)>> = vec![None];
        let mut queue: VecDeque<(usize, BagRuntime, usize)> = VecDeque::new();
        queue.push_back((root_id, root, 0));

        'bag_bfs: while let Some((node_id, node_rt, depth)) = queue.pop_front() {
            if stats.transitions_explored & 0xFF == 0
                && let Some(dl) = deadline
                && Instant::now() >= dl
            {
                stats.limits.hit(LimitKind::Time);
                break;
            }
            if depth >= config.max_depth {
                stats.limits.hit(LimitKind::Depth);
                continue;
            }

            let raw_actions = node_rt.enabled_actions();
            let actions = if let Some(ref mut sym) = choose_sym {
                sym.select_bag_actions(&raw_actions)
            } else {
                raw_actions
            };
            let child_depth = depth + 1;
            for action in actions {
                let mut child = node_rt.clone();
                match stats.step_bag(&mut child, action) {
                    Err(err) => match stats.end_run(
                        &code,
                        Some(child.runtime()),
                        Some(action.actor()),
                        &err,
                    ) {
                        None => continue,
                        Some(category) => {
                            let path = reconstruct_bag_bfs_path(&parents, node_id, action);
                            found_bug = Some(FoundExplicitBug {
                                category,
                                message: format_vm_error(&code, Some(child.runtime()), &err),
                                actions: Vec::new(),
                                bag_actions: Some(path),
                                is_liveness_cycle: false,
                                liveness_ce: None,
                            });
                            break 'bag_bfs;
                        }
                    },
                    Ok(_) => {
                        let (_, child_key) =
                            keyer.bag_state_key(config.state_key_mode, child.runtime());
                        if visited.get(&child_key).is_some() {
                            if keyer.is_scalarset() {
                                stats.symmetry_pruned_actions += 1;
                            }
                            continue;
                        }

                        let child_enabled = child.enabled_actions();
                        if child_enabled.is_empty() {
                            let path = reconstruct_bag_bfs_path(&parents, node_id, action);
                            if let Some(bug) = check_bag_quiescence_bug(&code, &child, &path) {
                                found_bug = Some(bug);
                                break 'bag_bfs;
                            }
                        }

                        let parent_mem =
                            parents.len() * std::mem::size_of::<Option<(usize, BagAction)>>();
                        if visited.len() >= config.max_states
                            || visited.memory_bytes().saturating_add(parent_mem)
                                >= config.max_memory_bytes
                        {
                            stats.limits.hit(storage_limit(visited.len(), config));
                            break 'bag_bfs;
                        }

                        let child_id = visited.insert(child_key);
                        parents.push(Some((node_id, action)));
                        stats.states_visited = visited.len();
                        if child_depth > stats.max_depth_reached {
                            stats.max_depth_reached = child_depth;
                        }
                        if child_enabled.is_empty() {
                            stats.final_states += 1;
                        } else {
                            if child_depth >= config.max_depth {
                                stats.limits.hit(LimitKind::Depth);
                            } else {
                                queue.push_back((child_id, child, child_depth));
                            }
                        }
                    }
                }
            }
        }
    } else {
        struct BagDfsFrame {
            rt: BagRuntime,
            actions: Vec<BagAction>,
            next_idx: usize,
            depth: usize,
        }

        let root_actions = if let Some(ref mut sym) = choose_sym {
            sym.select_bag_actions(&root_enabled)
        } else {
            root_enabled
        };
        let mut stack = vec![BagDfsFrame {
            rt: root,
            actions: root_actions,
            next_idx: 0,
            depth: 0,
        }];
        let mut path: Vec<BagAction> = Vec::new();

        while let Some(frame) = stack.last_mut() {
            if stats.transitions_explored & 0xFF == 0
                && let Some(dl) = deadline
                && Instant::now() >= dl
            {
                stats.limits.hit(LimitKind::Time);
                break;
            }

            if frame.next_idx >= frame.actions.len() {
                stack.pop();
                path.pop();
                continue;
            }

            let action = frame.actions[frame.next_idx];
            frame.next_idx += 1;
            let child_depth = frame.depth + 1;
            let mut child = frame.rt.clone();

            match stats.step_bag(&mut child, action) {
                Err(err) => {
                    match stats.end_run(&code, Some(child.runtime()), Some(action.actor()), &err) {
                        None => continue,
                        Some(category) => {
                            let mut bug_path = path.clone();
                            bug_path.push(action);
                            found_bug = Some(FoundExplicitBug {
                                category,
                                message: format_vm_error(&code, Some(child.runtime()), &err),
                                actions: Vec::new(),
                                bag_actions: Some(bug_path),
                                is_liveness_cycle: false,
                                liveness_ce: None,
                            });
                            break;
                        }
                    }
                }
                Ok(_) => {
                    let (_, child_key) =
                        keyer.bag_state_key(config.state_key_mode, child.runtime());
                    if visited.get(&child_key).is_some() {
                        if keyer.is_scalarset() {
                            stats.symmetry_pruned_actions += 1;
                        }
                        continue;
                    }

                    let child_enabled = child.enabled_actions();
                    if child_enabled.is_empty() {
                        let mut bug_path = path.clone();
                        bug_path.push(action);
                        if let Some(bug) = check_bag_quiescence_bug(&code, &child, &bug_path) {
                            found_bug = Some(bug);
                            break;
                        }
                    }

                    // Do NOT insert unexpanded depth-cutoff states into `visited` so a shallower
                    // path reaching the same state later can still expand it!
                    if !child_enabled.is_empty() && child_depth >= config.max_depth {
                        if child_depth > stats.max_depth_reached {
                            stats.max_depth_reached = child_depth;
                        }
                        stats.limits.hit(LimitKind::Depth);
                        continue;
                    }

                    if visited.len() >= config.max_states
                        || visited.memory_bytes() >= config.max_memory_bytes
                    {
                        stats.limits.hit(storage_limit(visited.len(), config));
                        break;
                    }

                    visited.insert(child_key);
                    stats.states_visited = visited.len();
                    if child_depth > stats.max_depth_reached {
                        stats.max_depth_reached = child_depth;
                    }

                    if child_enabled.is_empty() {
                        stats.final_states += 1;
                        continue;
                    }

                    let child_actions = if let Some(ref mut sym) = choose_sym {
                        sym.select_bag_actions(&child_enabled)
                    } else {
                        child_enabled
                    };
                    path.push(action);
                    stack.push(BagDfsFrame {
                        rt: child,
                        actions: child_actions,
                        next_idx: 0,
                        depth: child_depth,
                    });
                }
            }
        }
    }

    if let Some(sym) = choose_sym {
        stats.symmetry_pruned_actions = stats
            .symmetry_pruned_actions
            .saturating_add(sym.pruned_count());
    }
    stats.exhaustive_completed = stats.limits.is_empty() && found_bug.is_none();

    SearchRunResult { found_bug, stats }
}

fn reconstruct_bag_bfs_path(
    parents: &[Option<(usize, BagAction)>],
    parent_id: usize,
    final_action: BagAction,
) -> Vec<BagAction> {
    let mut actions = vec![final_action];
    let mut cur = parent_id;
    while let Some((prev, act)) = parents[cur] {
        actions.push(act);
        cur = prev;
    }
    actions.reverse();
    actions
}

#[allow(clippy::too_many_arguments)]
fn replay_bag_for_bug_report(
    code: Arc<Code>,
    plan_idx: usize,
    registry: Arc<ForeignRegistry>,
    runtime_config: RuntimeConfig,
    test_case: &str,
    bag_actions: &[BagAction],
    expected_category: BugCategory,
    fallback_message: &str,
) -> (ExecutionTrace, BugSummary, CoverageSnapshot) {
    let rt = match Runtime::new_with_observers(
        Arc::clone(&code),
        plan_idx,
        Arc::clone(&registry),
        runtime_config,
        Some(TraceRecorder::new(test_case)),
        Some(CoverageTracker::new()),
    ) {
        Ok(rt) => rt,
        Err(err) => {
            let category = classify_vm_error(&err).bug().unwrap_or(expected_category);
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
            return (
                ExecutionTrace {
                    test_case: test_case.to_string(),
                    seed: 0,
                    steps: vec![step.clone()],
                },
                BugSummary {
                    category,
                    message,
                    failing_machine: None,
                    state: None,
                    event: None,
                    sender: None,
                    span: None,
                    shrunk_steps: 0,
                    original_steps: bag_actions.len(),
                    shrunk_trace_summary: vec![step],
                    full_trace_path: None,
                },
                CoverageSnapshot::default(),
            );
        }
    };

    let mut bag_rt = BagRuntime::new(rt, TransportMode::UnorderedBag);
    let mut steps: Vec<TraceStep> = Vec::with_capacity(bag_actions.len() + 1);
    let mut triggered_err: Option<VmError> = None;

    for (idx, &action) in bag_actions.iter().enumerate() {
        let actor_id = action.actor();
        let machine_label = bag_rt
            .runtime()
            .machine_name(actor_id)
            .map(|n| format!("{n}({})", actor_id.0))
            .unwrap_or_else(|| format!("Machine({})", actor_id.0));
        let detail = match action {
            BagAction::DeliverInbox { queue_index, .. } => {
                Some(format!("bag deliver inbox[{queue_index}]"))
            }
            BagAction::Step(StepAction::Choose { choice, .. }) => Some(format!("choose({choice})")),
            BagAction::Step(StepAction::RunActor(_)) => None,
        };
        steps.push(TraceStep {
            step: idx,
            kind: match action {
                BagAction::DeliverInbox { .. } => "bag_deliver".to_string(),
                BagAction::Step(StepAction::Choose { .. }) => "choose".to_string(),
                BagAction::Step(StepAction::RunActor(_)) => "step".to_string(),
            },
            machine: machine_label,
            state: None,
            event: None,
            target: None,
            payload: None,
            detail,
        });
        if let Err(err) = bag_rt.step(action) {
            triggered_err = Some(err);
            break;
        }
    }

    let mut inner_rt = bag_rt.into_runtime();
    let cov = inner_rt
        .take_coverage()
        .map(|c| c.snapshot())
        .unwrap_or_default();

    let (category, message, failing_machine, state) = if let Some(ref err) = triggered_err {
        let id = failing_machine(err);
        (
            classify_vm_error(err).bug().unwrap_or(expected_category),
            format_vm_error(&code, Some(&inner_rt), err),
            id.map(|id| format_instance(&inner_rt, id)),
            id.and_then(|id| instance_state_and_span(&code, &inner_rt, id).0),
        )
    } else {
        let (machine, state, _) = match expected_category {
            BugCategory::LivenessViolation => find_hot_monitor_info(&code, &inner_rt),
            _ => find_deadlocked_machine_info(&code, &inner_rt),
        };
        (
            expected_category,
            fallback_message.to_string(),
            machine,
            state,
        )
    };

    steps.push(TraceStep {
        step: steps.len(),
        kind: "error".to_string(),
        machine: failing_machine
            .clone()
            .unwrap_or_else(|| "System".to_string()),
        state: None,
        event: None,
        target: None,
        payload: None,
        detail: Some(message.clone()),
    });

    let summary_steps = if steps.len() <= 50 {
        steps.clone()
    } else {
        let mut s = steps[..10].to_vec();
        s.extend_from_slice(&steps[steps.len() - 40..]);
        s
    };

    let trace = ExecutionTrace {
        test_case: test_case.to_string(),
        seed: 0,
        steps,
    };
    let summary = BugSummary {
        category,
        message,
        failing_machine,
        state,
        event: None,
        sender: None,
        span: None,
        shrunk_steps: bag_actions.len(),
        original_steps: bag_actions.len(),
        shrunk_trace_summary: summary_steps,
        full_trace_path: None,
    };

    (trace, summary, cov)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn finalize_outcome(
    core: &CoreProgram,
    code: Arc<Code>,
    plan_idx: usize,
    registry: Arc<ForeignRegistry>,
    sm: Option<&SourceMap>,
    runtime_config: RuntimeConfig,
    config: &ExplicitConfig,
    mode_name: &str,
    start_time: Instant,
    run_res: SearchRunResult,
) -> ExplicitOutcome {
    let test_case = code
        .plans
        .get(plan_idx)
        .map(|p| p.name.to_string())
        .unwrap_or_else(|| format!("plan_{plan_idx}"));

    let lint_json = run_lints(core, sm).json_diagnostics;
    let mut stats = run_res.stats;
    let mut cov_agg = CoverageAggregator::new();
    cov_agg.merge_tracker(&stats.coverage);

    // If false assumptions ended runs and no run came to an end, only an infinite run could have
    // been checked. Without one, every run was discarded.
    let mut all_discarded = false;
    if run_res.found_bug.is_none()
        && stats.limits.is_empty()
        && stats.discarded_by_assume > 0
        && stats.final_states == 0
    {
        let survivor = has_infinite_run(
            &code,
            plan_idx,
            &registry,
            &runtime_config,
            config,
            &StateKeyer::for_config(&code, plan_idx, config),
            config
                .timeout_ms
                .map(|ms| start_time + Duration::from_millis(ms)),
            &mut stats.limits,
        );
        all_discarded = survivor == Some(false);
        stats.exhaustive_completed = stats.limits.is_empty();
    }
    let liveness = plan_has_hot_spec(&code, plan_idx).then(|| {
        if stats.cycles_checked {
            LivenessSummary::cycles()
        } else {
            LivenessSummary::not_checked(why_cycles_were_skipped(config))
        }
    });

    let (bugs_found, bug_summary, exec_trace): (usize, Option<BugSummary>, Option<ExecutionTrace>) =
        if let Some(found) = run_res.found_bug {
            if let Some(ref bag_actions) = found.bag_actions {
                let (trace, summary, replay_cov) = replay_bag_for_bug_report(
                    Arc::clone(&code),
                    plan_idx,
                    Arc::clone(&registry),
                    runtime_config,
                    &test_case,
                    bag_actions,
                    found.category,
                    &found.message,
                );
                cov_agg.merge_snapshot(&replay_cov);
                (1, Some(summary), Some(trace))
            } else {
                let original_steps = found.actions.len();
                let final_actions =
                    if config.shrink_bug_trace && !found.is_liveness_cycle && original_steps > 1 {
                        let shrunk = shrink_bug_trace(
                            Arc::clone(&code),
                            plan_idx,
                            Arc::clone(&registry),
                            runtime_config.clone(),
                            usize::MAX,
                            &found.actions,
                            found.category,
                            DEFAULT_MAX_SHRINK_REPLAYS,
                        );
                        shrunk.actions
                    } else {
                        found.actions
                    };

                let (trace, mut summary, replay_cov) = replay_for_bug_report(
                    Arc::clone(&code),
                    plan_idx,
                    Arc::clone(&registry),
                    runtime_config,
                    usize::MAX,
                    &test_case,
                    0,
                    &final_actions,
                    original_steps,
                    found.category,
                    &found.message,
                    sm,
                );
                if let Some(ref ce) = found.liveness_ce
                    && summary.failing_machine.is_none()
                {
                    summary.failing_machine =
                        Some(format!("{}({})", ce.monitor_name, ce.monitor_id.0));
                }
                cov_agg.merge_snapshot(&replay_cov);
                (1, Some(summary), Some(trace))
            }
        } else {
            (0, None, None)
        };

    let mut report = CheckReport {
        bugs_found,
        limits: stats.limits.to_hits(|kind| configured_bound(kind, config)),
        exploration: Exploration {
            exhaustive: stats.exhaustive_completed,
            states: Some(stats.states_visited),
            transitions: Some(stats.transitions_explored),
            max_depth: Some(stats.max_depth_reached),
            discarded_by_assume: stats.discarded_by_assume,
            ..Exploration::default()
        },
        liveness,
        lints: lint_json,
        bug: bug_summary,
        coverage: Some(cov_agg.to_summary(&code)),
        ..CheckReport::new(test_case, mode_name)
    }
    .settle(all_discarded);

    report.apply_expect_bug(config.expect_bug);

    let check = CheckOutcome {
        report,
        trace: exec_trace,
        coverage_snapshot: cov_agg.into_snapshot(),
        strategy_name: mode_name.to_string(),
        seed: 0,
        winning_seed: None,
        pruned_schedules: stats.discarded_by_assume,
        timed_out: stats.limits.contains(LimitKind::Time),
        elapsed_ms: start_time.elapsed().as_millis() as u64,
    };

    ExplicitOutcome { check, stats }
}

/// Why the engine selected by `config` does not look for cycles in which a spec stays hot.
fn why_cycles_were_skipped(config: &ExplicitConfig) -> &'static str {
    if !config.check_liveness {
        "the cycle check is turned off (--no-liveness)"
    } else if config.transport_mode == TransportMode::UnorderedBag {
        "the cycle check does not support the bag transport"
    } else if config.mode == ExplicitMode::Bfs || config.mode == ExplicitMode::Iddfs {
        "only depth-first search records the state graph that the cycle check needs"
    } else if config.enable_scalarset {
        "with --scalarset, states that differ only in machine identity are merged"
    } else {
        "the search did not get far enough to record the state graph"
    }
}

/// The configured value behind a limit.
pub(crate) fn configured_bound(kind: LimitKind, config: &ExplicitConfig) -> Option<u64> {
    match kind {
        LimitKind::Depth => Some(config.max_depth as u64),
        LimitKind::States => Some(config.max_states as u64),
        LimitKind::Memory => Some(config.max_memory_bytes as u64),
        LimitKind::Time => config.timeout_ms,
        LimitKind::Queue => config.max_queue_size.map(|n| n as u64),
        LimitKind::Instructions => Some(DEFAULT_MAX_INSTRUCTIONS_PER_STEP as u64),
        LimitKind::StateRestore => None,
    }
}
