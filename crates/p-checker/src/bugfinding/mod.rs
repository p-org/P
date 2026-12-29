//! Multi-strategy, multi-core randomized BugFinding engine over `p_vm::runtime::Runtime`.

pub mod prng;
pub mod scheduler;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use p_ir::CoreProgram;
use p_span::SourceMap;
use p_vm::code::Code;
use p_vm::replay::{CoverageSnapshot, CoverageTracker};
use p_vm::runtime::{Runtime, RuntimeConfig};
use p_vm::{ForeignRegistry, StepAction, VmStepper};
use serde::{Deserialize, Serialize};

use crate::bugfinding::prng::mix64;
use crate::bugfinding::scheduler::Scheduler;
pub use crate::bugfinding::scheduler::Strategy;
use crate::quality::coverage::CoverageAggregator;
use crate::quality::lint::run_lints;
use crate::quality::shrink::{DEFAULT_MAX_SHRINK_REPLAYS, classify_vm_error, shrink_bug_trace};
use crate::quality::trace_convert::{
    find_deadlocked_machine_info, find_hot_monitor_info, format_vm_error, replay_for_bug_report,
};
use crate::report::{BugCategory, CHECK_SCHEMA_VERSION, CheckReport, ExecutionTrace};

/// Maximum number of exploration schedules on which structural coverage is sampled so large
/// schedule counts (`-s 10000`) run at peak native Rust speed with zero hot-path overhead.
const COVERAGE_SAMPLE_LIMIT: usize = 16;

/// Configuration for [`BugFindingEngine`].
#[derive(Debug, Clone)]
pub struct CheckConfig {
    pub schedules: usize,
    pub max_steps: usize,
    pub seed: u64,
    pub strategy: Strategy,
    pub workers: usize,
    pub timeout_ms: Option<u64>,
    pub max_queue_size: Option<usize>,
    pub liveness_temperature_threshold: Option<usize>,
    /// When `true` (default), enforces terminal hot-monitor and temperature-threshold liveness
    /// checks across `MachineKind::Spec` monitors.
    pub check_liveness: bool,
    pub run_lints: bool,
    pub fail_on_blocking_lints: bool,
    pub shrink_bug_trace: bool,
    pub collect_coverage: bool,
    pub stop_on_first_bug: bool,
}

impl Default for CheckConfig {
    fn default() -> Self {
        Self {
            schedules: 100,
            max_steps: 10_000,
            seed: 0,
            strategy: Strategy::Random,
            workers: 1,
            timeout_ms: None,
            max_queue_size: None,
            liveness_temperature_threshold: None,
            check_liveness: true,
            run_lints: true,
            fail_on_blocking_lints: false,
            shrink_bug_trace: true,
            collect_coverage: true,
            stop_on_first_bug: true,
        }
    }
}

impl CheckConfig {
    /// Returns the effective consecutive-hot-steps bound used to flag liveness violations.
    pub fn effective_liveness_threshold(&self) -> usize {
        if !self.check_liveness {
            return usize::MAX;
        }
        match self.liveness_temperature_threshold {
            Some(t) => t.max(1),
            None => {
                if self.max_steps >= 100 {
                    (self.max_steps / 2).min(1000)
                } else {
                    self.max_steps.max(1)
                }
            }
        }
    }

    /// Builds the corresponding [`RuntimeConfig`] for `p-vm`.
    pub fn runtime_config(&self) -> RuntimeConfig {
        RuntimeConfig {
            max_queue_size: self.max_queue_size,
            ..RuntimeConfig::default()
        }
    }
}

/// Live progress update emitted during BugFinding (used by `--ndjson`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProgressEvent {
    pub test_case: String,
    pub schedules_completed: usize,
    pub schedules_total: usize,
    pub bugs_found: usize,
    pub elapsed_ms: u64,
}

/// Internal record of a failing schedule prior to shrinking and traced replay.
#[derive(Debug, Clone)]
pub struct FoundBug {
    pub schedule_index: usize,
    pub schedule_seed: u64,
    pub category: BugCategory,
    pub message: String,
    pub actions: Vec<StepAction>,
}

/// Complete output of a BugFinding run (canonical report + optional full trace + metadata).
#[derive(Debug, Clone)]
pub struct CheckOutcome {
    pub report: CheckReport,
    pub trace: Option<ExecutionTrace>,
    pub coverage_snapshot: CoverageSnapshot,
    pub strategy_name: String,
    pub seed: u64,
    pub winning_seed: Option<u64>,
    pub pruned_schedules: usize,
    pub timed_out: bool,
    pub elapsed_ms: u64,
}

/// Outcome of executing one schedule.
enum SingleScheduleResult {
    Passed {
        coverage: Option<CoverageSnapshot>,
    },
    Pruned {
        coverage: Option<CoverageSnapshot>,
    },
    Bug {
        bug: FoundBug,
        coverage: Option<CoverageSnapshot>,
    },
    TimedOut {
        coverage: Option<CoverageSnapshot>,
    },
}

/// Multi-strategy, multi-core BugFinding engine.
pub struct BugFindingEngine;

impl BugFindingEngine {
    /// Checks a compiled plan without a progress callback or static lint pass.
    pub fn check_plan(
        code: Arc<Code>,
        plan_idx: usize,
        registry: Arc<ForeignRegistry>,
        config: &CheckConfig,
    ) -> CheckOutcome {
        Self::check_with_context(code, plan_idx, registry, None, None, config, None)
    }

    /// Checks a compiled plan with optional `CoreProgram` (for `p-lint`), optional `SourceMap`
    /// (for source spans in `BugSummary` and `lints`), and optional live progress callback.
    pub fn check_with_context(
        code: Arc<Code>,
        plan_idx: usize,
        registry: Arc<ForeignRegistry>,
        core: Option<&CoreProgram>,
        sm: Option<&SourceMap>,
        config: &CheckConfig,
        mut on_progress: Option<&mut dyn FnMut(ProgressEvent)>,
    ) -> CheckOutcome {
        let start_time = Instant::now();
        let test_case = code
            .plans
            .get(plan_idx)
            .map(|p| p.name.to_string())
            .unwrap_or_else(|| format!("plan_{plan_idx}"));

        // 1. Optional static model-quality linting (`p-lint`).
        let mut lint_json = Vec::new();
        let mut blocked_by_lints = false;
        if config.run_lints
            && let Some(core_prog) = core
        {
            let lint_out = run_lints(core_prog, sm);
            lint_json = lint_out.json_diagnostics;
            if config.fail_on_blocking_lints && lint_out.has_blocking {
                blocked_by_lints = true;
            }
        }

        if blocked_by_lints {
            let mut report = CheckReport::passed(&test_case, 0);
            report.ok = false;
            report.lints = lint_json;
            return CheckOutcome {
                report,
                trace: None,
                coverage_snapshot: CoverageSnapshot::default(),
                strategy_name: config.strategy.name().to_string(),
                seed: config.seed,
                winning_seed: None,
                pruned_schedules: 0,
                timed_out: false,
                elapsed_ms: start_time.elapsed().as_millis() as u64,
            };
        }

        let total_schedules = match &config.strategy {
            Strategy::Replay { .. } => config.schedules.clamp(1, 1),
            _ => config.schedules.max(1),
        };
        let workers = config.workers.max(1).min(total_schedules);
        let deadline = config
            .timeout_ms
            .map(|ms| start_time + Duration::from_millis(ms));
        let liveness_threshold = config.effective_liveness_threshold();
        let runtime_config = config.runtime_config();

        // 2. Run exploration (single-threaded fast path vs `std::thread::scope` multi-core).
        let (winning_bug, explored, bugs_found, pruned, timed_out, mut cov_agg) = if workers == 1 {
            run_single_threaded(
                Arc::clone(&code),
                plan_idx,
                Arc::clone(&registry),
                &test_case,
                config,
                &runtime_config,
                liveness_threshold,
                total_schedules,
                start_time,
                deadline,
                &mut on_progress,
            )
        } else {
            run_multi_threaded(
                Arc::clone(&code),
                plan_idx,
                Arc::clone(&registry),
                &test_case,
                config,
                &runtime_config,
                liveness_threshold,
                total_schedules,
                workers,
                start_time,
                deadline,
                &mut on_progress,
            )
        };

        // 3. Post-bug shrinking + single traced replay to build canonical `ExecutionTrace` & `BugSummary`.
        let (bug_summary, exec_trace, winning_seed) = if let Some(found) = winning_bug {
            let original_steps = found.actions.len();
            let final_actions = if config.shrink_bug_trace && original_steps > 1 {
                let shrunk = shrink_bug_trace(
                    Arc::clone(&code),
                    plan_idx,
                    Arc::clone(&registry),
                    runtime_config.clone(),
                    liveness_threshold,
                    &found.actions,
                    found.category,
                    DEFAULT_MAX_SHRINK_REPLAYS,
                );
                shrunk.actions
            } else {
                found.actions
            };

            let (trace, summary, replay_cov) = replay_for_bug_report(
                Arc::clone(&code),
                plan_idx,
                Arc::clone(&registry),
                runtime_config,
                liveness_threshold,
                &test_case,
                found.schedule_seed,
                &final_actions,
                original_steps,
                found.category,
                &found.message,
                sm,
            );
            if config.collect_coverage {
                cov_agg.merge_snapshot(&replay_cov);
            }
            (Some(summary), Some(trace), Some(found.schedule_seed))
        } else {
            (None, None, None)
        };

        let coverage_summary = cov_agg.to_summary(&code);
        let ok = bugs_found == 0;
        let report = CheckReport {
            schema_version: CHECK_SCHEMA_VERSION,
            ok,
            test_case,
            mode: "bugfinding".to_string(),
            schedules_explored: explored,
            bugs_found,
            lints: lint_json,
            bug: bug_summary,
            coverage: coverage_summary,
            scenarios: None,
        };

        CheckOutcome {
            report,
            trace: exec_trace,
            coverage_snapshot: cov_agg.into_snapshot(),
            strategy_name: config.strategy.name().to_string(),
            seed: config.seed,
            winning_seed,
            pruned_schedules: pruned,
            timed_out,
            elapsed_ms: start_time.elapsed().as_millis() as u64,
        }
    }
}

/// Pure deterministic PCT depth estimate derived solely from `(max_steps, schedule_seed)`,
/// guaranteeing 100% determinism across `workers: 1` vs `workers: N` and exact `Strategy::Replay`.
#[inline]
fn deterministic_pct_depth(max_steps: usize, schedule_seed: u64) -> usize {
    let base = max_steps.clamp(8, 64);
    if max_steps <= base {
        return max_steps.max(1);
    }
    match (mix64(schedule_seed, 0xD3F7_u64) >> 2) & 3 {
        0 | 1 => base,
        2 => (max_steps / 4).clamp(base, 256),
        _ => max_steps.min(1024).max(base),
    }
}

/// Pure deterministic unfair-choice bias derived solely from `schedule_seed`, ensuring that
/// `Strategy::Replay { seed: winning_seed, .. }` reproduces biased (`Some(false)`/`Some(true)`)
/// and unbiased (`None`) schedules 100% identically while keeping fair `$$` strictly unbiased.
#[inline]
fn unfair_bias_for_seed(schedule_seed: u64) -> Option<bool> {
    match mix64(schedule_seed, 0xB1A5_u64) & 3 {
        2 => Some(false),
        3 => Some(true),
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn run_single_threaded(
    code: Arc<Code>,
    plan_idx: usize,
    registry: Arc<ForeignRegistry>,
    test_case: &str,
    config: &CheckConfig,
    runtime_config: &RuntimeConfig,
    liveness_threshold: usize,
    total_schedules: usize,
    start_time: Instant,
    deadline: Option<Instant>,
    on_progress: &mut Option<&mut dyn FnMut(ProgressEvent)>,
) -> (
    Option<FoundBug>,
    usize,
    usize,
    usize,
    bool,
    CoverageAggregator,
) {
    let mut cov_agg = CoverageAggregator::new();
    let mut winning_bug: Option<FoundBug> = None;
    let mut explored = 0usize;
    let mut bugs_found = 0usize;
    let mut pruned = 0usize;
    let mut timed_out = false;
    let progress_stride = progress_stride_for(total_schedules);

    for sched_idx in 0..total_schedules {
        if let Some(dl) = deadline
            && Instant::now() >= dl
        {
            timed_out = true;
            break;
        }

        let res = execute_one_schedule(
            Arc::clone(&code),
            plan_idx,
            Arc::clone(&registry),
            config,
            runtime_config,
            liveness_threshold,
            sched_idx,
            deadline,
        );

        match res {
            SingleScheduleResult::Passed { coverage } => {
                explored += 1;
                if let Some(c) = coverage {
                    cov_agg.merge_snapshot(&c);
                }
            }
            SingleScheduleResult::Pruned { coverage } => {
                explored += 1;
                pruned += 1;
                if let Some(c) = coverage {
                    cov_agg.merge_snapshot(&c);
                }
            }
            SingleScheduleResult::Bug { bug, coverage } => {
                explored += 1;
                bugs_found += 1;
                if let Some(c) = coverage {
                    cov_agg.merge_snapshot(&c);
                }
                if winning_bug
                    .as_ref()
                    .is_none_or(|cur| bug.schedule_index < cur.schedule_index)
                {
                    winning_bug = Some(bug);
                }
                if config.stop_on_first_bug {
                    emit_progress(
                        on_progress,
                        test_case,
                        explored,
                        total_schedules,
                        bugs_found,
                        start_time,
                    );
                    break;
                }
            }
            SingleScheduleResult::TimedOut { coverage } => {
                timed_out = true;
                if let Some(c) = coverage {
                    cov_agg.merge_snapshot(&c);
                }
                break;
            }
        }

        if explored.is_multiple_of(progress_stride) || explored == total_schedules {
            emit_progress(
                on_progress,
                test_case,
                explored,
                total_schedules,
                bugs_found,
                start_time,
            );
        }
    }

    (
        winning_bug,
        explored,
        bugs_found,
        pruned,
        timed_out,
        cov_agg,
    )
}

#[allow(clippy::too_many_arguments)]
fn run_multi_threaded(
    code: Arc<Code>,
    plan_idx: usize,
    registry: Arc<ForeignRegistry>,
    test_case: &str,
    config: &CheckConfig,
    runtime_config: &RuntimeConfig,
    liveness_threshold: usize,
    total_schedules: usize,
    workers: usize,
    start_time: Instant,
    deadline: Option<Instant>,
    on_progress: &mut Option<&mut dyn FnMut(ProgressEvent)>,
) -> (
    Option<FoundBug>,
    usize,
    usize,
    usize,
    bool,
    CoverageAggregator,
) {
    let next_sched = AtomicUsize::new(0);
    let completed = AtomicUsize::new(0);
    let bugs_found_atomic = AtomicUsize::new(0);
    let pruned_atomic = AtomicUsize::new(0);
    let stop_flag = AtomicBool::new(false);
    let timed_out_flag = AtomicBool::new(false);
    let progress_stride = progress_stride_for(total_schedules);

    let (tx, rx) = mpsc::channel::<ProgressEvent>();

    let worker_results: Vec<(Option<FoundBug>, CoverageSnapshot)> = std::thread::scope(|s| {
        let mut handles = Vec::with_capacity(workers);
        for _ in 0..workers {
            let code_c = Arc::clone(&code);
            let reg_c = Arc::clone(&registry);
            let tx_c = tx.clone();
            let next_sched_ref = &next_sched;
            let completed_ref = &completed;
            let bugs_ref = &bugs_found_atomic;
            let pruned_ref = &pruned_atomic;
            let stop_ref = &stop_flag;
            let timeout_ref = &timed_out_flag;

            handles.push(s.spawn(move || {
                let mut local_bug: Option<FoundBug> = None;
                let mut local_cov = CoverageSnapshot::default();

                loop {
                    if stop_ref.load(Ordering::Relaxed) {
                        break;
                    }
                    if let Some(dl) = deadline
                        && Instant::now() >= dl
                    {
                        timeout_ref.store(true, Ordering::Relaxed);
                        stop_ref.store(true, Ordering::Relaxed);
                        break;
                    }
                    let sched_idx = next_sched_ref.fetch_add(1, Ordering::Relaxed);
                    if sched_idx >= total_schedules {
                        break;
                    }

                    let res = execute_one_schedule(
                        Arc::clone(&code_c),
                        plan_idx,
                        Arc::clone(&reg_c),
                        config,
                        runtime_config,
                        liveness_threshold,
                        sched_idx,
                        deadline,
                    );

                    match res {
                        SingleScheduleResult::Passed { coverage } => {
                            let done = completed_ref.fetch_add(1, Ordering::Relaxed) + 1;
                            if let Some(c) = coverage {
                                local_cov.merge(&c);
                            }
                            if done.is_multiple_of(progress_stride) || done == total_schedules {
                                let _ = tx_c.send(ProgressEvent {
                                    test_case: test_case.to_string(),
                                    schedules_completed: done,
                                    schedules_total: total_schedules,
                                    bugs_found: bugs_ref.load(Ordering::Relaxed),
                                    elapsed_ms: start_time.elapsed().as_millis() as u64,
                                });
                            }
                        }
                        SingleScheduleResult::Pruned { coverage } => {
                            let done = completed_ref.fetch_add(1, Ordering::Relaxed) + 1;
                            pruned_ref.fetch_add(1, Ordering::Relaxed);
                            if let Some(c) = coverage {
                                local_cov.merge(&c);
                            }
                            if done.is_multiple_of(progress_stride) || done == total_schedules {
                                let _ = tx_c.send(ProgressEvent {
                                    test_case: test_case.to_string(),
                                    schedules_completed: done,
                                    schedules_total: total_schedules,
                                    bugs_found: bugs_ref.load(Ordering::Relaxed),
                                    elapsed_ms: start_time.elapsed().as_millis() as u64,
                                });
                            }
                        }
                        SingleScheduleResult::Bug { bug, coverage } => {
                            let done = completed_ref.fetch_add(1, Ordering::Relaxed) + 1;
                            let total_bugs = bugs_ref.fetch_add(1, Ordering::Relaxed) + 1;
                            if let Some(c) = coverage {
                                local_cov.merge(&c);
                            }
                            if local_bug
                                .as_ref()
                                .is_none_or(|cur| bug.schedule_index < cur.schedule_index)
                            {
                                local_bug = Some(bug);
                            }
                            let _ = tx_c.send(ProgressEvent {
                                test_case: test_case.to_string(),
                                schedules_completed: done,
                                schedules_total: total_schedules,
                                bugs_found: total_bugs,
                                elapsed_ms: start_time.elapsed().as_millis() as u64,
                            });
                            if config.stop_on_first_bug {
                                stop_ref.store(true, Ordering::Relaxed);
                                break;
                            }
                        }
                        SingleScheduleResult::TimedOut { coverage } => {
                            if let Some(c) = coverage {
                                local_cov.merge(&c);
                            }
                            timeout_ref.store(true, Ordering::Relaxed);
                            stop_ref.store(true, Ordering::Relaxed);
                            break;
                        }
                    }
                }

                (local_bug, local_cov)
            }));
        }

        // Drop the main sender so `rx` terminates as soon as all workers finish.
        drop(tx);
        for ev in rx {
            if let Some(cb) = on_progress.as_deref_mut() {
                cb(ev);
            }
        }

        handles
            .into_iter()
            .map(|h| h.join().expect("checker worker panicked"))
            .collect()
    });

    let mut cov_agg = CoverageAggregator::new();
    let mut winning_bug: Option<FoundBug> = None;
    for (bug_opt, snap) in worker_results {
        cov_agg.merge_snapshot(&snap);
        if let Some(bug) = bug_opt
            && winning_bug
                .as_ref()
                .is_none_or(|cur| bug.schedule_index < cur.schedule_index)
        {
            winning_bug = Some(bug);
        }
    }

    (
        winning_bug,
        completed.load(Ordering::Relaxed),
        bugs_found_atomic.load(Ordering::Relaxed),
        pruned_atomic.load(Ordering::Relaxed),
        timed_out_flag.load(Ordering::Relaxed),
        cov_agg,
    )
}

#[allow(clippy::too_many_arguments)]
fn execute_one_schedule(
    code: Arc<Code>,
    plan_idx: usize,
    registry: Arc<ForeignRegistry>,
    config: &CheckConfig,
    runtime_config: &RuntimeConfig,
    liveness_threshold: usize,
    schedule_index: usize,
    deadline: Option<Instant>,
) -> SingleScheduleResult {
    let schedule_seed = match &config.strategy {
        Strategy::Replay { seed, .. } if schedule_index == 0 => *seed,
        _ => mix64(config.seed, schedule_index as u64),
    };

    let sample_cov = config.collect_coverage && schedule_index < COVERAGE_SAMPLE_LIMIT;
    let cov_tracker = sample_cov.then(CoverageTracker::new);

    let mut rt = match Runtime::new_with_observers(
        Arc::clone(&code),
        plan_idx,
        registry,
        runtime_config.clone(),
        None,
        cov_tracker,
    ) {
        Ok(rt) => rt,
        Err(err) => {
            return match classify_vm_error(&err) {
                None => SingleScheduleResult::Pruned { coverage: None },
                Some(category) => SingleScheduleResult::Bug {
                    bug: FoundBug {
                        schedule_index,
                        schedule_seed,
                        category,
                        message: format_vm_error(&code, None, &err),
                        actions: Vec::new(),
                    },
                    coverage: None,
                },
            };
        }
    };

    let estimated_depth = deterministic_pct_depth(config.max_steps, schedule_seed);
    let mut scheduler = Scheduler::new(&config.strategy, schedule_seed, estimated_depth);
    let mut actions = Vec::with_capacity(config.max_steps.min(256));
    let mut liveness = crate::quality::shrink::LivenessTracker::new(&rt);
    // Derive unfair `$` bias deterministically from `schedule_seed` (for both normal runs AND
    // `Strategy::Replay`), keeping fair `$$` strictly unbiased.
    let unfair_bias = unfair_bias_for_seed(schedule_seed);

    for step in 0..config.max_steps {
        if step & 0xFF == 0
            && let Some(dl) = deadline
            && Instant::now() >= dl
        {
            let cov = rt.take_coverage().map(|c| c.snapshot());
            return SingleScheduleResult::TimedOut { coverage: cov };
        }

        let enabled = rt.enabled_actions();
        if enabled.is_empty() {
            let cov = rt.take_coverage().map(|c| c.snapshot());
            if config.check_liveness && rt.has_hot_monitor() {
                let (m_label, st_name, _) = find_hot_monitor_info(&code, &rt);
                let msg = match (m_label, st_name) {
                    (Some(m), Some(s)) => {
                        format!(
                            "Liveness violation: monitor {m} ended in hot state '{s}' at termination"
                        )
                    }
                    _ => {
                        "Liveness violation: monitor ended in hot state at termination".to_string()
                    }
                };
                return SingleScheduleResult::Bug {
                    bug: FoundBug {
                        schedule_index,
                        schedule_seed,
                        category: BugCategory::LivenessViolation,
                        message: msg,
                        actions,
                    },
                    coverage: cov,
                };
            }
            if rt.is_deadlocked() {
                let (m_label, st_name, _) = find_deadlocked_machine_info(&code, &rt);
                let msg = match (m_label, st_name) {
                    (Some(m), Some(s)) => {
                        format!("Deadlock detected: machine {m} is stuck in state '{s}'")
                    }
                    _ => "Deadlock detected: no enabled actions remain".to_string(),
                };
                return SingleScheduleResult::Bug {
                    bug: FoundBug {
                        schedule_index,
                        schedule_seed,
                        category: BugCategory::Deadlock,
                        message: msg,
                        actions,
                    },
                    coverage: cov,
                };
            }
            return SingleScheduleResult::Passed { coverage: cov };
        }

        let mut action = scheduler.pick_action(step, &enabled);
        if let (Some(prefer_high), StepAction::Choose { actor, .. }) = (unfair_bias, action)
            && rt.is_waiting_unfair_bool_nondet(actor)
        {
            let candidate = if prefer_high {
                enabled
                    .iter()
                    .rev()
                    .find(|a| matches!(a, StepAction::Choose { actor: a_id, .. } if *a_id == actor))
            } else {
                enabled
                    .iter()
                    .find(|a| matches!(a, StepAction::Choose { actor: a_id, .. } if *a_id == actor))
            };
            if let Some(&biased) = candidate {
                action = biased;
            }
        }
        actions.push(action);

        match rt.step(action) {
            Ok(meta) => {
                scheduler.on_step(&enabled, &meta);
                if config.check_liveness
                    && let Some((mon_id, streak)) =
                        liveness.observe(&rt, &meta.cold_visited_monitors)
                    && streak >= liveness_threshold
                {
                    let cov = rt.take_coverage().map(|c| c.snapshot());
                    let (m_label, st_name, _) = find_hot_monitor_info(&code, &rt);
                    let m_fallback = rt
                        .machine_name(mon_id)
                        .map(|n| format!("{n}({})", mon_id.0));
                    let msg = match (m_label.or(m_fallback), st_name) {
                        (Some(m), Some(s)) => format!(
                            "Liveness violation: monitor {m} failed to reach a cold state for {streak} consecutive steps (currently in '{s}', threshold {liveness_threshold})"
                        ),
                        (Some(m), None) => format!(
                            "Liveness violation: monitor {m} failed to reach a cold state for {streak} consecutive steps (threshold {liveness_threshold})"
                        ),
                        _ => format!(
                            "Liveness violation: monitor failed to reach a cold state for {streak} consecutive steps (threshold {liveness_threshold})"
                        ),
                    };
                    return SingleScheduleResult::Bug {
                        bug: FoundBug {
                            schedule_index,
                            schedule_seed,
                            category: BugCategory::LivenessViolation,
                            message: msg,
                            actions,
                        },
                        coverage: cov,
                    };
                }
            }
            Err(err) => {
                let cov = rt.take_coverage().map(|c| c.snapshot());
                return match classify_vm_error(&err) {
                    None => SingleScheduleResult::Pruned { coverage: cov },
                    Some(category) => SingleScheduleResult::Bug {
                        bug: FoundBug {
                            schedule_index,
                            schedule_seed,
                            category,
                            message: format_vm_error(&code, Some(&rt), &err),
                            actions,
                        },
                        coverage: cov,
                    },
                };
            }
        }
    }

    let cov = rt.take_coverage().map(|c| c.snapshot());
    SingleScheduleResult::Passed { coverage: cov }
}

fn progress_stride_for(total: usize) -> usize {
    if total <= 20 {
        1
    } else if total <= 200 {
        10
    } else {
        (total / 20).max(25)
    }
}

fn emit_progress(
    on_progress: &mut Option<&mut dyn FnMut(ProgressEvent)>,
    test_case: &str,
    schedules_completed: usize,
    schedules_total: usize,
    bugs_found: usize,
    start_time: Instant,
) {
    if let Some(cb) = on_progress.as_deref_mut() {
        cb(ProgressEvent {
            test_case: test_case.to_string(),
            schedules_completed,
            schedules_total,
            bugs_found,
            elapsed_ms: start_time.elapsed().as_millis() as u64,
        });
    }
}
