#![forbid(unsafe_code)]
//! Multi-threaded OS I/O adapters for parallel Rust `PObserve` (JSONL/OTel files, `--stdin`, TCP).

use p_observe_core::ObserveReport;

/// Placeholder entrypoint to be implemented by Specialist `W3-C`.
pub fn empty_report() -> ObserveReport {
    ObserveReport::ok_empty(Vec::new())
}
