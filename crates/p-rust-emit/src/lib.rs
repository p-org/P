#![forbid(unsafe_code)]
//! Pure Core P IR -> runtime-free Sans-I/O Rust state machines & compiled native Rust monitors.
//!
//! Architectural invariant:
//! - Strictly zero I/O, zero dependency on `p-vm` or `p-checker`.
//! - Generates readable `#![forbid(unsafe_code)]` Rust code:
//!   - Deterministic machines: `fn step(&mut self, ev: Event) -> Result<Vec<Effect>, StepFailure>`.
//!     A step returns all its effects at once, in order, and a failed step the ones from before
//!     the failure. `step` of a machine that creates others also takes a function that gives out
//!     their ids.
//!   - Compiled native Rust `spec` / `scenario` monitors ready for in-process Rust tests or
//!     high-throughput parallel `PObserve` pipelines.

mod expr;
mod machines;
mod monitors;
mod stmt;
mod types;
mod writer;

use p_diag::{Diagnostic, codes};
use p_ir::p_sema::MachineKind;
use p_ir::{CoreProgram, IrMachine, looping_entry_states};

use crate::expr::EmitLog;
use crate::machines::emit_machines_rs;
use crate::monitors::emit_monitors_rs;
use crate::types::{RustTypeRegistry, emit_types_rs, sanitize_crate_name};
pub use crate::types::{sanitize_ident, to_upper_ident};
use crate::writer::RustWriter;

/// Options controlling Sans-I/O Rust code generation.
#[derive(Debug, Clone)]
pub struct RustEmitOptions {
    /// Target Rust crate name (sanitized to snake_case if omitted).
    pub crate_name: Option<String>,
    /// Emit deterministic implementation state machines (`step(&mut self, ev) -> Result<Vec<Effect>, StepFailure>`).
    pub emit_machines: bool,
    /// The machines to emit, by name. `None` means all of them.
    pub machines: Option<Vec<String>>,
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
            machines: None,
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
    /// What to look at before using the crate, such as a step that may never return.
    pub warnings: Vec<Diagnostic>,
}

/// Lowers a frozen [`CoreProgram`] into a self-contained Sans-I/O Rust crate.
///
/// Fails if an emitted machine or monitor, or a function that one of them calls, uses something
/// that generated Rust cannot run, such as `choose` or `receive`.
pub fn emit_rust(
    core: &CoreProgram,
    opts: &RustEmitOptions,
) -> Result<EmittedRust, Vec<Diagnostic>> {
    let crate_name = opts
        .crate_name
        .as_deref()
        .map(sanitize_crate_name)
        .unwrap_or_else(|| "p_generated".to_string());

    let machines = if opts.emit_machines {
        Some(select_machines(core, opts.machines.as_deref())?)
    } else {
        None
    };
    let reg = RustTypeRegistry::build(core);
    let mut log = EmitLog::default();

    let machines_rs = emit_machines_rs(core, &reg, machines.as_deref(), &mut log);
    let monitors_rs = emit_monitors_rs(core, &reg, opts.emit_monitors, &mut log);
    let types_rs = emit_types_rs(core, &reg, &mut log);
    if !log.errors.is_empty() {
        let mut errors: Vec<Diagnostic> = Vec::new();
        for e in log.errors {
            if !errors.contains(&e) {
                errors.push(e);
            }
        }
        return Err(errors);
    }

    Ok(EmittedRust {
        cargo_toml: emit_cargo_toml(&crate_name, opts.p_observe_core_path.as_deref()),
        crate_name,
        lib_rs: emit_lib_rs(),
        types_rs,
        machines_rs,
        monitors_rs,
        warnings: loop_warnings(core, machines.as_deref().unwrap_or_default()),
    })
}

/// In a model, entry code that leads back to its own state lets other machines run in between
/// (rule 2.5b of `Docs/p4-rust/SEMANTICS.md`). In generated Rust, one call runs all rounds.
fn loop_warnings(core: &CoreProgram, machines: &[&IrMachine]) -> Vec<Diagnostic> {
    let mut warnings = Vec::new();
    for machine in machines {
        let looping = looping_entry_states(core, machine);
        for state in machine.states.iter().filter(|s| looping.contains(&s.id)) {
            warnings.push(
                Diagnostic::warning(
                    state.span,
                    format!(
                        "the entry code of state '{}' in machine '{}' can lead back to '{}', and one call of `start` or `step` runs all rounds",
                        state.name, machine.name, state.name
                    ),
                )
                .with_code(codes::W_ENTRY_LOOP)
                .with_help("if the loop never ends, the call never returns and none of its effects are released; do one round per event instead"),
            );
        }
    }
    warnings
}

/// The machines called `names`, or all machines.
fn select_machines<'a>(
    core: &'a CoreProgram,
    names: Option<&[String]>,
) -> Result<Vec<&'a IrMachine>, Vec<Diagnostic>> {
    let mut machines: Vec<&IrMachine> = core
        .machines
        .iter()
        .filter(|m| m.kind == MachineKind::Machine)
        .collect();
    let Some(names) = names else {
        return Ok(machines);
    };
    let unknown: Vec<Diagnostic> = names
        .iter()
        .filter(|n| !machines.iter().any(|m| m.name == n.as_str()))
        .map(|n| {
            Diagnostic::bare_error(format!("there is no machine '{n}'"))
                .with_code(codes::R_UNKNOWN_MACHINE)
        })
        .collect();
    if !unknown.is_empty() {
        return Err(unknown);
    }
    machines.retain(|m| names.iter().any(|n| m.name == n.as_str()));
    Ok(machines)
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
    w.writeln("unused_braces,");
    w.writeln("unused_imports,");
    w.writeln("unreachable_code,");
    w.writeln("unreachable_patterns,");
    w.writeln("while_true,");
    w.writeln("non_camel_case_types,");
    w.writeln("non_snake_case,");
    w.writeln("unexpected_cfgs,");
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
    w.writeln("pub use crate::types::{");
    w.indent();
    w.writeln("Effect, Event, MachineId, NewMachine, PAny, PFloat, StepError, StepFailure,");
    w.dedent();
    w.writeln("};");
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
        assert_eq!(sanitize_ident("p_type"), "p_p_type");
        assert_eq!(sanitize_ident("p_p_type"), "p_p_p_type");
        assert_eq!(sanitize_ident("p_id"), "p_id");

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
    }
}
