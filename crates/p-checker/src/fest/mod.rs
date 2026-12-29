//! Fest feedback-guided exploration & scenario-coverage subsystem (`eval/fest-scenario-coverage/`).

pub mod merge;
pub mod minhash;
pub mod scenarios;
pub mod steering;
pub mod timelines;

use p_vm::TransitionMeta;
use serde::{Deserialize, Serialize};

pub const SCENARIO_COVERAGE_VERSION: u32 = 1;

/// All 4 Fest timeline representations from `eval/fest-scenario-coverage/Timeline-representation.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimelineRepr {
    /// Unordered set of adjacent event pairs `(e_i, e_{i+1})`.
    Pairwise,
    /// Overlapping k-grams of event/state transitions (default `k = 3`).
    KGram { k: usize },
    /// Per-actor causal happens-before edges (send -> receive + local control order).
    Causal,
    /// Combined Pairwise + Causal feature bag.
    #[default]
    Hybrid,
}

/// Per-scenario coverage entry matching `eval/fest-scenario-coverage/README.md:69-83` (camelCase v1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScenarioEntry {
    pub name: String,
    pub satisfied: bool,
    pub satisfying_schedules: usize,
    pub distinct_satisfying_timelines: usize,
    pub max_states_visited: usize,
    pub monitor_states: usize,
}

/// Per-test-case `*_scenario_coverage.json` artifact (version 1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScenarioCoverageReport {
    pub version: u32,
    pub test_case: String,
    pub scenarios: Vec<ScenarioEntry>,
}

impl ScenarioCoverageReport {
    pub fn new(test_case: impl Into<String>, scenarios: Vec<ScenarioEntry>) -> Self {
        Self {
            version: SCENARIO_COVERAGE_VERSION,
            test_case: test_case.into(),
            scenarios,
        }
    }
}

/// Pure observer hook called during schedule execution for Fest novelty & scenario tracking.
pub trait FeedbackObserver {
    fn on_schedule_start(&mut self, schedule_idx: usize);
    fn on_step(&mut self, step: usize, meta: &TransitionMeta);
    fn on_schedule_end(&mut self, schedule_idx: usize);
}
