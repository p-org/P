//! Structural coverage aggregation across sampled BugFinding schedules.

use p_vm::code::Code;
use p_vm::replay::{CoverageSnapshot, CoverageTracker};

use crate::report::CoverageSummary;

/// Accumulates structural coverage across schedules and summarizes into Contract 2 `CoverageSummary`.
#[derive(Clone, Debug, Default)]
pub struct CoverageAggregator {
    snapshot: CoverageSnapshot,
}

impl CoverageAggregator {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn merge_snapshot(&mut self, other: &CoverageSnapshot) {
        self.snapshot.merge(other);
    }

    pub fn merge_tracker(&mut self, tracker: &CoverageTracker) {
        self.snapshot.merge(&tracker.snapshot());
    }

    pub fn snapshot(&self) -> &CoverageSnapshot {
        &self.snapshot
    }

    pub fn into_snapshot(self) -> CoverageSnapshot {
        self.snapshot
    }

    /// Computes a deterministic [`CoverageSummary`] against `code`.
    pub fn to_summary(&self, code: &Code) -> CoverageSummary {
        CoverageSummary {
            statements_pct: round_pct(self.snapshot.statements_pct(code)),
            branches_pct: round_pct(self.snapshot.branches_pct(code)),
            uncovered_handlers: self.snapshot.uncovered_handlers(code),
            uncovered_states: self.snapshot.uncovered_states(code),
            schedules_sampled: None,
        }
    }
}

#[inline]
fn round_pct(pct: f64) -> f64 {
    (pct.clamp(0.0, 100.0) * 100.0).round() / 100.0
}
