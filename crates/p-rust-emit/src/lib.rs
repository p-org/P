#![forbid(unsafe_code)]
//! Pure Core P IR -> runtime-free Sans-I/O Rust state machines & compiled native Rust monitors.
//!
//! Architectural invariant:
//! - Strictly zero I/O, zero dependency on `p-vm` or `p-checker`.
//! - Generates readable `#![forbid(unsafe_code)]` Rust code:
//!   - Deterministic `implementation` machines: `fn step(&mut self, ev: Event) -> Result<Vec<Effect>, StepError>`
//!   - Compiled native Rust `spec` / `scenario` monitors ready for in-process Rust tests or
//!     high-throughput parallel `PObserve` pipelines.

mod expr;
mod machines;
mod monitors;
mod stmt;
mod types;
mod writer;

use p_diag::Diagnostic;
use p_ir::CoreProgram;

use crate::machines::emit_machines_rs;
use crate::monitors::emit_monitors_rs;
use crate::types::{RustTypeRegistry, emit_types_rs, sanitize_crate_name};
use crate::writer::RustWriter;

/// Options controlling Sans-I/O Rust code generation.
#[derive(Debug, Clone)]
pub struct RustEmitOptions {
    /// Target Rust crate name (sanitized to snake_case if omitted).
    pub crate_name: Option<String>,
    /// Emit deterministic implementation state machines (`step(&mut self, ev) -> Result<Vec<Effect>, StepError>`).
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
    let crate_name = opts
        .crate_name
        .as_deref()
        .map(sanitize_crate_name)
        .unwrap_or_else(|| "p_generated".to_string());

    let reg = RustTypeRegistry::build(core);
    let mut warnings = Vec::new();

    let types_rs = emit_types_rs(core, &reg, &mut warnings);
    let machines_rs = emit_machines_rs(core, &reg, opts.emit_machines, &mut warnings);
    let monitors_rs = emit_monitors_rs(core, &reg, opts.emit_monitors, &mut warnings);
    let lib_rs = emit_lib_rs();
    let cargo_toml = emit_cargo_toml(&crate_name, opts.p_observe_core_path.as_deref());

    Ok(EmittedRust {
        crate_name,
        cargo_toml,
        lib_rs,
        types_rs,
        machines_rs,
        monitors_rs,
        warnings,
    })
}

fn emit_lib_rs() -> String {
    let mut w = RustWriter::new();
    w.writeln("#![forbid(unsafe_code)]");
    w.writeln("#![allow(");
    w.indent();
    w.writeln("unused_variables,");
    w.writeln("unused_mut,");
    w.writeln("unused_assignments,");
    w.writeln("dead_code,");
    w.writeln("unused_parens,");
    w.writeln("unused_imports,");
    w.writeln("unreachable_code,");
    w.writeln("unreachable_patterns,");
    w.writeln("non_camel_case_types,");
    w.writeln("non_snake_case,");
    w.writeln("clippy::all");
    w.dedent();
    w.writeln(")]");
    w.writeln(
        "//! Auto-generated runtime-free Sans-I/O Rust crate emitted by P 4.0 (`p-rust-emit`).",
    );
    w.blank();
    w.writeln("pub mod types;");
    w.writeln("pub mod machines;");
    w.writeln("pub mod monitors;");
    w.blank();
    w.writeln("pub use crate::types::{Effect, Event, MachineId, PAny, PFloat, StepError};");
    w.finish()
}

fn emit_cargo_toml(crate_name: &str, p_observe_core_path: Option<&str>) -> String {
    let mut w = RustWriter::new();
    w.writeln("[package]");
    w.writeln(&format!("name = {crate_name:?}"));
    w.writeln("version = \"0.1.0\"");
    w.writeln("edition = \"2024\"");
    if let Some(path) = p_observe_core_path {
        w.blank();
        w.writeln("[features]");
        w.writeln("default = []");
        w.writeln("p-observe = [\"dep:p-observe-core\", \"dep:serde\", \"dep:serde_json\"]");
        w.blank();
        w.writeln("[dependencies]");
        w.writeln(&format!(
            "p-observe-core = {{ path = {path:?}, optional = true }}"
        ));
        w.writeln("serde = { version = \"1\", features = [\"derive\"], optional = true }");
        w.writeln("serde_json = { version = \"1\", optional = true }");
    }
    w.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{sanitize_crate_name, sanitize_ident, to_upper_ident};

    #[test]
    fn sanitizes_rust_keywords_and_crate_names() {
        assert_eq!(sanitize_ident("type"), "p_type");
        assert_eq!(sanitize_ident("match"), "p_match");
        assert_eq!(sanitize_ident("ref"), "p_ref");
        assert_eq!(sanitize_ident("self"), "p_self");
        assert_eq!(sanitize_ident("gen"), "p_gen");
        assert_eq!(sanitize_ident("123abc"), "p_123abc");
        assert_eq!(sanitize_ident("accountId"), "accountId");
        assert_eq!(sanitize_ident("__p_tmp_l"), "p___p_tmp_l");

        assert_eq!(to_upper_ident("eGrant"), "EGrant");
        assert_eq!(to_upper_ident("eWithDrawReq"), "EWithDrawReq");
        assert_eq!(to_upper_ident("Self"), "PSelf");

        assert_eq!(sanitize_crate_name("1_ClientServer"), "p_1_clientserver");
        assert_eq!(sanitize_crate_name("TwoPhase-Commit"), "twophase_commit");
        assert_eq!(sanitize_crate_name("match"), "p_match");
        assert_eq!(sanitize_crate_name(""), "p_generated");
    }

    #[test]
    fn emits_empty_core_program_cleanly() {
        let core = CoreProgram::default();
        let emitted = emit_rust(&core, &RustEmitOptions::default()).unwrap();
        assert_eq!(emitted.crate_name, "p_generated");
        assert!(emitted.lib_rs.starts_with("#![forbid(unsafe_code)]"));
        assert!(emitted.cargo_toml.contains("edition = \"2024\""));
        assert!(emitted.types_rs.contains("pub struct MachineId(pub u64);"));
        assert!(emitted.types_rs.contains("pub struct PFloat(pub f64);"));
        assert!(emitted.types_rs.contains("pub enum Event"));
        assert!(emitted.types_rs.contains("pub enum Effect"));
        assert!(emitted.types_rs.contains("pub enum StepError"));
        assert!(emitted.warnings.is_empty());
    }
}
