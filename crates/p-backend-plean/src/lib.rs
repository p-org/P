#![forbid(unsafe_code)]
//! OS `lake` / `leanchecker` orchestrator for `PLean` deductive verification (Contract 3).

use std::path::PathBuf;

use p_driver::verify::{VerifyAssumptions, VerifyReport};

/// Options controlling `p export --lean` and `p verify`.
#[derive(Debug, Clone)]
pub struct PLeanBackendOptions {
    pub plean_root: PathBuf,
    pub out_dir: PathBuf,
    pub module_name: Option<String>,
    pub auto_verify: bool,
    pub jobs: usize,
    pub tstack_kb: Option<usize>,
    pub json: bool,
}

impl Default for PLeanBackendOptions {
    fn default() -> Self {
        Self {
            plean_root: PathBuf::from("/home/antigravity/p-org/PLean"),
            out_dir: PathBuf::from("PGenerated/PLean"),
            module_name: None,
            auto_verify: false,
            jobs: 2,
            tstack_kb: Some(262_144),
            json: false,
        }
    }
}

/// Placeholder entry point for Wave 2A (`W2A-2` owns full `lake` + `leanchecker` implementation).
pub fn default_assumptions() -> VerifyAssumptions {
    VerifyAssumptions::default()
}

pub fn empty_report(module: impl Into<String>) -> VerifyReport {
    VerifyReport::new(module)
}
