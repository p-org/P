#![forbid(unsafe_code)]
//! Unified P BugFinding, structural coverage, trace shrinking, explicit PEx/DPOR, and Fest checker.

pub mod bugfinding;
pub mod expectation;
pub mod explicit;
pub mod fest;
pub mod limits;
pub mod properties;
pub mod quality;
pub mod report;

pub use crate::bugfinding::{
    BugFindingEngine, CheckConfig, CheckOutcome, FoundBug, ProgressEvent, Strategy,
};
pub use crate::expectation::{OtherBug, OtherBugs};
pub use crate::explicit::{
    ExplicitConfig, ExplicitMode, ExplicitOutcome, ExplicitStats, NoReduction, Reduction,
    ScalarsetConfig, ScalarsetSymmetry, StateKeyMode,
};
pub use crate::fest::{
    FeedbackObserver, SCENARIO_COVERAGE_VERSION, ScenarioCoverageReport, ScenarioEntry,
    TimelineRepr,
};
pub use crate::limits::{LimitHit, LimitKind, LimitLog};
pub use crate::properties::{NamedValue, PropertyReport, PropertyStatus, ViolatedProperty};
pub use crate::quality::{CoverageAggregator, LintOutcome, ShrinkResult};
pub use crate::report::{
    BugCategory, BugSummary, CHECK_SCHEMA_VERSION, CheckReport, CheckRunReport, CoverageSummary,
    EXIT_INCONCLUSIVE, ExecutionTrace, ExpectedViolation, Exploration, HotSpec, InfiniteRunCheck,
    LivenessSummary, NotEvaluated, ReductionWithoutEffect, TraceStep, Verdict, exit_code_for,
};
pub use p_vm::BufferKind;
