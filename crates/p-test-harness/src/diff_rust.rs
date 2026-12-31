//! Oracle A: `p-vm` <-> `p-rust-emit` lockstep differential oracle.
//!
//! Compiles P programs via `p_rust_emit::emit_rust` + live `rustc --edition 2024 -D warnings`
//! and asserts 100% step-by-step behavioral equality (state transitions, scalar field values,
//! emitted effects, halted status, and runtime errors) between `p-vm` and the compiled native
//! Rust state machines and monitors.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use p_ir::p_sema::hir::{EVENT_HALT, EVENT_NULL};
use p_ir::p_sema::ty::PType;
use p_ir::p_sema::{MachineKind, Temperature};
use p_ir::{CoreProgram, LowerOptions};
use p_observe_core::{EventRecord, VmMonitorFactory};
use p_rust_emit::{EmittedRust, RustEmitOptions, emit_rust};
use p_span::SourceMap;
use p_vm::code::Code;
use p_vm::compile::compile_program;
use p_vm::replay::{TraceEventKind, TraceRecorder};
use p_vm::runtime::{Runtime, RuntimeConfig};
use p_vm::{ForeignRegistry, MachineInstanceId, StepAction, VmError, VmStepper};

static TMP_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

/// RAII temporary directory cleaned up automatically on drop.
pub struct TempDirGuard {
    pub path: PathBuf,
}

impl TempDirGuard {
    pub fn new(tag: &str) -> Result<Self, String> {
        let seq = TMP_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let safe_tag: String = tag
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        let dir = std::env::temp_dir().join(format!("p4_harness_{safe_tag}_{pid}_{seq}"));
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("failed to create temp dir '{}': {e}", dir.display()))?;
        Ok(Self { path: dir })
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// Typed payload value fed in lockstep to both `p-vm` and compiled `p-rust-emit` code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LockstepVal {
    /// No payload, or `null` inside another value.
    Unit,
    Bool(bool),
    Int(i64),
    /// A float, as the bits of its `f64`.
    Float(u64),
    String(String),
    Enum {
        enum_name: String,
        variant: String,
    },
    /// An event used as a value.
    Event(String),
    /// The machine under test itself.
    MachineSelf,
    /// A machine other than the one under test (`MachineId` synced between `p-vm` and Rust).
    MachineSink,
    /// One of several further machines, told apart by number.
    MachinePeer(usize),
    Seq(Vec<LockstepVal>),
    Set(Vec<LockstepVal>),
    Map(Vec<(LockstepVal, LockstepVal)>),
    Tuple(Vec<LockstepVal>),
    /// Named tuple payload (`(field1 = v1, field2 = v2)`).
    NamedTuple(Vec<(String, LockstepVal)>),
}

/// The ids that the machine values of a case stand for.
#[derive(Debug, Clone, Default)]
struct LockstepMachines {
    target: u64,
    sink: u64,
    peers: Vec<u64>,
}

/// P statements that build a value. P has no literals for collections.
#[derive(Default)]
struct PValueBuilder {
    decls: String,
    stmts: String,
    next: usize,
}

impl PValueBuilder {
    fn fresh(&mut self, ty: &str) -> String {
        let name = format!("__v{}", self.next);
        self.next += 1;
        let _ = writeln!(self.decls, "        var {name}: {ty};");
        name
    }

    /// Returns a P expression for `val`, after adding the statements that it needs.
    fn build(
        &mut self,
        core: &CoreProgram,
        val: &LockstepVal,
        ty: &PType,
    ) -> Result<String, String> {
        Ok(match val {
            LockstepVal::Unit => "null".to_string(),
            LockstepVal::Bool(b) => b.to_string(),
            LockstepVal::Int(i) => i.to_string(),
            LockstepVal::Float(bits) => format!("{:?}", f64::from_bits(*bits)),
            LockstepVal::String(s) => format!("{s:?}"),
            LockstepVal::Enum { variant, .. } => variant.clone(),
            LockstepVal::Event(name) => name.clone(),
            LockstepVal::MachineSelf => "target".to_string(),
            LockstepVal::MachineSink => "sink".to_string(),
            LockstepVal::MachinePeer(i) => format!("peer{i}"),
            LockstepVal::Seq(items) => {
                let ety = match ty {
                    PType::Seq(e) => e.as_ref(),
                    _ => &PType::Any,
                };
                let v = self.fresh(&format!("seq[{}]", p_type_syntax(core, ety)?));
                for (i, item) in items.iter().enumerate() {
                    let e = self.build(core, item, ety)?;
                    let _ = writeln!(self.stmts, "        {v} += ({i}, {e});");
                }
                v
            }
            LockstepVal::Set(items) => {
                let ety = match ty {
                    PType::Set(e) => e.as_ref(),
                    _ => &PType::Any,
                };
                let v = self.fresh(&format!("set[{}]", p_type_syntax(core, ety)?));
                for item in items {
                    let e = self.build(core, item, ety)?;
                    let _ = writeln!(self.stmts, "        {v} += ({e});");
                }
                v
            }
            LockstepVal::Map(items) => {
                let (kty, vty) = match ty {
                    PType::Map(k, v) => (k.as_ref(), v.as_ref()),
                    _ => (&PType::Any, &PType::Any),
                };
                let v = self.fresh(&format!(
                    "map[{}, {}]",
                    p_type_syntax(core, kty)?,
                    p_type_syntax(core, vty)?
                ));
                for (key, value) in items {
                    let k = self.build(core, key, kty)?;
                    let e = self.build(core, value, vty)?;
                    let _ = writeln!(self.stmts, "        {v}[{k}] = {e};");
                }
                v
            }
            LockstepVal::Tuple(items) => {
                let mut parts = Vec::with_capacity(items.len());
                for (i, item) in items.iter().enumerate() {
                    let ety = match ty {
                        PType::Tuple(ts) => ts.get(i).unwrap_or(&PType::Any),
                        _ => &PType::Any,
                    };
                    parts.push(self.build(core, item, ety)?);
                }
                p_tuple_syntax(&parts)
            }
            LockstepVal::NamedTuple(fields) => {
                let mut parts = Vec::with_capacity(fields.len());
                for (name, item) in fields {
                    let fty = match ty {
                        PType::NamedTuple(fs) => fs
                            .iter()
                            .find(|(n, _)| n == name)
                            .map_or(&PType::Any, |(_, t)| t),
                        _ => &PType::Any,
                    };
                    parts.push(format!("{name} = {}", self.build(core, item, fty)?));
                }
                p_tuple_syntax(&parts)
            }
        })
    }
}

fn p_tuple_syntax(parts: &[String]) -> String {
    if parts.len() == 1 {
        format!("({},)", parts[0])
    } else {
        format!("({})", parts.join(", "))
    }
}

/// Writes a type in P syntax. Every machine reference becomes `machine`.
fn p_type_syntax(core: &CoreProgram, ty: &PType) -> Result<String, String> {
    Ok(match ty {
        PType::Bool => "bool".to_string(),
        PType::Int => "int".to_string(),
        PType::Float => "float".to_string(),
        PType::String => "string".to_string(),
        PType::Any => "any".to_string(),
        PType::Data => "data".to_string(),
        PType::Event | PType::EventInstance(_) => "event".to_string(),
        PType::Machine | PType::NamedMachine(_) | PType::Interface(_) | PType::EventSet(_) => {
            "machine".to_string()
        }
        PType::Enum(eid) => core
            .enums
            .get(eid.0 as usize)
            .map(|e| e.name.to_string())
            .ok_or_else(|| format!("enum {eid:?} missing"))?,
        PType::Seq(t) => format!("seq[{}]", p_type_syntax(core, t)?),
        PType::Set(t) => format!("set[{}]", p_type_syntax(core, t)?),
        PType::Map(k, v) => format!(
            "map[{}, {}]",
            p_type_syntax(core, k)?,
            p_type_syntax(core, v)?
        ),
        PType::Tuple(ts) => {
            let parts: Result<Vec<_>, _> = ts.iter().map(|t| p_type_syntax(core, t)).collect();
            p_tuple_syntax(&parts?)
        }
        PType::NamedTuple(fs) => {
            let parts: Result<Vec<_>, String> = fs
                .iter()
                .map(|(n, t)| Ok(format!("{n}: {}", p_type_syntax(core, t)?)))
                .collect();
            p_tuple_syntax(&parts?)
        }
        other => {
            return Err(format!(
                "no P syntax for type {other:?} in a lockstep driver"
            ));
        }
    })
}

impl LockstepVal {
    /// The largest `MachinePeer` number in this value, plus one.
    fn peer_count(&self) -> usize {
        match self {
            LockstepVal::MachinePeer(i) => i + 1,
            LockstepVal::Seq(xs) | LockstepVal::Set(xs) | LockstepVal::Tuple(xs) => {
                xs.iter().map(Self::peer_count).max().unwrap_or(0)
            }
            LockstepVal::Map(kvs) => kvs
                .iter()
                .map(|(k, v)| k.peer_count().max(v.peer_count()))
                .max()
                .unwrap_or(0),
            LockstepVal::NamedTuple(fs) => {
                fs.iter().map(|(_, v)| v.peer_count()).max().unwrap_or(0)
            }
            _ => 0,
        }
    }

    /// Formats this value as an expression of the generated crate's `PAny` type.
    fn to_pany_expr(
        &self,
        core: &CoreProgram,
        crate_name: &str,
        ids: &LockstepMachines,
    ) -> Result<String, String> {
        let list = |xs: &[LockstepVal]| -> Result<String, String> {
            let parts: Result<Vec<_>, _> = xs
                .iter()
                .map(|x| x.to_pany_expr(core, crate_name, ids))
                .collect();
            Ok(parts?.join(", "))
        };
        Ok(match self {
            LockstepVal::Unit => "PAny::Null".to_string(),
            LockstepVal::Bool(b) => format!("PAny::Bool({b})"),
            LockstepVal::Int(i) => format!("PAny::Int({i}i64)"),
            LockstepVal::Float(bits) => {
                format!("PAny::Float(PFloat::new(f64::from_bits({bits}u64)))")
            }
            LockstepVal::String(s) => format!("PAny::String(String::from({s:?}))"),
            LockstepVal::Enum { enum_name, variant } => {
                let en = core
                    .enums
                    .iter()
                    .find(|e| e.name == enum_name.as_str())
                    .ok_or_else(|| format!("enum '{enum_name}' not found"))?;
                let ty = to_upper_ident(&en.name);
                format!(
                    "PAny::Enum(PEnum::{ty}({crate_name}::types::{ty}::{}))",
                    to_upper_ident(variant)
                )
            }
            LockstepVal::Event(name) => {
                format!("PAny::Event(Box::new({}))", bare_event_expr(core, name)?)
            }
            LockstepVal::MachineSelf => format!("PAny::Machine(MachineId({}u64))", ids.target),
            LockstepVal::MachineSink => format!("PAny::Machine(MachineId({}u64))", ids.sink),
            LockstepVal::MachinePeer(i) => {
                format!("PAny::Machine(MachineId({}u64))", ids.peers[*i])
            }
            LockstepVal::Seq(xs) => format!("PAny::Seq(vec![{}])", list(xs)?),
            LockstepVal::Tuple(xs) => format!("PAny::Tuple(vec![{}])", list(xs)?),
            LockstepVal::Set(xs) => {
                format!("PAny::Set([{}].into_iter().collect())", list(xs)?)
            }
            LockstepVal::Map(kvs) => {
                let parts: Result<Vec<_>, String> = kvs
                    .iter()
                    .map(|(k, v)| {
                        Ok(format!(
                            "({}, {})",
                            k.to_pany_expr(core, crate_name, ids)?,
                            v.to_pany_expr(core, crate_name, ids)?
                        ))
                    })
                    .collect();
                format!("PAny::Map([{}].into_iter().collect())", parts?.join(", "))
            }
            LockstepVal::NamedTuple(fs) => {
                let names: Vec<String> = fs.iter().map(|(n, _)| format!("{n:?}")).collect();
                let values: Result<Vec<_>, String> = fs
                    .iter()
                    .map(|(_, v)| v.to_pany_expr(core, crate_name, ids))
                    .collect();
                format!(
                    "PAny::NamedTuple(&[{}], vec![{}])",
                    names.join(", "),
                    values?.join(", ")
                )
            }
        })
    }

    /// Converts this value into a JSON payload matching `p-observe-core::EventRecord`.
    pub fn to_json_payload(&self, sink_id: u64) -> serde_json::Value {
        let list = |xs: &[LockstepVal]| {
            serde_json::Value::Array(xs.iter().map(|x| x.to_json_payload(sink_id)).collect())
        };
        match self {
            LockstepVal::Unit => serde_json::Value::Null,
            LockstepVal::Bool(b) => serde_json::Value::Bool(*b),
            LockstepVal::Int(i) => serde_json::json!(*i),
            LockstepVal::Float(bits) => serde_json::json!(f64::from_bits(*bits)),
            LockstepVal::String(s) => serde_json::Value::String(s.clone()),
            LockstepVal::Enum { variant, .. } => serde_json::Value::String(variant.clone()),
            LockstepVal::Event(name) => serde_json::Value::String(name.clone()),
            LockstepVal::MachineSelf | LockstepVal::MachineSink => serde_json::json!(sink_id),
            LockstepVal::MachinePeer(i) => serde_json::json!(sink_id + 1 + *i as u64),
            LockstepVal::Seq(xs) | LockstepVal::Set(xs) | LockstepVal::Tuple(xs) => list(xs),
            LockstepVal::Map(kvs) => serde_json::Value::Array(
                kvs.iter()
                    .map(|(k, v)| {
                        serde_json::json!([k.to_json_payload(sink_id), v.to_json_payload(sink_id)])
                    })
                    .collect(),
            ),
            LockstepVal::NamedTuple(fields) => {
                let mut map = serde_json::Map::new();
                for (k, v) in fields {
                    map.insert(k.clone(), v.to_json_payload(sink_id));
                }
                serde_json::Value::Object(map)
            }
        }
    }
}

/// An `Event` of the generated crate whose payload, if it has one, is the default value.
fn bare_event_expr(core: &CoreProgram, name: &str) -> Result<String, String> {
    if name == "halt" {
        return Ok("Event::Halt".to_string());
    }
    let ev = core
        .events
        .iter()
        .find(|e| e.name == name && !e.is_ghost)
        .ok_or_else(|| format!("event '{name}' not found in CoreProgram"))?;
    let variant = to_upper_ident(&ev.name);
    Ok(if matches!(ev.payload, PType::Null) {
        format!("Event::{variant}")
    } else {
        format!("Event::{variant}(Default::default())")
    })
}

/// One event fed into a machine or monitor during lockstep comparison.
#[derive(Debug, Clone)]
pub struct LockstepEvent {
    pub event_name: String,
    pub payload: LockstepVal,
}

impl LockstepEvent {
    pub fn unit(event_name: impl Into<String>) -> Self {
        Self {
            event_name: event_name.into(),
            payload: LockstepVal::Unit,
        }
    }

    pub fn int(event_name: impl Into<String>, val: i64) -> Self {
        Self {
            event_name: event_name.into(),
            payload: LockstepVal::Int(val),
        }
    }

    pub fn bool_ev(event_name: impl Into<String>, val: bool) -> Self {
        Self {
            event_name: event_name.into(),
            payload: LockstepVal::Bool(val),
        }
    }

    pub fn with_payload(event_name: impl Into<String>, payload: LockstepVal) -> Self {
        Self {
            event_name: event_name.into(),
            payload,
        }
    }
}

/// One machine to run in lockstep: its constructor argument, which cannot mention the machine
/// itself, and the events it gets, one by one.
#[derive(Debug, Clone)]
pub struct LockstepCase {
    pub machine: String,
    pub arg: LockstepVal,
    pub events: Vec<LockstepEvent>,
    /// Which action to start after the entry code and after each event: number `n % possible` of
    /// the possible ones. Nothing is started where there is no number or no possible action.
    pub picks: Vec<usize>,
}

impl LockstepCase {
    fn other_machine_count(&self) -> usize {
        self.events
            .iter()
            .map(|e| e.payload.peer_count())
            .chain([self.arg.peer_count()])
            .max()
            .unwrap_or(0)
    }
}

/// Per-step observable snapshot for a deterministic P state machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MachineStepSnapshot {
    pub step_index: usize,
    pub state: String,
    pub halted: bool,
    pub effects: Vec<String>,
    pub fields: Vec<(String, String)>,
    /// The actions that are possible now, as `State.action`.
    pub possible: Vec<String>,
    pub error: Option<String>,
}

/// Per-step observable snapshot for a `spec` or `scenario` monitor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonitorStepSnapshot {
    pub step_index: usize,
    pub state: String,
    pub is_hot: bool,
    pub is_cold: bool,
    pub fields: Vec<(String, String)>,
    pub error: Option<String>,
}

/// Summary returned after a successful lockstep differential run.
#[derive(Debug, Clone)]
pub struct LockstepReport {
    pub target_name: String,
    pub steps_compared: usize,
    /// How many of the steps are actions.
    pub actions: usize,
    pub ended_with_error: Option<String>,
}

/// Emits a Sans-I/O Rust crate via `p_rust_emit::emit_rust` and compiles it with
/// `rustc --edition 2024 --crate-type lib -D warnings` inside `dir`.
pub fn emit_and_compile_rust_lib(
    core: &CoreProgram,
    opts: &RustEmitOptions,
    dir: &Path,
) -> Result<(EmittedRust, PathBuf), String> {
    let crate_name = opts.crate_name.as_deref().unwrap_or_default();
    let emitted = emit_rust(core, opts)
        .map_err(|diags| format!("p_rust_emit failed for '{crate_name}': {diags:?}"))?;

    let src_dir = dir.join("src");
    std::fs::create_dir_all(&src_dir)
        .map_err(|e| format!("failed creating src dir '{}': {e}", src_dir.display()))?;
    std::fs::write(dir.join("Cargo.toml"), &emitted.cargo_toml)
        .map_err(|e| format!("write Cargo.toml: {e}"))?;
    std::fs::write(src_dir.join("lib.rs"), &emitted.lib_rs)
        .map_err(|e| format!("write lib.rs: {e}"))?;
    std::fs::write(src_dir.join("types.rs"), &emitted.types_rs)
        .map_err(|e| format!("write types.rs: {e}"))?;
    std::fs::write(src_dir.join("machines.rs"), &emitted.machines_rs)
        .map_err(|e| format!("write machines.rs: {e}"))?;
    std::fs::write(src_dir.join("monitors.rs"), &emitted.monitors_rs)
        .map_err(|e| format!("write monitors.rs: {e}"))?;

    let rlib_path = dir.join(format!("lib{}.rlib", emitted.crate_name));
    let out = Command::new("rustc")
        .args([
            "--edition",
            "2024",
            "--crate-type",
            "lib",
            "-D",
            "warnings",
            "--crate-name",
            &emitted.crate_name,
        ])
        .arg(src_dir.join("lib.rs"))
        .arg("-o")
        .arg(&rlib_path)
        .output()
        .map_err(|e| format!("failed invoking rustc: {e}"))?;

    if !out.status.success() {
        return Err(format!(
            "rustc -D warnings failed for emitted crate '{}':\nstdout:\n{}\nstderr:\n{}\n--- types.rs ---\n{}\n--- machines.rs ---\n{}\n--- monitors.rs ---\n{}",
            emitted.crate_name,
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr),
            emitted.types_rs,
            emitted.machines_rs,
            emitted.monitors_rs,
        ));
    }

    Ok((emitted, rlib_path))
}

/// Compiles and executes a generated Rust harness against `rlib_path`, returning its stdout.
pub fn compile_and_run_harness(
    dir: &Path,
    crate_name: &str,
    rlib_path: &Path,
    harness_src: &str,
) -> Result<String, String> {
    let harness_file = dir.join("harness.rs");
    let bin_path = dir.join("harness_bin");
    std::fs::write(&harness_file, harness_src)
        .map_err(|e| format!("failed writing harness.rs: {e}"))?;

    let build = Command::new("rustc")
        .args(["--edition", "2024", "-D", "warnings"])
        .arg("--extern")
        .arg(format!("{crate_name}={}", rlib_path.display()))
        .arg(&harness_file)
        .arg("-o")
        .arg(&bin_path)
        .output()
        .map_err(|e| format!("failed invoking rustc for harness: {e}"))?;

    if !build.status.success() {
        return Err(format!(
            "rustc failed to compile lockstep harness for '{crate_name}':\nstdout:\n{}\nstderr:\n{}\n--- harness.rs ---\n{}",
            String::from_utf8_lossy(&build.stdout),
            String::from_utf8_lossy(&build.stderr),
            harness_src,
        ));
    }

    let run = Command::new(&bin_path)
        .output()
        .map_err(|e| format!("failed running lockstep harness binary: {e}"))?;

    if !run.status.success() {
        return Err(format!(
            "lockstep harness binary exited with {}:\nstdout:\n{}\nstderr:\n{}",
            run.status,
            String::from_utf8_lossy(&run.stdout),
            String::from_utf8_lossy(&run.stderr),
        ));
    }

    Ok(String::from_utf8_lossy(&run.stdout).into_owned())
}

/// Verifies `p-vm` <-> `p-rust-emit` step-by-step lockstep behavioral equality for a single
/// deterministic `machine` driven by `events`.
pub fn verify_machine_lockstep(
    tag: &str,
    p_src: &str,
    machine_name: &str,
    events: &[LockstepEvent],
) -> Result<LockstepReport, String> {
    let case = LockstepCase {
        machine: machine_name.to_string(),
        arg: LockstepVal::Unit,
        events: events.to_vec(),
        picks: Vec::new(),
    };
    let mut reports = verify_machine_lockstep_cases(tag, p_src, &[case])?;
    Ok(reports.remove(0))
}

/// Runs every case in `p-vm` and in the Rust code generated for `p_src`, which is compiled once,
/// and requires the same state, fields, effects (with their targets, ids and arguments, and also
/// those before a failure) and error after every event. A machine's messages to itself are
/// delivered back to it. All other machines only receive.
pub fn verify_machine_lockstep_cases(
    tag: &str,
    p_src: &str,
    cases: &[LockstepCase],
) -> Result<Vec<LockstepReport>, String> {
    let base_core = compile_p_to_core(tag, p_src)?;

    // 1. Run `p-vm` with a deterministic synthetic driver feeding the exact event sequences.
    let runs: Vec<VmMachineRun> = cases
        .iter()
        .map(|case| run_machine_in_vm(tag, p_src, &base_core, case))
        .collect::<Result<_, _>>()?;

    // 2. Emit Sans-I/O Rust crate, compile with `rustc --edition 2024 -D warnings`, run harness.
    let tmp = TempDirGuard::new(&format!("mach_{tag}"))?;
    let crate_name = sanitize_crate_name(&format!("lockstep_{tag}"));
    let machines: BTreeSet<&str> = cases.iter().map(|c| c.machine.as_str()).collect();
    let opts = RustEmitOptions {
        crate_name: Some(crate_name),
        machines: Some(machines.into_iter().map(str::to_string).collect()),
        emit_monitors: false,
        ..RustEmitOptions::default()
    };
    let (emitted, rlib_path) = emit_and_compile_rust_lib(&base_core, &opts, &tmp.path)?;
    let harness_src = build_machine_rust_harness(&base_core, &emitted.crate_name, cases, &runs)?;
    let stdout = compile_and_run_harness(&tmp.path, &emitted.crate_name, &rlib_path, &harness_src)?;
    let mut rust_steps = parse_machine_stdout(&stdout)?;

    let mut reports = Vec::with_capacity(cases.len());
    for (idx, (case, run)) in cases.iter().zip(&runs).enumerate() {
        let rust = rust_steps.remove(&idx).unwrap_or_default();
        if run.steps != rust {
            let step = run
                .steps
                .iter()
                .zip(&rust)
                .position(|(v, r)| v != r)
                .unwrap_or(run.steps.len().min(rust.len()));
            let input = run.inputs.get(step).map_or("?", String::as_str);
            return Err(format!(
                "p-vm <-> p-rust-emit LOCKSTEP MISMATCH for machine '{}' in '{tag}' (case {idx}) at step {step} ({input}):\n--- p-vm ({} steps) ---\n{:#?}\n--- p-rust-emit ({} steps) ---\n{:#?}",
                case.machine,
                run.steps.len(),
                run.steps.get(step),
                rust.len(),
                rust.get(step)
            ));
        }
        reports.push(LockstepReport {
            target_name: case.machine.clone(),
            steps_compared: run.steps.len(),
            actions: run.actions,
            ended_with_error: run.steps.last().and_then(|s| s.error.clone()),
        });
    }
    Ok(reports)
}

/// Verifies 3-way step-by-step lockstep equality for a `spec` or `scenario` monitor across:
/// 1. `p-vm` `Runtime` (`announce` events),
/// 2. `p-observe-core` `VmMonitor`, and
/// 3. `p-rust-emit` compiled native Rust `<Mon>Monitor` (`rustc --edition 2024 -D warnings`).
pub fn verify_monitor_lockstep(
    tag: &str,
    p_src: &str,
    monitor_name: &str,
    events: &[LockstepEvent],
) -> Result<LockstepReport, String> {
    compare_monitor(tag, p_src, monitor_name, &[], events, true)
}

/// Like [`verify_monitor_lockstep`], for a spec with parameters. `args` are their values.
pub fn verify_monitor_lockstep_with_args(
    tag: &str,
    p_src: &str,
    monitor_name: &str,
    args: &[LockstepVal],
    events: &[LockstepEvent],
) -> Result<LockstepReport, String> {
    compare_monitor(tag, p_src, monitor_name, args, events, true)
}

/// Like [`verify_monitor_lockstep`], but without `VmMonitor`. That one reads its events from JSON,
/// which does not say what type a value inside `any` has.
pub fn verify_monitor_vm_and_rust(
    tag: &str,
    p_src: &str,
    monitor_name: &str,
    events: &[LockstepEvent],
) -> Result<LockstepReport, String> {
    compare_monitor(tag, p_src, monitor_name, &[], events, false)
}

fn compare_monitor(
    tag: &str,
    p_src: &str,
    monitor_name: &str,
    args: &[LockstepVal],
    events: &[LockstepEvent],
    with_vm_monitor: bool,
) -> Result<LockstepReport, String> {
    let base_core = compile_p_to_core(tag, p_src)?;
    let mon_ir = base_core
        .machines
        .iter()
        .find(|m| {
            matches!(m.kind, MachineKind::Spec | MachineKind::Scenario) && m.name == monitor_name
        })
        .ok_or_else(|| format!("spec/scenario monitor '{monitor_name}' not found in '{tag}'"))?;

    // 1. Run in `p-vm` `Runtime` via synthetic `announce` driver.
    let (vm_steps, ids, driver_code) =
        run_monitor_in_vm(tag, p_src, &base_core, mon_ir, args, events)?;

    // 2. Run in `p-observe-core::VmMonitor`.
    let obs_steps = if with_vm_monitor {
        let registry = Arc::new(ForeignRegistry::new());
        let factory = if args.is_empty() {
            let base_code = compile_program(&base_core)
                .map_err(|diags| format!("p-vm compile failed for '{tag}': {diags:?}"))?;
            VmMonitorFactory::from_code(base_code, &[monitor_name.to_string()], registry)?
        } else {
            VmMonitorFactory::from_test(driver_code, "__LockstepMonTest", &[], registry)?
        };
        Some(run_monitor_in_vm_observe(&factory, events, ids.sink)?)
    } else {
        None
    };

    // 3. Emit + compile + execute native Rust monitor with `rustc --edition 2024 -D warnings`.
    let tmp = TempDirGuard::new(&format!("mon_{tag}"))?;
    let crate_name = sanitize_crate_name(&format!("lockstep_mon_{tag}"));
    let opts = RustEmitOptions {
        crate_name: Some(crate_name),
        emit_machines: false,
        ..RustEmitOptions::default()
    };
    let (emitted, rlib_path) = emit_and_compile_rust_lib(&base_core, &opts, &tmp.path)?;
    let harness_src =
        build_monitor_rust_harness(&base_core, mon_ir, args, &emitted.crate_name, &ids, events)?;
    let stdout = compile_and_run_harness(&tmp.path, &emitted.crate_name, &rlib_path, &harness_src)?;
    let rust_steps = parse_monitor_stdout(&stdout)?;

    if vm_steps != rust_steps {
        return Err(format!(
            "p-vm <-> p-rust-emit MONITOR LOCKSTEP MISMATCH for '{monitor_name}' in '{tag}':\n--- p-vm ({} steps) ---\n{:#?}\n--- p-rust-emit ({} steps) ---\n{:#?}",
            vm_steps.len(),
            vm_steps,
            rust_steps.len(),
            rust_steps
        ));
    }

    // Compare state + error at every step against `p-observe-core::VmMonitor` as well.
    let vm_obs_proj: Vec<(usize, String, Option<String>)> = vm_steps
        .iter()
        .map(|s| (s.step_index, s.state.clone(), s.error.clone()))
        .collect();
    if let Some(obs_steps) = obs_steps
        && vm_obs_proj != obs_steps
    {
        return Err(format!(
            "p-vm <-> p-observe-core VmMonitor MISMATCH for '{monitor_name}' in '{tag}':\n--- p-vm ---\n{:#?}\n--- VmMonitor ---\n{:#?}",
            vm_obs_proj, obs_steps
        ));
    }

    let ended_with_error = vm_steps.last().and_then(|s| s.error.clone());
    Ok(LockstepReport {
        target_name: monitor_name.to_string(),
        steps_compared: vm_steps.len(),
        actions: 0,
        ended_with_error,
    })
}

pub fn compile_p_to_core(name: &str, src: &str) -> Result<CoreProgram, String> {
    let mut sm = SourceMap::new();
    let fid = sm.add_file(name, src);
    let parsed = p_syntax::parse(fid, src);
    if !parsed.errors.is_empty() {
        return Err(format!("parse errors in '{name}': {:?}", parsed.errors));
    }
    let (prog, sdiag) = p_sema::analyze(&sm, &[parsed.file], true);
    if sdiag.has_errors() {
        return Err(format!("sema errors in '{name}': {:?}", sdiag.diagnostics));
    }
    let (core, irdiag) = p_ir::lower(
        &prog,
        &LowerOptions {
            inline_machine_helpers: false,
            continue_on_error: true,
        },
    );
    if irdiag.has_errors() {
        return Err(format!("ir errors in '{name}': {:?}", irdiag.diagnostics));
    }
    Ok(core)
}

/// What one [`LockstepCase`] did in `p-vm`.
struct VmMachineRun {
    steps: Vec<MachineStepSnapshot>,
    /// What started each step.
    inputs: Vec<String>,
    actions: usize,
    ids: LockstepMachines,
    /// The ids of the machines that the target created, in order.
    created: Vec<u64>,
}

/// Declares a sink machine and the fields of a driver that hold it and `n` peers.
fn push_sink_and_peer_fields(wrapper: &mut String, driver: &str, n: usize) {
    wrapper.push_str("machine __LockstepSink { start state Sink {} }\n");
    let _ = writeln!(wrapper, "machine {driver} {{");
    wrapper.push_str("    var stepIdx: int;\n    var sink: machine;\n");
    for i in 0..n {
        let _ = writeln!(wrapper, "    var peer{i}: machine;");
    }
}

/// Creates the sink and the peers, in that order.
fn push_sink_and_peer_creation(wrapper: &mut String, n: usize) {
    wrapper.push_str("        sink = new __LockstepSink();\n");
    for i in 0..n {
        let _ = writeln!(wrapper, "        peer{i} = new __LockstepSink();");
    }
}

/// Adds one function per event, and the handler that calls them one after the other.
fn push_event_functions(
    wrapper: &mut String,
    core: &CoreProgram,
    events: &[LockstepEvent],
    stmt: &str,
    next_event: &str,
) -> Result<(), String> {
    let _ = writeln!(wrapper, "        on {next_event} do {{");
    for i in 0..events.len() {
        let _ = writeln!(
            wrapper,
            "            {} (stepIdx == {i}) {{ stepIdx = {}; __step{i}(); }}",
            if i == 0 { "if" } else { "else if" },
            i + 1
        );
    }
    wrapper.push_str("        }\n    }\n");
    for (i, ev) in events.iter().enumerate() {
        let payload_ty = core
            .events
            .iter()
            .find(|e| e.name == ev.event_name.as_str())
            .map_or(PType::Null, |e| e.payload.clone());
        let mut b = PValueBuilder::default();
        let payload = if matches!(payload_ty, PType::Null) {
            String::new()
        } else {
            format!(", {}", b.build(core, &ev.payload, &payload_ty)?)
        };
        let _ = writeln!(
            wrapper,
            "    fun __step{i}() {{\n{}{}        {stmt}{}{payload};",
            b.decls, b.stmts, ev.event_name
        );
        if i + 1 < events.len() {
            let _ = writeln!(wrapper, "        send this, {next_event};");
        }
        wrapper.push_str("    }\n");
    }
    Ok(())
}

fn machine_arg_type(core: &CoreProgram, machine_name: &str) -> PType {
    core.machines
        .iter()
        .find(|m| m.name == machine_name)
        .map_or(PType::Null, |m| m.payload.clone())
}

fn run_machine_in_vm(
    tag: &str,
    p_src: &str,
    base_core: &CoreProgram,
    case: &LockstepCase,
) -> Result<VmMachineRun, String> {
    let machine_name = case.machine.as_str();
    let events = &case.events;
    base_core
        .machines
        .iter()
        .find(|m| m.kind == MachineKind::Machine && m.name == machine_name)
        .ok_or_else(|| format!("machine '{machine_name}' not found in '{tag}'"))?;

    let n_peers = case.other_machine_count();
    let mut wrapper = String::from(p_src);
    wrapper.push_str("\n\n// --- Synthetic lockstep driver ---\n");
    wrapper.push_str("event __eLockstepNext;\n");
    push_sink_and_peer_fields(&mut wrapper, "__LockstepDriver", n_peers);
    wrapper.push_str("    var target: machine;\n");
    wrapper.push_str("    start state Drive {\n");
    wrapper.push_str("        entry { __begin(); }\n");
    if events.is_empty() {
        wrapper.push_str("    }\n");
    } else {
        push_event_functions(
            &mut wrapper,
            base_core,
            events,
            "send target, ",
            "__eLockstepNext",
        )?;
    }
    let arg_ty = machine_arg_type(base_core, machine_name);
    let mut b = PValueBuilder::default();
    let has_params =
        (base_core.machines.iter()).any(|m| m.name == machine_name && m.param_count > 0);
    let arg = match (&arg_ty, &case.arg) {
        (PType::Null, _) => String::new(),
        // One argument for each parameter.
        (PType::NamedTuple(types), LockstepVal::NamedTuple(values)) if has_params => {
            let mut args = Vec::with_capacity(values.len());
            for ((name, value), (_, ty)) in values.iter().zip(types) {
                args.push(format!("{name} = {}", b.build(base_core, value, ty)?));
            }
            args.join(", ")
        }
        _ => b.build(base_core, &case.arg, &arg_ty)?,
    };
    let _ = writeln!(wrapper, "    fun __begin() {{\n{}", b.decls);
    push_sink_and_peer_creation(&mut wrapper, n_peers);
    let _ = writeln!(
        wrapper,
        "{}        target = new {machine_name}({arg});",
        b.stmts
    );
    if !events.is_empty() {
        wrapper.push_str("        send this, __eLockstepNext;\n");
    }
    wrapper.push_str("    }\n}\n");

    let mut module_machines: Vec<String> = base_core
        .machines
        .iter()
        .filter(|m| m.kind == MachineKind::Machine)
        .map(|m| m.name.to_string())
        .collect();
    module_machines.push("__LockstepSink".to_string());
    module_machines.push("__LockstepDriver".to_string());
    let _ = writeln!(
        wrapper,
        "test __LockstepMachineTest [main=__LockstepDriver]: {{ {} }};",
        module_machines.join(", ")
    );

    let full_core = compile_p_to_core(&format!("{tag}_vm_driver"), &wrapper)?;
    let code = compile_program(&full_core)
        .map_err(|diags| format!("p-vm compile failed for lockstep driver '{tag}': {diags:?}"))?;
    let (plan_idx, _) = code
        .plan_by_name("__LockstepMachineTest")
        .ok_or_else(|| "missing synthetic plan __LockstepMachineTest".to_string())?;
    let reg = Arc::new(ForeignRegistry::new());
    let mut rt = Runtime::new_with_observers(
        Arc::clone(&code),
        plan_idx,
        reg,
        RuntimeConfig::default(),
        Some(TraceRecorder::new("__LockstepMachineTest")),
        None,
    )
    .map_err(|e| format!("failed to init lockstep VM runtime: {e:?}"))?;

    // Step 0a: run __LockstepDriver's start entry to instantiate the other machines & target.
    let driver_id = find_instance_by_name(&rt, "__LockstepDriver")?;
    rt.run_handler(StepAction::RunActor(driver_id))
        .map_err(|e| format!("lockstep driver init failed: {e:?}"))?;
    let target_id = find_instance_by_name(&rt, machine_name)?;

    // Step 0 runs the target's start entry (`start()`). Then the driver sends the events one by
    // one, and the target handles each completely. An action may follow each of these steps.
    let mut run = VmMachineRun {
        steps: Vec::new(),
        inputs: Vec::new(),
        actions: 0,
        ids: machine_ids(&rt, target_id.0 as u64),
        created: Vec::new(),
    };
    for k in 0..=events.len() {
        let input = if k == 0 {
            "start".to_string()
        } else {
            rt.run_handler(StepAction::RunActor(driver_id))
                .map_err(|e| format!("lockstep driver step {k} failed: {e:?}"))?;
            format!("{:?}", events[k - 1])
        };
        if run.step(&mut rt, target_id, input, None)? {
            break;
        }
        let possible: Vec<StepAction> = (rt.enabled_actions().into_iter())
            .filter(|a| a.actor() == target_id && rt.action_code(*a).is_some())
            .collect();
        if let Some(n) = case.picks.get(k)
            && !possible.is_empty()
        {
            let action = possible[n % possible.len()];
            if run.step(&mut rt, target_id, format!("{action:?}"), Some(action))? {
                break;
            }
        }
    }
    Ok(run)
}

impl VmMachineRun {
    /// Starts `action`, if there is one, and lets `target` run until it has nothing to do. Returns
    /// `true` if it failed.
    fn step(
        &mut self,
        rt: &mut Runtime,
        target: MachineInstanceId,
        input: String,
        action: Option<StepAction>,
    ) -> Result<bool, String> {
        let trace_mark = rt.trace().map_or(0, |t| t.events().len());
        let mut err = action.and_then(|action| rt.step(action).err());
        if err.is_none() {
            err = drain_actor(rt, target)?;
        }
        let failed = err.is_some();
        let effects = collect_actor_effects(rt, target, trace_mark, &mut self.created);
        let code = Arc::clone(rt.code());
        let index = self.steps.len();
        let snapshot = snapshot_machine(rt, &code, target, index, effects, err);
        self.steps.push(snapshot);
        self.inputs.push(input);
        self.actions += usize::from(action.is_some());
        Ok(failed)
    }
}

/// The ids of the target and of the synthetic sink and peers, which the driver creates in that
/// order.
fn machine_ids(rt: &Runtime, target: u64) -> LockstepMachines {
    let mut ids = rt
        .machines()
        .iter()
        .filter(|m| rt.code().machines[m.machine_id as usize].name == "__LockstepSink")
        .map(|m| m.id.0 as u64);
    LockstepMachines {
        target,
        sink: ids.next().unwrap_or(0),
        peers: ids.collect(),
    }
}

fn run_monitor_in_vm(
    tag: &str,
    p_src: &str,
    base_core: &CoreProgram,
    mon_ir: &p_ir::IrMachine,
    args: &[LockstepVal],
    events: &[LockstepEvent],
) -> Result<(Vec<MonitorStepSnapshot>, LockstepMachines, Arc<Code>), String> {
    let monitor_name = mon_ir.name.as_str();
    let n_peers = events
        .iter()
        .map(|e| e.payload.peer_count())
        .max()
        .unwrap_or(0);
    let mut wrapper = String::from(p_src);
    wrapper.push_str("\n\n// --- Synthetic monitor lockstep driver ---\n");
    wrapper.push_str("event __eMonStep;\n");
    push_sink_and_peer_fields(&mut wrapper, "__LockstepMonDriver", n_peers);
    wrapper.push_str("    start state Drive {\n");
    wrapper.push_str("        entry { __begin(); }\n");
    if events.is_empty() {
        wrapper.push_str("    }\n");
    } else {
        push_event_functions(&mut wrapper, base_core, events, "announce ", "__eMonStep")?;
    }
    wrapper.push_str("    fun __begin() {\n");
    push_sink_and_peer_creation(&mut wrapper, n_peers);
    if !events.is_empty() {
        wrapper.push_str("        send this, __eMonStep;\n");
    }
    wrapper.push_str("        if (stepIdx < 0) { __announceAll(); }\n    }\n");
    // A monitor may only observe what the system can send, so the driver has an announcement of
    // each observed event, also of those not in `events`. It never runs.
    wrapper.push_str("    fun __announceAll() {\n");
    for id in &mon_ir.observes {
        let event = &base_core.events[id.0 as usize];
        let payload = match &event.payload {
            PType::Null => String::new(),
            ty => format!(", default({})", p_type_syntax(base_core, ty)?),
        };
        let _ = writeln!(wrapper, "        announce {}{payload};", event.name);
    }
    wrapper.push_str("    }\n}\n");
    if args.is_empty() {
        let _ = writeln!(
            wrapper,
            "test __LockstepMonTest [main=__LockstepMonDriver]: assert {monitor_name} in {{ __LockstepMonDriver, __LockstepSink }};"
        );
    } else {
        let mut calls = Vec::with_capacity(args.len());
        for (i, (val, ty)) in args.iter().zip(param_types(base_core, mon_ir)).enumerate() {
            let mut b = PValueBuilder::default();
            let value = b.build(base_core, val, ty)?;
            let _ = writeln!(
                wrapper,
                "fun __monArg{i}(): {} {{\n{}{}        return {value};\n}}",
                p_type_syntax(base_core, ty)?,
                b.decls,
                b.stmts,
            );
            calls.push(format!("__monArg{i}()"));
        }
        let _ = writeln!(
            wrapper,
            "test __LockstepMonTest {{\n    system {{ __LockstepSink }};\n    main __LockstepMonDriver;\n    check {monitor_name}({});\n}}",
            calls.join(", ")
        );
    }

    let full_core = compile_p_to_core(&format!("{tag}_mon_vm_driver"), &wrapper)?;
    let code = compile_program(&full_core)
        .map_err(|diags| format!("p-vm compile failed for monitor driver '{tag}': {diags:?}"))?;
    let (plan_idx, _) = code
        .plan_by_name("__LockstepMonTest")
        .ok_or_else(|| "missing synthetic plan __LockstepMonTest".to_string())?;
    let reg = Arc::new(ForeignRegistry::new());
    let mut rt =
        Runtime::new_with_config(Arc::clone(&code), plan_idx, reg, RuntimeConfig::default())
            .map_err(|e| format!("failed to init monitor lockstep VM runtime: {e:?}"))?;

    let driver_id = find_instance_by_name(&rt, "__LockstepMonDriver")?;
    rt.run_handler(StepAction::RunActor(driver_id))
        .map_err(|e| format!("monitor driver init failed: {e:?}"))?;
    let ids = machine_ids(&rt, 0);

    let mut snapshots = Vec::with_capacity(events.len() + 1);
    snapshots.push(snapshot_monitor(&rt, &code, monitor_name, 0, None)?);

    for k in 0..events.len() {
        let step_err = rt.run_handler(StepAction::RunActor(driver_id)).err();
        let snap = snapshot_monitor(&rt, &code, monitor_name, k + 1, step_err)?;
        let failed = snap.error.is_some();
        snapshots.push(snap);
        if failed {
            break;
        }
    }

    Ok((snapshots, ids, code))
}

fn run_monitor_in_vm_observe(
    factory: &VmMonitorFactory,
    events: &[LockstepEvent],
    sink_id: u64,
) -> Result<Vec<(usize, String, Option<String>)>, String> {
    let mut mons = factory.instantiate();
    let mon = mons
        .first_mut()
        .ok_or("VmMonitorFactory did not instantiate the monitor")?;

    let mut out = Vec::with_capacity(events.len() + 1);
    out.push((0, mon.current_state().to_string(), None));
    for (idx, ev) in events.iter().enumerate() {
        let rec = EventRecord {
            timestamp_ns: Some((idx as u64 + 1) * 1000),
            seq: Some(idx as u64),
            key: None,
            event: ev.event_name.clone(),
            payload: ev.payload.to_json_payload(sink_id),
            source: Some("lockstep".to_string()),
        };
        match mon.on_event(&rec, idx) {
            Ok(()) => out.push((idx + 1, mon.current_state().to_string(), None)),
            Err(err) => {
                let tag = classify_monitor_error_msg(&err.message);
                out.push((idx + 1, mon.current_state().to_string(), Some(tag)));
                break;
            }
        }
    }
    Ok(out)
}

fn find_instance_by_name(rt: &Runtime, name: &str) -> Result<MachineInstanceId, String> {
    rt.machines()
        .iter()
        .find(|m| rt.code().machines[m.machine_id as usize].name == name)
        .map(|m| m.id)
        .ok_or_else(|| format!("instance of machine '{name}' not found in Runtime"))
}

/// Runs `actor` until it has nothing to do or fails.
fn drain_actor(rt: &mut Runtime, actor: MachineInstanceId) -> Result<Option<VmError>, String> {
    for _ in 0..256 {
        if !rt.enabled_actions().contains(&StepAction::RunActor(actor)) {
            return Ok(None);
        }
        if let Err(err) = rt.step(StepAction::RunActor(actor)) {
            return Ok(Some(err));
        }
    }
    Err("the machine under test keeps itself busy for more than 256 steps".to_string())
}

/// Lists what `actor` did since trace entry `from_idx`, and adds the ids of the machines that it
/// created to `created`.
fn collect_actor_effects(
    rt: &Runtime,
    actor: MachineInstanceId,
    from_idx: usize,
    created: &mut Vec<u64>,
) -> Vec<String> {
    let mut out = Vec::new();
    let Some(trace) = rt.trace() else {
        return out;
    };
    for ev in &trace.events()[from_idx..] {
        match &ev.kind {
            TraceEventKind::SendEvent {
                sender,
                target,
                event_name,
                payload,
                ..
            } if *sender == actor => {
                out.push(format!(
                    "Send(machine({}), {event_name}, {payload})",
                    target.0
                ));
            }
            TraceEventKind::Announce {
                sender,
                event_name,
                payload,
                ..
            } if *sender == actor => {
                out.push(format!("Announce({event_name}, {payload})"));
            }
            TraceEventKind::CreateMachine {
                creator: Some(c),
                machine_name,
                machine_id,
                payload,
            } if *c == actor => {
                created.push(machine_id.0 as u64);
                out.push(format!(
                    "Create(machine({}), {machine_name}, {payload})",
                    machine_id.0
                ));
            }
            TraceEventKind::Print {
                machine_id,
                message,
                ..
            } if *machine_id == actor => {
                out.push(format!("Print({message})"));
            }
            TraceEventKind::Halt { machine_id, .. } if *machine_id == actor => {
                out.push("Halt".to_string());
            }
            _ => {}
        }
    }
    out
}

fn snapshot_machine(
    rt: &Runtime,
    code: &Code,
    actor: MachineInstanceId,
    step_index: usize,
    effects: Vec<String>,
    err: Option<VmError>,
) -> MachineStepSnapshot {
    let inst = rt
        .machines()
        .iter()
        .find(|m| m.id == actor)
        .expect("target actor exists");
    let mdef = &code.machines[inst.machine_id as usize];
    let state = mdef
        .states
        .iter()
        .find(|s| s.id == inst.state)
        .map(|s| s.name.to_string())
        .unwrap_or_else(|| "<unknown>".to_string());

    let mut fields = Vec::new();
    for (idx, fdef) in mdef.fields.iter().enumerate() {
        let ty = &code.types[fdef.ty as usize];
        if is_comparable_field_type(ty) {
            let val = inst.fields[idx].format_display(rt.strings(), code);
            fields.push((fdef.name.to_string(), val));
        }
    }

    let error = err.as_ref().map(|e| match e {
        VmError::AssertionFailed { message, .. } => format!("AssertionFailed: {message}"),
        e => vm_error_tag(e),
    });

    let possible = (rt.enabled_actions().into_iter())
        .filter(|a| a.actor() == actor && error.is_none())
        .filter_map(|a| rt.action_code(a))
        .map(|(state, action)| format!("{}.{}", state.name, action.name))
        .collect();

    MachineStepSnapshot {
        step_index,
        state,
        halted: inst.halted,
        effects,
        fields,
        possible,
        error,
    }
}

fn snapshot_monitor(
    rt: &Runtime,
    code: &Code,
    monitor_name: &str,
    step_index: usize,
    err: Option<VmError>,
) -> Result<MonitorStepSnapshot, String> {
    let mon = rt
        .monitors()
        .iter()
        .find(|m| code.machines[m.machine_id as usize].name == monitor_name)
        .ok_or_else(|| format!("monitor '{monitor_name}' instance not found in Runtime"))?;
    let mdef = &code.machines[mon.machine_id as usize];
    let st = mdef
        .states
        .iter()
        .find(|s| s.id == mon.state)
        .ok_or_else(|| format!("state {} missing in monitor '{monitor_name}'", mon.state))?;

    let mut fields = Vec::new();
    for (idx, fdef) in mdef.fields.iter().enumerate() {
        let ty = &code.types[fdef.ty as usize];
        if is_comparable_field_type(ty) {
            let val = mon.fields[idx].format_display(rt.strings(), code);
            fields.push((fdef.name.to_string(), val));
        }
    }

    Ok(MonitorStepSnapshot {
        step_index,
        state: st.name.to_string(),
        is_hot: st.temperature == Temperature::Hot,
        is_cold: st.temperature == Temperature::Cold,
        fields,
        error: err.as_ref().map(vm_error_tag),
    })
}

fn is_comparable_field_type(ty: &PType) -> bool {
    match ty {
        PType::Bool
        | PType::Int
        | PType::Float
        | PType::String
        | PType::Any
        | PType::Data
        | PType::Event
        | PType::EventInstance(_)
        | PType::Enum(_)
        | PType::Machine
        | PType::NamedMachine(_)
        | PType::Interface(_)
        | PType::EventSet(_) => true,
        PType::Option(inner) | PType::Seq(inner) | PType::Set(inner) => {
            is_comparable_field_type(inner)
        }
        PType::Map(k, v) => is_comparable_field_type(k) && is_comparable_field_type(v),
        PType::Tuple(elems) => elems.iter().all(is_comparable_field_type),
        PType::NamedTuple(fields) => fields.iter().all(|(_, fty)| is_comparable_field_type(fty)),
        _ => false,
    }
}

fn vm_error_tag(err: &VmError) -> String {
    match err {
        VmError::AssertionFailed { .. } => "AssertionFailed".to_string(),
        VmError::UnhandledEvent { .. } => "UnhandledEvent".to_string(),
        VmError::NullTarget { .. } => "NullTarget".to_string(),
        VmError::Deadlock => "Deadlock".to_string(),
        VmError::QueueOverflow { .. } => "QueueOverflow".to_string(),
        VmError::InvalidOperation(_) if Runtime::is_assumption_failure(err) => {
            "AssumptionFailed".to_string()
        }
        VmError::InvalidOperation(_) => "InvalidOperation".to_string(),
    }
}

fn classify_monitor_error_msg(msg: &str) -> String {
    let lower = msg.to_ascii_lowercase();
    if lower.contains("unhandled event") {
        "UnhandledEvent".to_string()
    } else if lower.contains("assumption failed") {
        "AssumptionFailed".to_string()
    } else if lower.contains("invalid")
        || lower.contains("out of bounds")
        || lower.contains("division")
    {
        "InvalidOperation".to_string()
    } else {
        "AssertionFailed".to_string()
    }
}

pub(crate) fn write_json_escape_helper(h: &mut String) {
    h.push_str(
        r#"fn json_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                use std::fmt::Write as _;
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[allow(dead_code)]
fn json_str_array(items: &[String]) -> String {
    let parts: Vec<String> = items.iter().map(|s| json_str(s)).collect();
    format!("[{}]", parts.join(","))
}

#[allow(dead_code)]
fn json_kv_array(items: &[(String, String)]) -> String {
    let parts: Vec<String> = items
        .iter()
        .map(|(k, v)| format!("[{},{}]", json_str(k), json_str(v)))
        .collect();
    format!("[{}]", parts.join(","))
}

"#,
    );
}

/// The fields of `m` that the lockstep comparison looks at, as a Rust function `fn_name`.
fn write_field_collector(
    h: &mut String,
    core: &CoreProgram,
    m: &p_ir::IrMachine,
    crate_name: &str,
    fn_name: &str,
    rust_type: &str,
) {
    let _ = writeln!(
        h,
        "fn {fn_name}(m: &{rust_type}) -> Vec<(String, String)> {{"
    );
    h.push_str("    let mut parts: Vec<(String, String)> = Vec::new();\n");
    for &vid in &m.fields {
        if let Some(v) = core.vars.get(vid.0 as usize)
            && !v.is_ghost
            && is_comparable_field_type(&v.ty)
        {
            let place = format!("m.{}", sanitize_ident(&v.name));
            let val_expr = format_rust_val_expr(&place, &v.ty, core, crate_name);
            let _ = writeln!(
                h,
                "    parts.push(({:?}.to_string(), {val_expr}));",
                v.name.as_str()
            );
        }
    }
    h.push_str("    parts\n}\n\n");
}

fn build_machine_rust_harness(
    core: &CoreProgram,
    crate_name: &str,
    cases: &[LockstepCase],
    runs: &[VmMachineRun],
) -> Result<String, String> {
    let mut h = String::new();
    let _ = writeln!(h, "#![forbid(unsafe_code)]");
    let _ = writeln!(h, "#![allow(unused, non_snake_case)]");
    let _ = writeln!(h, "use std::collections::VecDeque;");
    let _ = writeln!(
        h,
        "use {crate_name}::types::{{Effect, Event, MachineId, NewMachine, PAny, PEnum, PFloat, StepError}};"
    );
    h.push('\n');

    write_json_escape_helper(&mut h);
    write_event_payload_formatter(&mut h, core, crate_name);
    write_new_machine_formatter(&mut h, core, crate_name);
    write_error_tag_helper(&mut h);

    let machine_names: BTreeSet<&str> = cases.iter().map(|c| c.machine.as_str()).collect();
    for name in machine_names {
        let m = core
            .machines
            .iter()
            .find(|m| m.kind == MachineKind::Machine && m.name == name)
            .ok_or_else(|| format!("machine '{name}' not found"))?;
        let rust_type = to_upper_ident(name);
        write_field_collector(
            &mut h,
            core,
            m,
            crate_name,
            &format!("fields_of_{rust_type}"),
            &format!("{crate_name}::machines::{rust_type}"),
        );
    }

    h.push_str("fn collect_effects(fx: &[Effect]) -> Vec<String> {\n");
    h.push_str("    let mut parts = Vec::new();\n");
    h.push_str("    for e in fx {\n");
    h.push_str("        match e {\n");
    h.push_str("            Effect::Send { target, event } => parts.push(format!(\"Send(machine({}), {}, {})\", target.0, event.event_name(), format_event_payload(event))),\n");
    h.push_str("            Effect::Announce { event } => parts.push(format!(\"Announce({}, {})\", event.event_name(), format_event_payload(event))),\n");
    h.push_str("            Effect::Create { id, machine } => parts.push(format!(\"Create(machine({}), {}, {})\", id.0, machine.name(), format_new_machine(machine))),\n");
    h.push_str("            Effect::Print(msg) => parts.push(format!(\"Print({msg})\")),\n");
    h.push_str("            Effect::Halt => parts.push(\"Halt\".to_string()),\n");
    h.push_str("        }\n");
    h.push_str("    }\n");
    h.push_str("    parts\n}\n\n");

    h.push_str("fn emit_step(case: usize, step: usize, state: &str, halted: bool, effects: &[String], fields: &[(String, String)], possible: &[String], err: Option<&StepError>) {\n");
    h.push_str(
        "    let err = err.map(|e| match e { StepError::AssertionFailed(m) => format!(\"AssertionFailed: {m}\"), e => err_tag(e).to_string() });\n",
    );
    h.push_str(
        "    let err_json = match &err { Some(e) => json_str(e), None => \"null\".to_string() };\n",
    );
    h.push_str("    println!(\"{{\\\"kind\\\":\\\"step\\\",\\\"case\\\":{case},\\\"step\\\":{step},\\\"state\\\":{},\\\"halted\\\":{halted},\\\"effects\\\":{},\\\"fields\\\":{},\\\"possible\\\":{},\\\"error\\\":{err_json}}}\", json_str(state), json_str_array(effects), json_kv_array(fields), json_str_array(possible));\n");
    h.push_str("}\n\n");

    for (idx, (case, run)) in cases.iter().zip(runs).enumerate() {
        let rust_type = to_upper_ident(&case.machine);
        let arg_ty = machine_arg_type(core, &case.machine);
        let arg = if matches!(arg_ty, PType::Null) {
            "None".to_string()
        } else {
            let hint = format!("{crate_name}::types::{rust_type}InitPayload");
            format!(
                "Some({})",
                typed_rust_expr(core, crate_name, &case.arg, &arg_ty, &hint, &run.ids)?
            )
        };
        let _ = writeln!(h, "fn case_{idx}() {{");
        let _ = writeln!(
            h,
            "    let mut m = {crate_name}::machines::{rust_type}::new(MachineId({}u64));",
            run.ids.target
        );
        h.push_str("    let events: Vec<Event> = vec![\n");
        for expr in build_event_expr_list(core, crate_name, &run.ids, &case.events)? {
            let _ = writeln!(h, "        {expr},");
        }
        h.push_str("    ];\n");
        let machine = (core.machines.iter()).find(|m| m.name == case.machine.as_str());
        let creates = machine.is_some_and(|m| !m.creates.is_empty());
        let acts = machine.is_some_and(|m| m.states.iter().any(|s| !s.actions.is_empty()));
        let ids = if creates { ", &mut new_id" } else { "" };
        let _ = writeln!(h, "    let mut ids = {:?}.into_iter();", run.created);
        h.push_str("    let mut new_id = || MachineId(ids.next().unwrap_or(0u64));\n");
        let _ = writeln!(h, "    let mut result = m.start({arg}{ids});");
        h.push_str("    let mut events = events.into_iter();\n");
        let _ = writeln!(
            h,
            "    let mut picks = <[usize]>::iter(&{:?}).copied();",
            case.picks
        );
        h.push_str("    let mut acted = false;\n");
        h.push_str("    for step in 0usize.. {\n");
        h.push_str("        let mut effects = Vec::new();\n");
        h.push_str("        let mut to_self = VecDeque::new();\n");
        h.push_str("        let mut error = None;\n");
        h.push_str("        loop {\n");
        h.push_str("            let fx = match result {\n");
        h.push_str("                Ok(fx) => fx,\n");
        h.push_str(
            "                Err(failure) => { error = Some(failure.error); failure.effects }\n",
        );
        h.push_str("            };\n");
        h.push_str("            effects.extend(collect_effects(&fx));\n");
        h.push_str("            if error.is_some() { break; }\n");
        h.push_str("            for e in fx {\n");
        h.push_str("                if let Effect::Send { target, event } = e && target == m.id { to_self.push_back(event); }\n");
        h.push_str("            }\n");
        h.push_str("            let Some(ev) = to_self.pop_front() else { break };\n");
        let _ = writeln!(h, "            result = m.step(ev{ids});");
        h.push_str("        }\n");
        if acts {
            h.push_str("        let mut actions = Vec::new();\n");
            h.push_str("        if error.is_none() {\n");
            h.push_str("            match m.enabled_actions() { Ok(a) => actions = a, Err(e) => error = Some(e) }\n");
            h.push_str("        }\n");
            h.push_str("        let possible: Vec<String> = actions.iter().map(|a| a.name().to_string()).collect();\n");
        } else {
            h.push_str("        let possible: Vec<String> = Vec::new();\n");
        }
        let _ = writeln!(
            h,
            "        emit_step({idx}, step, m.state.name(), m.halted, &effects, &fields_of_{rust_type}(&m), &possible, error.as_ref());"
        );
        h.push_str("        if error.is_some() { break; }\n");
        if acts {
            h.push_str(
                "        if !acted && let Some(n) = picks.next() && !actions.is_empty() {\n",
            );
            h.push_str("            acted = true;\n");
            let _ = writeln!(
                h,
                "            result = m.act(actions[n % actions.len()]{ids});"
            );
            h.push_str("            continue;\n");
            h.push_str("        }\n");
            h.push_str("        acted = false;\n");
        }
        h.push_str("        let Some(ev) = events.next() else { break };\n");
        let _ = writeln!(h, "        result = m.step(ev{ids});");
        h.push_str("    }\n");
        h.push_str("}\n\n");
    }

    h.push_str("fn main() {\n");
    for idx in 0..cases.len() {
        let _ = writeln!(h, "    case_{idx}();");
    }
    h.push_str("}\n");
    Ok(h)
}

/// A constructor argument as a typed Rust expression. `hint` is the struct of a named tuple.
fn typed_rust_expr(
    core: &CoreProgram,
    crate_name: &str,
    val: &LockstepVal,
    ty: &PType,
    hint: &str,
    ids: &LockstepMachines,
) -> Result<String, String> {
    let inner = |v: &LockstepVal, t: &PType| typed_rust_expr(core, crate_name, v, t, "", ids);
    Ok(match (val, ty) {
        (_, PType::Any | PType::Data) => val.to_pany_expr(core, crate_name, ids)?,
        (LockstepVal::Bool(b), PType::Bool) => b.to_string(),
        (LockstepVal::Int(i), PType::Int) => format!("{i}i64"),
        (LockstepVal::Float(bits), PType::Float) => {
            format!("PFloat::new(f64::from_bits({bits}u64))")
        }
        (LockstepVal::String(s), PType::String) => format!("String::from({s:?})"),
        (LockstepVal::Enum { enum_name, variant }, PType::Enum(_)) => format!(
            "{crate_name}::types::{}::{}",
            to_upper_ident(enum_name),
            to_upper_ident(variant)
        ),
        (LockstepVal::Event(name), PType::Event) => bare_event_expr(core, name)?,
        (LockstepVal::MachineSelf, _) => format!("MachineId({}u64)", ids.target),
        (LockstepVal::MachineSink, _) => format!("MachineId({}u64)", ids.sink),
        (LockstepVal::MachinePeer(i), _) => format!("MachineId({}u64)", ids.peers[*i]),
        (LockstepVal::Seq(xs), PType::Seq(t)) => {
            let parts: Result<Vec<_>, _> = xs.iter().map(|x| inner(x, t)).collect();
            format!("vec![{}]", parts?.join(", "))
        }
        (LockstepVal::Set(xs), PType::Set(t)) => {
            let parts: Result<Vec<_>, _> = xs.iter().map(|x| inner(x, t)).collect();
            format!("[{}].into_iter().collect()", parts?.join(", "))
        }
        (LockstepVal::Map(kvs), PType::Map(k, v)) => {
            let parts: Result<Vec<_>, String> = kvs
                .iter()
                .map(|(a, b)| Ok(format!("({}, {})", inner(a, k)?, inner(b, v)?)))
                .collect();
            format!("[{}].into_iter().collect()", parts?.join(", "))
        }
        (LockstepVal::Tuple(xs), PType::Tuple(ts)) if xs.len() == ts.len() => {
            let parts: Result<Vec<_>, _> = xs.iter().zip(ts).map(|(x, t)| inner(x, t)).collect();
            p_tuple_syntax(&parts?)
        }
        (LockstepVal::NamedTuple(fs), PType::NamedTuple(ts)) if !hint.is_empty() => {
            let mut parts = Vec::with_capacity(fs.len());
            for (name, v) in fs {
                let (_, t) = ts
                    .iter()
                    .find(|(n, _)| n == name)
                    .ok_or_else(|| format!("no field '{name}' in constructor argument"))?;
                parts.push(format!("{}: {}", sanitize_ident(name), inner(v, t)?));
            }
            format!("{hint} {{ {} }}", parts.join(", "))
        }
        _ => {
            return Err(format!(
                "constructor argument {val:?} of type {ty:?} is not supported by the harness"
            ));
        }
    })
}

/// The types of the parameters of a machine or spec, which are its first fields.
pub(crate) fn param_types<'a>(
    core: &'a CoreProgram,
    machine: &'a p_ir::IrMachine,
) -> impl Iterator<Item = &'a PType> {
    (machine.fields[..machine.param_count].iter()).map(|vid| &core.vars[vid.0 as usize].ty)
}

/// The arguments for `new` of a compiled monitor.
fn monitor_args_in_rust(
    core: &CoreProgram,
    mon_ir: &p_ir::IrMachine,
    args: &[LockstepVal],
    crate_name: &str,
    ids: &LockstepMachines,
) -> Result<String, String> {
    let args: Result<Vec<String>, String> = (args.iter().zip(param_types(core, mon_ir)))
        .map(|(val, ty)| typed_rust_expr(core, crate_name, val, ty, "", ids))
        .collect();
    Ok(args?.join(", "))
}

/// Like [`monitor_args_in_rust`], for arguments without machines.
pub(crate) fn spec_args_in_rust(
    core: &CoreProgram,
    mon_ir: &p_ir::IrMachine,
    args: &[LockstepVal],
    crate_name: &str,
) -> Result<String, String> {
    monitor_args_in_rust(core, mon_ir, args, crate_name, &LockstepMachines::default())
}

fn build_monitor_rust_harness(
    core: &CoreProgram,
    mon_ir: &p_ir::IrMachine,
    args: &[LockstepVal],
    crate_name: &str,
    ids: &LockstepMachines,
    events: &[LockstepEvent],
) -> Result<String, String> {
    let mon_struct = format!("{}Monitor", to_upper_ident(&mon_ir.name));
    let mut h = String::new();
    let _ = writeln!(h, "#![forbid(unsafe_code)]");
    let _ = writeln!(h, "#![allow(unused, non_snake_case)]");
    let _ = writeln!(h, "use {crate_name}::monitors::{mon_struct};");
    let _ = writeln!(
        h,
        "use {crate_name}::types::{{Event, MachineId, PAny, PEnum, PFloat, StepError}};"
    );
    h.push('\n');

    write_json_escape_helper(&mut h);
    write_error_tag_helper(&mut h);
    write_field_collector(
        &mut h,
        core,
        mon_ir,
        crate_name,
        "collect_fields",
        &mon_struct,
    );

    h.push_str("fn emit_mstep(step: usize, state: &str, is_hot: bool, is_cold: bool, fields: &[(String, String)], err: Option<&str>) {\n");
    h.push_str(
        "    let err_json = match err { Some(e) => json_str(e), None => \"null\".to_string() };\n",
    );
    h.push_str("    println!(\"{{\\\"kind\\\":\\\"mstep\\\",\\\"step\\\":{step},\\\"state\\\":{},\\\"is_hot\\\":{is_hot},\\\"is_cold\\\":{is_cold},\\\"fields\\\":{},\\\"error\\\":{err_json}}}\", json_str(state), json_kv_array(fields));\n");
    h.push_str("}\n\n");

    h.push_str("fn main() {\n");
    let args = monitor_args_in_rust(core, mon_ir, args, crate_name, ids)?;
    let _ = writeln!(h, "    let mut mon = {mon_struct}::new({args});");
    h.push_str("    if let Some(ref err) = mon.init_error {\n");
    h.push_str("        emit_mstep(0, mon.current_state_name(), mon.is_hot(), mon.is_cold(), &collect_fields(&mon), Some(err_tag(err)));\n");
    h.push_str("        return;\n");
    h.push_str("    }\n");
    h.push_str("    emit_mstep(0, mon.current_state_name(), mon.is_hot(), mon.is_cold(), &collect_fields(&mon), None);\n");

    let event_exprs = build_event_expr_list(core, crate_name, ids, events)?;
    h.push_str("    let events: Vec<Event> = vec![\n");
    for expr in event_exprs {
        let _ = writeln!(h, "        {expr},");
    }
    h.push_str("    ];\n");
    h.push_str("    for (idx, ev) in events.iter().enumerate() {\n");
    h.push_str("        let step_no = idx + 1;\n");
    h.push_str("        match mon.on_event(ev) {\n");
    h.push_str("            Ok(()) => emit_mstep(step_no, mon.current_state_name(), mon.is_hot(), mon.is_cold(), &collect_fields(&mon), None),\n");
    h.push_str("            Err(err) => {\n");
    h.push_str("                emit_mstep(step_no, mon.current_state_name(), mon.is_hot(), mon.is_cold(), &collect_fields(&mon), Some(err_tag(&err)));\n");
    h.push_str("                break;\n");
    h.push_str("            }\n");
    h.push_str("        }\n");
    h.push_str("    }\n");
    h.push_str("}\n");

    Ok(h)
}

fn write_error_tag_helper(h: &mut String) {
    h.push_str("fn err_tag(err: &StepError) -> &'static str {\n");
    h.push_str("    match err {\n");
    h.push_str("        StepError::AssertionFailed(_) => \"AssertionFailed\",\n");
    h.push_str("        StepError::UnhandledEvent { .. } => \"UnhandledEvent\",\n");
    h.push_str("        StepError::InvalidOperation(_) => \"InvalidOperation\",\n");
    h.push_str("        StepError::AssumptionFailed(_) => \"AssumptionFailed\",\n");
    h.push_str("        StepError::NullTarget => \"NullTarget\",\n");
    h.push_str("    }\n");
    h.push_str("}\n\n");
}

fn write_event_payload_formatter(h: &mut String, core: &CoreProgram, crate_name: &str) {
    h.push_str("fn format_event_payload(ev: &Event) -> String {\n");
    h.push_str("    match ev {\n");
    h.push_str("        Event::Null => \"null\".to_string(),\n");
    h.push_str("        Event::Halt => \"null\".to_string(),\n");
    for ev in &core.events {
        if ev.id == EVENT_NULL || ev.id == EVENT_HALT || ev.is_builtin || ev.is_ghost {
            continue;
        }
        let variant = to_upper_ident(&ev.name);
        if matches!(ev.payload, PType::Null) {
            let _ = writeln!(h, "        Event::{variant} => \"null\".to_string(),");
        } else {
            let expr = format_rust_val_expr("p", &ev.payload, core, crate_name);
            let _ = writeln!(h, "        Event::{variant}(p) => {expr},");
        }
    }
    h.push_str("    }\n");
    h.push_str("}\n\n");
}

fn write_new_machine_formatter(h: &mut String, core: &CoreProgram, crate_name: &str) {
    h.push_str("fn format_new_machine(m: &NewMachine) -> String {\n");
    h.push_str("    match m {\n");
    for iface in &core.interfaces {
        let variant = to_upper_ident(&iface.name);
        if matches!(iface.payload, PType::Null) {
            let _ = writeln!(h, "        NewMachine::{variant} => \"null\".to_string(),");
        } else {
            let expr = format_rust_val_expr("p", &iface.payload, core, crate_name);
            let _ = writeln!(h, "        NewMachine::{variant}(p) => {expr},");
        }
    }
    h.push_str("    }\n");
    h.push_str("}\n\n");
}

fn format_rust_val_expr(binding: &str, ty: &PType, core: &CoreProgram, crate_name: &str) -> String {
    match ty {
        PType::Null => "\"null\".to_string()".to_string(),
        PType::Bool
        | PType::Int
        | PType::Float
        | PType::String
        | PType::Any
        | PType::Data
        | PType::Event
        | PType::EventInstance(_) => {
            format!("format!(\"{{}}\", {binding})")
        }
        PType::Enum(eid) => {
            if let Some(en) = core.enums.get(eid.0 as usize) {
                let enum_ty = format!("{crate_name}::types::{}", to_upper_ident(&en.name));
                let arms: Vec<String> = en
                    .elements
                    .iter()
                    .map(|(vname, _)| {
                        format!(
                            "{enum_ty}::{} => {:?}.to_string()",
                            to_upper_ident(vname),
                            vname.as_str()
                        )
                    })
                    .collect();
                format!(
                    "{{ let __ev = &{binding}; match __ev {{ {} }} }}",
                    arms.join(", ")
                )
            } else {
                format!("format!(\"{{:?}}\", {binding})")
            }
        }
        PType::Machine | PType::NamedMachine(_) | PType::Interface(_) | PType::EventSet(_) => {
            format!(
                "{{ let __m = &{binding}; if __m.0 == 0 {{ \"null\".to_string() }} else {{ format!(\"machine({{}})\", __m.0) }} }}"
            )
        }
        PType::Option(inner) => {
            let inner_expr = format_rust_val_expr("__ov", inner, core, crate_name);
            format!(
                "{{ let __opt = &{binding}; match __opt {{ None => \"null\".to_string(), Some(__ov) => {inner_expr} }} }}"
            )
        }
        PType::Seq(inner) => {
            let inner_expr = format_rust_val_expr("__sv", inner, core, crate_name);
            format!(
                "format!(\"[{{}}]\", {binding}.iter().map(|__sv| {inner_expr}).collect::<Vec<_>>().join(\", \"))"
            )
        }
        PType::Set(inner) => {
            let inner_expr = format_rust_val_expr("__sv", inner, core, crate_name);
            format!(
                "format!(\"{{{{{{}}}}}}\", {binding}.iter().map(|__sv| {inner_expr}).collect::<Vec<_>>().join(\", \"))"
            )
        }
        PType::Map(kty, vty) => {
            let k_expr = format_rust_val_expr("__mk", kty, core, crate_name);
            let v_expr = format_rust_val_expr("__mv", vty, core, crate_name);
            format!(
                "format!(\"{{{{{{}}}}}}\", {binding}.iter().map(|(__mk, __mv)| format!(\"{{}}: {{}}\", {k_expr}, {v_expr})).collect::<Vec<_>>().join(\", \"))"
            )
        }
        PType::Tuple(elems) => {
            let items: Vec<String> = elems
                .iter()
                .enumerate()
                .map(|(idx, ety)| {
                    format_rust_val_expr(&format!("__tup.{idx}"), ety, core, crate_name)
                })
                .collect();
            if items.is_empty() {
                "\"()\".to_string()".to_string()
            } else {
                format!(
                    "{{ let __tup = &{binding}; format!(\"({{}})\", [{}].join(\", \")) }}",
                    items.join(", ")
                )
            }
        }
        PType::NamedTuple(fields) => {
            let mut items = Vec::with_capacity(fields.len());
            for (fname, fty) in fields {
                let rname = sanitize_ident(fname);
                let val_expr =
                    format_rust_val_expr(&format!("__nt.{rname}"), fty, core, crate_name);
                items.push(format!("format!(\"{fname} = {{}}\", {val_expr})"));
            }
            if items.is_empty() {
                "\"()\".to_string()".to_string()
            } else {
                format!(
                    "{{ let __nt = &{binding}; format!(\"({{}})\", [{}].join(\", \")) }}",
                    items.join(", ")
                )
            }
        }
        _ => format!("format!(\"{{:?}}\", {binding})"),
    }
}

fn build_event_expr_list(
    core: &CoreProgram,
    crate_name: &str,
    ids: &LockstepMachines,
    events: &[LockstepEvent],
) -> Result<Vec<String>, String> {
    events
        .iter()
        .map(|ev| {
            let bare = bare_event_expr(core, &ev.event_name)?;
            if !bare.contains('(') {
                return Ok(bare);
            }
            let payload = ev.payload.to_pany_expr(core, crate_name, ids)?;
            Ok(format!(
                "{bare}.with_payload({payload}).expect(\"event payload\")"
            ))
        })
        .collect()
}

fn parse_json_kv_fields(val: &serde_json::Value) -> Result<Vec<(String, String)>, String> {
    let arr = val
        .as_array()
        .ok_or_else(|| format!("expected fields array in JSON line, got {val}"))?;
    let mut out = Vec::with_capacity(arr.len());
    for pair in arr {
        let items = pair
            .as_array()
            .filter(|a| a.len() == 2)
            .ok_or_else(|| format!("expected [k, v] field pair, got {pair}"))?;
        let k = items[0]
            .as_str()
            .ok_or_else(|| format!("field key not string: {}", items[0]))?;
        let v = items[1]
            .as_str()
            .ok_or_else(|| format!("field val not string: {}", items[1]))?;
        out.push((k.to_string(), v.to_string()));
    }
    Ok(out)
}

/// Reads the harness output back, by case.
fn parse_machine_stdout(stdout: &str) -> Result<BTreeMap<usize, Vec<MachineStepSnapshot>>, String> {
    let mut out: BTreeMap<usize, Vec<MachineStepSnapshot>> = BTreeMap::new();
    for line in stdout.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with('{') {
            continue;
        }
        let v: serde_json::Value = serde_json::from_str(trimmed)
            .map_err(|e| format!("malformed machine step JSON '{trimmed}': {e}"))?;
        if v.get("kind").and_then(|k| k.as_str()) != Some("step") {
            continue;
        }
        let step_index = v["step"]
            .as_u64()
            .ok_or_else(|| format!("missing step in '{trimmed}'"))?
            as usize;
        let state = v["state"]
            .as_str()
            .ok_or_else(|| format!("missing state in '{trimmed}'"))?
            .to_string();
        let halted = v["halted"]
            .as_bool()
            .ok_or_else(|| format!("missing halted in '{trimmed}'"))?;
        let strings = |key: &str| -> Result<Vec<String>, String> {
            v[key]
                .as_array()
                .ok_or_else(|| format!("missing {key} in '{trimmed}'"))?
                .iter()
                .map(|e| {
                    e.as_str()
                        .map(str::to_string)
                        .ok_or_else(|| format!("{e} in {key} is not a string"))
                })
                .collect()
        };
        let effects = strings("effects")?;
        let possible = strings("possible")?;
        let fields = parse_json_kv_fields(&v["fields"])?;
        let error = v["error"].as_str().map(str::to_string);
        let case = v["case"]
            .as_u64()
            .ok_or_else(|| format!("missing case in '{trimmed}'"))? as usize;
        out.entry(case).or_default().push(MachineStepSnapshot {
            step_index,
            state,
            halted,
            effects,
            fields,
            possible,
            error,
        });
    }
    Ok(out)
}

fn parse_monitor_stdout(stdout: &str) -> Result<Vec<MonitorStepSnapshot>, String> {
    let mut out = Vec::new();
    for line in stdout.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with('{') {
            continue;
        }
        let v: serde_json::Value = serde_json::from_str(trimmed)
            .map_err(|e| format!("malformed monitor step JSON '{trimmed}': {e}"))?;
        if v.get("kind").and_then(|k| k.as_str()) != Some("mstep") {
            continue;
        }
        let step_index = v["step"]
            .as_u64()
            .ok_or_else(|| format!("missing step in '{trimmed}'"))?
            as usize;
        let state = v["state"]
            .as_str()
            .ok_or_else(|| format!("missing state in '{trimmed}'"))?
            .to_string();
        let is_hot = v["is_hot"]
            .as_bool()
            .ok_or_else(|| format!("missing is_hot in '{trimmed}'"))?;
        let is_cold = v["is_cold"]
            .as_bool()
            .ok_or_else(|| format!("missing is_cold in '{trimmed}'"))?;
        let fields = parse_json_kv_fields(&v["fields"])?;
        let error = v["error"].as_str().map(str::to_string);
        out.push(MonitorStepSnapshot {
            step_index,
            state,
            is_hot,
            is_cold,
            fields,
            error,
        });
    }
    Ok(out)
}

pub(crate) fn sanitize_ident(raw: &str) -> String {
    let mut s: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if s.is_empty() || s.as_bytes()[0].is_ascii_digit() {
        s.insert_str(0, "p_");
    }
    if is_rust_keyword(&s) {
        s.insert_str(0, "p_");
    }
    s
}

pub(crate) fn to_upper_ident(raw: &str) -> String {
    let mut s: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if s.is_empty() || s.as_bytes()[0].is_ascii_digit() {
        s.insert(0, 'P');
    } else if s.as_bytes()[0].is_ascii_lowercase() {
        let upper = (s.as_bytes()[0] as char).to_ascii_uppercase();
        s.replace_range(0..1, &upper.to_string());
    }
    if is_rust_keyword(&s) {
        s.insert(0, 'P');
    }
    s
}

pub(crate) fn sanitize_crate_name(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_underscore = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_underscore = false;
        } else if !prev_underscore && !out.is_empty() {
            out.push('_');
            prev_underscore = true;
        }
    }
    while out.ends_with('_') {
        out.pop();
    }
    if out.is_empty() || out.as_bytes()[0].is_ascii_digit() {
        out.insert_str(0, "p_");
    }
    out
}

fn is_rust_keyword(s: &str) -> bool {
    matches!(
        s,
        "as" | "async"
            | "await"
            | "break"
            | "const"
            | "continue"
            | "crate"
            | "dyn"
            | "else"
            | "enum"
            | "extern"
            | "false"
            | "fn"
            | "for"
            | "gen"
            | "if"
            | "impl"
            | "in"
            | "let"
            | "loop"
            | "match"
            | "mod"
            | "move"
            | "mut"
            | "pub"
            | "ref"
            | "return"
            | "self"
            | "Self"
            | "static"
            | "struct"
            | "super"
            | "trait"
            | "true"
            | "type"
            | "unsafe"
            | "use"
            | "where"
            | "while"
    )
}
