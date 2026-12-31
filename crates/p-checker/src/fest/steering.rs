//! Fest `ScenarioSteering` (`--sch-feedbackpct`) novelty- and scenario-progress-guided PCT.
//!
//! Combines MinHash timeline novelty ([`NoveltyCorpus`]) with live scenario monitor progress
//! ([`ScenarioComplianceObserver`]) to steer PCT actor priorities and nondeterministic choices
//! toward novel timelines and rare / unsatisfied scenario states.

use std::sync::Arc;

use p_span::SourceMap;
use p_vm::code::Code;
use p_vm::runtime::{DEFAULT_MAX_INSTRUCTIONS_PER_STEP, Runtime, RuntimeConfig, SpecEventLog};
use p_vm::{ForeignRegistry, MachineInstanceId, StepAction, TransportMode, VmStepper};
use rustc_hash::FxHashMap;

use crate::bugfinding::prng::{Xoshiro256StarStar, mix64};
use crate::bugfinding::scheduler::action_actor;
use crate::bugfinding::{plan_has_hot_spec, specs_without_events};
use crate::fest::minhash::NoveltyCorpus;
use crate::fest::scenarios::{ScenarioComplianceObserver, ensure_scenarios_attached};
use crate::fest::timelines::TimelineBuilder;
use crate::fest::{FeedbackObserver, ScenarioCoverageReport, TimelineRepr};
use crate::limits::{LimitHit, LimitKind, LimitLog};
use crate::quality::coverage::CoverageAggregator;
use crate::quality::shrink::{
    DEFAULT_MAX_SHRINK_REPLAYS, LivenessTracker, RunEnd, classify_vm_error, shrink_bug_trace,
};
use crate::quality::trace_convert::{
    deadlock_message, find_hot_monitor_info, format_instance, format_vm_error,
    instance_state_and_span, limit_detail, replay_for_bug_report, stuck_hot_message,
};
use crate::report::{
    BugCategory, BugSummary, CheckReport, CoverageSummary, ExecutionTrace, Exploration,
    LivenessSummary, mode_with_transport,
};

/// Exponential moving average smoothing factor for actor/choice rewards.
const EMA_ALPHA: f64 = 0.25;

/// UCB1 exploration constant `c` in `ema + c * sqrt(ln(N + 1) / (pulls + 1))`.
const UCB_EXPLORATION_C: f64 = 0.75;

/// Configuration for [`FeedbackPctEngine`] (`--sch-feedbackpct`).
#[derive(Debug, Clone)]
pub struct FeedbackPctConfig {
    pub schedules: usize,
    pub max_steps: usize,
    /// Step bound of one schedule; `None` means ten times `max_steps`. The scheduler never
    /// passes over an enabled machine for long, so its schedules count as fair (as in P 3).
    pub max_fair_steps: Option<usize>,
    pub seed: u64,
    pub priority_switch_points: usize,
    pub timeline_repr: TimelineRepr,
    pub steering_weight: f64,
    pub max_queue_size: Option<usize>,
    /// How machine buffers deliver messages. With a bag, the schedule also picks the message.
    pub transport: TransportMode,
}

impl Default for FeedbackPctConfig {
    fn default() -> Self {
        Self {
            schedules: 100,
            max_steps: 10_000,
            max_fair_steps: None,
            seed: 0,
            priority_switch_points: 3,
            timeline_repr: TimelineRepr::default(),
            steering_weight: 2.0,
            max_queue_size: None,
            transport: TransportMode::default(),
        }
    }
}

impl FeedbackPctConfig {
    fn step_bound(&self) -> usize {
        self.max_fair_steps
            .unwrap_or_else(|| self.max_steps.saturating_mul(10))
    }

    fn effective_liveness_threshold(&self) -> usize {
        (self.step_bound() / 2).max(1)
    }
}

/// Complete outcome of a [`FeedbackPctEngine::run`] execution.
#[derive(Debug, Clone)]
pub struct FeedbackRunOutcome {
    pub scenario_report: ScenarioCoverageReport,
    pub distinct_timelines: usize,
    pub schedules_explored: usize,
    pub bugs_found: usize,
    pub first_bug_message: Option<String>,
    pub first_bug_category: Option<BugCategory>,
    pub first_bug: Option<BugSummary>,
    pub first_bug_trace: Option<ExecutionTrace>,
    pub first_bug_seed: Option<u64>,
    pub first_bug_coverage: Option<CoverageSummary>,
    /// Schedules ended by a false `assume`.
    pub discarded: usize,
    /// Schedules that were still running at `step_bound`.
    pub cut_at_step_bound: usize,
    pub step_bound: usize,
    pub transport: TransportMode,
    /// Limits other than the step bound that cut schedules short.
    pub limits: Vec<LimitHit>,
    pub liveness: Option<LivenessSummary>,
    /// See [`CheckReport::specs_without_events`].
    pub specs_without_events: Vec<String>,
}

impl FeedbackRunOutcome {
    /// Converts this Fest feedback run into a canonical [`CheckReport`] with populated
    /// `scenarios` and (whenever `bugs_found > 0`) populated `bug` summary.
    pub fn to_check_report(&self) -> Result<CheckReport, serde_json::Error> {
        let bug = self.first_bug.clone().or_else(|| {
            if self.bugs_found > 0 {
                Some(BugSummary {
                    category: self
                        .first_bug_category
                        .unwrap_or(BugCategory::AssertionFailure),
                    message: self
                        .first_bug_message
                        .clone()
                        .unwrap_or_else(|| "Bug found during feedbackpct exploration".to_string()),
                    failing_machine: None,
                    state: None,
                    event: None,
                    sender: None,
                    span: None,
                    shrunk_steps: 0,
                    original_steps: 0,
                    shrunk_trace_summary: Vec::new(),
                    full_trace_path: None,
                })
            } else {
                None
            }
        });
        Ok(CheckReport {
            schedules_explored: self.schedules_explored,
            bugs_found: self.bugs_found,
            limits: self.limits.clone(),
            exploration: Exploration {
                discarded_by_assume: self.discarded,
                schedules_cut_at_step_bound: self.cut_at_step_bound,
                step_bound: Some(self.step_bound),
                ..Exploration::default()
            },
            liveness: self.liveness.clone(),
            specs_without_events: self.specs_without_events.clone(),
            bug,
            coverage: self.first_bug_coverage.clone(),
            scenarios: Some(serde_json::to_value(&self.scenario_report)?),
            ..CheckReport::new(
                self.scenario_report.test_case.clone(),
                mode_with_transport("feedbackpct", self.transport),
            )
        }
        .settle(self.schedules_explored > 0 && self.discarded == self.schedules_explored))
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct RewardStat {
    pulls: usize,
    ema_reward: f64,
}

impl RewardStat {
    fn update(&mut self, reward: f64) {
        self.pulls += 1;
        if self.pulls == 1 {
            self.ema_reward = reward;
        } else {
            self.ema_reward = (1.0 - EMA_ALPHA) * self.ema_reward + EMA_ALPHA * reward;
        }
    }

    fn ucb_score(&self, total_updates: usize) -> f64 {
        let n = (total_updates + 1) as f64;
        let pulls = (self.pulls + 1) as f64;
        self.ema_reward + UCB_EXPLORATION_C * (n.ln().max(0.0) / pulls).sqrt()
    }
}

/// Cross-schedule novelty and scenario-progress steering bandit (Fest D4 steering).
///
/// Maintains UCB1 + EMA reward estimates per actor and per `(actor, choice)` decision so
/// subsequent PCT schedules prioritize actors and nondet choices that discover novel
/// timelines or advance unsatisfied scenario monitors into newly visited states.
#[derive(Debug, Clone)]
pub struct ScenarioSteering {
    steering_weight: f64,
    total_updates: usize,
    actor_stats: FxHashMap<MachineInstanceId, RewardStat>,
    choice_stats: FxHashMap<(MachineInstanceId, usize), RewardStat>,
}

impl ScenarioSteering {
    /// Creates a new [`ScenarioSteering`] controller with the given `steering_weight`.
    pub fn new(steering_weight: f64) -> Self {
        Self {
            steering_weight: steering_weight.max(0.0),
            total_updates: 0,
            actor_stats: FxHashMap::default(),
            choice_stats: FxHashMap::default(),
        }
    }

    /// Configured steering weight.
    #[inline]
    pub fn steering_weight(&self) -> f64 {
        self.steering_weight
    }

    /// Computes a priority bonus for `actor` based on historical novelty + scenario progress.
    pub fn actor_priority_bonus(&self, actor: MachineInstanceId) -> f64 {
        if self.steering_weight == 0.0 {
            return 0.0;
        }
        let stat = self.actor_stats.get(&actor).copied().unwrap_or_default();
        self.steering_weight * stat.ucb_score(self.total_updates)
    }

    /// Computes a UCB1 + EMA score for `(actor, choice)` nondeterministic decisions.
    pub fn choice_score(&self, actor: MachineInstanceId, choice: usize) -> f64 {
        let stat = self
            .choice_stats
            .get(&(actor, choice))
            .copied()
            .unwrap_or_default();
        stat.ucb_score(self.total_updates)
    }

    /// Applies an immediate credit bonus to an actor (and optional choice) that advanced an
    /// unsatisfied scenario monitor on a specific step.
    pub fn record_step_bonus(
        &mut self,
        actor: MachineInstanceId,
        choice: Option<usize>,
        bonus: f64,
    ) {
        if bonus <= 0.0 {
            return;
        }
        self.total_updates += 1;
        self.actor_stats.entry(actor).or_default().update(bonus);
        if let Some(c) = choice {
            self.choice_stats
                .entry((actor, c))
                .or_default()
                .update(bonus);
        }
    }

    /// Updates actor and choice reward statistics at the end of a schedule.
    pub fn record_schedule_reward(
        &mut self,
        actors: &[MachineInstanceId],
        choices: &[(MachineInstanceId, usize)],
        reward: f64,
    ) {
        self.total_updates += 1;
        for &actor in actors {
            self.actor_stats.entry(actor).or_default().update(reward);
        }
        for &(actor, choice) in choices {
            self.choice_stats
                .entry((actor, choice))
                .or_default()
                .update(reward);
        }
    }

    /// Total number of reward updates applied so far.
    #[inline]
    pub fn total_updates(&self) -> usize {
        self.total_updates
    }
}

/// Weak-fairness starvation window (matching `FairPct`) so feedback-guided PCT never starves
/// enabled actors indefinitely under liveness monitors.
const FAIRNESS_WINDOW: usize = 16;

/// Per-schedule feedback-steered PCT scheduler with weak-fairness starvation avoidance.
struct SteeredPctScheduler<'a> {
    rng: Xoshiro256StarStar,
    steering: &'a ScenarioSteering,
    pure_explore: bool,
    priorities: FxHashMap<MachineInstanceId, f64>,
    wait_steps: FxHashMap<MachineInstanceId, usize>,
    switch_points: Vec<usize>,
    next_low_priority: f64,
    next_high_priority: f64,
    actor_scratch: Vec<MachineInstanceId>,
}

impl<'a> SteeredPctScheduler<'a> {
    fn new(
        seed: u64,
        switch_count: usize,
        estimated_depth: usize,
        steering: &'a ScenarioSteering,
        pure_explore: bool,
    ) -> Self {
        let mut rng = Xoshiro256StarStar::from_seed(seed);
        let switch_points = sample_switch_points(&mut rng, switch_count, estimated_depth);
        Self {
            rng,
            steering,
            pure_explore,
            priorities: FxHashMap::default(),
            wait_steps: FxHashMap::default(),
            switch_points,
            next_low_priority: -1.0,
            next_high_priority: 1_000_000.0,
            actor_scratch: Vec::with_capacity(16),
        }
    }

    fn pick_action(&mut self, step: usize, enabled: &[StepAction]) -> StepAction {
        debug_assert!(!enabled.is_empty());

        // Collect distinct enabled actors in deterministic order (always run priority and
        // weak-fairness `wait_steps` bookkeeping even when `enabled.len() == 1`).
        self.actor_scratch.clear();
        for &act in enabled {
            let actor = action_actor(act);
            if self.actor_scratch.last().copied() != Some(actor)
                && !self.actor_scratch.contains(&actor)
            {
                self.actor_scratch.push(actor);
            }
        }

        // Assign initial steered priorities to newly observed actors.
        for &actor in &self.actor_scratch {
            self.priorities.entry(actor).or_insert_with(|| {
                let rand_base = self.rng.next_f64();
                if self.pure_explore {
                    rand_base
                } else {
                    rand_base + self.steering.actor_priority_bonus(actor)
                }
            });
        }

        // Weak fairness: boost any enabled actor that has waited >= FAIRNESS_WINDOW steps.
        for &actor in &self.actor_scratch {
            let w = self.wait_steps.entry(actor).or_insert(0);
            if *w >= FAIRNESS_WINDOW {
                self.next_high_priority += 1.0;
                self.priorities.insert(actor, self.next_high_priority);
                *w = 0;
            }
        }

        let mut best_actor = self.actor_scratch[0];
        let mut best_prio = self.priorities[&best_actor];
        for &actor in &self.actor_scratch[1..] {
            let p = self.priorities[&actor];
            if p > best_prio {
                best_prio = p;
                best_actor = actor;
            }
        }

        // PCT priority drop at sampled switch points.
        if self.actor_scratch.len() > 1 && self.switch_points.binary_search(&step).is_ok() {
            let drop_prio = self.next_low_priority;
            self.next_low_priority -= 1.0;
            self.priorities.insert(best_actor, drop_prio);

            best_actor = self.actor_scratch[0];
            best_prio = self.priorities[&best_actor];
            for &actor in &self.actor_scratch[1..] {
                let p = self.priorities[&actor];
                if p > best_prio {
                    best_prio = p;
                    best_actor = actor;
                }
            }
        }

        for &actor in &self.actor_scratch {
            if actor == best_actor {
                self.wait_steps.insert(actor, 0);
            } else {
                *self.wait_steps.entry(actor).or_insert(0) += 1;
            }
        }

        self.pick_action_for_actor(enabled, best_actor)
    }

    fn pick_action_for_actor(
        &mut self,
        enabled: &[StepAction],
        actor: MachineInstanceId,
    ) -> StepAction {
        let mut count = 0usize;
        let mut first = None;
        for &act in enabled {
            if action_actor(act) == actor {
                if first.is_none() {
                    first = Some(act);
                }
                count += 1;
            }
        }
        if count <= 1 {
            return first.unwrap_or(enabled[0]);
        }

        // Rewards are kept per `choose` value; which message a bag delivers stays random, so that
        // every message is taken sooner or later.
        // Pure exploration schedules, large choose(N) domains, or 35% epsilon-random picks keep
        // choice diversity high without locking onto a single withdrawal/payload value.
        if self.pure_explore
            || self.steering.steering_weight() == 0.0
            || count > 16
            || matches!(first, Some(StepAction::Deliver { .. }))
            || self.rng.next_f64() < 0.35
        {
            let mut target = self.rng.gen_range(count);
            for &act in enabled {
                if action_actor(act) == actor {
                    if target == 0 {
                        return act;
                    }
                    target -= 1;
                }
            }
            return first.unwrap_or(enabled[0]);
        }

        // Steered UCB1 + jitter choice selection for payload-dependent & rare scenarios.
        let mut best_act = first.unwrap_or(enabled[0]);
        let mut best_score = f64::NEG_INFINITY;
        for &act in enabled {
            if let StepAction::Choose {
                actor: a_id,
                choice,
            } = act
                && a_id == actor
            {
                let score = self.steering.choice_score(actor, choice) + 0.5 * self.rng.next_f64();
                if score > best_score {
                    best_score = score;
                    best_act = act;
                }
            }
        }
        best_act
    }
}

fn sample_switch_points(
    rng: &mut Xoshiro256StarStar,
    count: usize,
    estimated_depth: usize,
) -> Vec<usize> {
    if count == 0 || estimated_depth <= 1 {
        return Vec::new();
    }
    let bound = estimated_depth.max(2);
    let mut pts = Vec::with_capacity(count);
    for _ in 0..count {
        pts.push(1 + rng.gen_range(bound - 1));
    }
    pts.sort_unstable();
    pts.dedup();
    pts
}

/// Feedback-guided PCT exploration engine combining MinHash novelty and scenario steering.
pub struct FeedbackPctEngine;

impl FeedbackPctEngine {
    /// Runs `config.schedules` feedback-steered PCT schedules on `code.plans[plan_idx]`.
    pub fn run(
        code: Arc<Code>,
        plan_idx: usize,
        registry: Arc<ForeignRegistry>,
        config: &FeedbackPctConfig,
    ) -> FeedbackRunOutcome {
        Self::run_with_context(code, plan_idx, registry, None, config)
    }

    /// Runs `config.schedules` feedback-steered PCT schedules with an optional [`SourceMap`]
    /// so discovered bug summaries include `.p` file/line/column locations.
    pub fn run_with_context(
        code: Arc<Code>,
        plan_idx: usize,
        registry: Arc<ForeignRegistry>,
        sm: Option<&SourceMap>,
        config: &FeedbackPctConfig,
    ) -> FeedbackRunOutcome {
        let code = ensure_scenarios_attached(code, plan_idx);
        let total_schedules = config.schedules.max(1);
        let liveness_threshold = config.effective_liveness_threshold();
        let runtime_config = RuntimeConfig {
            max_queue_size: config.max_queue_size,
            transport: config.transport,
            spec_events: Some(SpecEventLog::new(&code)),
            ..RuntimeConfig::default()
        };

        let mut corpus = NoveltyCorpus::new();
        let mut scenarios =
            ScenarioComplianceObserver::new(Arc::clone(&code), plan_idx, config.timeline_repr);
        let mut timeline = TimelineBuilder::new(config.timeline_repr);
        let mut steering = ScenarioSteering::new(config.steering_weight);

        let step_bound = config.step_bound();
        let mut limits = LimitLog::default();
        let mut discarded = 0usize;
        let mut cut_at_step_bound = 0usize;
        let mut estimated_depth = config.max_steps.clamp(8, 64);
        let mut schedules_explored = 0usize;
        let mut bugs_found = 0usize;
        let mut first_bug_message: Option<String> = None;
        let mut first_bug_category: Option<BugCategory> = None;
        let mut first_bug_actions: Option<Vec<StepAction>> = None;
        let mut first_bug_seed: Option<u64> = None;

        let mut schedule_actors: Vec<MachineInstanceId> = Vec::with_capacity(16);
        let mut schedule_choices: Vec<(MachineInstanceId, usize)> = Vec::with_capacity(32);
        let mut schedule_actions: Vec<StepAction> = Vec::with_capacity(64);

        for sched_idx in 0..total_schedules {
            let sched_seed = mix64(config.seed, sched_idx as u64);
            let pure_explore = sched_idx == 0 || sched_idx % 5 == 0;

            timeline.reset();
            scenarios.on_schedule_start(sched_idx);
            schedule_actors.clear();
            schedule_choices.clear();
            schedule_actions.clear();

            let mut rt = match Runtime::new_with_config(
                Arc::clone(&code),
                plan_idx,
                Arc::clone(&registry),
                runtime_config.clone(),
            ) {
                Ok(rt) => rt,
                Err(err) => {
                    schedules_explored += 1;
                    match classify_vm_error(&err) {
                        RunEnd::Discarded => discarded += 1,
                        RunEnd::Limit(kind) => {
                            limits.hit_at(kind, || limit_detail(&code, None, None, &err));
                        }
                        RunEnd::Bug(cat) => {
                            bugs_found += 1;
                            if first_bug_message.is_none() {
                                first_bug_message = Some(format_vm_error(&code, None, &err));
                                first_bug_category = Some(cat);
                                first_bug_actions = Some(Vec::new());
                                first_bug_seed = Some(sched_seed);
                            }
                        }
                    }
                    continue;
                }
            };

            scenarios.observe_runtime_initial(&rt);

            let mut liveness = LivenessTracker::new(&rt);
            let mut scheduler = SteeredPctScheduler::new(
                sched_seed,
                config.priority_switch_points,
                estimated_depth,
                &steering,
                pure_explore,
            );

            let mut step_bonuses: Vec<(MachineInstanceId, Option<usize>, f64)> = Vec::new();
            let mut steps_taken = 0usize;
            let mut schedule_pruned = false;
            let mut stopped = false;

            for step in 0..step_bound {
                let enabled = rt.enabled_actions();
                if enabled.is_empty() {
                    stopped = true;
                    if rt.has_hot_monitor() {
                        bugs_found += 1;
                        if first_bug_message.is_none() {
                            let (m_label, st_name, _) = find_hot_monitor_info(&code, &rt);
                            let msg = match (m_label, st_name) {
                                (Some(m), Some(s)) => format!(
                                    "Liveness violation: monitor {m} ended in hot state '{s}' at termination"
                                ),
                                _ => {
                                    "Liveness violation: monitor ended in hot state at termination"
                                        .to_string()
                                }
                            };
                            first_bug_message = Some(msg);
                            first_bug_category = Some(BugCategory::LivenessViolation);
                            first_bug_actions = Some(schedule_actions.clone());
                            first_bug_seed = Some(sched_seed);
                        }
                    } else if rt.is_deadlocked() {
                        bugs_found += 1;
                        if first_bug_message.is_none() {
                            let msg = deadlock_message(&code, &rt);
                            first_bug_message = Some(msg);
                            first_bug_category = Some(BugCategory::Deadlock);
                            first_bug_actions = Some(schedule_actions.clone());
                            first_bug_seed = Some(sched_seed);
                        }
                    }
                    break;
                }

                let action = scheduler.pick_action(step, &enabled);
                let actor = action_actor(action);
                if !schedule_actors.contains(&actor) {
                    schedule_actors.push(actor);
                }
                let chosen_idx = match action {
                    StepAction::Choose { choice, .. } => {
                        schedule_choices.push((actor, choice));
                        Some(choice)
                    }
                    StepAction::RunActor(_) | StepAction::Deliver { .. } => None,
                };
                if first_bug_actions.is_none() {
                    schedule_actions.push(action);
                }

                match rt.step(action) {
                    Ok(meta) => {
                        steps_taken += 1;
                        timeline.on_step(step, &meta);
                        let progress = scenarios.observe_step(step, &meta, &rt);

                        let step_bonus = 3.0 * progress.newly_satisfied_ever as f64
                            + 1.5 * progress.new_global_states as f64
                            + 1.0 * progress.unsatisfied_progress_states as f64;
                        if step_bonus > 0.0 {
                            step_bonuses.push((actor, chosen_idx, step_bonus));
                        }

                        if let Some((mon_id, streak)) = liveness.observe(&rt, &meta)
                            && streak > liveness_threshold
                        {
                            bugs_found += 1;
                            if first_bug_message.is_none() {
                                let msg = stuck_hot_message(
                                    Some(&format_instance(&rt, mon_id)),
                                    instance_state_and_span(&code, &rt, mon_id).0.as_deref(),
                                    streak,
                                    liveness_threshold,
                                );
                                first_bug_message = Some(msg);
                                first_bug_category = Some(BugCategory::LivenessViolation);
                                first_bug_actions = Some(schedule_actions.clone());
                                first_bug_seed = Some(sched_seed);
                            }
                            stopped = true;
                            break;
                        }
                    }
                    Err(err) => {
                        stopped = true;
                        match classify_vm_error(&err) {
                            RunEnd::Discarded => {
                                discarded += 1;
                                schedule_pruned = true;
                            }
                            RunEnd::Limit(kind) => {
                                limits.hit_at(kind, || {
                                    limit_detail(&code, Some(&rt), Some(actor), &err)
                                });
                                schedule_pruned = true;
                            }
                            RunEnd::Bug(cat) => {
                                bugs_found += 1;
                                if first_bug_message.is_none() {
                                    first_bug_message =
                                        Some(format_vm_error(&code, Some(&rt), &err));
                                    first_bug_category = Some(cat);
                                    first_bug_actions = Some(schedule_actions.clone());
                                    first_bug_seed = Some(sched_seed);
                                }
                            }
                        }
                        break;
                    }
                }
            }

            schedules_explored += 1;
            cut_at_step_bound += usize::from(!stopped);
            estimated_depth = estimated_depth.max(steps_taken);

            // Drop the immutable borrow of `steering` held by `scheduler` before updating rewards.
            drop(scheduler);

            if schedule_pruned {
                // `assume false` pruned this schedule: discard it completely from novelty corpus,
                // scenario satisfaction/progress, and steering rewards.
                scenarios.abort_schedule();
            } else {
                let features = timeline.build();
                let fp = features.timeline_fingerprint();
                let (is_new_timeline, novelty_score) = corpus.insert(&features);
                let sc_feedback = scenarios.finish_schedule_with_fingerprint(sched_idx, fp);

                for (actor, choice, bonus) in step_bonuses {
                    steering.record_step_bonus(actor, choice, bonus);
                }

                let scenario_bonus = 3.0 * sc_feedback.newly_satisfied_ever as f64
                    + 1.5 * sc_feedback.new_global_states as f64
                    + 1.0 * sc_feedback.unsatisfied_progress_states as f64;
                let total_reward =
                    novelty_score + if is_new_timeline { 0.25 } else { 0.0 } + scenario_bonus;

                steering.record_schedule_reward(&schedule_actors, &schedule_choices, total_reward);
            }
        }

        let scenario_report = scenarios.report();
        let (first_bug, first_bug_trace, first_bug_coverage) =
            if let (Some(actions), Some(cat), Some(msg)) = (
                first_bug_actions.as_ref(),
                first_bug_category,
                first_bug_message.as_ref(),
            ) {
                let original_steps = actions.len();
                let final_actions = if original_steps > 1 {
                    shrink_bug_trace(
                        Arc::clone(&code),
                        plan_idx,
                        Arc::clone(&registry),
                        runtime_config.clone(),
                        liveness_threshold,
                        actions,
                        cat,
                        DEFAULT_MAX_SHRINK_REPLAYS,
                    )
                    .actions
                } else {
                    actions.clone()
                };
                let (trace, summary, cov_snap) = replay_for_bug_report(
                    Arc::clone(&code),
                    plan_idx,
                    Arc::clone(&registry),
                    runtime_config.clone(),
                    liveness_threshold,
                    &scenario_report.test_case,
                    first_bug_seed.unwrap_or(config.seed),
                    &final_actions,
                    original_steps,
                    cat,
                    msg,
                    sm,
                );
                let mut cov_agg = CoverageAggregator::new();
                cov_agg.merge_snapshot(&cov_snap);
                (Some(summary), Some(trace), Some(cov_agg.to_summary(&code)))
            } else {
                (None, None, None)
            };

        FeedbackRunOutcome {
            scenario_report,
            distinct_timelines: corpus.distinct_timelines(),
            schedules_explored,
            bugs_found,
            first_bug_message,
            first_bug_category,
            first_bug,
            first_bug_trace,
            first_bug_seed,
            first_bug_coverage,
            discarded,
            cut_at_step_bound,
            step_bound,
            transport: config.transport,
            limits: limits.to_hits(|kind| match kind {
                LimitKind::Queue => config.max_queue_size.map(|n| n as u64),
                LimitKind::Instructions => Some(DEFAULT_MAX_INSTRUCTIONS_PER_STEP as u64),
                _ => None,
            }),
            specs_without_events: specs_without_events(&code, plan_idx, &runtime_config),
            liveness: plan_has_hot_spec(&code, plan_idx)
                .then(|| LivenessSummary::threshold(liveness_threshold)),
        }
    }
}
