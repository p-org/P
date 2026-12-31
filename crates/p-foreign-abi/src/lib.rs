#![forbid(unsafe_code)]
//! Rust-only Foreign Code SDK and hardened `--allow-foreign` CLI `.rs` runner for P 4.0.

pub mod runner;
pub mod sdk;

pub use p_checker::{
    BugCategory, BugFindingEngine, CheckConfig, CheckOutcome, CheckReport, CheckRunReport,
    ExplicitConfig, ExplicitMode, ExplicitOutcome, StateKeyMode, Verdict,
};
pub use p_checker::{EXIT_INCONCLUSIVE, exit_code_for};
pub use p_vm::value::StringInterner;
pub use p_vm::{ForeignRegistry, ForeignType, PForeignValue, Value, VmError};
pub use serde_json;

pub use crate::runner::{
    ForeignRunRequest, ForeignRunResult, PreparedRunnerCrate, compute_content_hash,
    escape_toml_string, has_register_foreign_fn, prepare_isolated_runner_crate, resolve_cache_dir,
    resolve_cache_dir_with_env, run_with_foreign_rs,
};
pub use crate::sdk::{
    ForeignCheckHarness, ForeignSdkBuilder, PortableForeign, PortableValue, args, canonical,
};

/// Security options for the external `.rs` foreign code CLI runner (default-deny).
#[derive(Debug, Clone, Default)]
pub struct ForeignRunnerOptions {
    /// MUST be explicitly set to `true` (via `--allow-foreign`) before compiling or executing
    /// external `.rs` foreign files.
    pub allow_foreign: bool,
    /// Optional explicit cache directory override (defaults to `$XDG_CACHE_HOME/p4/foreign`).
    pub cache_dir: Option<std::path::PathBuf>,
}

/// Validates that `--allow-foreign` has been explicitly granted before invoking any foreign `.rs`
/// compilation or execution.
pub fn require_allow_foreign(opts: &ForeignRunnerOptions) -> Result<(), String> {
    if opts.allow_foreign {
        Ok(())
    } else {
        Err(
            "refusing to compile or execute external Rust foreign files without explicit `--allow-foreign` flag"
                .to_string(),
        )
    }
}
