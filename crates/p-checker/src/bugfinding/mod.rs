//! Multi-strategy, multi-core randomized BugFinding engine over `p_vm::runtime::Runtime`.

pub mod prng;
pub mod scheduler;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use p_ir::p_sema::{MachineKind, Temperature};
use p_ir::{CoreProgram, Expected};
use p_span::SourceMap;
use p_vm::code::Code;
use p_vm::property::PropertyWatch;
use p_vm::replay::{CoverageSnapshot, CoverageTracker};
use p_vm::runtime::{
    DEFAULT_MAX_INSTRUCTIONS_PER_STEP, FailedStart, Runtime, RuntimeConfig, SpecLog,
};
use p_vm::{BufferKind, ForeignRegistry, StepAction, VmStepper};
use serde::{Deserialize, Serialize};

use crate::bugfinding::prng::mix64;
pub use crate::bugfinding::scheduler::Strategy;
use crate::bugfinding::scheduler::{Scheduler, action_actor};
use crate::expectation::{OtherBugs, expected, is_wanted, is_wanted_at_end};
use crate::limits::{LimitKind, LimitLog};
use crate::properties::{
    LateBug, config_for_replay, finish_paused_handlers, properties_for, property_reports,
};
use crate::quality::coverage::CoverageAggregator;
use crate::quality::lint::run_lints;
use crate::quality::shrink::{
    DEFAULT_MAX_SHRINK_REPLAYS, LivenessTracker, RunEnd, classify_vm_error, shrink_bug_trace,
};
use crate::quality::trace_convert::{
    deadlock_message, format_instance, format_vm_error, hot_at_end_message,
    instance_state_and_span, limit_detail, replay_for_bug_report, stuck_hot_message,
};
use crate::report::{
    BugCategory, CheckReport, ExecutionTrace, ExpectedViolation, Exploration, HotSpec,
    LivenessSummary,
};

/// Maximum number of exploration schedules on which structural coverage is sampled so large
/// schedule counts (`-s 10000`) run at peak native Rust speed with zero hot-path overhead.
const COVERAGE_SAMPLE_LIMIT: usize = 16;

/// Configuration for [`BugFindingEngine`].
#[derive(Debug, Clone)]
pub struct CheckConfig {
    pub schedules: usize,
    /// Step bound of one schedule under an unfair strategy.
    pub max_steps: usize,
    /// Step bound of one schedule under a fair strategy; `None` means ten times `max_steps`.
    /// Fair schedules get more room because only they can show that a spec stays hot forever.
    pub max_fair_steps: Option<usize>,
    pub seed: u64,
    pub strategy: Strategy,
    pub workers: usize,
    pub timeout_ms: Option<u64>,
    pub max_queue_size: Option<usize>,
    /// The buffer of machines that do not declare one.
    pub default_buffer: BufferKind,
    pub liveness_temperature_threshold: Option<usize>,
    pub run_lints: bool,
    pub fail_on_blocking_lints: bool,
    pub shrink_bug_trace: bool,
    pub collect_coverage: bool,
    pub stop_on_first_bug: bool,
    /// Evaluate the `invariant`, `init-condition` and `axiom` declarations. Needs the
    /// `CoreProgram`.
    pub invariants: bool,
}

impl Default for CheckConfig {
    fn default() -> Self {
        Self {
            schedules: 100,
            max_steps: 10_000,
            max_fair_steps: None,
            seed: 0,
            strategy: Strategy::default(),
            workers: 1,
            timeout_ms: None,
            max_queue_size: None,
            default_buffer: BufferKind::Queue,
            liveness_temperature_threshold: None,
            run_lints: true,
            fail_on_blocking_lints: false,
            shrink_bug_trace: true,
            collect_coverage: true,
            stop_on_first_bug: true,
            invariants: false,
        }
    }
}

impl CheckConfig {
    fn fair_step_bound(&self) -> usize {
        self.max_fair_steps
            .unwrap_or_else(|| self.max_steps.saturating_mul(10))
    }

    /// Step bound of one schedule: the one for fair schedules if the strategy has any.
    pub fn step_bound(&self) -> usize {
        self.step_bound_of(&self.strategy)
    }

    /// Step bound of a schedule that runs `strategy`.
    fn step_bound_of(&self, strategy: &Strategy) -> usize {
        if strategy.is_fair() {
            self.fair_step_bound()
        } else {
            self.max_steps
        }
    }

    /// Hot steps after which a fair schedule counts as stuck: a spec hot for *more* than this
    /// many steps is a liveness violation. The default is half the fair step bound, as in P 3
    /// (50,000 steps by default).
    pub fn effective_liveness_threshold(&self) -> usize {
        self.liveness_temperature_threshold
            .unwrap_or_else(|| self.fair_step_bound() / 2)
            .max(1)
    }

    /// The threshold to enforce in a schedule that runs `strategy`. An unfair strategy may starve
    /// the very machine that would cool the spec down, so it can only judge how a run ends.
    fn enforced_liveness_threshold(&self, strategy: &Strategy) -> usize {
        if strategy.is_fair() {
            self.effective_liveness_threshold()
        } else {
            usize::MAX
        }
    }

    /// What this configuration checks about hot specs, or `None` if the plan has none.
    fn liveness_summary(&self, code: &Code, plan_idx: usize) -> Option<LivenessSummary> {
        if !plan_has_hot_spec(code, plan_idx) {
            return None;
        }
        let threshold = self.enforced_liveness_threshold(&self.strategy);
        Some(if !self.strategy.is_fair() {
            LivenessSummary::not_checked(format!(
                "strategy '{}' is not fair, so a spec that stays hot may only have been starved",
                self.strategy.effective().name()
            ))
        } else if threshold >= self.step_bound() {
            LivenessSummary::not_checked(format!(
                "the liveness threshold ({threshold}) is not below the step bound ({})",
                self.step_bound()
            ))
        } else {
            LivenessSummary::threshold(threshold)
        })
    }

    /// Builds the corresponding [`RuntimeConfig`] for `p-vm`.
    pub fn runtime_config(&self) -> RuntimeConfig {
        RuntimeConfig {
            max_queue_size: self.max_queue_size,
            default_buffer: self.default_buffer,
            ..RuntimeConfig::default()
        }
    }
}

/// The names of the plan's specs that received no event in any run made with `config`.
pub(crate) fn specs_without_events(
    code: &Code,
    plan_idx: usize,
    config: &RuntimeConfig,
) -> Vec<String> {
    let (Some(plan), Some(log)) = (code.plans.get(plan_idx), &config.spec_log) else {
        return Vec::new();
    };
    let mut names: Vec<String> = (plan.monitors.iter())
        .filter(|m| !log.received_event(m.machine_id))
        .map(|m| &code.machines[m.machine_id as usize])
        .filter(|m| m.kind == MachineKind::Spec)
        .map(|m| m.name.to_string())
        .collect();
    names.dedup();
    names
}

/// The machine IDs of the plan's specs that have a `hot` state. A spec that is checked several times
/// is there once.
fn hot_specs(code: &Code, plan_idx: usize) -> Vec<u32> {
    let has_hot_state = |machine_id: &u32| {
        let machine = &code.machines[*machine_id as usize];
        machine.kind == MachineKind::Spec
            && (machine.states.iter()).any(|s| s.temperature == Temperature::Hot)
    };
    let monitors = (code.plans.get(plan_idx).into_iter()).flat_map(|plan| &plan.monitors);
    let mut specs: Vec<u32> = Vec::new();
    for id in monitors.map(|m| m.machine_id).filter(has_hot_state) {
        if !specs.contains(&id) {
            specs.push(id);
        }
    }
    specs
}

/// Returns `true` if the plan attaches a `spec` that has a `hot` state.
pub fn plan_has_hot_spec(code: &Code, plan_idx: usize) -> bool {
    !hot_specs(code, plan_idx).is_empty()
}

/// Adds how often the plan's specs became hot in the runs made with `config`.
pub(crate) fn with_hot_specs(
    mut summary: LivenessSummary,
    code: &Code,
    plan_idx: usize,
    config: &RuntimeConfig,
) -> LivenessSummary {
    if let Some(log) = &config.spec_log {
        summary.specs = (hot_specs(code, plan_idx).into_iter())
            .map(|id| HotSpec {
                name: code.machines[id as usize].name.to_string(),
                became_hot: log.became_hot(id),
                hot_in: None,
                reason: None,
            })
            .collect();
    }
    summary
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
    /// The strategy of this schedule, never `Mixed`.
    pub strategy: Strategy,
    /// Run length that PCT spread its priority changes over; part of what replay needs.
    pub estimated_depth: usize,
}

/// Complete output of a BugFinding run (canonical report + optional full trace + metadata).
#[derive(Debug, Clone)]
pub struct CheckOutcome {
    pub report: CheckReport,
    pub trace: Option<ExecutionTrace>,
    pub coverage_snapshot: CoverageSnapshot,
    /// The strategy that found the bug, or the one that was asked for if there is none.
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
        /// `false` if the run was still going when it reached the step bound.
        ended: bool,
        coverage: Option<CoverageSnapshot>,
    },
    Pruned {
        coverage: Option<CoverageSnapshot>,
    },
    Bug {
        bug: FoundBug,
        coverage: Option<CoverageSnapshot>,
    },
    /// The run was cut by a limit other than the step bound.
    Limit {
        kind: LimitKind,
        detail: Option<String>,
        coverage: Option<CoverageSnapshot>,
    },
}

/// Totals of all schedules of one check.
#[derive(Default)]
struct RunTotals {
    winning_bug: Option<FoundBug>,
    explored: usize,
    bugs_found: usize,
    pruned: usize,
    cut_at_step_bound: usize,
    limits: LimitLog,
    other_bugs: OtherBugs,
    coverage: CoverageAggregator,
}

impl RunTotals {
    fn keep_earliest(&mut self, bug: FoundBug) {
        if self
            .winning_bug
            .as_ref()
            .is_none_or(|cur| bug.schedule_index < cur.schedule_index)
        {
            self.winning_bug = Some(bug);
        }
    }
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
        let expects_invariant = matches!(expected(&code, plan_idx), Some(Expected::Invariant(_)));
        assert!(
            core.is_some() || !expects_invariant,
            "without the model, no invariant can be evaluated"
        );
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
            let report = CheckReport::not_run(&test_case, "bugfinding", lint_json)
                .with_default_buffer(config.default_buffer);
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
        let runtime_config = RuntimeConfig {
            spec_log: Some(SpecLog::new(&code)),
            properties: properties_for(core, &code, plan_idx, config.invariants)
                .map(PropertyWatch::sampling),
            ..config.runtime_config()
        };

        // 2. Run exploration (single-threaded fast path vs `std::thread::scope` multi-core).
        let mut totals = if workers == 1 {
            run_single_threaded(
                Arc::clone(&code),
                plan_idx,
                Arc::clone(&registry),
                &test_case,
                config,
                &runtime_config,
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
                total_schedules,
                workers,
                start_time,
                deadline,
                &mut on_progress,
            )
        };

        let specs_without_events = specs_without_events(&code, plan_idx, &runtime_config);
        let properties = property_reports(&runtime_config, false, sm);

        // 3. Post-bug shrinking + single traced replay to build canonical `ExecutionTrace` & `BugSummary`.
        let mut replay = None;
        let mut strategy_name = config.strategy.name();
        let (bug_summary, exec_trace, winning_seed) = if let Some(found) = totals.winning_bug {
            replay = Some(
                found
                    .strategy
                    .replay_spec(found.schedule_seed, found.estimated_depth),
            );
            strategy_name = found.strategy.name();
            let liveness_threshold = config.enforced_liveness_threshold(&found.strategy);
            let original_steps = found.actions.len();
            let runtime_config = config_for_replay(&runtime_config, found.category, &found.message);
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
                totals.coverage.merge_snapshot(&replay_cov);
            }
            (Some(summary), Some(trace), Some(found.schedule_seed))
        } else {
            (None, None, None)
        };

        let coverage = config.collect_coverage.then(|| {
            let mut summary = totals.coverage.to_summary(&code);
            summary.schedules_sampled = Some(totals.explored.min(COVERAGE_SAMPLE_LIMIT));
            summary
        });
        let timed_out = totals.limits.contains(LimitKind::Time);
        let report = CheckReport {
            schedules_explored: totals.explored,
            bugs_found: totals.bugs_found,
            limits: totals.limits.to_hits(|kind| match kind {
                LimitKind::Time => config.timeout_ms,
                LimitKind::Queue => config.max_queue_size.map(|n| n as u64),
                LimitKind::Instructions => Some(DEFAULT_MAX_INSTRUCTIONS_PER_STEP as u64),
                _ => None,
            }),
            exploration: Exploration {
                discarded_by_assume: totals.pruned,
                schedules_cut_at_step_bound: totals.cut_at_step_bound,
                step_bound: Some(config.step_bound()),
                unfair_step_bound: (config.strategy == Strategy::Mixed).then_some(config.max_steps),
                ..Exploration::default()
            },
            liveness: (config.liveness_summary(&code, plan_idx))
                .map(|it| with_hot_specs(it, &code, plan_idx, &runtime_config)),
            expected_violation: ExpectedViolation::of(
                expected(&code, plan_idx),
                std::mem::take(&mut totals.other_bugs),
            ),
            specs_without_events,
            properties,
            lints: lint_json,
            bug: bug_summary,
            replay,
            coverage,
            ..CheckReport::new(test_case, "bugfinding").with_default_buffer(config.default_buffer)
        }
        .settle(totals.explored > 0 && totals.pruned == totals.explored);

        CheckOutcome {
            report,
            trace: exec_trace,
            coverage_snapshot: totals.coverage.into_snapshot(),
            strategy_name: strategy_name.to_string(),
            seed: config.seed,
            winning_seed,
            pruned_schedules: totals.pruned,
            timed_out,
            elapsed_ms: start_time.elapsed().as_millis() as u64,
        }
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
    total_schedules: usize,
    start_time: Instant,
    deadline: Option<Instant>,
    on_progress: &mut Option<&mut dyn FnMut(ProgressEvent)>,
) -> RunTotals {
    let mut totals = RunTotals::default();
    let progress_stride = progress_stride_for(total_schedules);

    for sched_idx in 0..total_schedules {
        if let Some(dl) = deadline
            && Instant::now() >= dl
        {
            totals.limits.hit(LimitKind::Time);
            break;
        }

        let res = execute_one_schedule(
            Arc::clone(&code),
            plan_idx,
            Arc::clone(&registry),
            config,
            runtime_config,
            sched_idx,
            deadline,
            &mut totals.other_bugs,
        );

        let coverage = match res {
            SingleScheduleResult::Passed { ended, coverage } => {
                totals.explored += 1;
                totals.cut_at_step_bound += usize::from(!ended);
                coverage
            }
            SingleScheduleResult::Pruned { coverage } => {
                totals.explored += 1;
                totals.pruned += 1;
                coverage
            }
            SingleScheduleResult::Limit {
                kind: LimitKind::Time,
                coverage,
                ..
            } => {
                totals.limits.hit(LimitKind::Time);
                if let Some(c) = coverage {
                    totals.coverage.merge_snapshot(&c);
                }
                break;
            }
            SingleScheduleResult::Limit {
                kind,
                detail,
                coverage,
            } => {
                totals.explored += 1;
                totals.limits.hit_at(kind, || detail.unwrap_or_default());
                coverage
            }
            SingleScheduleResult::Bug { bug, coverage } => {
                totals.explored += 1;
                totals.bugs_found += 1;
                totals.keep_earliest(bug);
                coverage
            }
        };
        if let Some(c) = coverage {
            totals.coverage.merge_snapshot(&c);
        }

        let stop = config.stop_on_first_bug && totals.bugs_found > 0;
        if stop
            || totals.explored.is_multiple_of(progress_stride)
            || totals.explored == total_schedules
        {
            emit_progress(
                on_progress,
                test_case,
                totals.explored,
                total_schedules,
                totals.bugs_found,
                start_time,
            );
        }
        if stop {
            break;
        }
    }

    totals
}

#[allow(clippy::too_many_arguments)]
fn run_multi_threaded(
    code: Arc<Code>,
    plan_idx: usize,
    registry: Arc<ForeignRegistry>,
    test_case: &str,
    config: &CheckConfig,
    runtime_config: &RuntimeConfig,
    total_schedules: usize,
    workers: usize,
    start_time: Instant,
    deadline: Option<Instant>,
    on_progress: &mut Option<&mut dyn FnMut(ProgressEvent)>,
) -> RunTotals {
    let next_sched = AtomicUsize::new(0);
    let completed = AtomicUsize::new(0);
    let bugs_found_atomic = AtomicUsize::new(0);
    let pruned_atomic = AtomicUsize::new(0);
    let cut_atomic = AtomicUsize::new(0);
    let stop_flag = AtomicBool::new(false);
    let progress_stride = progress_stride_for(total_schedules);

    let (tx, rx) = mpsc::channel::<ProgressEvent>();

    let worker_results: Vec<(Option<FoundBug>, LimitLog, OtherBugs, CoverageSnapshot)> =
        std::thread::scope(|s| {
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
                let cut_ref = &cut_atomic;

                handles.push(s.spawn(move || {
                    let mut local_bug: Option<FoundBug> = None;
                    let mut local_limits = LimitLog::default();
                    let mut local_cov = CoverageSnapshot::default();
                    let mut local_others = OtherBugs::default();

                    loop {
                        if stop_ref.load(Ordering::Relaxed) {
                            break;
                        }
                        if let Some(dl) = deadline
                            && Instant::now() >= dl
                        {
                            local_limits.hit(LimitKind::Time);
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
                            sched_idx,
                            deadline,
                            &mut local_others,
                        );

                        match res {
                            SingleScheduleResult::Passed { ended, coverage } => {
                                let done = completed_ref.fetch_add(1, Ordering::Relaxed) + 1;
                                cut_ref.fetch_add(usize::from(!ended), Ordering::Relaxed);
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
                            SingleScheduleResult::Limit {
                                kind,
                                detail,
                                coverage,
                            } => {
                                if let Some(c) = coverage {
                                    local_cov.merge(&c);
                                }
                                if kind == LimitKind::Time {
                                    local_limits.hit(kind);
                                    stop_ref.store(true, Ordering::Relaxed);
                                    break;
                                }
                                local_limits.hit_at(kind, || detail.unwrap_or_default());
                                completed_ref.fetch_add(1, Ordering::Relaxed);
                            }
                        }
                    }

                    (local_bug, local_limits, local_others, local_cov)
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

    let mut totals = RunTotals {
        explored: completed.load(Ordering::Relaxed),
        bugs_found: bugs_found_atomic.load(Ordering::Relaxed),
        pruned: pruned_atomic.load(Ordering::Relaxed),
        cut_at_step_bound: cut_atomic.load(Ordering::Relaxed),
        ..RunTotals::default()
    };
    for (bug, limits, others, snap) in worker_results {
        totals.coverage.merge_snapshot(&snap);
        totals.limits.merge(&limits);
        totals.other_bugs.merge(others);
        if let Some(bug) = bug {
            totals.keep_earliest(bug);
        }
    }
    if let Some(bug) = &totals.winning_bug {
        totals.other_bugs.before(bug.schedule_index);
    }
    totals
}

/// The run length PCT assumes when it spreads its priority changes. It depends only on the bound
/// and the seed, so that the number of workers makes no difference and a replay repeats the run.
/// Half of the schedules assume a short run, the others longer ones.
fn estimated_depth(config: &CheckConfig, schedule_seed: u64) -> usize {
    if let Strategy::Replay { depth: Some(d), .. } = &config.strategy {
        return *d;
    }
    let max_steps = config.max_steps;
    let short = max_steps.clamp(8, 64);
    if max_steps <= short {
        return max_steps.max(1);
    }
    match (mix64(schedule_seed, 0xD3F7) >> 2) & 3 {
        0 | 1 => short,
        2 => (max_steps / 4).clamp(short, 256),
        _ => max_steps.min(1024),
    }
}

/// Seed of schedule `index`. Its two lowest bits are those of `index`, so that the seed alone
/// decides how `$` is biased (see [`unfair_bias`]) and replaying the seed repeats the run.
fn seed_of_schedule(base: u64, index: usize) -> u64 {
    (mix64(base, index as u64) & !3) | (index as u64 & 3)
}

/// Half of the schedules resolve every `$` the same way, always low or always high. `$` promises
/// nothing (SEMANTICS 8.4), and loops that need one answer forever are unlikely by chance.
/// `$$` is never biased.
fn unfair_bias(schedule_seed: u64) -> Option<bool> {
    match schedule_seed & 3 {
        2 => Some(false),
        3 => Some(true),
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn execute_one_schedule(
    code: Arc<Code>,
    plan_idx: usize,
    registry: Arc<ForeignRegistry>,
    config: &CheckConfig,
    runtime_config: &RuntimeConfig,
    schedule_index: usize,
    deadline: Option<Instant>,
    other_bugs: &mut OtherBugs,
) -> SingleScheduleResult {
    let expected = expected(&code, plan_idx);
    let strategy = config.strategy.of_schedule(schedule_index);
    let liveness_threshold = config.enforced_liveness_threshold(strategy);
    let schedule_seed = match &config.strategy {
        Strategy::Replay { seed, .. } if schedule_index == 0 => *seed,
        _ => seed_of_schedule(config.seed, schedule_index),
    };

    let estimated_depth = estimated_depth(config, schedule_seed);

    let sample_cov = config.collect_coverage && schedule_index < COVERAGE_SAMPLE_LIMIT;
    let cov_tracker = sample_cov.then(CoverageTracker::new);

    let mut rt = match Runtime::begin(
        Arc::clone(&code),
        plan_idx,
        registry,
        runtime_config.clone(),
        None,
        cov_tracker,
    ) {
        Ok(rt) => rt,
        Err(failed) => {
            let FailedStart { error, mut run } = *failed;
            let coverage = (run.as_mut())
                .and_then(Runtime::take_coverage)
                .map(|c| c.snapshot());
            return match classify_vm_error(&error) {
                RunEnd::Bug(category) if !is_wanted(expected, run.as_ref(), &error) => {
                    let message = format_vm_error(&code, run.as_ref(), &error);
                    other_bugs.add(schedule_index, category, message);
                    SingleScheduleResult::Passed {
                        ended: true,
                        coverage,
                    }
                }
                RunEnd::Discarded => SingleScheduleResult::Pruned { coverage },
                RunEnd::Limit(kind) => SingleScheduleResult::Limit {
                    kind,
                    detail: Some(limit_detail(&code, run.as_ref(), None, &error)),
                    coverage,
                },
                RunEnd::Bug(category) => SingleScheduleResult::Bug {
                    bug: FoundBug {
                        schedule_index,
                        schedule_seed,
                        category,
                        message: format_vm_error(&code, run.as_ref(), &error),
                        actions: Vec::new(),
                        strategy: strategy.clone(),
                        estimated_depth,
                    },
                    coverage,
                },
            };
        }
    };

    let mut scheduler = Scheduler::new(strategy, schedule_seed, estimated_depth);
    let mut actions = Vec::with_capacity(config.max_steps.min(256));
    let mut liveness = LivenessTracker::new(&rt);
    let mut liveness_of_others = LivenessTracker::of_other_specs(&rt);
    let unfair_bias = unfair_bias(schedule_seed);

    for step in 0..config.step_bound_of(strategy) {
        if step & 0xFF == 0
            && let Some(dl) = deadline
            && Instant::now() >= dl
        {
            let cov = rt.take_coverage().map(|c| c.snapshot());
            return SingleScheduleResult::Limit {
                kind: LimitKind::Time,
                detail: None,
                coverage: cov,
            };
        }

        let enabled = rt.enabled_actions();
        // The run may end here. If plain actions are possible, it may also go on.
        if rt.may_end(&enabled) {
            let end = if rt.has_hot_monitor() {
                Some((
                    BugCategory::LivenessViolation,
                    hot_at_end_message(&code, &rt),
                ))
            } else if rt.is_deadlocked() {
                Some((BugCategory::Deadlock, deadlock_message(&code, &rt)))
            } else {
                None
            };
            let is_wanted = is_wanted_at_end(expected, &rt);
            if let (Some((category, message)), false) = (&end, is_wanted) {
                other_bugs.add(schedule_index, *category, message.clone());
            }
            if let Some((category, message)) = end.filter(|_| is_wanted) {
                return SingleScheduleResult::Bug {
                    bug: FoundBug {
                        schedule_index,
                        schedule_seed,
                        category,
                        message,
                        actions,
                        strategy: strategy.clone(),
                        estimated_depth,
                    },
                    coverage: rt.take_coverage().map(|c| c.snapshot()),
                };
            }
            if enabled.is_empty() {
                return SingleScheduleResult::Passed {
                    ended: true,
                    coverage: rt.take_coverage().map(|c| c.snapshot()),
                };
            }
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
                scheduler.on_step(&enabled, &meta, rt.is_mid_handler(meta.actor));
                if let Some((mon_id, streak)) = liveness.observe(&rt, &meta)
                    && streak > liveness_threshold
                {
                    let cov = rt.take_coverage().map(|c| c.snapshot());
                    let msg = stuck_hot_message(
                        Some(&format_instance(&rt, mon_id)),
                        instance_state_and_span(&code, &rt, mon_id).0.as_deref(),
                        streak,
                        liveness_threshold,
                    );
                    return SingleScheduleResult::Bug {
                        bug: FoundBug {
                            schedule_index,
                            schedule_seed,
                            category: BugCategory::LivenessViolation,
                            message: msg,
                            actions,
                            strategy: strategy.clone(),
                            estimated_depth,
                        },
                        coverage: cov,
                    };
                }
                if let Some(others) = &mut liveness_of_others
                    && let Some((spec, streak)) = others.observe(&rt, &meta)
                    && streak > liveness_threshold
                {
                    let message = stuck_hot_message(
                        Some(&format_instance(&rt, spec)),
                        instance_state_and_span(&code, &rt, spec).0.as_deref(),
                        streak,
                        liveness_threshold,
                    );
                    other_bugs.add(schedule_index, BugCategory::LivenessViolation, message);
                    // Once in a run is enough.
                    liveness_of_others = None;
                }
                let seed = mix64(schedule_seed, step as u64);
                let late = finish_paused_handlers(&mut rt, meta.actor, seed);
                // Another bug that only shows up in this way is not worth ending the run for.
                let is_wanted = |late: &LateBug| is_wanted(expected, Some(&late.rt), &late.error);
                if let Some(late) = late.filter(is_wanted) {
                    actions.extend(late.steps);
                    return SingleScheduleResult::Bug {
                        bug: FoundBug {
                            schedule_index,
                            schedule_seed,
                            category: late.category,
                            message: format_vm_error(&code, Some(&late.rt), &late.error),
                            actions,
                            strategy: strategy.clone(),
                            estimated_depth,
                        },
                        coverage: rt.take_coverage().map(|c| c.snapshot()),
                    };
                }
            }
            Err(err) => {
                let cov = rt.take_coverage().map(|c| c.snapshot());
                return match classify_vm_error(&err) {
                    RunEnd::Bug(category) if !is_wanted(expected, Some(&rt), &err) => {
                        let message = format_vm_error(&code, Some(&rt), &err);
                        other_bugs.add(schedule_index, category, message);
                        SingleScheduleResult::Passed {
                            ended: true,
                            coverage: cov,
                        }
                    }
                    RunEnd::Discarded => SingleScheduleResult::Pruned { coverage: cov },
                    RunEnd::Limit(kind) => SingleScheduleResult::Limit {
                        kind,
                        detail: Some(limit_detail(
                            &code,
                            Some(&rt),
                            Some(action_actor(action)),
                            &err,
                        )),
                        coverage: cov,
                    },
                    RunEnd::Bug(category) => SingleScheduleResult::Bug {
                        bug: FoundBug {
                            schedule_index,
                            schedule_seed,
                            category,
                            message: format_vm_error(&code, Some(&rt), &err),
                            actions,
                            strategy: strategy.clone(),
                            estimated_depth,
                        },
                        coverage: cov,
                    },
                };
            }
        }
    }

    let cov = rt.take_coverage().map(|c| c.snapshot());
    SingleScheduleResult::Passed {
        ended: false,
        coverage: cov,
    }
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
