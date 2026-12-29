//! Pure cross-test-case `p merge-scenario-coverage` aggregator.
//!
//! Deduplicates per `testCase` by keeping the **latest** report for each test case (so re-runs
//! never double-count) and aggregates per-scenario satisfaction, schedule counts, distinct
//! timeline counts, best partial state progress, and covering test cases.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use crate::fest::{SCENARIO_COVERAGE_VERSION, ScenarioCoverageReport};

/// Aggregated coverage entry for a single `scenario` monitor across test cases.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MergedScenarioEntry {
    pub name: String,
    pub satisfied: bool,
    pub satisfying_schedules: usize,
    pub distinct_satisfying_timelines: usize,
    pub max_states_visited: usize,
    pub monitor_states: usize,
    pub covered_by_tests: Vec<String>,
}

/// Unified cross-test-case scenario coverage report produced by [`merge_scenario_reports`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MergedScenarioCoverageReport {
    pub version: u32,
    pub test_cases: Vec<String>,
    pub satisfied_count: usize,
    pub total_count: usize,
    pub scenarios: Vec<MergedScenarioEntry>,
}

/// Merges per-test-case [`ScenarioCoverageReport`]s into a single unified report.
///
/// If the same `testCase` appears multiple times in `reports`, only the **latest** occurrence
/// (last in slice order) is retained so re-runs never double-count.
pub fn merge_scenario_reports(reports: &[ScenarioCoverageReport]) -> MergedScenarioCoverageReport {
    // Keep only the latest report per testCase, sorted deterministically by testCase name.
    let mut latest_by_test: BTreeMap<&str, &ScenarioCoverageReport> = BTreeMap::new();
    for report in reports {
        latest_by_test.insert(report.test_case.as_str(), report);
    }

    let test_cases: Vec<String> = latest_by_test.keys().map(|s| (*s).to_string()).collect();

    let mut merged: BTreeMap<String, MergedScenarioEntry> = BTreeMap::new();
    for (test_case, report) in &latest_by_test {
        for entry in &report.scenarios {
            let agg = merged
                .entry(entry.name.clone())
                .or_insert_with(|| MergedScenarioEntry {
                    name: entry.name.clone(),
                    satisfied: false,
                    satisfying_schedules: 0,
                    distinct_satisfying_timelines: 0,
                    max_states_visited: 0,
                    monitor_states: entry.monitor_states,
                    covered_by_tests: Vec::new(),
                });

            agg.satisfied |= entry.satisfied;
            agg.satisfying_schedules += entry.satisfying_schedules;
            agg.distinct_satisfying_timelines += entry.distinct_satisfying_timelines;
            agg.max_states_visited = agg.max_states_visited.max(entry.max_states_visited);
            agg.monitor_states = agg.monitor_states.max(entry.monitor_states);

            if entry.satisfied {
                agg.covered_by_tests.push((*test_case).to_string());
            }
        }
    }

    let scenarios: Vec<MergedScenarioEntry> = merged.into_values().collect();
    let total_count = scenarios.len();
    let satisfied_count = scenarios.iter().filter(|s| s.satisfied).count();

    MergedScenarioCoverageReport {
        version: SCENARIO_COVERAGE_VERSION,
        test_cases,
        satisfied_count,
        total_count,
        scenarios,
    }
}

/// Renders a [`MergedScenarioCoverageReport`] as a concise human-readable text table.
pub fn render_merged_text(report: &MergedScenarioCoverageReport) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "Scenario Coverage Summary: {}/{} satisfied across {} test case(s)",
        report.satisfied_count,
        report.total_count,
        report.test_cases.len()
    );
    if !report.test_cases.is_empty() {
        let _ = writeln!(out, "Test Cases: {}", report.test_cases.join(", "));
    }
    for s in &report.scenarios {
        if s.satisfied {
            let _ = writeln!(
                out,
                "  [COVERED]   {} | schedules={} timelines={} states={}/{} | covered_by=[{}]",
                s.name,
                s.satisfying_schedules,
                s.distinct_satisfying_timelines,
                s.max_states_visited,
                s.monitor_states,
                s.covered_by_tests.join(", "),
            );
        } else {
            let _ = writeln!(
                out,
                "  [UNCOVERED] {} | best partial progress: {}/{} states",
                s.name, s.max_states_visited, s.monitor_states,
            );
        }
    }
    out
}

/// Renders a [`MergedScenarioCoverageReport`] as pretty-printed camelCase JSON (version 1).
pub fn render_merged_json(report: &MergedScenarioCoverageReport) -> String {
    serde_json::to_string_pretty(report)
        .expect("MergedScenarioCoverageReport serialization is infallible")
}
