#![forbid(unsafe_code)]
//! Unified P BugFinding, structural coverage, trace shrinking, explicit PEx/DPOR, and Fest checker.

pub mod bugfinding;
pub mod explicit;
pub mod fest;
pub mod quality;
pub mod report;

pub use crate::bugfinding::{
    BugFindingEngine, CheckConfig, CheckOutcome, FoundBug, ProgressEvent, Strategy,
};
pub use crate::explicit::{
    ExplicitConfig, ExplicitMode, ExplicitOutcome, ExplicitStats, NoReduction, Reduction,
    ScalarsetConfig, ScalarsetSymmetry, StateKeyMode,
};
pub use crate::fest::{
    FeedbackObserver, SCENARIO_COVERAGE_VERSION, ScenarioCoverageReport, ScenarioEntry,
    TimelineRepr,
};
pub use crate::quality::{CoverageAggregator, LintOutcome, ShrinkResult};
pub use crate::report::{
    BugCategory, BugSummary, CHECK_SCHEMA_VERSION, CheckReport, CoverageSummary, ExecutionTrace,
    TraceStep,
};
pub use p_vm::TransportMode;
