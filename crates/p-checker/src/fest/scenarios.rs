//! Fest `ScenarioComplianceObserver` tracking satisfied `scenario` monitors, distinct
//! satisfying timelines, and best partial state progress (`maxStatesVisited / monitorStates`).

use std::collections::BTreeSet;
use std::sync::Arc;

use p_ir::p_sema::{MachineKind, Temperature};
use p_vm::TransitionMeta;
use p_vm::code::{Code, CodePlanMonitor};
use p_vm::runtime::Runtime;
use p_vm::value::Value;
use rustc_hash::FxHashSet;

use crate::fest::timelines::TimelineBuilder;
use crate::fest::{FeedbackObserver, ScenarioCoverageReport, ScenarioEntry, TimelineRepr};

/// Ensures every `MachineKind::Scenario` monitor declared in `code` is auto-attached to
/// `code.plans[plan_idx].monitor_map`, matching P's scenario rule (no explicit `assert` needed).
///
/// Returns the original `Arc<Code>` without cloning if all scenarios are already attached.
pub fn ensure_scenarios_attached(code: Arc<Code>, plan_idx: usize) -> Arc<Code> {
    let Some(plan) = code.plans.get(plan_idx) else {
        return code;
    };

    let attached = |mid: u32| plan.monitors.iter().any(|m| m.machine_id == mid);
    let missing: Vec<u32> = code
        .machines
        .iter()
        .filter(|m| m.kind == MachineKind::Scenario && !attached(m.id))
        .map(|m| m.id)
        .collect();

    if missing.is_empty() {
        return code;
    }

    let mut all_ifaces: BTreeSet<u32> = plan.interface_def.keys().copied().collect();
    for &mid in plan.interface_def.values() {
        if let Some(m) = code.machines.get(mid as usize)
            && let Some(iid) = m.implicit_interface
        {
            all_ifaces.insert(iid);
        }
    }
    for &iid in plan.link_map.keys() {
        all_ifaces.insert(iid);
    }
    let iface_list: Vec<u32> = all_ifaces.into_iter().collect();

    let mut cloned = (*code).clone();
    let target_plan = &mut cloned.plans[plan_idx];
    for scenario_mid in missing {
        target_plan.monitors.push(CodePlanMonitor {
            machine_id: scenario_mid,
            args: None,
            interfaces: iface_list.clone(),
            within: None,
        });
    }
    target_plan.monitors.sort_by_key(|m| m.machine_id);
    Arc::new(cloned)
}

/// Immediate per-step scenario progress signal returned by [`ScenarioComplianceObserver::observe_step`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ScenarioStepProgress {
    /// Scenarios that became satisfied for the first time in the current schedule on this step.
    pub newly_satisfied_in_schedule: usize,
    /// Scenarios that became satisfied for the very first time globally on this step.
    pub newly_satisfied_ever: usize,
    /// Distinct scenario states visited for the very first time across all schedules.
    pub new_global_states: usize,
    /// Distinct states newly visited on scenarios that are not yet satisfied globally.
    pub unsatisfied_progress_states: usize,
}

/// End-of-schedule scenario feedback summary used by [`crate::fest::steering::ScenarioSteering`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ScheduleScenarioFeedback {
    pub timeline_fingerprint: u64,
    pub satisfied_in_schedule: usize,
    pub newly_satisfied_ever: usize,
    pub new_global_states: usize,
    pub unsatisfied_progress_states: usize,
}

#[derive(Debug, Clone)]
struct ScenarioTrack {
    machine_id: u32,
    name: String,
    start_state: u32,
    monitor_states: usize,
    cold_states: Vec<bool>,
    observes: BTreeSet<u32>,
    // Cross-schedule aggregates:
    satisfying_schedules: usize,
    distinct_timelines: FxHashSet<u64>,
    max_states_visited: usize,
    globally_visited_states: FxHashSet<u32>,
    // Per-schedule transient state:
    cur_state: u32,
    cur_fields: Vec<Value>,
    observed_any: bool,
    cur_visited_states: FxHashSet<u32>,
    cur_satisfied: bool,
    cur_handler_hits: usize,
    schedule_newly_satisfied_ever: bool,
    schedule_new_global_states: usize,
    schedule_unsatisfied_progress: usize,
    schedule_added_global_states: Vec<u32>,
}

impl ScenarioTrack {
    fn reset_for_schedule(&mut self) {
        self.cur_state = self.start_state;
        self.cur_fields.clear();
        self.observed_any = false;
        self.cur_visited_states.clear();
        self.cur_visited_states.insert(self.start_state);
        self.cur_satisfied = false;
        self.cur_handler_hits = 0;
        self.schedule_newly_satisfied_ever = false;
        self.schedule_new_global_states = 0;
        self.schedule_unsatisfied_progress = 0;
        self.schedule_added_global_states.clear();
    }

    fn abort_schedule(&mut self) {
        for sid in self.schedule_added_global_states.drain(..) {
            self.globally_visited_states.remove(&sid);
        }
        self.reset_for_schedule();
    }

    #[inline]
    fn is_cold(&self, state_id: u32) -> bool {
        self.cold_states
            .get(state_id as usize)
            .copied()
            .unwrap_or(false)
    }

    #[inline]
    fn was_ever_satisfied(&self) -> bool {
        self.satisfying_schedules > 0
    }

    fn record_visited_state(
        &mut self,
        state_id: u32,
        was_unsatisfied_globally: bool,
        progress: &mut ScenarioStepProgress,
    ) {
        let entered_new_in_sched = self.cur_visited_states.insert(state_id);
        if self.globally_visited_states.insert(state_id) {
            self.schedule_added_global_states.push(state_id);
            progress.new_global_states += 1;
            self.schedule_new_global_states += 1;
            if was_unsatisfied_globally {
                progress.unsatisfied_progress_states += 1;
                self.schedule_unsatisfied_progress += 1;
            }
        } else if entered_new_in_sched && was_unsatisfied_globally {
            progress.unsatisfied_progress_states += 1;
            self.schedule_unsatisfied_progress += 1;
        }

        if self.observed_any && self.is_cold(state_id) && !self.cur_satisfied {
            self.cur_satisfied = true;
            progress.newly_satisfied_in_schedule += 1;
            if was_unsatisfied_globally && !self.schedule_newly_satisfied_ever {
                self.schedule_newly_satisfied_ever = true;
                progress.newly_satisfied_ever += 1;
            }
        }
    }
}

/// Tracks compliance, distinct satisfying timelines, and best partial progress for every
/// `MachineKind::Scenario` monitor in a compiled P program.
///
/// Enforces the Fest observed-behavior rule (`eval/fest-scenario-coverage/README.md:29-32`):
/// a scenario is satisfied in a schedule iff it is in (or enters) a `Temperature::Cold`
/// accepting state **after observing at least one event** (`observed_any == true`). A
/// `start cold state` before any event is never trivially marked satisfied.
#[derive(Debug, Clone)]
pub struct ScenarioComplianceObserver {
    _code: Arc<Code>,
    test_case: String,
    tracks: Vec<ScenarioTrack>,
    timeline: TimelineBuilder,
    schedule_active: bool,
}

impl ScenarioComplianceObserver {
    /// Creates a new observer discovering all `MachineKind::Scenario` monitors in `code`
    /// for test plan `plan_idx`.
    pub fn new(code: Arc<Code>, plan_idx: usize, timeline_repr: TimelineRepr) -> Self {
        let test_case = code
            .plans
            .get(plan_idx)
            .map(|p| p.name.to_string())
            .unwrap_or_else(|| format!("plan_{plan_idx}"));

        let mut tracks: Vec<ScenarioTrack> = code
            .machines
            .iter()
            .filter(|m| m.kind == MachineKind::Scenario)
            .map(|m| {
                let cold_states: Vec<bool> = m
                    .states
                    .iter()
                    .map(|s| s.temperature == Temperature::Cold)
                    .collect();
                let mut globally_visited = FxHashSet::default();
                globally_visited.insert(m.start_state);
                ScenarioTrack {
                    machine_id: m.id,
                    name: m.name.to_string(),
                    start_state: m.start_state,
                    monitor_states: m.states.len(),
                    cold_states,
                    observes: m.observes.clone(),
                    satisfying_schedules: 0,
                    distinct_timelines: FxHashSet::default(),
                    max_states_visited: 0,
                    globally_visited_states: globally_visited,
                    cur_state: m.start_state,
                    cur_fields: Vec::new(),
                    observed_any: false,
                    cur_visited_states: FxHashSet::default(),
                    cur_satisfied: false,
                    cur_handler_hits: 0,
                    schedule_newly_satisfied_ever: false,
                    schedule_new_global_states: 0,
                    schedule_unsatisfied_progress: 0,
                    schedule_added_global_states: Vec::new(),
                }
            })
            .collect();

        // Deterministic lexicographic ordering by scenario name.
        tracks.sort_by(|a, b| a.name.cmp(&b.name));

        Self {
            _code: code,
            test_case,
            tracks,
            timeline: TimelineBuilder::new(timeline_repr),
            schedule_active: false,
        }
    }

    /// Name of the test case being observed.
    #[inline]
    pub fn test_case(&self) -> &str {
        &self.test_case
    }

    /// Number of discovered `scenario` monitors.
    #[inline]
    pub fn scenario_count(&self) -> usize {
        self.tracks.len()
    }

    /// Returns `true` if at least one scenario has not yet been satisfied in any schedule.
    pub fn has_unsatisfied_scenarios(&self) -> bool {
        self.tracks.iter().any(|t| !t.was_ever_satisfied())
    }

    /// Snapshots initial scenario monitor states immediately after [`Runtime`] creation
    /// (before any step executes). Does NOT mark `observed_any` or `cur_satisfied`, preserving
    /// the rule that a `start cold state` without observed events is not trivially satisfied.
    pub fn observe_runtime_initial(&mut self, rt: &Runtime) {
        if !self.schedule_active {
            self.on_schedule_start(0);
        }
        for track in &mut self.tracks {
            if let Some(mon) = rt
                .monitors()
                .iter()
                .find(|m| m.machine_id == track.machine_id)
            {
                track.cur_state = mon.state;
                track.cur_fields = mon.fields.clone();
                track.cur_visited_states.insert(mon.state);
                if track.globally_visited_states.insert(mon.state) {
                    track.schedule_added_global_states.push(mon.state);
                }
                if let Some(cov) = rt.coverage() {
                    track.cur_handler_hits = cov
                        .handlers
                        .iter()
                        .filter(|&&(mid, _, _)| mid == track.machine_id)
                        .count();
                }
            }
        }
    }

    /// Observes a single executed VM step against live [`Runtime`] monitor state.
    ///
    /// Consumes `meta.monitor_transitions` directly for transitions that occurred during THIS
    /// step (never replaying historical `cov.states` from startup or earlier steps, which would
    /// falsely mark a `start cold` scenario satisfied when leaving its start state into `Hot`).
    pub fn observe_step(
        &mut self,
        step: usize,
        meta: &TransitionMeta,
        rt: &Runtime,
    ) -> ScenarioStepProgress {
        self.timeline.on_step(step, meta);

        let sender_iface = rt
            .machines()
            .iter()
            .find(|m| m.id == meta.actor)
            .and_then(|m| m.interface_id);

        let mut progress = ScenarioStepProgress::default();

        for track in &mut self.tracks {
            let Some(mon) = rt
                .monitors()
                .iter()
                .find(|m| m.machine_id == track.machine_id)
            else {
                continue;
            };

            let prev_state = track.cur_state;
            let state_changed = mon.state != prev_state;
            let fields_changed = !track.cur_fields.is_empty() && mon.fields != track.cur_fields;
            let sender_monitored =
                sender_iface.is_none_or(|iid| mon.monitored_interfaces.contains(&iid));
            let sent_observed_event = sender_monitored
                && meta
                    .sends
                    .iter()
                    .any(|send| track.observes.contains(&send.event_id));
            let transitioned_this_step = meta
                .monitor_transitions
                .iter()
                .any(|&(mid, _)| mid == mon.id);

            let cov_handler_hits = rt.coverage().map(|cov| {
                cov.handlers
                    .iter()
                    .filter(|&&(mid, _, _)| mid == track.machine_id)
                    .count()
            });
            let cov_saw_handler =
                cov_handler_hits.is_some_and(|hits| hits > track.cur_handler_hits);
            if let Some(hits) = cov_handler_hits {
                track.cur_handler_hits = hits;
            }

            let saw_event = transitioned_this_step
                || state_changed
                || fields_changed
                || sent_observed_event
                || cov_saw_handler;

            if saw_event {
                track.observed_any = true;
            }

            let was_unsatisfied_globally = !track.was_ever_satisfied();

            // Record every state entered by this scenario monitor during the current step in
            // exact execution order directly from `meta.monitor_transitions`.
            for &(mid, sid) in &meta.monitor_transitions {
                if mid == mon.id {
                    track.record_visited_state(sid, was_unsatisfied_globally, &mut progress);
                }
            }

            if state_changed {
                track.cur_state = mon.state;
            }
            if fields_changed || track.cur_fields.is_empty() {
                track.cur_fields = mon.fields.clone();
            }

            track.record_visited_state(mon.state, was_unsatisfied_globally, &mut progress);
        }

        progress
    }

    /// Discards the current schedule without recording scenario satisfaction, timelines, or
    /// partial state progress (used when a schedule is pruned by `assume false`).
    pub fn abort_schedule(&mut self) {
        self.timeline.reset();
        for track in &mut self.tracks {
            track.abort_schedule();
        }
        self.schedule_active = false;
    }

    /// Finalizes the current schedule using an externally computed `timeline_fingerprint`.
    pub fn finish_schedule_with_fingerprint(
        &mut self,
        _schedule_idx: usize,
        timeline_fingerprint: u64,
    ) -> ScheduleScenarioFeedback {
        let mut feedback = ScheduleScenarioFeedback {
            timeline_fingerprint,
            ..ScheduleScenarioFeedback::default()
        };

        for track in &mut self.tracks {
            track.max_states_visited = track.max_states_visited.max(track.cur_visited_states.len());
            if track.cur_satisfied {
                track.satisfying_schedules += 1;
                track.distinct_timelines.insert(timeline_fingerprint);
                feedback.satisfied_in_schedule += 1;
            }
            if track.schedule_newly_satisfied_ever {
                feedback.newly_satisfied_ever += 1;
            }
            feedback.new_global_states += track.schedule_new_global_states;
            feedback.unsatisfied_progress_states += track.schedule_unsatisfied_progress;
        }

        self.schedule_active = false;
        feedback
    }

    /// Finalizes the current schedule using this observer's internal [`TimelineBuilder`].
    pub fn finish_schedule(&mut self, schedule_idx: usize) -> ScheduleScenarioFeedback {
        let fp = self.timeline.build().timeline_fingerprint();
        self.finish_schedule_with_fingerprint(schedule_idx, fp)
    }

    /// Builds the canonical version-1 [`ScenarioCoverageReport`] in deterministic sorted order.
    pub fn report(&self) -> ScenarioCoverageReport {
        let entries: Vec<ScenarioEntry> = self
            .tracks
            .iter()
            .map(|t| ScenarioEntry {
                name: t.name.clone(),
                satisfied: t.satisfying_schedules > 0,
                satisfying_schedules: t.satisfying_schedules,
                distinct_satisfying_timelines: t.distinct_timelines.len(),
                max_states_visited: t.max_states_visited,
                monitor_states: t.monitor_states,
            })
            .collect();
        ScenarioCoverageReport::new(self.test_case.clone(), entries)
    }

    /// Serializes the current [`ScenarioCoverageReport`] to canonical camelCase v1 JSON.
    pub fn report_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(&self.report())
    }
}

impl FeedbackObserver for ScenarioComplianceObserver {
    fn on_schedule_start(&mut self, _schedule_idx: usize) {
        self.timeline.reset();
        for track in &mut self.tracks {
            track.reset_for_schedule();
        }
        self.schedule_active = true;
    }

    fn on_step(&mut self, step: usize, meta: &TransitionMeta) {
        self.timeline.on_step(step, meta);
    }

    fn on_schedule_end(&mut self, schedule_idx: usize) {
        let _ = self.finish_schedule(schedule_idx);
    }
}
