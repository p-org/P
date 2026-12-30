//! Model quality: blocking `p-lint` integration, structural coverage aggregation,
//! and post-bug counterexample trace shrinking.

pub mod coverage;
pub mod lint;
pub mod shrink;
pub mod trace_convert;

pub use crate::quality::coverage::CoverageAggregator;
pub use crate::quality::lint::{LintOutcome, run_lints};
pub use crate::quality::shrink::{
    DEFAULT_MAX_SHRINK_REPLAYS, LivenessTracker, RunEnd, ShrinkResult, classify_vm_error,
    shrink_bug_trace,
};
pub use crate::quality::trace_convert::{
    find_deadlocked_machine_info, find_hot_monitor_info, format_vm_error, replay_for_bug_report,
};
