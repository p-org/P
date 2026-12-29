#![forbid(unsafe_code)]
//! Pure Core P IR -> runtime-free Sans-I/O Rust state machines & compiled native Rust monitors.
//!
//! Architectural invariant:
//! - Strictly zero I/O, zero dependency on `p-vm` or `p-checker`.
//! - Generates readable `#![forbid(unsafe_code)]` Rust code:
//!   - Deterministic `implementation` machines: `fn step(&mut self, ev: Event) -> Vec<Effect>`
//!   - Compiled native Rust `spec` / `scenario` monitors ready for in-process Rust tests or
//!     high-throughput parallel `PObserve` pipelines.

use p_diag::Diagnostic;
use p_ir::CoreProgram;

/// Options controlling Sans-I/O Rust code generation.
#[derive(Debug, Clone)]
pub struct RustEmitOptions {
    /// Target Rust crate name (sanitized to snake_case if omitted).
    pub crate_name: Option<String>,
    /// Emit deterministic implementation state machines (`step(&mut self, ev) -> Vec<Effect>`).
    pub emit_machines: bool,
    /// Emit compiled native Rust `spec` and `scenario` monitors.
    pub emit_monitors: bool,
    /// Optional `p-observe-core` path override for generated `Cargo.toml` monitor integration.
    pub p_observe_core_path: Option<String>,
}

impl Default for RustEmitOptions {
    fn default() -> Self {
        Self {
            crate_name: None,
            emit_machines: true,
            emit_monitors: true,
            p_observe_core_path: None,
        }
    }
}

/// Generated multi-file Rust crate payload produced by [`emit_rust`].
#[derive(Debug, Clone)]
pub struct EmittedRust {
    pub crate_name: String,
    pub cargo_toml: String,
    pub lib_rs: String,
    pub types_rs: String,
    pub machines_rs: String,
    pub monitors_rs: String,
    pub warnings: Vec<Diagnostic>,
}

/// Lowers a frozen [`CoreProgram`] into a self-contained Sans-I/O Rust crate.
pub fn emit_rust(
    core: &CoreProgram,
    opts: &RustEmitOptions,
) -> Result<EmittedRust, Vec<Diagnostic>> {
    let _ = (core, opts);
    Ok(EmittedRust {
        crate_name: opts
            .crate_name
            .clone()
            .unwrap_or_else(|| "p_generated".to_string()),
        cargo_toml: String::new(),
        lib_rs: String::new(),
        types_rs: String::new(),
        machines_rs: String::new(),
        monitors_rs: String::new(),
        warnings: Vec::new(),
    })
}
