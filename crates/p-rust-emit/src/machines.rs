//! Runtime-free Sans-I/O Rust state machine codegen (`machines.rs`).

use std::collections::{BTreeMap, BTreeSet};

use p_diag::Diagnostic;
use p_ir::p_sema::MachineKind;
use p_ir::p_sema::hir::{EVENT_HALT, EventId, FunId, HirStateAction, VarId};
use p_ir::{CoreProgram, IrMachine};

use crate::expr::{EmitCtx, fun_uses_flow};
use crate::stmt::{build_local_names, emit_fun_body, state_entry_param_type};
use crate::types::{RustTypeRegistry, claim_unique, normalize_type, sanitize_ident};
use crate::writer::RustWriter;

pub(crate) fn emit_machines_rs(
    core: &CoreProgram,
    reg: &RustTypeRegistry,
    emit_machines: bool,
    warnings: &mut Vec<Diagnostic>,
) -> String {
    let mut w = RustWriter::new();
    w.writeln(
        "//! Runtime-free Sans-I/O Rust state machines generated from P `machine` declarations.",
    );
    w.blank();
    if !emit_machines {
        w.writeln("// Machine emission disabled via `RustEmitOptions::emit_machines = false`.");
        return w.finish();
    }

    let normal_machines: Vec<&IrMachine> = core
        .machines
        .iter()
        .filter(|m| m.kind == MachineKind::Machine)
        .collect();

    if normal_machines.is_empty() {
        w.writeln("// No `machine` declarations in program.");
        return w.finish();
    }

    let any_defer = normal_machines.iter().any(|m| machine_uses_defer(core, m));
    if any_defer {
        w.writeln("use std::collections::VecDeque;");
    }
    w.writeln("use crate::types::{Effect, Event, MachineId, StepError};");
    w.blank();

    for m in normal_machines {
        emit_machine(&mut w, core, reg, m, warnings);
        w.blank();
    }

    w.finish()
}

fn machine_uses_defer(core: &CoreProgram, m: &IrMachine) -> bool {
    m.states.iter().any(|st| {
        st.handlers.iter().any(|(eid, act)| {
            !core.events.get(eid.0 as usize).is_some_and(|e| e.is_ghost)
                && matches!(act, HirStateAction::Defer(_))
        })
    })
}

fn build_field_names(core: &CoreProgram, m: &IrMachine) -> BTreeMap<VarId, String> {
    let mut used = BTreeSet::new();
    for reserved in ["id", "state", "halted", "deferred", "observed_any"] {
        used.insert(reserved.to_string());
    }
    let mut map = BTreeMap::new();
    for &vid in &m.fields {
        if let Some(v) = core.vars.get(vid.0 as usize)
            && !v.is_ghost
        {
            let name = claim_unique(&mut used, &sanitize_ident(&v.name));
            map.insert(vid, name);
        }
    }
    map
}

fn build_method_names(core: &CoreProgram, m: &IrMachine) -> (BTreeMap<FunId, String>, Vec<FunId>) {
    let mut used = BTreeSet::new();
    for reserved in [
        "new",
        "start",
        "step",
        "run_loop",
        "run_entry",
        "run_exit",
        "dispatch_single",
        "is_deferred_in_current_state",
        "drain_deferred",
    ] {
        used.insert(reserved.to_string());
    }
    let mut map = BTreeMap::new();
    let mut ordered = Vec::new();

    // Named machine methods first.
    for &fid in &m.funs {
        if let Some(f) = core.funs.get(fid.0 as usize)
            && !map.contains_key(&fid)
        {
            let name = claim_unique(&mut used, &sanitize_ident(&f.name));
            map.insert(fid, name);
            ordered.push(fid);
        }
    }

    // Anonymous / state handler functions.
    let mut register_handler = |fid: FunId| {
        if !map.contains_key(&fid) && core.funs.get(fid.0 as usize).is_some() {
            let base = format!("__handler_{}", fid.0);
            let name = claim_unique(&mut used, &base);
            map.insert(fid, name);
            ordered.push(fid);
        }
    };
    for st in &m.states {
        if let Some(ef) = st.entry {
            register_handler(ef);
        }
        if let Some(xf) = st.exit {
            register_handler(xf);
        }
        for (eid, act) in &st.handlers {
            if core.events.get(eid.0 as usize).is_some_and(|e| e.is_ghost) {
                continue;
            }
            match act {
                HirStateAction::Do { handler, .. } => register_handler(*handler),
                HirStateAction::Goto {
                    transition_fn: Some(tf),
                    ..
                } => register_handler(*tf),
                _ => {}
            }
        }
    }

    (map, ordered)
}

fn emit_machine(
    w: &mut RustWriter,
    core: &CoreProgram,
    reg: &RustTypeRegistry,
    m: &IrMachine,
    warnings: &mut Vec<Diagnostic>,
) {
    let mname = reg.machine_names[&m.id].clone();
    let state_enum = format!("{mname}State");
    let goto_enum = format!("{mname}Goto");
    let flow_enum = format!("{mname}Flow");
    let uses_defer = machine_uses_defer(core, m);
    let field_names = build_field_names(core, m);
    let (method_names, all_funs) = build_method_names(core, m);

    let start_sid = m.start_state.or_else(|| m.states.first().map(|s| s.id));
    let start_state_rust = start_sid
        .and_then(|sid| reg.state_names.get(&(m.id, sid)).cloned())
        .unwrap_or_else(|| "Init".to_string());
    let start_payload_ptype = start_sid.and_then(|sid| state_entry_param_type(core, m.id, sid));
    let start_payload_rust = start_payload_ptype
        .as_ref()
        .map(|ty| reg.format_ptype(ty, true))
        .unwrap_or_else(|| "()".to_string());

    // 1. State enum
    w.writeln("#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]");
    w.block(&format!("pub enum {state_enum}"), |w| {
        if m.states.is_empty() {
            w.writeln("Init,");
        } else {
            for st in &m.states {
                let sname = &reg.state_names[&(m.id, st.id)];
                w.writeln(&format!("{sname},"));
            }
        }
    });
    w.blank();
    w.block(&format!("impl {state_enum}"), |w| {
        w.block("pub fn name(self) -> &'static str", |w| {
            w.block("match self", |w| {
                if m.states.is_empty() {
                    w.writeln("Self::Init => \"Init\",");
                } else {
                    for st in &m.states {
                        let sname = &reg.state_names[&(m.id, st.id)];
                        w.writeln(&format!("Self::{sname} => {:?},", st.name.as_str()));
                    }
                }
            });
        });
    });
    w.blank();

    // 2. Private Goto & Flow enums
    w.block(&format!("enum {goto_enum}"), |w| {
        if m.states.is_empty() {
            w.writeln("Init,");
        } else {
            for st in &m.states {
                let sname = &reg.state_names[&(m.id, st.id)];
                if let Some(pty) = state_entry_param_type(core, m.id, st.id) {
                    w.writeln(&format!("{sname}({}),", reg.format_ptype(&pty, true)));
                } else {
                    w.writeln(&format!("{sname},"));
                }
            }
        }
    });
    w.blank();
    w.block(&format!("enum {flow_enum}<T = ()>"), |w| {
        w.writeln("Done(T),");
        w.writeln(&format!("Goto({goto_enum}),"));
        w.writeln(&format!("Enter({goto_enum}),"));
        w.writeln("Raise(Event),");
    });
    w.blank();

    // 3. Machine struct
    w.writeln("#[derive(Debug, Clone)]");
    w.block(&format!("pub struct {mname}"), |w| {
        w.writeln("pub id: MachineId,");
        w.writeln(&format!("pub state: {state_enum},"));
        w.writeln("pub halted: bool,");
        if uses_defer {
            w.writeln("deferred: VecDeque<Event>,");
        }
        for &vid in &m.fields {
            if let Some(v) = core.vars.get(vid.0 as usize)
                && !v.is_ghost
                && let Some(fname) = field_names.get(&vid)
            {
                w.writeln(&format!("pub {fname}: {},", reg.format_ptype(&v.ty, true)));
            }
        }
    });
    w.blank();

    // 4. `impl <M>`
    w.block(&format!("impl {mname}"), |w| {
        // `new`
        w.block("pub fn new(id: MachineId) -> Self", |w| {
            w.block("Self", |w| {
                w.writeln("id,");
                w.writeln(&format!("state: {state_enum}::{start_state_rust},"));
                w.writeln("halted: false,");
                if uses_defer {
                    w.writeln("deferred: VecDeque::new(),");
                }
                for &vid in &m.fields {
                    if let Some(v) = core.vars.get(vid.0 as usize)
                        && !v.is_ghost
                        && let Some(fname) = field_names.get(&vid)
                    {
                        w.writeln(&format!("{fname}: {},", reg.default_expr(&v.ty, true)));
                    }
                }
            });
        });
        w.blank();

        // `start`
        w.block(
            &format!(
                "pub fn start(&mut self, payload: Option<{start_payload_rust}>) -> Result<Vec<Effect>, StepError>"
            ),
            |w| {
                w.writeln("let mut effects = Vec::new();");
                if let Some(pty) = &start_payload_ptype {
                    let def = reg.default_expr(pty, true);
                    w.writeln(&format!("let _payload = payload.unwrap_or_else(|| {def});"));
                    w.writeln(&format!(
                        "self.run_loop({flow_enum}::Enter({goto_enum}::{start_state_rust}(_payload)), &mut effects)?;"
                    ));
                } else {
                    w.writeln("let _ = payload;");
                    w.writeln(&format!(
                        "self.run_loop({flow_enum}::Enter({goto_enum}::{start_state_rust}), &mut effects)?;"
                    ));
                }
                w.writeln("Ok(effects)");
            },
        );
        w.blank();

        // `step`
        w.block(
            "pub fn step(&mut self, event: Event) -> Result<Vec<Effect>, StepError>",
            |w| {
                w.block("if self.halted", |w| {
                    w.writeln("return Ok(Vec::new());");
                });
                w.writeln("let mut effects = Vec::new();");
                w.writeln(&format!(
                    "self.run_loop({flow_enum}::Raise(event), &mut effects)?;"
                ));
                w.writeln("Ok(effects)");
            },
        );
        w.blank();

        // `run_loop`
        w.block(
            &format!(
                "fn run_loop(&mut self, initial: {flow_enum}<()>, effects: &mut Vec<Effect>) -> Result<(), StepError>"
            ),
            |w| {
                w.writeln("let mut pending = Some(initial);");
                if uses_defer {
                    w.writeln("let mut state_changed = false;");
                }
                w.block("while let Some(action) = pending.take()", |w| {
                    w.block("if self.halted", |w| {
                        w.writeln("break;");
                    });
                    w.block("match action", |w| {
                        w.writeln(&format!("{flow_enum}::Done(()) => {{}}"));
                        w.block(&format!("{flow_enum}::Goto(target) =>"), |w| {
                            w.writeln("self.run_exit(effects)?;");
                            w.writeln(&format!("pending = Some({flow_enum}::Enter(target));"));
                        });
                        w.block(&format!("{flow_enum}::Enter(target) =>"), |w| {
                            if uses_defer {
                                w.writeln("state_changed = true;");
                            }
                            w.writeln("let next = self.run_entry(target, effects)?;");
                            w.block("match next", |w| {
                                w.writeln(&format!("{flow_enum}::Done(()) => {{}}"));
                                w.writeln("other => pending = Some(other),");
                            });
                        });
                        w.block(&format!("{flow_enum}::Raise(ev) =>"), |w| {
                            w.writeln("let next = self.dispatch_single(ev, effects)?;");
                            w.block("match next", |w| {
                                w.writeln(&format!("{flow_enum}::Done(()) => {{}}"));
                                w.writeln("other => pending = Some(other),");
                            });
                        });
                    });
                });
                if uses_defer {
                    w.block("if state_changed && !self.halted", |w| {
                        w.writeln("self.drain_deferred(effects)?;");
                    });
                }
                w.writeln("Ok(())");
            },
        );
        w.blank();

        // `run_entry`
        w.block(
            &format!(
                "fn run_entry(&mut self, target: {goto_enum}, effects: &mut Vec<Effect>) -> Result<{flow_enum}<()>, StepError>"
            ),
            |w| {
                w.block("match target", |w| {
                    if m.states.is_empty() {
                        w.writeln(&format!(
                            "{goto_enum}::Init => {{ self.state = {state_enum}::Init; Ok({flow_enum}::Done(())) }}"
                        ));
                    } else {
                        for st in &m.states {
                            let sname = &reg.state_names[&(m.id, st.id)];
                            let has_param = state_entry_param_type(core, m.id, st.id).is_some();
                            let pat = if has_param {
                                format!("{goto_enum}::{sname}(_payload)")
                            } else {
                                format!("{goto_enum}::{sname}")
                            };
                            w.block(&format!("{pat} =>"), |w| {
                                w.writeln(&format!("self.state = {state_enum}::{sname};"));
                                if let Some(entry_fid) = st.entry
                                    && let Some(efun) = core.funs.get(entry_fid.0 as usize)
                                {
                                    let emname = &method_names[&entry_fid];
                                    let call = if has_param {
                                        format!("self.{emname}(_payload, effects)?")
                                    } else {
                                        format!("self.{emname}(effects)?")
                                    };
                                    if fun_uses_flow(efun) {
                                        w.writeln(&format!("match {call} {{"));
                                        w.indent();
                                        w.writeln(&format!(
                                            "{flow_enum}::Done(_) => Ok({flow_enum}::Done(())),"
                                        ));
                                        w.writeln(&format!(
                                            "{flow_enum}::Goto(g) => Ok({flow_enum}::Goto(g)),"
                                        ));
                                        w.writeln(&format!(
                                            "{flow_enum}::Enter(g) => Ok({flow_enum}::Enter(g)),"
                                        ));
                                        w.writeln(&format!(
                                            "{flow_enum}::Raise(e) => Ok({flow_enum}::Raise(e)),"
                                        ));
                                        w.dedent();
                                        w.writeln("}");
                                    } else {
                                        w.writeln(&format!("let _ = {call};"));
                                        w.writeln(&format!("Ok({flow_enum}::Done(()))"));
                                    }
                                } else {
                                    w.writeln(&format!("Ok({flow_enum}::Done(()))"));
                                }
                            });
                        }
                    }
                });
            },
        );
        w.blank();

        // `run_exit`
        w.block(
            "fn run_exit(&mut self, effects: &mut Vec<Effect>) -> Result<(), StepError>",
            |w| {
                w.block("match self.state", |w| {
                    for st in &m.states {
                        if let Some(exit_fid) = st.exit
                            && core.funs.get(exit_fid.0 as usize).is_some()
                        {
                            let sname = &reg.state_names[&(m.id, st.id)];
                            let xmname = &method_names[&exit_fid];
                            w.block(&format!("{state_enum}::{sname} =>"), |w| {
                                w.writeln(&format!("let _ = self.{xmname}(effects)?;"));
                                w.writeln("Ok(())");
                            });
                        }
                    }
                    w.writeln("_ => Ok(()),");
                });
            },
        );
        w.blank();

        // `dispatch_single`
        w.block(
            &format!(
                "fn dispatch_single(&mut self, event: Event, effects: &mut Vec<Effect>) -> Result<{flow_enum}<()>, StepError>"
            ),
            |w| {
                w.block("match self.state", |w| {
                    if m.states.is_empty() {
                        w.block(&format!("{state_enum}::Init =>"), |w| {
                            w.block("if matches!(event, Event::Halt)", |w| {
                                w.writeln("self.halted = true;");
                                w.writeln("effects.push(Effect::Halt);");
                                w.writeln(&format!("return Ok({flow_enum}::Done(()));"));
                            });
                            w.writeln(&format!(
                                "Err(StepError::UnhandledEvent {{ machine: {:?}, state: self.state.name(), event: event.event_name() }})",
                                m.name.as_str()
                            ));
                        });
                    } else {
                        for st in &m.states {
                            let sname = &reg.state_names[&(m.id, st.id)];
                            let has_explicit_halt =
                                st.handlers.iter().any(|(eid, _)| *eid == EVENT_HALT);
                            w.block(&format!("{state_enum}::{sname} =>"), |w| {
                                w.block("match event", |w| {
                                    for (eid, act) in &st.handlers {
                                        let Some(ev_meta) = reg.event_meta(*eid) else {
                                            continue;
                                        };
                                        emit_handler_arm(
                                            w,
                                            core,
                                            reg,
                                            m,
                                            &flow_enum,
                                            &goto_enum,
                                            &method_names,
                                            *eid,
                                            &ev_meta.variant_name,
                                            ev_meta.is_unit,
                                            ev_meta.is_boxed,
                                            act,
                                        );
                                    }
                                    if !has_explicit_halt {
                                        w.block("Event::Halt =>", |w| {
                                            // A machine that halts leaves its state.
                                            if st.exit.is_some() {
                                                w.writeln("self.run_exit(effects)?;");
                                            }
                                            w.writeln("self.halted = true;");
                                            w.writeln("effects.push(Effect::Halt);");
                                            w.writeln(&format!("Ok({flow_enum}::Done(()))"));
                                        });
                                    }
                                    w.writeln(&format!(
                                        "_other => Err(StepError::UnhandledEvent {{ machine: {:?}, state: self.state.name(), event: _other.event_name() }}),",
                                        m.name.as_str()
                                    ));
                                });
                            });
                        }
                    }
                });
            },
        );

        // `is_deferred_in_current_state` + `drain_deferred`
        if uses_defer {
            w.blank();
            w.block("fn is_deferred_in_current_state(&self, event: &Event) -> bool", |w| {
                w.block("match self.state", |w| {
                    for st in &m.states {
                        let deferred_evs: Vec<EventId> = st
                            .handlers
                            .iter()
                            .filter_map(|(eid, act)| {
                                if matches!(act, HirStateAction::Defer(_))
                                    && reg.event_meta(*eid).is_some()
                                {
                                    Some(*eid)
                                } else {
                                    None
                                }
                            })
                            .collect();
                        if deferred_evs.is_empty() {
                            continue;
                        }
                        let sname = &reg.state_names[&(m.id, st.id)];
                        let pats: Vec<String> = deferred_evs
                            .iter()
                            .filter_map(|eid| {
                                let meta = reg.event_meta(*eid)?;
                                if meta.is_unit {
                                    Some(format!("Event::{}", meta.variant_name))
                                } else {
                                    Some(format!("Event::{}(_)", meta.variant_name))
                                }
                            })
                            .collect();
                        w.writeln(&format!(
                            "{state_enum}::{sname} => matches!(event, {}),",
                            pats.join(" | ")
                        ));
                    }
                    w.writeln("_ => false,");
                });
            });
            w.blank();
            w.block(
                "fn drain_deferred(&mut self, effects: &mut Vec<Effect>) -> Result<(), StepError>",
                |w| {
                    w.block("loop", |w| {
                        w.block("if self.halted", |w| {
                            w.writeln("break;");
                        });
                        w.writeln(
                            "let pos = self.deferred.iter().position(|ev| !self.is_deferred_in_current_state(ev));",
                        );
                        w.writeln("let Some(idx) = pos else { break; };");
                        w.writeln("let Some(ev) = self.deferred.remove(idx) else { break; };");
                        w.writeln("let next = self.dispatch_single(ev, effects)?;");
                        w.block(&format!("if !matches!(next, {flow_enum}::Done(()))"), |w| {
                            w.writeln("self.run_loop(next, effects)?;");
                        });
                    });
                    w.writeln("Ok(())");
                },
            );
        }

        // Emit all machine methods & state handlers
        for fid in all_funs {
            let Some(f) = core.funs.get(fid.0 as usize) else {
                continue;
            };
            w.blank();
            let rmname = &method_names[&fid];
            let local_names = build_local_names(core, &f.params, f.ret_var, &f.locals);
            let mut params_sig = vec!["&mut self".to_string()];
            for &pvid in &f.params {
                if let Some(pv) = core.vars.get(pvid.0 as usize)
                    && !pv.is_ghost
                    && let Some(pname) = local_names.get(&pvid)
                {
                    params_sig.push(format!("mut {pname}: {}", reg.format_ptype(&pv.ty, true)));
                }
            }
            params_sig.push("effects: &mut Vec<Effect>".to_string());
            let ret_ty_str = reg.format_ptype(&f.ret, true);
            let uses_flow = fun_uses_flow(f);
            let full_ret = if uses_flow {
                format!("Result<{flow_enum}<{ret_ty_str}>, StepError>")
            } else {
                format!("Result<{ret_ty_str}, StepError>")
            };

            w.block(
                &format!("fn {rmname}({}) -> {full_ret}", params_sig.join(", ")),
                |w| {
                    if f.is_foreign {
                        warnings.push(Diagnostic::warning(
                            f.span,
                            format!(
                                "foreign machine method '{}::{}' emitted as default stub",
                                m.name, f.name
                            ),
                        ));
                        let def = reg.default_expr(&f.ret, true);
                        if uses_flow {
                            w.writeln(&format!("Ok({flow_enum}::Done({def}))"));
                        } else {
                            w.writeln(&format!("Ok({def})"));
                        }
                        return;
                    }
                    let mut ctx = EmitCtx {
                        core,
                        reg,
                        qualify_types: true,
                        current_machine: Some(m.id),
                        is_monitor: false,
                        has_effects: true,
                        flow_enum: uses_flow.then(|| flow_enum.clone()),
                        goto_enum: Some(goto_enum.clone()),
                        field_names: field_names.clone(),
                        method_names: method_names.clone(),
                        local_names,
                        ret_var: f.ret_var,
                        ret_ty: f.ret.clone(),
                        warnings,
                    };
                    emit_fun_body(w, &mut ctx, f);
                },
            );
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn emit_handler_arm(
    w: &mut RustWriter,
    core: &CoreProgram,
    reg: &RustTypeRegistry,
    m: &IrMachine,
    flow_enum: &str,
    goto_enum: &str,
    method_names: &BTreeMap<FunId, String>,
    eid: EventId,
    variant_name: &str,
    is_unit: bool,
    is_boxed: bool,
    act: &HirStateAction,
) {
    match act {
        HirStateAction::Ignore(_) => {
            let pat = if is_unit {
                format!("Event::{variant_name}")
            } else {
                format!("Event::{variant_name}(_)")
            };
            w.writeln(&format!("{pat} => Ok({flow_enum}::Done(())),"));
        }
        HirStateAction::Defer(_) => {
            let pat = if is_unit {
                format!("_ev @ Event::{variant_name}")
            } else {
                format!("_ev @ Event::{variant_name}(_)")
            };
            w.block(&format!("{pat} =>"), |w| {
                w.writeln("self.deferred.push_back(_ev);");
                w.writeln(&format!("Ok({flow_enum}::Done(()))"));
            });
        }
        HirStateAction::Do { handler, .. } => {
            let Some(hfun) = core.funs.get(handler.0 as usize) else {
                return;
            };
            let hmname = &method_names[handler];
            let takes_param = !hfun.params.is_empty()
                && core
                    .vars
                    .get(hfun.params[0].0 as usize)
                    .is_some_and(|v| !v.is_ghost);
            let pat = if is_unit {
                format!("Event::{variant_name}")
            } else if takes_param {
                format!("Event::{variant_name}(_payload)")
            } else {
                format!("Event::{variant_name}(_)")
            };
            w.block(&format!("{pat} =>"), |w| {
                let call = if !is_unit && takes_param {
                    let arg = if is_boxed { "*_payload" } else { "_payload" };
                    format!("self.{hmname}({arg}, effects)?")
                } else if takes_param {
                    let pty = &core.vars[hfun.params[0].0 as usize].ty;
                    let def = reg.default_expr(pty, true);
                    format!("self.{hmname}({def}, effects)?")
                } else {
                    format!("self.{hmname}(effects)?")
                };
                if fun_uses_flow(hfun) {
                    w.writeln(&format!("match {call} {{"));
                    w.indent();
                    w.writeln(&format!(
                        "{flow_enum}::Done(_) => Ok({flow_enum}::Done(())),"
                    ));
                    w.writeln(&format!(
                        "{flow_enum}::Goto(g) => Ok({flow_enum}::Goto(g)),"
                    ));
                    w.writeln(&format!(
                        "{flow_enum}::Enter(g) => Ok({flow_enum}::Enter(g)),"
                    ));
                    w.writeln(&format!(
                        "{flow_enum}::Raise(e) => Ok({flow_enum}::Raise(e)),"
                    ));
                    w.dedent();
                    w.writeln("}");
                } else {
                    w.writeln(&format!("let _ = {call};"));
                    w.writeln(&format!("Ok({flow_enum}::Done(()))"));
                }
            });
        }
        HirStateAction::Goto {
            target,
            transition_fn,
            ..
        } => {
            let target_name = &reg.state_names[&(m.id, *target)];
            let target_entry_ty = state_entry_param_type(core, m.id, *target);
            let ev_payload_ty = reg.event_meta(eid).map(|em| &em.payload);
            let pass_payload = match (&target_entry_ty, is_unit, ev_payload_ty) {
                (Some(ety), false, Some(ep)) => &normalize_type(ety) == ep,
                _ => false,
            };
            if let Some(tf_id) = transition_fn
                && let Some(tfun) = core.funs.get(tf_id.0 as usize)
            {
                let tfname = &method_names[tf_id];
                let takes_param = !tfun.params.is_empty()
                    && core
                        .vars
                        .get(tfun.params[0].0 as usize)
                        .is_some_and(|v| !v.is_ghost);
                let bind_payload = !is_unit && (takes_param || pass_payload);
                let pat = if is_unit {
                    format!("Event::{variant_name}")
                } else if bind_payload {
                    format!("Event::{variant_name}(_payload)")
                } else {
                    format!("Event::{variant_name}(_)")
                };
                w.block(&format!("{pat} =>"), |w| {
                    if bind_payload && is_boxed {
                        w.writeln("let _payload = *_payload;");
                    }
                    w.writeln("self.run_exit(effects)?;");
                    let call = if !is_unit && takes_param {
                        if pass_payload {
                            format!("self.{tfname}(_payload.clone(), effects)?")
                        } else {
                            format!("self.{tfname}(_payload, effects)?")
                        }
                    } else if takes_param {
                        let pty = &core.vars[tfun.params[0].0 as usize].ty;
                        let def = reg.default_expr(pty, true);
                        format!("self.{tfname}({def}, effects)?")
                    } else {
                        format!("self.{tfname}(effects)?")
                    };
                    let enter_target = if let Some(pty) = &target_entry_ty {
                        if pass_payload {
                            format!("{goto_enum}::{target_name}(_payload)")
                        } else {
                            let def = reg.default_expr(pty, true);
                            format!("{goto_enum}::{target_name}({def})")
                        }
                    } else {
                        format!("{goto_enum}::{target_name}")
                    };
                    if fun_uses_flow(tfun) {
                        w.writeln(&format!("match {call} {{"));
                        w.indent();
                        w.writeln(&format!(
                            "{flow_enum}::Done(_) => Ok({flow_enum}::Enter({enter_target})),"
                        ));
                        w.writeln(&format!(
                            "{flow_enum}::Goto(g) | {flow_enum}::Enter(g) => Ok({flow_enum}::Enter(g)),"
                        ));
                        w.writeln(&format!(
                            "{flow_enum}::Raise(e) => Ok({flow_enum}::Raise(e)),"
                        ));
                        w.dedent();
                        w.writeln("}");
                    } else {
                        w.writeln(&format!("let _ = {call};"));
                        w.writeln(&format!("Ok({flow_enum}::Enter({enter_target}))"));
                    }
                });
            } else {
                let pat = if is_unit {
                    format!("Event::{variant_name}")
                } else if pass_payload {
                    format!("Event::{variant_name}(_payload)")
                } else {
                    format!("Event::{variant_name}(_)")
                };
                let goto_expr = if let Some(ety) = &target_entry_ty {
                    if pass_payload {
                        let arg = if is_boxed { "*_payload" } else { "_payload" };
                        format!("{goto_enum}::{target_name}({arg})")
                    } else {
                        let def = reg.default_expr(ety, true);
                        format!("{goto_enum}::{target_name}({def})")
                    }
                } else {
                    format!("{goto_enum}::{target_name}")
                };
                w.writeln(&format!("{pat} => Ok({flow_enum}::Goto({goto_expr})),"));
            }
        }
    }
}
