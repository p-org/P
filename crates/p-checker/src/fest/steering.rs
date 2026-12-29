//! Fest `ScenarioSteering` (`--sch-feedbackpct`) novelty- and scenario-progress-guided PCT.
//!
//! Combines MinHash timeline novelty ([`NoveltyCorpus`]) with live scenario monitor progress
//! ([`ScenarioComplianceObserver`]) to steer PCT actor priorities and nondeterministic choices
//! toward novel timelines and rare / unsatisfied scenario states.

use std::sync::Arc;

use p_ir::p_sema::{MachineKind, Temperature};
use p_span::SourceMap;
use p_vm::code::Code;
use p_vm::runtime::{Runtime, RuntimeConfig};
use p_vm::{ForeignRegistry, MachineInstanceId, StepAction, VmStepper};
use rustc_hash::FxHashMap;

use crate::bugfinding::prng::{Xoshiro256StarStar, mix64};
use crate::bugfinding::scheduler::action_actor;
use crate::fest::minhash::NoveltyCorpus;
use crate::fest::scenarios::{ScenarioComplianceObserver, ensure_scenarios_attached};
use crate::fest::timelines::TimelineBuilder;
use crate::fest::{FeedbackObserver, ScenarioCoverageReport, TimelineRepr};
use crate::quality::coverage::CoverageAggregator;
use crate::quality::shrink::{DEFAULT_MAX_SHRINK_REPLAYS, classify_vm_error, shrink_bug_trace};
use crate::quality::trace_convert::{
    find_deadlocked_machine_info, find_hot_monitor_info, format_vm_error, replay_for_bug_report,
};
use crate::report::{
    BugCategory, BugSummary, CHECK_SCHEMA_VERSION, CheckReport, CoverageSummary, ExecutionTrace,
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
    pub seed: u64,
    pub priority_switch_points: usize,
    pub timeline_repr: TimelineRepr,
    pub steering_weight: f64,
    pub max_queue_size: Option<usize>,
}

impl Default for FeedbackPctConfig {
    fn default() -> Self {
        Self {
            schedules: 100,
            max_steps: 10_000,
            seed: 0,
            priority_switch_points: 3,
            timeline_repr: TimelineRepr::default(),
            steering_weight: 2.0,
            max_queue_size: None,
        }
    }
}

impl FeedbackPctConfig {
    fn effective_liveness_threshold(&self) -> usize {
        if self.max_steps >= 100 {
            (self.max_steps / 2).min(1000)
        } else {
            self.max_steps.max(1)
        }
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
    pub first_bug_coverage: CoverageSummary,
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
            schema_version: CHECK_SCHEMA_VERSION,
            ok: self.bugs_found == 0,
            test_case: self.scenario_report.test_case.clone(),
            mode: "feedbackpct".to_string(),
            schedules_explored: self.schedules_explored,
            bugs_found: self.bugs_found,
            lints: Vec::new(),
            bug,
            coverage: self.first_bug_coverage.clone(),
            scenarios: Some(serde_json::to_value(&self.scenario_report)?),
        })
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
        if enabled.len() == 1 {
            return enabled[0];
        }

        // Collect distinct enabled actors in deterministic order.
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

        // Pure exploration schedules, large choose(N) domains, or 35% epsilon-random picks keep
        // choice diversity high without locking onto a single withdrawal/payload value.
        if self.pure_explore
            || self.steering.steering_weight() == 0.0
            || count > 16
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

/// Per-`spec`-monitor liveness tracker (strictly excluding `MachineKind::Scenario` monitors).
///
/// For monitors declaring at least one `Cold` state, entering `Cold` resets the hot-step counter.
/// For hot/warm-only monitors (such as `GuaranteedWithDrawProgress` in `Tutorial/1_ClientServer`),
/// returning to a non-hot (`Warm`) state indicates progress and resets the consecutive-hot streak.
struct SpecLivenessTracker {
    has_cold_state: Vec<bool>,
    hot_streak: Vec<usize>,
}

impl SpecLivenessTracker {
    fn new(code: &Code, rt: &Runtime) -> Self {
        let mut has_cold_state = Vec::new();
        let mut hot_streak = Vec::new();
        for mon in rt.monitors() {
            let mdef = &code.machines[mon.machine_id as usize];
            if mdef.kind == MachineKind::Scenario {
                continue;
            }
            let any_cold = mdef
                .states
                .iter()
                .any(|s| s.temperature == Temperature::Cold);
            let cur_temp = mdef.states[mon.state as usize].temperature;
            has_cold_state.push(any_cold);
            hot_streak.push(usize::from(cur_temp == Temperature::Hot));
        }
        Self {
            has_cold_state,
            hot_streak,
        }
    }

    fn observe(&mut self, rt: &Runtime) -> Option<(MachineInstanceId, usize)> {
        let temps = rt.spec_monitor_temperatures();
        if self.hot_streak.len() < temps.len() {
            self.hot_streak.resize(temps.len(), 0);
            self.has_cold_state.resize(temps.len(), false);
        }
        let mut worst: Option<(MachineInstanceId, usize)> = None;
        for (i, (mon_id, temp)) in temps.into_iter().enumerate() {
            match temp {
                Temperature::Cold => {
                    self.hot_streak[i] = 0;
                }
                Temperature::Hot => {
                    self.hot_streak[i] += 1;
                }
                Temperature::Warm => {
                    if !self.has_cold_state[i] {
                        self.hot_streak[i] = 0;
                    }
                }
            }
            let s = self.hot_streak[i];
            if s > 0 && worst.is_none_or(|(_, cur)| s > cur) {
                worst = Some((mon_id, s));
            }
        }
        worst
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
            ..RuntimeConfig::default()
        };

        let mut corpus = NoveltyCorpus::new();
        let mut scenarios =
            ScenarioComplianceObserver::new(Arc::clone(&code), plan_idx, config.timeline_repr);
        let mut timeline = TimelineBuilder::new(config.timeline_repr);
        let mut steering = ScenarioSteering::new(config.steering_weight);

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
                    if let Some(cat) = classify_vm_error(&err) {
                        bugs_found += 1;
                        if first_bug_message.is_none() {
                            first_bug_message = Some(format_vm_error(&code, None, &err));
                            first_bug_category = Some(cat);
                            first_bug_actions = Some(Vec::new());
                            first_bug_seed = Some(sched_seed);
                        }
                    }
                    let features = timeline.build();
                    let _ = corpus.insert(&features);
                    let _ = scenarios.finish_schedule_with_fingerprint(
                        sched_idx,
                        features.timeline_fingerprint(),
                    );
                    continue;
                }
            };

            scenarios.observe_runtime_initial(&rt);

            let mut liveness = SpecLivenessTracker::new(&code, &rt);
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

            for step in 0..config.max_steps {
                let enabled = rt.enabled_actions();
                if enabled.is_empty() {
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
                            let (m_label, st_name, _) = find_deadlocked_machine_info(&code, &rt);
                            let msg = match (m_label, st_name) {
                                (Some(m), Some(s)) => {
                                    format!(
                                        "Deadlock detected: machine {m} is stuck in state '{s}'"
                                    )
                                }
                                _ => "Deadlock detected: no enabled actions remain".to_string(),
                            };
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
                    StepAction::RunActor(_) => None,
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

                        if let Some((mon_id, streak)) = liveness.observe(&rt)
                            && streak >= liveness_threshold
                        {
                            bugs_found += 1;
                            if first_bug_message.is_none() {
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
                                first_bug_message = Some(msg);
                                first_bug_category = Some(BugCategory::LivenessViolation);
                                first_bug_actions = Some(schedule_actions.clone());
                                first_bug_seed = Some(sched_seed);
                            }
                            break;
                        }
                    }
                    Err(err) => {
                        match classify_vm_error(&err) {
                            None => {
                                schedule_pruned = true;
                            }
                            Some(cat) => {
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
            if steps_taken > estimated_depth {
                estimated_depth = steps_taken.min(config.max_steps);
            }

            // Drop the immutable borrow of `steering` held by `scheduler` before updating rewards.
            drop(scheduler);

            let features = timeline.build();
            let fp = features.timeline_fingerprint();
            let (is_new_timeline, novelty_score) = corpus.insert(&features);
            let sc_feedback = scenarios.finish_schedule_with_fingerprint(sched_idx, fp);

            if !schedule_pruned {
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
                    runtime_config,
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
                (Some(summary), Some(trace), cov_agg.to_summary(&code))
            } else {
                (None, None, CoverageSummary::default())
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
        }
    }
}
