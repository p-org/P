//! Oracle B: `PObserve` cross-engine differential oracle.
//!
//! Drives identical JSONL event streams (passing and violating, partitioned across multiple
//! keys) through:
//! 1. `p-vm`-backed `VmMonitorFactory` + `ParallelObserveEngine` with `workers: 1`,
//! 2. `p-vm`-backed `VmMonitorFactory` + `ParallelObserveEngine` with `workers: 4`, and
//! 3. Compiled native Rust monitors emitted by `p_rust_emit::emit_rust` and compiled live with
//!    `rustc --edition 2024 -D warnings`,
//!
//! asserting 100% equality on `ok`, `events_processed`, `partitions`, violation count,
//! failing `(partition, event_index, monitor, state, event)` tuples, and end-of-stream
//! `HotAtEnd` / `ScenarioSatisfied` / `ScenarioUnsatisfied` verdicts.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::Arc;

use p_ir::CoreProgram;
use p_ir::p_sema::MachineKind;
use p_ir::p_sema::hir::{EVENT_HALT, EVENT_NULL};
use p_ir::p_sema::ty::PType;
use p_observe_core::{
    EventRecord, MonitorVerdict, ObserveEngineConfig, ObserveReport, ParallelObserveEngine,
    VmMonitorFactory, parse_jsonl_line,
};
use p_vm::ForeignRegistry;
use p_vm::compile::compile_program;

use crate::diff_rust::{
    TempDirGuard, compile_and_run_harness, compile_p_to_core, emit_and_compile_rust_lib,
    sanitize_crate_name, sanitize_ident, to_upper_ident,
};

/// Normalized violation entry compared across `PObserve(1w)`, `PObserve(4w)`, and compiled Rust.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct NormalizedObserveError {
    pub partition: Option<String>,
    pub event_index: usize,
    pub monitor: String,
    pub state: String,
    pub event: String,
}

/// Normalized end-of-stream verdict compared across all three `PObserve` backends.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct NormalizedObserveVerdict {
    pub kind: String,
    pub partition: Option<String>,
    pub monitor: String,
    pub state: String,
}

/// Summary of a completed 3-way `PObserve` differential verification run.
#[derive(Debug, Clone)]
pub struct ObserveDiffReport {
    pub ok: bool,
    pub events_processed: usize,
    pub partitions: usize,
    pub monitors: Vec<String>,
    pub violations: Vec<NormalizedObserveError>,
    pub verdicts: Vec<NormalizedObserveVerdict>,
    pub vm_report_w1: ObserveReport,
    pub vm_report_w4: ObserveReport,
}

/// Parses a JSONL stream (ignoring blank lines) via `p_observe_core::parse_jsonl_line`.
pub fn parse_jsonl_stream(jsonl: &str) -> Result<Vec<EventRecord>, String> {
    let mut records = Vec::new();
    for (idx, line) in jsonl.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let rec = parse_jsonl_line(trimmed)
            .map_err(|e| format!("invalid JSONL on line {}: {e}", idx + 1))?;
        records.push(rec);
    }
    Ok(records)
}

/// Serializes `EventRecord`s to canonical JSONL text (one JSON object per line).
pub fn records_to_jsonl(records: &[EventRecord]) -> Result<String, String> {
    let mut out = String::new();
    for rec in records {
        let line = serde_json::to_string(rec)
            .map_err(|e| format!("failed to serialize EventRecord to JSONL: {e}"))?;
        out.push_str(&line);
        out.push('\n');
    }
    Ok(out)
}

/// Runs the full 3-way Oracle B differential check on a raw JSONL event stream:
/// `PObserve(VmMonitor, workers=1)` == `PObserve(VmMonitor, workers=4)` == `compiled Rust monitor`.
pub fn verify_observe_jsonl_differential(
    tag: &str,
    p_src: &str,
    monitor_filter: &[String],
    jsonl: &str,
) -> Result<ObserveDiffReport, String> {
    let records = parse_jsonl_stream(jsonl)?;
    verify_observe_records_differential(tag, p_src, monitor_filter, &records)
}

/// Runs the full 3-way Oracle B differential check on parsed `EventRecord`s (first round-tripping
/// through JSONL wire format so `parse_jsonl_line` is always exercised).
pub fn verify_observe_records_differential(
    tag: &str,
    p_src: &str,
    monitor_filter: &[String],
    input_records: &[EventRecord],
) -> Result<ObserveDiffReport, String> {
    // Round-trip through JSONL so wire parsing is part of the oracle.
    let jsonl = records_to_jsonl(input_records)?;
    let records = parse_jsonl_stream(&jsonl)?;

    let core = compile_p_to_core(tag, p_src)?;
    let code = compile_program(&core)
        .map_err(|diags| format!("p-vm compile failed for observe '{tag}': {diags:?}"))?;

    // 1. Run `p-vm`-backed `VmMonitorFactory` with `workers: 1`.
    let factory = VmMonitorFactory::from_code(
        Arc::clone(&code),
        monitor_filter,
        Arc::new(ForeignRegistry::new()),
    )?;
    let engine_w1 = ParallelObserveEngine::new(
        || factory.instantiate(),
        ObserveEngineConfig::default().with_workers(1),
    );
    let vm_report_w1 = engine_w1.observe_slice(&records);

    // 2. Run identical stream with `workers: 4` and small `batch_size: 2` to force sharding.
    let engine_w4 = ParallelObserveEngine::new(
        || factory.instantiate(),
        ObserveEngineConfig::default()
            .with_workers(4)
            .with_batch_size(2),
    );
    let vm_report_w4 = engine_w4.observe_slice(&records);

    if vm_report_w1 != vm_report_w4 {
        return Err(format!(
            "PObserve PARALLEL SHARDING MISMATCH (workers=1 vs workers=4) for '{tag}':\n--- workers=1 ---\n{:#?}\n--- workers=4 ---\n{:#?}",
            vm_report_w1, vm_report_w4
        ));
    }

    // 3. Emit + compile + execute compiled native Rust monitors (`rustc --edition 2024 -D warnings`).
    let selected_monitors = select_monitors(&core, monitor_filter)?;
    let tmp = TempDirGuard::new(&format!("obs_{tag}"))?;
    let crate_name = sanitize_crate_name(&format!("obs_{tag}"));
    let (emitted, rlib_path) = emit_and_compile_rust_lib(&core, &crate_name, &tmp.path)?;

    let harness_src = build_observe_rust_harness(
        &core,
        &emitted.types_rs,
        &emitted.crate_name,
        &selected_monitors,
        &records,
    )?;
    let stdout = compile_and_run_harness(&tmp.path, &emitted.crate_name, &rlib_path, &harness_src)?;
    let rust_summary = parse_observe_harness_stdout(&stdout)?;

    // 4. Compare normalized summaries across `PObserve(p-vm)` and compiled Rust monitors.
    let vm_errors = normalize_vm_errors(&vm_report_w1);
    let vm_verdicts = normalize_vm_verdicts(&vm_report_w1);

    if vm_report_w1.ok != rust_summary.ok
        || vm_report_w1.events_processed != rust_summary.events_processed
        || vm_report_w1.partitions != rust_summary.partitions
        || vm_errors != rust_summary.errors
        || vm_verdicts != rust_summary.verdicts
    {
        return Err(format!(
            "PObserve VM <-> COMPILED RUST MONITOR MISMATCH for '{tag}':\n\
             --- p-vm ObserveReport (w1 == w4) ---\n\
             ok={}, events_processed={}, partitions={}\n\
             errors={:#?}\n\
             verdicts={:#?}\n\
             --- compiled native Rust monitor ---\n\
             ok={}, events_processed={}, partitions={}\n\
             errors={:#?}\n\
             verdicts={:#?}",
            vm_report_w1.ok,
            vm_report_w1.events_processed,
            vm_report_w1.partitions,
            vm_errors,
            vm_verdicts,
            rust_summary.ok,
            rust_summary.events_processed,
            rust_summary.partitions,
            rust_summary.errors,
            rust_summary.verdicts,
        ));
    }

    Ok(ObserveDiffReport {
        ok: vm_report_w1.ok,
        events_processed: vm_report_w1.events_processed,
        partitions: vm_report_w1.partitions,
        monitors: vm_report_w1.monitors.clone(),
        violations: vm_errors,
        verdicts: vm_verdicts,
        vm_report_w1,
        vm_report_w4,
    })
}

fn select_monitors<'a>(
    core: &'a CoreProgram,
    filter: &[String],
) -> Result<Vec<&'a p_ir::IrMachine>, String> {
    let all: Vec<&p_ir::IrMachine> = core
        .machines
        .iter()
        .filter(|m| matches!(m.kind, MachineKind::Spec | MachineKind::Scenario))
        .collect();
    if filter.is_empty() {
        if all.is_empty() {
            return Err("program contains no spec or scenario monitors".to_string());
        }
        return Ok(all);
    }
    let mut selected = Vec::with_capacity(filter.len());
    for name in filter {
        let Some(m) = all
            .iter()
            .copied()
            .find(|m| m.name.as_str() == name.as_str())
        else {
            return Err(format!("requested monitor '{name}' not found in program"));
        };
        selected.push(m);
    }
    Ok(selected)
}

fn normalize_vm_errors(report: &ObserveReport) -> Vec<NormalizedObserveError> {
    let mut out: Vec<NormalizedObserveError> = report
        .errors
        .iter()
        .map(|e| NormalizedObserveError {
            partition: e.partition.clone(),
            event_index: e.event_index,
            monitor: e.monitor.clone(),
            state: e.state.clone(),
            event: e.event.clone(),
        })
        .collect();
    out.sort();
    out
}

fn normalize_vm_verdicts(report: &ObserveReport) -> Vec<NormalizedObserveVerdict> {
    let mut out: Vec<NormalizedObserveVerdict> = report
        .verdicts
        .iter()
        .map(|v| match v {
            MonitorVerdict::Ok { monitor, state } => NormalizedObserveVerdict {
                kind: "ok".to_string(),
                partition: None,
                monitor: monitor.clone(),
                state: state.clone(),
            },
            MonitorVerdict::HotAtEnd {
                monitor,
                state,
                partition,
            } => NormalizedObserveVerdict {
                kind: "hot_at_end".to_string(),
                partition: partition.clone(),
                monitor: monitor.clone(),
                state: state.clone(),
            },
            MonitorVerdict::ScenarioSatisfied {
                monitor,
                state,
                partition,
            } => NormalizedObserveVerdict {
                kind: "scenario_satisfied".to_string(),
                partition: partition.clone(),
                monitor: monitor.clone(),
                state: state.clone(),
            },
            MonitorVerdict::ScenarioUnsatisfied {
                monitor,
                state,
                partition,
            } => NormalizedObserveVerdict {
                kind: "scenario_unsatisfied".to_string(),
                partition: partition.clone(),
                monitor: monitor.clone(),
                state: state.clone(),
            },
        })
        .collect();
    out.sort();
    out
}

/// Extracts exact Rust payload type names for each `Event::Variant(TypeName)` in `types.rs`.
fn parse_event_variant_types(types_rs: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let mut in_event_enum = false;
    for line in types_rs.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("pub enum Event") {
            in_event_enum = true;
            continue;
        }
        if in_event_enum {
            if trimmed == "}" {
                break;
            }
            if let Some(open) = trimmed.find('(')
                && let Some(close) = trimmed.rfind(')')
                && close > open
            {
                let variant = trimmed[..open].trim().to_string();
                let ty = trimmed[open + 1..close].trim().to_string();
                map.insert(variant, ty);
            }
        }
    }
    map
}

fn build_observe_rust_harness(
    core: &CoreProgram,
    types_rs: &str,
    crate_name: &str,
    monitors: &[&p_ir::IrMachine],
    records: &[EventRecord],
) -> Result<String, String> {
    let variant_types = parse_event_variant_types(types_rs);
    let mut h = String::new();
    let _ = writeln!(h, "#![forbid(unsafe_code)]");
    let _ = writeln!(h, "use std::collections::BTreeMap;");
    let _ = writeln!(h, "use {crate_name}::types::Event;");
    for m in monitors {
        let m_struct = format!("{}Monitor", to_upper_ident(&m.name));
        let _ = writeln!(h, "use {crate_name}::monitors::{m_struct};");
    }
    h.push('\n');

    // Wrapper enum unifying all selected compiled native monitors.
    h.push_str("enum AnyMon {\n");
    for (idx, m) in monitors.iter().enumerate() {
        let m_struct = format!("{}Monitor", to_upper_ident(&m.name));
        let _ = writeln!(h, "    M{idx}({m_struct}),");
    }
    h.push_str("}\n\n");

    h.push_str("impl AnyMon {\n");
    h.push_str("    fn name(&self) -> &'static str {\n        match self {\n");
    for (idx, m) in monitors.iter().enumerate() {
        let _ = writeln!(h, "            Self::M{idx}(_) => {:?},", m.name.as_str());
    }
    h.push_str("        }\n    }\n");

    h.push_str("    fn is_scenario(&self) -> bool {\n        match self {\n");
    for (idx, _) in monitors.iter().enumerate() {
        let _ = writeln!(h, "            Self::M{idx}(m) => m.is_scenario(),");
    }
    h.push_str("        }\n    }\n");

    h.push_str("    fn is_hot(&self) -> bool {\n        match self {\n");
    for (idx, _) in monitors.iter().enumerate() {
        let _ = writeln!(h, "            Self::M{idx}(m) => m.is_hot(),");
    }
    h.push_str("        }\n    }\n");

    h.push_str("    fn is_cold(&self) -> bool {\n        match self {\n");
    for (idx, _) in monitors.iter().enumerate() {
        let _ = writeln!(h, "            Self::M{idx}(m) => m.is_cold(),");
    }
    h.push_str("        }\n    }\n");

    h.push_str("    fn current_state(&self) -> &'static str {\n        match self {\n");
    for (idx, _) in monitors.iter().enumerate() {
        let _ = writeln!(h, "            Self::M{idx}(m) => m.current_state_name(),");
    }
    h.push_str("        }\n    }\n");

    h.push_str("    fn observes(&self, ev_name: &str) -> bool {\n        match self {\n");
    for (idx, m) in monitors.iter().enumerate() {
        let m_struct = format!("{}Monitor", to_upper_ident(&m.name));
        let _ = writeln!(
            h,
            "            Self::M{idx}(_) => {m_struct}::observes_event_name(ev_name),"
        );
    }
    h.push_str("        }\n    }\n");

    h.push_str(
        "    fn on_event(&mut self, ev: &Event) -> Result<(), String> {\n        match self {\n",
    );
    for (idx, _) in monitors.iter().enumerate() {
        let _ = writeln!(
            h,
            "            Self::M{idx}(m) => m.on_event(ev).map_err(|e| e.to_string()),"
        );
    }
    h.push_str("        }\n    }\n");
    h.push_str("}\n\n");

    h.push_str("struct Slot {\n    mon: AnyMon,\n    faulted: bool,\n}\n\n");
    h.push_str("fn make_slots() -> Vec<Slot> {\n    vec![\n");
    for (idx, m) in monitors.iter().enumerate() {
        let m_struct = format!("{}Monitor", to_upper_ident(&m.name));
        let _ = writeln!(
            h,
            "        Slot {{ mon: AnyMon::M{idx}({m_struct}::new()), faulted: false }},"
        );
    }
    h.push_str("    ]\n}\n\n");

    h.push_str("fn main() {\n");
    h.push_str("    let records: Vec<(&str, &str, Option<Event>)> = vec![\n");
    for rec in records {
        let key = rec.key.as_deref().unwrap_or("");
        let ev_expr = json_record_to_rust_event(core, crate_name, &variant_types, rec)?;
        let _ = writeln!(h, "        ({key:?}, {:?}, {ev_expr}),", rec.event.as_str());
    }
    h.push_str("    ];\n\n");

    h.push_str("    let mut partitions: BTreeMap<String, Vec<Slot>> = BTreeMap::new();\n");
    h.push_str("    let mut events_processed: usize = 0;\n");
    h.push_str("    let mut errors: Vec<(String, usize, String, String, String)> = Vec::new();\n");
    h.push_str(
        "    for (event_index, (key, ev_name, ev_opt)) in records.into_iter().enumerate() {\n",
    );
    h.push_str(
        "        let slots = partitions.entry(key.to_string()).or_insert_with(make_slots);\n",
    );
    h.push_str("        events_processed += 1;\n");
    h.push_str("        for slot in slots.iter_mut() {\n");
    h.push_str("            if slot.faulted || !slot.mon.observes(ev_name) {\n");
    h.push_str("                continue;\n");
    h.push_str("            }\n");
    h.push_str("            match &ev_opt {\n");
    h.push_str("                Some(ev) => {\n");
    h.push_str("                    if slot.mon.on_event(ev).is_err() {\n");
    h.push_str("                        let st = slot.mon.current_state().to_string();\n");
    h.push_str("                        let mn = slot.mon.name().to_string();\n");
    h.push_str("                        slot.faulted = true;\n");
    h.push_str("                        errors.push((key.to_string(), event_index, mn, st, ev_name.to_string()));\n");
    h.push_str("                    }\n");
    h.push_str("                }\n");
    h.push_str("                None => {\n");
    h.push_str("                    let st = slot.mon.current_state().to_string();\n");
    h.push_str("                    let mn = slot.mon.name().to_string();\n");
    h.push_str("                    slot.faulted = true;\n");
    h.push_str("                    errors.push((key.to_string(), event_index, mn, st, ev_name.to_string()));\n");
    h.push_str("                }\n");
    h.push_str("            }\n");
    h.push_str("        }\n");
    h.push_str("    }\n\n");

    h.push_str("    let mut verdicts: Vec<(&str, String, String, String)> = Vec::new();\n");
    h.push_str("    let mut has_hot_at_end = false;\n");
    h.push_str("    for (key, slots) in &partitions {\n");
    h.push_str("        for slot in slots {\n");
    h.push_str("            if slot.faulted {\n");
    h.push_str("                continue;\n");
    h.push_str("            }\n");
    h.push_str("            let mn = slot.mon.name().to_string();\n");
    h.push_str("            let st = slot.mon.current_state().to_string();\n");
    h.push_str("            if slot.mon.is_scenario() {\n");
    h.push_str("                if slot.mon.is_cold() {\n");
    h.push_str(
        "                    verdicts.push((\"scenario_satisfied\", key.clone(), mn, st));\n",
    );
    h.push_str("                } else {\n");
    h.push_str(
        "                    verdicts.push((\"scenario_unsatisfied\", key.clone(), mn, st));\n",
    );
    h.push_str("                }\n");
    h.push_str("            } else if slot.mon.is_hot() {\n");
    h.push_str("                has_hot_at_end = true;\n");
    h.push_str("                verdicts.push((\"hot_at_end\", key.clone(), mn, st));\n");
    h.push_str("            } else {\n");
    h.push_str("                verdicts.push((\"ok\", String::new(), mn, st));\n");
    h.push_str("            }\n");
    h.push_str("        }\n");
    h.push_str("    }\n\n");

    h.push_str("    let ok = errors.is_empty() && !has_hot_at_end;\n");
    h.push_str("    println!(\"SUMMARY|{ok}|{events_processed}|{}\", partitions.len());\n");
    h.push_str("    for (part, idx, mn, st, ev) in &errors {\n");
    h.push_str("        println!(\"ERR|{part}|{idx}|{mn}|{st}|{ev}\");\n");
    h.push_str("    }\n");
    h.push_str("    for (kind, part, mn, st) in &verdicts {\n");
    h.push_str("        println!(\"VERDICT|{kind}|{part}|{mn}|{st}\");\n");
    h.push_str("    }\n");
    h.push_str("}\n");

    Ok(h)
}

fn json_record_to_rust_event(
    core: &CoreProgram,
    crate_name: &str,
    variant_types: &BTreeMap<String, String>,
    rec: &EventRecord,
) -> Result<String, String> {
    if rec.event == "halt" {
        return Ok("Some(Event::Halt)".to_string());
    }
    let Some(ir_ev) = core
        .events
        .iter()
        .find(|e| e.id != EVENT_NULL && e.id != EVENT_HALT && !e.is_ghost && e.name == rec.event)
    else {
        return Ok("None".to_string());
    };
    let variant = to_upper_ident(&ir_ev.name);
    if matches!(ir_ev.payload, PType::Null) {
        return Ok(format!("Some(Event::{variant})"));
    }
    let struct_hint = variant_types
        .get(&variant)
        .map(String::as_str)
        .unwrap_or_default();
    let hint_opt = if struct_hint.is_empty() {
        None
    } else {
        Some(struct_hint)
    };
    let expr = json_val_to_rust_expr(core, crate_name, &ir_ev.payload, hint_opt, &rec.payload)?;
    Ok(format!("Some(Event::{variant}({expr}))"))
}

fn json_val_to_rust_expr(
    core: &CoreProgram,
    crate_name: &str,
    ty: &PType,
    struct_hint: Option<&str>,
    val: &serde_json::Value,
) -> Result<String, String> {
    match ty {
        PType::Null => Ok("()".to_string()),
        PType::Bool => {
            let b = val
                .as_bool()
                .ok_or_else(|| format!("expected bool JSON payload, got {val}"))?;
            Ok(b.to_string())
        }
        PType::Int => {
            let i = val
                .as_i64()
                .ok_or_else(|| format!("expected int JSON payload, got {val}"))?;
            Ok(format!("{i}i64"))
        }
        PType::Float => {
            let f = val
                .as_f64()
                .ok_or_else(|| format!("expected float JSON payload, got {val}"))?;
            Ok(format!("{f:?}f64"))
        }
        PType::String => {
            let s = val
                .as_str()
                .ok_or_else(|| format!("expected string JSON payload, got {val}"))?;
            Ok(format!("String::from({s:?})"))
        }
        PType::Enum(eid) => {
            let en = core
                .enums
                .get(eid.0 as usize)
                .ok_or_else(|| format!("enum {:?} missing in CoreProgram", eid))?;
            let variant_name = if let Some(s) = val.as_str() {
                en.elements
                    .iter()
                    .find(|(name, _)| name.as_str() == s)
                    .map(|(name, _)| name.as_str())
                    .ok_or_else(|| format!("unknown enum variant '{s}' for '{}'", en.name))?
            } else if let Some(n) = val.as_i64() {
                en.elements
                    .iter()
                    .find(|(_, value)| *value == n)
                    .map(|(name, _)| name.as_str())
                    .ok_or_else(|| format!("unknown enum ordinal {n} for '{}'", en.name))?
            } else {
                return Err(format!("expected string/int enum JSON payload, got {val}"));
            };
            Ok(format!(
                "{crate_name}::types::{}::{}",
                to_upper_ident(&en.name),
                to_upper_ident(variant_name)
            ))
        }
        PType::Machine | PType::NamedMachine(_) | PType::Interface(_) | PType::EventSet(_) => {
            let id = if let Some(u) = val.as_u64() {
                u
            } else if let Some(i) = val.as_i64() {
                i.max(0) as u64
            } else if let Some(s) = val.as_str() {
                s.trim_start_matches("machine(")
                    .trim_end_matches(')')
                    .parse::<u64>()
                    .map_err(|_| format!("invalid machine ID string '{s}'"))?
            } else {
                return Err(format!("expected machine ID JSON payload, got {val}"));
            };
            Ok(format!("{crate_name}::types::MachineId({id}u64)"))
        }
        PType::Option(inner) => {
            if val.is_null() {
                Ok("None".to_string())
            } else {
                let inner_expr = json_val_to_rust_expr(core, crate_name, inner, None, val)?;
                Ok(format!("Some({inner_expr})"))
            }
        }
        PType::Seq(elem_ty) => {
            let arr = val
                .as_array()
                .ok_or_else(|| format!("expected array JSON payload for seq, got {val}"))?;
            let mut items = Vec::with_capacity(arr.len());
            for item in arr {
                items.push(json_val_to_rust_expr(
                    core, crate_name, elem_ty, None, item,
                )?);
            }
            Ok(format!("vec![{}]", items.join(", ")))
        }
        PType::Set(elem_ty) => {
            let arr = val
                .as_array()
                .ok_or_else(|| format!("expected array JSON payload for set, got {val}"))?;
            let mut items = Vec::with_capacity(arr.len());
            for item in arr {
                items.push(json_val_to_rust_expr(
                    core, crate_name, elem_ty, None, item,
                )?);
            }
            Ok(format!(
                "std::collections::BTreeSet::from([{}])",
                items.join(", ")
            ))
        }
        PType::Tuple(elems) => {
            let arr = val
                .as_array()
                .ok_or_else(|| format!("expected array JSON payload for tuple, got {val}"))?;
            if arr.len() != elems.len() {
                return Err(format!(
                    "tuple arity mismatch: expected {}, got {}",
                    elems.len(),
                    arr.len()
                ));
            }
            let mut parts = Vec::with_capacity(elems.len());
            for (et, ev) in elems.iter().zip(arr.iter()) {
                parts.push(json_val_to_rust_expr(core, crate_name, et, None, ev)?);
            }
            if parts.len() == 1 {
                Ok(format!("({},)", parts[0]))
            } else {
                Ok(format!("({})", parts.join(", ")))
            }
        }
        PType::NamedTuple(fields) => {
            let obj = val.as_object().ok_or_else(|| {
                format!("expected object JSON payload for named tuple, got {val}")
            })?;
            let struct_name = struct_hint.unwrap_or("Record");
            let mut parts = Vec::with_capacity(fields.len());
            for (fname, fty) in fields {
                let fval = obj
                    .get(fname.as_str())
                    .ok_or_else(|| format!("missing field '{fname}' in JSON payload {val}"))?;
                let rfield = sanitize_ident(fname);
                let fexpr = json_val_to_rust_expr(core, crate_name, fty, None, fval)?;
                parts.push(format!("{rfield}: {fexpr}"));
            }
            Ok(format!(
                "{crate_name}::types::{struct_name} {{ {} }}",
                parts.join(", ")
            ))
        }
        other => Err(format!(
            "unsupported JSON payload type for compiled Rust observe harness: {other:?}"
        )),
    }
}

struct ParsedRustObserve {
    ok: bool,
    events_processed: usize,
    partitions: usize,
    errors: Vec<NormalizedObserveError>,
    verdicts: Vec<NormalizedObserveVerdict>,
}

fn parse_observe_harness_stdout(stdout: &str) -> Result<ParsedRustObserve, String> {
    let mut summary: Option<(bool, usize, usize)> = None;
    let mut errors = Vec::new();
    let mut verdicts = Vec::new();

    for line in stdout.lines() {
        if let Some(rest) = line.strip_prefix("SUMMARY|") {
            let parts: Vec<&str> = rest.split('|').collect();
            if parts.len() != 3 {
                return Err(format!("malformed SUMMARY line: '{line}'"));
            }
            let ok = parts[0]
                .parse::<bool>()
                .map_err(|e| format!("bad ok '{}': {e}", parts[0]))?;
            let events_processed = parts[1]
                .parse::<usize>()
                .map_err(|e| format!("bad events_processed '{}': {e}", parts[1]))?;
            let partitions = parts[2]
                .parse::<usize>()
                .map_err(|e| format!("bad partitions '{}': {e}", parts[2]))?;
            summary = Some((ok, events_processed, partitions));
        } else if let Some(rest) = line.strip_prefix("ERR|") {
            let parts: Vec<&str> = rest.split('|').collect();
            if parts.len() != 5 {
                return Err(format!("malformed ERR line: '{line}'"));
            }
            let partition = if parts[0].is_empty() {
                None
            } else {
                Some(parts[0].to_string())
            };
            let event_index = parts[1]
                .parse::<usize>()
                .map_err(|e| format!("bad event_index '{}': {e}", parts[1]))?;
            errors.push(NormalizedObserveError {
                partition,
                event_index,
                monitor: parts[2].to_string(),
                state: parts[3].to_string(),
                event: parts[4].to_string(),
            });
        } else if let Some(rest) = line.strip_prefix("VERDICT|") {
            let parts: Vec<&str> = rest.split('|').collect();
            if parts.len() != 4 {
                return Err(format!("malformed VERDICT line: '{line}'"));
            }
            let partition = if parts[1].is_empty() {
                None
            } else {
                Some(parts[1].to_string())
            };
            verdicts.push(NormalizedObserveVerdict {
                kind: parts[0].to_string(),
                partition,
                monitor: parts[2].to_string(),
                state: parts[3].to_string(),
            });
        }
    }

    let (ok, events_processed, partitions) = summary
        .ok_or_else(|| format!("missing SUMMARY line in observe harness stdout:\n{stdout}"))?;
    errors.sort();
    verdicts.sort();

    Ok(ParsedRustObserve {
        ok,
        events_processed,
        partitions,
        errors,
        verdicts,
    })
}
