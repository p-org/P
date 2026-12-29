//! Oracle A: `p-vm` <-> `p-rust-emit` lockstep differential oracle.
//!
//! Compiles P programs via `p_rust_emit::emit_rust` + live `rustc --edition 2024 -D warnings`
//! and asserts 100% step-by-step behavioral equality (state transitions, scalar field values,
//! emitted effects, halted status, and runtime errors) between `p-vm` and the compiled native
//! Rust state machines and monitors.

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
    Unit,
    Bool(bool),
    Int(i64),
    String(String),
    Enum {
        enum_name: String,
        variant: String,
    },
    /// Deterministic sink machine instance (`MachineId` synced between `p-vm` and Rust).
    MachineSink,
    /// Named tuple payload (`(field1 = v1, field2 = v2)`).
    NamedTuple(Vec<(String, LockstepVal)>),
}

impl LockstepVal {
    /// Formats this value as a P expression for the synthetic `p-vm` driver.
    pub fn to_p_expr(&self, sink_var: &str) -> String {
        match self {
            LockstepVal::Unit => String::new(),
            LockstepVal::Bool(b) => b.to_string(),
            LockstepVal::Int(i) => i.to_string(),
            LockstepVal::String(s) => format!("{s:?}"),
            LockstepVal::Enum { variant, .. } => variant.clone(),
            LockstepVal::MachineSink => sink_var.to_string(),
            LockstepVal::NamedTuple(fields) => {
                let mut parts = Vec::with_capacity(fields.len());
                for (k, v) in fields {
                    parts.push(format!("{k} = {}", v.to_p_expr(sink_var)));
                }
                if parts.len() == 1 {
                    format!("({},)", parts[0])
                } else {
                    format!("({})", parts.join(", "))
                }
            }
        }
    }

    /// Formats this value as a Rust expression matching `p-rust-emit` generated types.
    pub fn to_rust_expr(
        &self,
        crate_name: &str,
        expected_ty: &PType,
        payload_struct_hint: Option<&str>,
        sink_id: u64,
    ) -> String {
        match self {
            LockstepVal::Unit => "()".to_string(),
            LockstepVal::Bool(b) => b.to_string(),
            LockstepVal::Int(i) => format!("{i}i64"),
            LockstepVal::String(s) => format!("String::from({s:?})"),
            LockstepVal::Enum { enum_name, variant } => {
                format!(
                    "{crate_name}::types::{}::{}",
                    to_upper_ident(enum_name),
                    to_upper_ident(variant)
                )
            }
            LockstepVal::MachineSink => {
                format!("{crate_name}::types::MachineId({sink_id}u64)")
            }
            LockstepVal::NamedTuple(fields) => {
                let struct_name = payload_struct_hint
                    .map(str::to_string)
                    .unwrap_or_else(|| "Record".to_string());
                let field_tys: Vec<(&str, &PType)> = match expected_ty {
                    PType::NamedTuple(fs) => fs.iter().map(|(n, t)| (n.as_str(), t)).collect(),
                    _ => Vec::new(),
                };
                let mut parts = Vec::with_capacity(fields.len());
                for (k, v) in fields {
                    let fty = field_tys
                        .iter()
                        .find(|(n, _)| *n == k.as_str())
                        .map(|(_, t)| *t)
                        .unwrap_or(&PType::Null);
                    let rfield = sanitize_ident(k);
                    parts.push(format!(
                        "{rfield}: {}",
                        v.to_rust_expr(crate_name, fty, None, sink_id)
                    ));
                }
                format!(
                    "{crate_name}::types::{struct_name} {{ {} }}",
                    parts.join(", ")
                )
            }
        }
    }

    /// Converts this value into a JSON payload matching `p-observe-core::EventRecord`.
    pub fn to_json_payload(&self, sink_id: u64) -> serde_json::Value {
        match self {
            LockstepVal::Unit => serde_json::Value::Null,
            LockstepVal::Bool(b) => serde_json::Value::Bool(*b),
            LockstepVal::Int(i) => serde_json::json!(*i),
            LockstepVal::String(s) => serde_json::Value::String(s.clone()),
            LockstepVal::Enum { variant, .. } => serde_json::Value::String(variant.clone()),
            LockstepVal::MachineSink => serde_json::json!(sink_id),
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

/// Per-step observable snapshot for a deterministic P state machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MachineStepSnapshot {
    pub step_index: usize,
    pub state: String,
    pub halted: bool,
    pub effects: Vec<String>,
    pub fields: Vec<(String, String)>,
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
    pub ended_with_error: Option<String>,
}

/// Emits a Sans-I/O Rust crate via `p_rust_emit::emit_rust` and compiles it with
/// `rustc --edition 2024 --crate-type lib -D warnings` inside `dir`.
pub fn emit_and_compile_rust_lib(
    core: &CoreProgram,
    crate_name: &str,
    dir: &Path,
) -> Result<(EmittedRust, PathBuf), String> {
    let emitted = emit_rust(
        core,
        &RustEmitOptions {
            crate_name: Some(crate_name.to_string()),
            emit_machines: true,
            emit_monitors: true,
            p_observe_core_path: None,
        },
    )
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
    let base_core = compile_p_to_core(tag, p_src)?;
    let target_ir = base_core
        .machines
        .iter()
        .find(|m| m.kind == MachineKind::Machine && m.name == machine_name)
        .ok_or_else(|| format!("machine '{machine_name}' not found in '{tag}'"))?;

    // 1. Run `p-vm` with a deterministic synthetic driver feeding the exact event sequence.
    let (vm_steps, target_id, sink_id) =
        run_machine_in_vm(tag, p_src, &base_core, machine_name, events)?;

    // 2. Emit Sans-I/O Rust crate, compile with `rustc --edition 2024 -D warnings`, run harness.
    let tmp = TempDirGuard::new(&format!("mach_{tag}"))?;
    let crate_name = sanitize_crate_name(&format!("lockstep_{tag}"));
    let (emitted, rlib_path) = emit_and_compile_rust_lib(&base_core, &crate_name, &tmp.path)?;
    let harness_src = build_machine_rust_harness(
        &base_core,
        target_ir,
        &emitted.crate_name,
        target_id.0 as u64,
        sink_id.0 as u64,
        events,
    )?;
    let stdout = compile_and_run_harness(&tmp.path, &emitted.crate_name, &rlib_path, &harness_src)?;
    let rust_steps = parse_machine_stdout(&stdout)?;

    if vm_steps != rust_steps {
        return Err(format!(
            "p-vm <-> p-rust-emit LOCKSTEP MISMATCH for machine '{machine_name}' in '{tag}':\n--- p-vm ({} steps) ---\n{:#?}\n--- p-rust-emit ({} steps) ---\n{:#?}",
            vm_steps.len(),
            vm_steps,
            rust_steps.len(),
            rust_steps
        ));
    }

    let ended_with_error = vm_steps.last().and_then(|s| s.error.clone());
    Ok(LockstepReport {
        target_name: machine_name.to_string(),
        steps_compared: vm_steps.len(),
        ended_with_error,
    })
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
    let base_core = compile_p_to_core(tag, p_src)?;
    let mon_ir = base_core
        .machines
        .iter()
        .find(|m| {
            matches!(m.kind, MachineKind::Spec | MachineKind::Scenario) && m.name == monitor_name
        })
        .ok_or_else(|| format!("spec/scenario monitor '{monitor_name}' not found in '{tag}'"))?;

    // 1. Run in `p-vm` `Runtime` via synthetic `announce` driver.
    let (vm_steps, sink_id) = run_monitor_in_vm(tag, p_src, monitor_name, events)?;

    // 2. Run in `p-observe-core::VmMonitor`.
    let base_code = compile_program(&base_core)
        .map_err(|diags| format!("p-vm compile failed for '{tag}': {diags:?}"))?;
    let obs_steps = run_monitor_in_vm_observe(base_code, monitor_name, events, sink_id.0 as u64)?;

    // 3. Emit + compile + execute native Rust monitor with `rustc --edition 2024 -D warnings`.
    let tmp = TempDirGuard::new(&format!("mon_{tag}"))?;
    let crate_name = sanitize_crate_name(&format!("lockstep_mon_{tag}"));
    let (emitted, rlib_path) = emit_and_compile_rust_lib(&base_core, &crate_name, &tmp.path)?;
    let harness_src = build_monitor_rust_harness(
        &base_core,
        mon_ir,
        &emitted.crate_name,
        sink_id.0 as u64,
        events,
    )?;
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
    if vm_obs_proj != obs_steps {
        return Err(format!(
            "p-vm <-> p-observe-core VmMonitor MISMATCH for '{monitor_name}' in '{tag}':\n--- p-vm ---\n{:#?}\n--- VmMonitor ---\n{:#?}",
            vm_obs_proj, obs_steps
        ));
    }

    let ended_with_error = vm_steps.last().and_then(|s| s.error.clone());
    Ok(LockstepReport {
        target_name: monitor_name.to_string(),
        steps_compared: vm_steps.len(),
        ended_with_error,
    })
}

pub(crate) fn compile_p_to_core(name: &str, src: &str) -> Result<CoreProgram, String> {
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

fn run_machine_in_vm(
    tag: &str,
    p_src: &str,
    base_core: &CoreProgram,
    machine_name: &str,
    events: &[LockstepEvent],
) -> Result<
    (
        Vec<MachineStepSnapshot>,
        MachineInstanceId,
        MachineInstanceId,
    ),
    String,
> {
    let mut wrapper = String::from(p_src);
    wrapper.push_str("\n\n// --- Synthetic lockstep driver ---\n");
    wrapper.push_str("event __eLockstepNext;\n");
    wrapper.push_str("machine __LockstepSink { start state Sink {} }\n");
    wrapper.push_str("machine __LockstepDriver {\n");
    let _ = writeln!(wrapper, "    var target: {machine_name};");
    wrapper.push_str("    var sink: __LockstepSink;\n");
    wrapper.push_str("    var stepIdx: int;\n");
    wrapper.push_str("    start state Drive {\n");
    wrapper.push_str("        entry {\n");
    wrapper.push_str("            sink = new __LockstepSink();\n");
    let _ = writeln!(wrapper, "            target = new {machine_name}();");
    if !events.is_empty() {
        wrapper.push_str("            send this, __eLockstepNext;\n");
    }
    wrapper.push_str("        }\n");
    wrapper.push_str("        on __eLockstepNext do {\n");
    for (i, ev) in events.iter().enumerate() {
        let kw = if i == 0 { "if" } else { "else if" };
        let _ = writeln!(wrapper, "            {kw} (stepIdx == {i}) {{");
        let _ = writeln!(wrapper, "                stepIdx = {};", i + 1);
        let p_payload = ev.payload.to_p_expr("sink");
        if p_payload.is_empty() {
            let _ = writeln!(wrapper, "                send target, {};", ev.event_name);
        } else {
            let _ = writeln!(
                wrapper,
                "                send target, {}, {p_payload};",
                ev.event_name
            );
        }
        if i + 1 < events.len() {
            wrapper.push_str("                send this, __eLockstepNext;\n");
        }
        wrapper.push_str("            }");
    }
    wrapper.push_str("\n        }\n");
    wrapper.push_str("    }\n");
    wrapper.push_str("}\n");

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
        RuntimeConfig {
            yield_on_comm: false,
            ..RuntimeConfig::default()
        },
        Some(TraceRecorder::new("__LockstepMachineTest")),
        None,
    )
    .map_err(|e| format!("failed to init lockstep VM runtime: {e:?}"))?;

    // Step 0a: run __LockstepDriver's start entry to instantiate sink & target.
    let driver_id = find_instance_by_name(&rt, "__LockstepDriver")?;
    rt.step(StepAction::RunActor(driver_id))
        .map_err(|e| format!("lockstep driver init failed: {e:?}"))?;
    let sink_id = find_instance_by_name(&rt, "__LockstepSink")?;
    let target_id = find_instance_by_name(&rt, machine_name)?;

    // Step 0b: execute target's start entry (`start()`).
    let mut snapshots = Vec::with_capacity(events.len() + 1);
    let trace_start = rt.trace().map_or(0, |t| t.events().len());
    let start_err = drain_actor(&mut rt, target_id);
    let start_effects = collect_actor_effects(&rt, target_id, sink_id, trace_start);
    let snap0 = snapshot_machine(&rt, &code, target_id, 0, start_effects, start_err);
    let had_err = snap0.error.is_some();
    snapshots.push(snap0);
    if had_err {
        return Ok((snapshots, target_id, sink_id));
    }

    // Steps 1..=N: send each event via driver, then drain target actor.
    for k in 0..events.len() {
        rt.step(StepAction::RunActor(driver_id))
            .map_err(|e| format!("lockstep driver step {k} failed: {e:?}"))?;
        let trace_mark = rt.trace().map_or(0, |t| t.events().len());
        let step_err = drain_actor(&mut rt, target_id);
        let effects = collect_actor_effects(&rt, target_id, sink_id, trace_mark);
        let snap = snapshot_machine(&rt, &code, target_id, k + 1, effects, step_err);
        let failed = snap.error.is_some();
        snapshots.push(snap);
        if failed {
            break;
        }
    }

    Ok((snapshots, target_id, sink_id))
}

fn run_monitor_in_vm(
    tag: &str,
    p_src: &str,
    monitor_name: &str,
    events: &[LockstepEvent],
) -> Result<(Vec<MonitorStepSnapshot>, MachineInstanceId), String> {
    let mut wrapper = String::from(p_src);
    wrapper.push_str("\n\n// --- Synthetic monitor lockstep driver ---\n");
    wrapper.push_str("event __eMonStep;\n");
    wrapper.push_str("machine __LockstepSink { start state Sink {} }\n");
    wrapper.push_str("machine __LockstepMonDriver {\n");
    wrapper.push_str("    var sink: __LockstepSink;\n");
    wrapper.push_str("    var stepIdx: int;\n");
    wrapper.push_str("    start state Drive {\n");
    wrapper.push_str("        entry {\n");
    wrapper.push_str("            sink = new __LockstepSink();\n");
    if !events.is_empty() {
        wrapper.push_str("            send this, __eMonStep;\n");
    }
    wrapper.push_str("        }\n");
    wrapper.push_str("        on __eMonStep do {\n");
    for (i, ev) in events.iter().enumerate() {
        let kw = if i == 0 { "if" } else { "else if" };
        let _ = writeln!(wrapper, "            {kw} (stepIdx == {i}) {{");
        let _ = writeln!(wrapper, "                stepIdx = {};", i + 1);
        let p_payload = ev.payload.to_p_expr("sink");
        if p_payload.is_empty() {
            let _ = writeln!(wrapper, "                announce {};", ev.event_name);
        } else {
            let _ = writeln!(
                wrapper,
                "                announce {}, {p_payload};",
                ev.event_name
            );
        }
        if i + 1 < events.len() {
            wrapper.push_str("                send this, __eMonStep;\n");
        }
        wrapper.push_str("            }");
    }
    wrapper.push_str("\n        }\n");
    wrapper.push_str("    }\n");
    wrapper.push_str("}\n");
    let _ = writeln!(
        wrapper,
        "test __LockstepMonTest [main=__LockstepMonDriver]: assert {monitor_name} in {{ __LockstepMonDriver, __LockstepSink }};"
    );

    let full_core = compile_p_to_core(&format!("{tag}_mon_vm_driver"), &wrapper)?;
    let code = compile_program(&full_core)
        .map_err(|diags| format!("p-vm compile failed for monitor driver '{tag}': {diags:?}"))?;
    let (plan_idx, _) = code
        .plan_by_name("__LockstepMonTest")
        .ok_or_else(|| "missing synthetic plan __LockstepMonTest".to_string())?;
    let reg = Arc::new(ForeignRegistry::new());
    let mut rt = Runtime::new_with_config(
        Arc::clone(&code),
        plan_idx,
        reg,
        RuntimeConfig {
            yield_on_comm: false,
            ..RuntimeConfig::default()
        },
    )
    .map_err(|e| format!("failed to init monitor lockstep VM runtime: {e:?}"))?;

    let driver_id = find_instance_by_name(&rt, "__LockstepMonDriver")?;
    rt.step(StepAction::RunActor(driver_id))
        .map_err(|e| format!("monitor driver init failed: {e:?}"))?;
    let sink_id = find_instance_by_name(&rt, "__LockstepSink")?;

    let mut snapshots = Vec::with_capacity(events.len() + 1);
    snapshots.push(snapshot_monitor(&rt, &code, monitor_name, 0, None)?);

    for k in 0..events.len() {
        let step_err = rt.step(StepAction::RunActor(driver_id)).err();
        let snap = snapshot_monitor(&rt, &code, monitor_name, k + 1, step_err)?;
        let failed = snap.error.is_some();
        snapshots.push(snap);
        if failed {
            break;
        }
    }

    Ok((snapshots, sink_id))
}

fn run_monitor_in_vm_observe(
    code: Arc<Code>,
    monitor_name: &str,
    events: &[LockstepEvent],
    sink_id: u64,
) -> Result<Vec<(usize, String, Option<String>)>, String> {
    let factory = VmMonitorFactory::from_code(
        code,
        &[monitor_name.to_string()],
        Arc::new(ForeignRegistry::new()),
    )?;
    let mut mons = factory.instantiate();
    let mon = mons
        .first_mut()
        .ok_or_else(|| format!("VmMonitorFactory did not instantiate '{monitor_name}'"))?;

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

fn drain_actor(rt: &mut Runtime, actor: MachineInstanceId) -> Option<VmError> {
    let mut guard = 0usize;
    while rt.enabled_actions().contains(&StepAction::RunActor(actor)) {
        guard += 1;
        if guard > 256 {
            return Some(VmError::InvalidOperation(
                "actor drain loop exceeded 256 consecutive steps".to_string(),
            ));
        }
        if let Err(err) = rt.step(StepAction::RunActor(actor)) {
            return Some(err);
        }
    }
    None
}

fn normalize_target_id(id: u64, target_id: u64, sink_id: u64) -> String {
    if id == target_id {
        "self".to_string()
    } else if id == sink_id {
        "sink".to_string()
    } else {
        format!("machine({id})")
    }
}

fn collect_actor_effects(
    rt: &Runtime,
    actor: MachineInstanceId,
    sink_id: MachineInstanceId,
    from_idx: usize,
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
                let tgt = normalize_target_id(target.0 as u64, actor.0 as u64, sink_id.0 as u64);
                out.push(format!("Send({tgt}, {event_name}, {payload})"));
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
                ..
            } if *c == actor => {
                out.push(format!("Create({machine_name})"));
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

    let error = err.as_ref().map(vm_error_tag);
    // On error, clear partial effects since Rust `step()` returns `Err` without partial effects.
    let effects = if error.is_some() { Vec::new() } else { effects };

    MachineStepSnapshot {
        step_index,
        state,
        halted: inst.halted,
        effects,
        fields,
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
        VmError::InvalidOperation(_) => "InvalidOperation".to_string(),
    }
}

fn classify_monitor_error_msg(msg: &str) -> String {
    let lower = msg.to_ascii_lowercase();
    if lower.contains("unhandled event") {
        "UnhandledEvent".to_string()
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

fn build_machine_rust_harness(
    core: &CoreProgram,
    target_ir: &p_ir::IrMachine,
    crate_name: &str,
    target_id: u64,
    sink_id: u64,
    events: &[LockstepEvent],
) -> Result<String, String> {
    let m_struct = to_upper_ident(&target_ir.name);
    let mut h = String::new();
    let _ = writeln!(h, "#![forbid(unsafe_code)]");
    let _ = writeln!(h, "use {crate_name}::machines::{m_struct};");
    let _ = writeln!(
        h,
        "use {crate_name}::types::{{Effect, Event, MachineId, StepError}};"
    );
    h.push('\n');

    write_json_escape_helper(&mut h);
    write_event_payload_formatter(&mut h, core, crate_name);
    write_error_tag_helper(&mut h);

    // Field collector for ALL comparable non-ghost fields (FA6-16).
    let mut comp_fields: Vec<(String, String, PType)> = Vec::new();
    for &vid in &target_ir.fields {
        if let Some(v) = core.vars.get(vid.0 as usize)
            && !v.is_ghost
            && is_comparable_field_type(&v.ty)
        {
            comp_fields.push((v.name.to_string(), sanitize_ident(&v.name), v.ty.clone()));
        }
    }

    let _ = writeln!(
        h,
        "fn collect_fields(m: &{m_struct}) -> Vec<(String, String)> {{"
    );
    h.push_str("    let mut parts: Vec<(String, String)> = Vec::new();\n");
    for (orig, rname, fty) in &comp_fields {
        let val_expr = format_rust_val_expr(&format!("m.{rname}"), fty, core, crate_name);
        let _ = writeln!(h, "    parts.push(({orig:?}.to_string(), {val_expr}));");
    }
    h.push_str("    parts\n}\n\n");

    let _ = writeln!(
        h,
        "fn normalize_target(id: u64) -> String {{\n\
         \x20   if id == {target_id}u64 {{ \"self\".to_string() }}\n\
         \x20   else if id == {sink_id}u64 {{ \"sink\".to_string() }}\n\
         \x20   else {{ format!(\"machine({{id}})\") }}\n\
         }}\n"
    );

    h.push_str("fn collect_effects(fx: &[Effect]) -> Vec<String> {\n");
    h.push_str("    let mut parts = Vec::new();\n");
    h.push_str("    for e in fx {\n");
    h.push_str("        match e {\n");
    h.push_str("            Effect::Send { target, event } => parts.push(format!(\"Send({}, {}, {})\", normalize_target(target.0), event.event_name(), format_event_payload(event))),\n");
    h.push_str("            Effect::Announce { event } => parts.push(format!(\"Announce({}, {})\", event.event_name(), format_event_payload(event))),\n");
    h.push_str("            Effect::Create { machine_type, .. } => parts.push(format!(\"Create({machine_type})\")),\n");
    h.push_str("            Effect::Print(msg) => parts.push(format!(\"Print({msg})\")),\n");
    h.push_str("            Effect::Halt => parts.push(\"Halt\".to_string()),\n");
    h.push_str("        }\n");
    h.push_str("    }\n");
    h.push_str("    parts\n}\n\n");

    h.push_str("fn emit_step(step: usize, state: &str, halted: bool, effects: &[String], fields: &[(String, String)], err: Option<&str>) {\n");
    h.push_str(
        "    let err_json = match err { Some(e) => json_str(e), None => \"null\".to_string() };\n",
    );
    h.push_str("    println!(\"{{\\\"kind\\\":\\\"step\\\",\\\"step\\\":{step},\\\"state\\\":{},\\\"halted\\\":{halted},\\\"effects\\\":{},\\\"fields\\\":{},\\\"error\\\":{err_json}}}\", json_str(state), json_str_array(effects), json_kv_array(fields));\n");
    h.push_str("}\n\n");

    h.push_str("fn main() {\n");
    let _ = writeln!(
        h,
        "    let mut m = {m_struct}::new(MachineId({target_id}u64));"
    );
    h.push_str("    match m.start(None) {\n");
    h.push_str("        Ok(fx) => emit_step(0, m.state.name(), m.halted, &collect_effects(&fx), &collect_fields(&m), None),\n");
    h.push_str("        Err(err) => {\n");
    h.push_str("            emit_step(0, m.state.name(), m.halted, &[], &collect_fields(&m), Some(err_tag(&err)));\n");
    h.push_str("            return;\n");
    h.push_str("        }\n");
    h.push_str("    }\n");

    let event_exprs = build_event_expr_list(core, crate_name, sink_id, events)?;
    let _ = writeln!(h, "    let events: Vec<Event> = vec![");
    for expr in event_exprs {
        let _ = writeln!(h, "        {expr},");
    }
    h.push_str("    ];\n");
    h.push_str("    for (idx, ev) in events.into_iter().enumerate() {\n");
    h.push_str("        let step_no = idx + 1;\n");
    h.push_str("        match m.step(ev) {\n");
    h.push_str("            Ok(fx) => emit_step(step_no, m.state.name(), m.halted, &collect_effects(&fx), &collect_fields(&m), None),\n");
    h.push_str("            Err(err) => {\n");
    h.push_str("                emit_step(step_no, m.state.name(), m.halted, &[], &collect_fields(&m), Some(err_tag(&err)));\n");
    h.push_str("                break;\n");
    h.push_str("            }\n");
    h.push_str("        }\n");
    h.push_str("    }\n");
    h.push_str("}\n");

    Ok(h)
}

fn build_monitor_rust_harness(
    core: &CoreProgram,
    mon_ir: &p_ir::IrMachine,
    crate_name: &str,
    sink_id: u64,
    events: &[LockstepEvent],
) -> Result<String, String> {
    let mon_struct = format!("{}Monitor", to_upper_ident(&mon_ir.name));
    let mut h = String::new();
    let _ = writeln!(h, "#![forbid(unsafe_code)]");
    let _ = writeln!(h, "use {crate_name}::monitors::{mon_struct};");
    let _ = writeln!(h, "use {crate_name}::types::{{Event, StepError}};");
    h.push('\n');

    write_json_escape_helper(&mut h);
    write_error_tag_helper(&mut h);

    let mut comp_fields: Vec<(String, String, PType)> = Vec::new();
    for &vid in &mon_ir.fields {
        if let Some(v) = core.vars.get(vid.0 as usize)
            && !v.is_ghost
            && is_comparable_field_type(&v.ty)
        {
            comp_fields.push((v.name.to_string(), sanitize_ident(&v.name), v.ty.clone()));
        }
    }

    let _ = writeln!(
        h,
        "fn collect_fields(m: &{mon_struct}) -> Vec<(String, String)> {{"
    );
    h.push_str("    let mut parts: Vec<(String, String)> = Vec::new();\n");
    for (orig, rname, fty) in &comp_fields {
        let val_expr = format_rust_val_expr(&format!("m.{rname}"), fty, core, crate_name);
        let _ = writeln!(h, "    parts.push(({orig:?}.to_string(), {val_expr}));");
    }
    h.push_str("    parts\n}\n\n");

    h.push_str("fn emit_mstep(step: usize, state: &str, is_hot: bool, is_cold: bool, fields: &[(String, String)], err: Option<&str>) {\n");
    h.push_str(
        "    let err_json = match err { Some(e) => json_str(e), None => \"null\".to_string() };\n",
    );
    h.push_str("    println!(\"{{\\\"kind\\\":\\\"mstep\\\",\\\"step\\\":{step},\\\"state\\\":{},\\\"is_hot\\\":{is_hot},\\\"is_cold\\\":{is_cold},\\\"fields\\\":{},\\\"error\\\":{err_json}}}\", json_str(state), json_kv_array(fields));\n");
    h.push_str("}\n\n");

    h.push_str("fn main() {\n");
    let _ = writeln!(h, "    let mut mon = {mon_struct}::new();");
    h.push_str("    if let Some(ref err) = mon.init_error {\n");
    h.push_str("        emit_mstep(0, mon.current_state_name(), mon.is_hot(), mon.is_cold(), &collect_fields(&mon), Some(err_tag(err)));\n");
    h.push_str("        return;\n");
    h.push_str("    }\n");
    h.push_str("    emit_mstep(0, mon.current_state_name(), mon.is_hot(), mon.is_cold(), &collect_fields(&mon), None);\n");

    let event_exprs = build_event_expr_list(core, crate_name, sink_id, events)?;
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

fn format_rust_val_expr(binding: &str, ty: &PType, core: &CoreProgram, crate_name: &str) -> String {
    match ty {
        PType::Null => "\"null\".to_string()".to_string(),
        PType::Bool | PType::Int | PType::Float | PType::String => {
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
            format!("{{ let __m = &{binding}; format!(\"machine({{}})\", __m.0) }}")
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

pub(crate) fn build_event_expr_list(
    core: &CoreProgram,
    crate_name: &str,
    sink_id: u64,
    events: &[LockstepEvent],
) -> Result<Vec<String>, String> {
    let mut out = Vec::with_capacity(events.len());
    for ev in events {
        if ev.event_name == "halt" {
            out.push("Event::Halt".to_string());
            continue;
        }
        let ir_ev = core
            .events
            .iter()
            .find(|e| e.name == ev.event_name && !e.is_ghost)
            .ok_or_else(|| format!("event '{}' not found in CoreProgram", ev.event_name))?;
        let variant = to_upper_ident(&ir_ev.name);
        if matches!(ir_ev.payload, PType::Null) {
            out.push(format!("Event::{variant}"));
        } else {
            let hint = format!("{variant}Payload");
            let val_expr =
                ev.payload
                    .to_rust_expr(crate_name, &ir_ev.payload, Some(&hint), sink_id);
            out.push(format!("Event::{variant}({val_expr})"));
        }
    }
    Ok(out)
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

fn parse_machine_stdout(stdout: &str) -> Result<Vec<MachineStepSnapshot>, String> {
    let mut out = Vec::new();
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
        let effects = v["effects"]
            .as_array()
            .ok_or_else(|| format!("missing effects in '{trimmed}'"))?
            .iter()
            .map(|e| {
                e.as_str()
                    .map(str::to_string)
                    .ok_or_else(|| format!("non-string effect {e}"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let fields = parse_json_kv_fields(&v["fields"])?;
        let error = v["error"].as_str().map(str::to_string);
        out.push(MachineStepSnapshot {
            step_index,
            state,
            halted,
            effects,
            fields,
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
