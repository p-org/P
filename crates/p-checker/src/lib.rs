#![forbid(unsafe_code)]
//! Unified P BugFinding, structural coverage, trace shrinking, explicit PEx/DPOR, and Fest checker.

pub mod bugfinding;
pub mod quality;
pub mod report;

pub use crate::bugfinding::{
    BugFindingEngine, CheckConfig, CheckOutcome, FoundBug, ProgressEvent, Strategy,
};
pub use crate::quality::{CoverageAggregator, LintOutcome, ShrinkResult};
pub use crate::report::{
    BugCategory, BugSummary, CHECK_SCHEMA_VERSION, CheckReport, CoverageSummary, ExecutionTrace,
    TraceStep,
};
