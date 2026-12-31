//! Runtime-free Sans-I/O Rust state machine codegen (`machines.rs`).

use std::collections::{BTreeMap, BTreeSet};

use p_ir::p_sema::hir::{EVENT_HALT, EVENT_NULL, EventId, FunId, HirAction, HirStateAction, VarId};
use p_ir::{BufferKind, CoreProgram, IrMachine, IrState};

use crate::expr::{EmitCtx, EmitLog, adapt_event_payload, field_start_value, fun_uses_flow};
use crate::stmt::{HELP_BODY, build_local_names, emit_fun_body, state_entry_param_type};
use crate::types::{RustTypeRegistry, claim_unique, sanitize_ident, to_upper_ident};
use crate::writer::RustWriter;

pub(crate) fn emit_machines_rs(
    core: &CoreProgram,
    reg: &RustTypeRegistry,
    machines: Option<&[&IrMachine]>,
    log: &mut EmitLog,
) -> String {
    let mut w = RustWriter::new();
    w.writeln(
        "//! Runtime-free Sans-I/O Rust state machines generated from P `machine` declarations.",
    );
    w.blank();
    let Some(machines) = machines else {
        w.writeln("// Machine emission disabled via `RustEmitOptions::emit_machines = false`.");
        return w.finish();
    };
    if machines.is_empty() {
        w.writeln("// No `machine` declarations in program.");
        return w.finish();
    }

    let any_defer = machines.iter().any(|m| machine_uses_defer(core, m));
    if any_defer {
        w.writeln("use std::collections::VecDeque;");
    }
    w.writeln(
        "use crate::types::{BufferKind, Effect, Event, MachineId, Outbox, StepError, StepFailure};",
    );
    w.blank();

    for m in machines {
        emit_machine(&mut w, core, reg, m, log);
        w.blank();
    }

    w.finish()
}

fn machine_uses_defer(core: &CoreProgram, m: &IrMachine) -> bool {
    m.states.iter().any(|st| {
        st.handlers.iter().any(|(eid, act)| {
            *eid != EVENT_NULL
                && !core.events.get(eid.0 as usize).is_some_and(|e| e.is_ghost)
                && matches!(act, HirStateAction::Defer(_))
        })
    })
}

fn machine_uses_null_handler(m: &IrMachine) -> bool {
    m.states.iter().any(|st| {
        st.handlers.iter().any(|(eid, act)| {
            *eid == EVENT_NULL
                && matches!(act, HirStateAction::Do { .. } | HirStateAction::Goto { .. })
        })
    })
}

fn build_field_names(core: &CoreProgram, m: &IrMachine) -> BTreeMap<VarId, String> {
    let mut used = BTreeSet::new();
    for reserved in [
        "id",
        "state",
        "started",
        "halted",
        "deferred",
        "observed_any",
    ] {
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
        "BUFFER",
        "start_into",
        "step_into",
        "run_loop",
        "run_entry",
        "run_exit",
        "dispatch_single",
        "dispatch_null",
        "has_null_handler_in_current_state",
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
        (st.entry.into_iter())
            .chain(st.exit)
            .chain(st.actions.iter().flat_map(|a| a.code()))
            .for_each(&mut register_handler);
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
    log: &mut EmitLog,
) {
    let mname = reg.machine_names[&m.id].clone();
    let state_enum = format!("{mname}State");
    let goto_enum = format!("{mname}Goto");
    let flow_enum = format!("{mname}Flow");
    let uses_defer = machine_uses_defer(core, m);
    let uses_null = machine_uses_null_handler(m);
    let field_names = build_field_names(core, m);
    let (method_names, all_funs) = build_method_names(core, m);

    let start_sid = m.start_state.or_else(|| m.states.first().map(|s| s.id));
    let start_state_rust = start_sid
        .and_then(|sid| reg.state_names.get(&(m.id, sid)).cloned())
        .unwrap_or_else(|| "Init".to_string());
    let params = &m.fields[..m.param_count];
    let start_payload_ptype = if params.is_empty() {
        start_sid.and_then(|sid| state_entry_param_type(core, m.id, sid))
    } else {
        Some(m.payload.clone())
    };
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

    let actions = action_variants(reg, m);
    emit_action_enum(w, &mname, &actions);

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
        w.writeln("Dispatch(Event),");
    });
    w.blank();

    // 3. Machine struct
    w.writeln("#[derive(Debug, Clone)]");
    w.block(&format!("pub struct {mname}"), |w| {
        w.writeln("pub id: MachineId,");
        w.writeln(&format!("pub state: {state_enum},"));
        w.writeln("pub started: bool,");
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
        let buffer = match m.buffer {
            Some(BufferKind::Queue) => "Some(BufferKind::Queue)",
            Some(BufferKind::PerSender) => "Some(BufferKind::PerSender)",
            Some(BufferKind::Bag) => "Some(BufferKind::Bag)",
            None => "None",
        };
        w.writeln("/// The `[buffer = ...]` of the model. `None` means that the model does not say.");
        w.writeln(&format!(
            "pub const BUFFER: std::option::Option<BufferKind> = std::option::Option::{buffer};"
        ));
        w.blank();

        // `new`
        w.block("pub fn new(id: MachineId) -> Self", |w| {
            w.block("Self", |w| {
                w.writeln("id,");
                w.writeln(&format!("state: {state_enum}::{start_state_rust},"));
                w.writeln("started: false,");
                w.writeln("halted: false,");
                if uses_defer {
                    w.writeln("deferred: VecDeque::new(),");
                }
                for &vid in &m.fields {
                    if let Some(v) = core.vars.get(vid.0 as usize)
                        && !v.is_ghost
                        && let Some(fname) = field_names.get(&vid)
                    {
                        let start = field_start_value(core, reg, v, log);
                        w.writeln(&format!("{fname}: {start},"));
                    }
                }
            });
        });
        w.blank();

        // A machine that creates others needs their ids from the host.
        let (ids_param, new_outbox) = if !m.creates.is_empty() {
            (
                ", new_id: &mut dyn FnMut() -> MachineId",
                "Outbox::with_ids(new_id)",
            )
        } else {
            ("", "Outbox::new()")
        };

        // `start`
        w.writeln("/// Runs the entry of the start state. Fails with the effects from before the failure.");
        w.block(
            &format!(
                "pub fn start(&mut self, payload: std::option::Option<{start_payload_rust}>{ids_param}) -> std::result::Result<std::vec::Vec<Effect>, StepFailure>"
            ),
            |w| {
                w.writeln(&format!("let mut effects = {new_outbox};"));
                w.writeln("let result = self.start_into(payload, &mut effects);");
                w.writeln("effects.finish(result)");
            },
        );
        w.blank();
        w.block(
            &format!(
                "fn start_into(&mut self, payload: std::option::Option<{start_payload_rust}>, effects: &mut Outbox<'_>) -> std::result::Result<(), StepError>"
            ),
            |w| {
                w.block("if self.started", |w| {
                    w.writeln(
                        "return std::result::Result::Err(StepError::InvalidOperation(\"machine has already been started\".to_string()));",
                    );
                });
                if start_payload_ptype.is_some() {
                    w.block("let std::option::Option::Some(payload) = payload else", |w| {
                        w.writeln(
                            "return std::result::Result::Err(StepError::InvalidOperation(\"machine requires start(Some(payload))\".to_string()));",
                        );
                    });
                    w.writeln(";");
                    w.writeln("self.started = true;");
                    // The entry code of a machine with parameters takes no payload.
                    let args = (reg.named_tuple_def(&m.payload)).map_or(&[][..], |d| &d.fields);
                    for (vid, (_, arg, _)) in params.iter().zip(args) {
                        w.writeln(&format!("self.{} = payload.{arg};", field_names[vid]));
                    }
                    let payload = if params.is_empty() { "(payload)" } else { "" };
                    w.writeln(&format!(
                        "self.run_loop({flow_enum}::Enter({goto_enum}::{start_state_rust}{payload}), effects)"
                    ));
                } else {
                    w.writeln("self.started = true;");
                    w.writeln(&format!(
                        "self.run_loop({flow_enum}::Enter({goto_enum}::{start_state_rust}), effects)"
                    ));
                }
            },
        );
        w.blank();

        // `step`
        w.writeln("/// Handles one event. Fails with the effects from before the failure.");
        w.block(
            &format!(
                "pub fn step(&mut self, event: Event{ids_param}) -> std::result::Result<std::vec::Vec<Effect>, StepFailure>"
            ),
            |w| {
                w.writeln(&format!("let mut effects = {new_outbox};"));
                w.writeln("let result = self.step_into(event, &mut effects);");
                w.writeln("effects.finish(result)");
            },
        );
        w.blank();
        w.block(
            "fn step_into(&mut self, event: Event, effects: &mut Outbox<'_>) -> std::result::Result<(), StepError>",
            |w| {
                w.block("if self.halted", |w| {
                    w.writeln("return std::result::Result::Ok(());");
                });
                w.block("if !self.started", |w| {
                    if start_payload_ptype.is_none() {
                        w.writeln("self.start_into(std::option::Option::None, effects)?;");
                        w.block("if self.halted", |w| {
                            w.writeln("return std::result::Result::Ok(());");
                        });
                    } else {
                        w.writeln(
                            "return std::result::Result::Err(StepError::InvalidOperation(\"machine requires start(Some(payload)) before step()\".to_string()));",
                        );
                    }
                });
                w.writeln(&format!("self.run_loop({flow_enum}::Dispatch(event), effects)"));
            },
        );
        w.blank();

        if !actions.is_empty() {
            let names = &method_names;
            emit_action_methods(w, core, reg, m, &actions, names, ids_param, new_outbox);
        }

        // `run_loop` (iterative outer loop: O(1) stack depth for deferred draining + bounded `on null`)
        w.block(
            &format!(
                "fn run_loop(&mut self, initial: {flow_enum}<()>, effects: &mut Outbox<'_>) -> std::result::Result<(), StepError>"
            ),
            |w| {
                w.writeln("let mut __p_tmp_pending = std::option::Option::Some(initial);");
                if uses_null {
                    w.writeln("const __P_MAX_NULL_STEPS: usize = 1024;");
                    w.writeln("let mut __p_tmp_null_steps: usize = 0;");
                }
                w.block("loop", |w| {
                    w.block(
                        "while let std::option::Option::Some(__p_tmp_action) = __p_tmp_pending.take()",
                        |w| {
                            w.block("if self.halted", |w| {
                                w.writeln("return std::result::Result::Ok(());");
                            });
                            w.block("match __p_tmp_action", |w| {
                                w.writeln(&format!("{flow_enum}::Done(()) => {{}}"));
                                w.block(&format!("{flow_enum}::Goto(__p_tmp_target) =>"), |w| {
                                    w.writeln("self.run_exit(effects)?;");
                                    w.writeln(&format!(
                                        "__p_tmp_pending = std::option::Option::Some({flow_enum}::Enter(__p_tmp_target));"
                                    ));
                                });
                                w.block(&format!("{flow_enum}::Enter(__p_tmp_target) =>"), |w| {
                                    w.writeln(
                                        "let __p_tmp_next = self.run_entry(__p_tmp_target, effects)?;",
                                    );
                                    w.block("match __p_tmp_next", |w| {
                                        w.writeln(&format!("{flow_enum}::Done(()) => {{}}"));
                                        w.writeln(
                                            "__p_tmp_other => __p_tmp_pending = std::option::Option::Some(__p_tmp_other),",
                                        );
                                    });
                                });
                                w.block(&format!("{flow_enum}::Raise(__p_tmp_ev) =>"), |w| {
                                    w.writeln(
                                        "let __p_tmp_next = self.dispatch_single(__p_tmp_ev, true, effects)?;",
                                    );
                                    w.block("match __p_tmp_next", |w| {
                                        w.writeln(&format!("{flow_enum}::Done(()) => {{}}"));
                                        w.writeln(
                                            "__p_tmp_other => __p_tmp_pending = std::option::Option::Some(__p_tmp_other),",
                                        );
                                    });
                                });
                                w.block(&format!("{flow_enum}::Dispatch(__p_tmp_ev) =>"), |w| {
                                    w.writeln(
                                        "let __p_tmp_next = self.dispatch_single(__p_tmp_ev, false, effects)?;",
                                    );
                                    w.block("match __p_tmp_next", |w| {
                                        w.writeln(&format!("{flow_enum}::Done(()) => {{}}"));
                                        w.writeln(
                                            "__p_tmp_other => __p_tmp_pending = std::option::Option::Some(__p_tmp_other),",
                                        );
                                    });
                                });
                            });
                        },
                    );
                    w.block("if self.halted", |w| {
                        w.writeln("break;");
                    });
                    if uses_defer {
                        w.block(
                            "if let std::option::Option::Some(__p_tmp_idx) = self.deferred.iter().position(|__p_tmp_ev| !self.is_deferred_in_current_state(__p_tmp_ev))",
                            |w| {
                                w.block(
                                    "if let std::option::Option::Some(__p_tmp_ev) = self.deferred.remove(__p_tmp_idx)",
                                    |w| {
                                        w.writeln(&format!(
                                            "__p_tmp_pending = std::option::Option::Some({flow_enum}::Dispatch(__p_tmp_ev));"
                                        ));
                                        w.writeln("continue;");
                                    },
                                );
                            },
                        );
                    }
                    if uses_null {
                        w.block("if self.has_null_handler_in_current_state()", |w| {
                            w.writeln("__p_tmp_null_steps += 1;");
                            w.block("if __p_tmp_null_steps > __P_MAX_NULL_STEPS", |w| {
                                w.writeln(
                                    "return std::result::Result::Err(StepError::InvalidOperation(\"exceeded maximum null transition steps (1024)\".to_string()));",
                                );
                            });
                            w.writeln("let __p_tmp_next = self.dispatch_null(effects)?;");
                            w.block("match __p_tmp_next", |w| {
                                w.writeln(&format!("{flow_enum}::Done(()) => {{}}"));
                                w.writeln(
                                    "__p_tmp_other => __p_tmp_pending = std::option::Option::Some(__p_tmp_other),",
                                );
                            });
                            w.writeln("continue;");
                        });
                    }
                    w.writeln("break;");
                });
                w.writeln("std::result::Result::Ok(())");
            },
        );
        w.blank();

        // `run_entry`
        w.block(
            &format!(
                "fn run_entry(&mut self, target: {goto_enum}, effects: &mut Outbox<'_>) -> std::result::Result<{flow_enum}<()>, StepError>"
            ),
            |w| {
                w.block("match target", |w| {
                    if m.states.is_empty() {
                        w.writeln(&format!(
                            "{goto_enum}::Init => {{ self.state = {state_enum}::Init; std::result::Result::Ok({flow_enum}::Done(())) }}"
                        ));
                    } else {
                        for st in &m.states {
                            let sname = &reg.state_names[&(m.id, st.id)];
                            let has_param = state_entry_param_type(core, m.id, st.id).is_some();
                            let pat = if has_param {
                                format!("{goto_enum}::{sname}(__p_tmp_payload)")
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
                                        format!("self.{emname}(__p_tmp_payload, effects)?")
                                    } else {
                                        format!("self.{emname}(effects)?")
                                    };
                                    if fun_uses_flow(efun) {
                                        w.writeln(&format!("match {call} {{"));
                                        w.indent();
                                        w.writeln(&format!(
                                            "{flow_enum}::Done(_) => std::result::Result::Ok({flow_enum}::Done(())),"
                                        ));
                                        w.writeln(&format!(
                                            "{flow_enum}::Goto(__p_tmp_g) => std::result::Result::Ok({flow_enum}::Goto(__p_tmp_g)),"
                                        ));
                                        w.writeln(&format!(
                                            "{flow_enum}::Enter(__p_tmp_g) => std::result::Result::Ok({flow_enum}::Enter(__p_tmp_g)),"
                                        ));
                                        w.writeln(&format!(
                                            "{flow_enum}::Raise(__p_tmp_e) => std::result::Result::Ok({flow_enum}::Raise(__p_tmp_e)),"
                                        ));
                                        w.writeln(&format!(
                                            "{flow_enum}::Dispatch(__p_tmp_e) => std::result::Result::Ok({flow_enum}::Dispatch(__p_tmp_e)),"
                                        ));
                                        w.dedent();
                                        w.writeln("}");
                                    } else {
                                        w.writeln(&format!("let _ = {call};"));
                                        w.writeln(&format!(
                                            "std::result::Result::Ok({flow_enum}::Done(()))"
                                        ));
                                    }
                                } else {
                                    w.writeln(&format!(
                                        "std::result::Result::Ok({flow_enum}::Done(()))"
                                    ));
                                }
                            });
                        }
                    }
                });
            },
        );
        w.blank();

        // `run_exit` (rejects `goto`/`raise` inside `exit` handlers)
        w.block(
            "fn run_exit(&mut self, effects: &mut Outbox<'_>) -> std::result::Result<(), StepError>",
            |w| {
                w.block("match self.state", |w| {
                    for st in &m.states {
                        if let Some(exit_fid) = st.exit
                            && let Some(xfun) = core.funs.get(exit_fid.0 as usize)
                        {
                            let sname = &reg.state_names[&(m.id, st.id)];
                            let xmname = &method_names[&exit_fid];
                            w.block(&format!("{state_enum}::{sname} =>"), |w| {
                                if fun_uses_flow(xfun) {
                                    w.writeln(&format!("match self.{xmname}(effects)? {{"));
                                    w.indent();
                                    w.writeln(&format!(
                                        "{flow_enum}::Done(_) => std::result::Result::Ok(()),"
                                    ));
                                    w.writeln(&format!(
                                        "{flow_enum}::Goto(_) | {flow_enum}::Enter(_) | {flow_enum}::Raise(_) | {flow_enum}::Dispatch(_) => std::result::Result::Err(StepError::InvalidOperation(\"goto/raise is not permitted inside exit handler\".to_string())),"
                                    ));
                                    w.dedent();
                                    w.writeln("}");
                                } else {
                                    w.writeln(&format!("let _ = self.{xmname}(effects)?;"));
                                    w.writeln("std::result::Result::Ok(())");
                                }
                            });
                        }
                    }
                    w.writeln("_ => std::result::Result::Ok(()),");
                });
            },
        );
        w.blank();

        // `dispatch_single`
        w.block(
            &format!(
                "fn dispatch_single(&mut self, event: Event, from_raise: bool, effects: &mut Outbox<'_>) -> std::result::Result<{flow_enum}<()>, StepError>"
            ),
            |w| {
                w.writeln("let _ = from_raise;");
                w.block("if matches!(event, Event::Null)", |w| {
                    w.writeln(
                        "return std::result::Result::Err(StepError::InvalidOperation(\"cannot dispatch null event\".to_string()));",
                    );
                });
                w.block("match self.state", |w| {
                    if m.states.is_empty() {
                        w.block(&format!("{state_enum}::Init =>"), |w| {
                            w.block("if matches!(event, Event::Halt)", |w| {
                                if uses_defer {
                                    w.writeln("self.deferred.clear();");
                                }
                                w.writeln("self.halted = true;");
                                w.writeln("effects.push(Effect::Halt);");
                                w.writeln(&format!(
                                    "return std::result::Result::Ok({flow_enum}::Done(()));"
                                ));
                            });
                            w.writeln(&format!(
                                "std::result::Result::Err(StepError::UnhandledEvent {{ machine: {:?}, state: self.state.name(), event: event.event_name() }})",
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
                                        if *eid == EVENT_NULL {
                                            continue;
                                        }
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
                                            ev_meta,
                                            act,
                                        );
                                    }
                                    if !has_explicit_halt {
                                        w.block("Event::Halt =>", |w| {
                                            // A machine that halts leaves its state.
                                            if st.exit.is_some() {
                                                w.writeln("self.run_exit(effects)?;");
                                            }
                                            if uses_defer {
                                                w.writeln("self.deferred.clear();");
                                            }
                                            w.writeln("self.halted = true;");
                                            w.writeln("effects.push(Effect::Halt);");
                                            w.writeln(&format!(
                                                "std::result::Result::Ok({flow_enum}::Done(()))"
                                            ));
                                        });
                                    }
                                    w.writeln(&format!(
                                        "__p_tmp_other => std::result::Result::Err(StepError::UnhandledEvent {{ machine: {:?}, state: self.state.name(), event: __p_tmp_other.event_name() }}),",
                                        m.name.as_str()
                                    ));
                                });
                            });
                        }
                    }
                });
            },
        );

        // `has_null_handler_in_current_state` + `dispatch_null` (for `on null` handlers)
        if uses_null {
            w.blank();
            w.block("fn has_null_handler_in_current_state(&self) -> bool", |w| {
                let null_states: Vec<String> = m
                    .states
                    .iter()
                    .filter(|st| {
                        st.handlers.iter().any(|(eid, act)| {
                            *eid == EVENT_NULL
                                && matches!(
                                    act,
                                    HirStateAction::Do { .. } | HirStateAction::Goto { .. }
                                )
                        })
                    })
                    .map(|st| format!("{state_enum}::{}", reg.state_names[&(m.id, st.id)]))
                    .collect();
                if null_states.is_empty() {
                    w.writeln("false");
                } else {
                    w.writeln(&format!(
                        "matches!(self.state, {})",
                        null_states.join(" | ")
                    ));
                }
            });
            w.blank();
            w.block(
                &format!(
                    "fn dispatch_null(&mut self, effects: &mut Outbox<'_>) -> std::result::Result<{flow_enum}<()>, StepError>"
                ),
                |w| {
                    w.block("match self.state", |w| {
                        for st in &m.states {
                            let Some((_, act)) = st.handlers.iter().find(|(eid, act)| {
                                *eid == EVENT_NULL
                                    && matches!(
                                        act,
                                        HirStateAction::Do { .. } | HirStateAction::Goto { .. }
                                    )
                            }) else {
                                continue;
                            };
                            let sname = &reg.state_names[&(m.id, st.id)];
                            w.block(&format!("{state_enum}::{sname} =>"), |w| {
                                emit_null_action_body(
                                    w,
                                    core,
                                    reg,
                                    m,
                                    &flow_enum,
                                    &goto_enum,
                                    &method_names,
                                    act,
                                );
                            });
                        }
                        w.writeln(&format!(
                            "_ => std::result::Result::Ok({flow_enum}::Done(())),"
                        ));
                    });
                },
            );
        }

        // `is_deferred_in_current_state`
        if uses_defer {
            w.blank();
            w.block(
                "fn is_deferred_in_current_state(&self, event: &Event) -> bool",
                |w| {
                    w.block("match self.state", |w| {
                        for st in &m.states {
                            let deferred_evs: Vec<EventId> = st
                                .handlers
                                .iter()
                                .filter_map(|(eid, act)| {
                                    if *eid != EVENT_NULL
                                        && matches!(act, HirStateAction::Defer(_))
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
            params_sig.push("effects: &mut Outbox<'_>".to_string());
            let ret_ty_str = reg.format_ptype(&f.ret, true);
            let uses_flow = fun_uses_flow(f);
            let full_ret = if uses_flow {
                format!("std::result::Result<{flow_enum}<{ret_ty_str}>, StepError>")
            } else {
                format!("std::result::Result<{ret_ty_str}, StepError>")
            };

            w.block(
                &format!("fn {rmname}({}) -> {full_ret}", params_sig.join(", ")),
                |w| {
                    if f.is_foreign {
                        log.unsupported(
                            f.span,
                            format_args!("the foreign function '{}::{}'", m.name, f.name),
                            HELP_BODY,
                        );
                        let def = reg.default_expr(&f.ret, true);
                        if uses_flow {
                            w.writeln(&format!(
                                "std::result::Result::Ok({flow_enum}::Done({def}))"
                            ));
                        } else {
                            w.writeln(&format!("std::result::Result::Ok({def})"));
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
                        tmp_counter: 0,
                        log,
                    };
                    emit_fun_body(w, &mut ctx, f);
                },
            );
        }
    });
}

/// An action of a state, with the name of its variant in the generated `<Machine>Action`.
struct ActionVariant<'a> {
    name: String,
    state: &'a IrState,
    action: &'a HirAction,
}

fn action_variants<'a>(reg: &RustTypeRegistry, m: &'a IrMachine) -> Vec<ActionVariant<'a>> {
    let mut used = BTreeSet::new();
    let mut out = Vec::new();
    for state in &m.states {
        for action in &state.actions {
            let state_name = &reg.state_names[&(m.id, state.id)];
            let base = format!("{state_name}{}", to_upper_ident(&action.name));
            out.push(ActionVariant {
                name: claim_unique(&mut used, &base),
                state,
                action,
            });
        }
    }
    out
}

/// `<Machine>Action`, if the machine has actions.
fn emit_action_enum(w: &mut RustWriter, mname: &str, actions: &[ActionVariant<'_>]) {
    if actions.is_empty() {
        return;
    }
    let action_enum = format!("{mname}Action");
    w.writeln("/// The actions of the model. The host decides when to start one that is possible.");
    w.writeln("#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]");
    w.block(&format!("pub enum {action_enum}"), |w| {
        for a in actions {
            w.writeln(&format!("{},", a.name));
        }
    });
    w.blank();
    w.block(&format!("impl {action_enum}"), |w| {
        w.writeln("/// The state and the name of the action in the model.");
        w.block("pub fn name(self) -> &'static str", |w| {
            w.block("match self", |w| {
                for a in actions {
                    let name = format!("{}.{}", a.state.name, a.action.name);
                    w.writeln(&format!("Self::{} => {name:?},", a.name));
                }
            });
        });
        w.blank();
        w.writeln("/// Whether the model says `fair action`: if it stays possible, the host must start it");
        w.writeln("/// sooner or later. Nothing requires any other action to happen.");
        w.block("pub fn is_fair(self) -> bool", |w| {
            w.block("match self", |w| {
                for a in actions {
                    w.writeln(&format!("Self::{} => {},", a.name, a.action.is_fair));
                }
            });
        });
    });
    w.blank();
}

/// `enabled_actions` and `act`.
#[allow(clippy::too_many_arguments)]
fn emit_action_methods(
    w: &mut RustWriter,
    core: &CoreProgram,
    reg: &RustTypeRegistry,
    m: &IrMachine,
    actions: &[ActionVariant<'_>],
    method_names: &BTreeMap<FunId, String>,
    ids_param: &str,
    new_outbox: &str,
) {
    let mname = &reg.machine_names[&m.id];
    let (action_enum, state_enum) = (format!("{mname}Action"), format!("{mname}State"));
    let (flow_enum, goto_enum) = (format!("{mname}Flow"), format!("{mname}Goto"));

    w.writeln(
        "/// The actions that are possible now, between two calls of `step`. Changes nothing.",
    );
    w.block(
        &format!("pub fn enabled_actions(&mut self) -> std::result::Result<std::vec::Vec<{action_enum}>, StepError>"),
        |w| {
            w.writeln("let mut __p_tmp_found = std::vec::Vec::new();");
            w.block("if !self.started || self.halted", |w| {
                w.writeln("return std::result::Result::Ok(__p_tmp_found);");
            });
            for a in actions {
                let state = &reg.state_names[&(m.id, a.state.id)];
                let mut test = format!("matches!(self.state, {state_enum}::{state})");
                if let Some(when) = a.action.when {
                    let when = &method_names[&when];
                    test.push_str(&format!(" && self.{when}(&mut Outbox::new())?"));
                }
                w.block(&format!("if {test}"), |w| {
                    w.writeln(&format!("__p_tmp_found.push({action_enum}::{});", a.name));
                });
            }
            w.writeln("std::result::Result::Ok(__p_tmp_found)");
        },
    );
    w.blank();

    w.writeln("/// Starts `action`, which must be possible. Fails with the effects from before the failure.");
    w.block(
        &format!("pub fn act(&mut self, action: {action_enum}{ids_param}) -> std::result::Result<std::vec::Vec<Effect>, StepFailure>"),
        |w| {
            w.writeln(&format!("let mut effects = {new_outbox};"));
            w.writeln("let result = self.act_into(action, &mut effects);");
            w.writeln("effects.finish(result)");
        },
    );
    w.blank();
    w.block(
        &format!("fn act_into(&mut self, action: {action_enum}, effects: &mut Outbox<'_>) -> std::result::Result<(), StepError>"),
        |w| {
            w.block("if !self.enabled_actions()?.contains(&action)", |w| {
                w.writeln("return std::result::Result::Err(StepError::InvalidOperation(format!(\"action '{}' is not possible now\", action.name())));");
            });
            w.writeln("let __p_tmp_next = self.dispatch_action(action, effects)?;");
            w.writeln("self.run_loop(__p_tmp_next, effects)");
        },
    );
    w.blank();
    w.block(
        &format!("fn dispatch_action(&mut self, action: {action_enum}, effects: &mut Outbox<'_>) -> std::result::Result<{flow_enum}<()>, StepError>"),
        |w| {
            w.block("match action", |w| {
                for a in actions {
                    w.block(&format!("{action_enum}::{} =>", a.name), |w| {
                        let body = HirStateAction::Do {
                            handler: a.action.body,
                            span: a.action.span,
                        };
                        emit_null_action_body(
                            w, core, reg, m, &flow_enum, &goto_enum, method_names, &body,
                        );
                    });
                }
            });
        },
    );
    w.blank();
}

#[allow(clippy::too_many_arguments)]
fn emit_null_action_body(
    w: &mut RustWriter,
    core: &CoreProgram,
    reg: &RustTypeRegistry,
    m: &IrMachine,
    flow_enum: &str,
    goto_enum: &str,
    method_names: &BTreeMap<FunId, String>,
    act: &HirStateAction,
) {
    match act {
        HirStateAction::Do { handler, .. } => {
            let Some(hfun) = core.funs.get(handler.0 as usize) else {
                w.writeln(&format!("std::result::Result::Ok({flow_enum}::Done(()))"));
                return;
            };
            let hmname = &method_names[handler];
            let param_ty = hfun
                .params
                .first()
                .and_then(|vid| core.vars.get(vid.0 as usize))
                .filter(|v| !v.is_ghost)
                .map(|v| &v.ty);
            let call = if let Some(pty) = param_ty {
                let def = reg.default_expr(pty, true);
                format!("self.{hmname}({def}, effects)?")
            } else {
                format!("self.{hmname}(effects)?")
            };
            if fun_uses_flow(hfun) {
                w.writeln(&format!("match {call} {{"));
                w.indent();
                w.writeln(&format!(
                    "{flow_enum}::Done(_) => std::result::Result::Ok({flow_enum}::Done(())),"
                ));
                w.writeln(&format!(
                    "{flow_enum}::Goto(__p_tmp_g) => std::result::Result::Ok({flow_enum}::Goto(__p_tmp_g)),"
                ));
                w.writeln(&format!(
                    "{flow_enum}::Enter(__p_tmp_g) => std::result::Result::Ok({flow_enum}::Enter(__p_tmp_g)),"
                ));
                w.writeln(&format!(
                    "{flow_enum}::Raise(__p_tmp_e) => std::result::Result::Ok({flow_enum}::Raise(__p_tmp_e)),"
                ));
                w.writeln(&format!(
                    "{flow_enum}::Dispatch(__p_tmp_e) => std::result::Result::Ok({flow_enum}::Dispatch(__p_tmp_e)),"
                ));
                w.dedent();
                w.writeln("}");
            } else {
                w.writeln(&format!("let _ = {call};"));
                w.writeln(&format!("std::result::Result::Ok({flow_enum}::Done(()))"));
            }
        }
        HirStateAction::Goto {
            target,
            transition_fn,
            ..
        } => {
            let target_name = &reg.state_names[&(m.id, *target)];
            let target_entry_ty = state_entry_param_type(core, m.id, *target);
            let target_expr = if let Some(pty) = &target_entry_ty {
                let def = reg.default_expr(pty, true);
                format!("{goto_enum}::{target_name}({def})")
            } else {
                format!("{goto_enum}::{target_name}")
            };
            if let Some(tf_id) = transition_fn
                && let Some(tfun) = core.funs.get(tf_id.0 as usize)
            {
                let tfname = &method_names[tf_id];
                let tf_param_ty = tfun
                    .params
                    .first()
                    .and_then(|vid| core.vars.get(vid.0 as usize))
                    .filter(|v| !v.is_ghost)
                    .map(|v| &v.ty);
                w.writeln("self.run_exit(effects)?;");
                let call = if let Some(pty) = tf_param_ty {
                    let def = reg.default_expr(pty, true);
                    format!("self.{tfname}({def}, effects)?")
                } else {
                    format!("self.{tfname}(effects)?")
                };
                if fun_uses_flow(tfun) {
                    w.writeln(&format!("match {call} {{"));
                    w.indent();
                    w.writeln(&format!(
                        "{flow_enum}::Done(_) => std::result::Result::Ok({flow_enum}::Enter({target_expr})),"
                    ));
                    w.writeln(&format!(
                        "{flow_enum}::Goto(_) | {flow_enum}::Enter(_) | {flow_enum}::Raise(_) | {flow_enum}::Dispatch(_) => std::result::Result::Err(StepError::InvalidOperation(\"goto/raise is not permitted inside transition function\".to_string())),"
                    ));
                    w.dedent();
                    w.writeln("}");
                } else {
                    w.writeln(&format!("let _ = {call};"));
                    w.writeln(&format!(
                        "std::result::Result::Ok({flow_enum}::Enter({target_expr}))"
                    ));
                }
            } else {
                w.writeln(&format!(
                    "std::result::Result::Ok({flow_enum}::Goto({target_expr}))"
                ));
            }
        }
        _ => {
            w.writeln(&format!("std::result::Result::Ok({flow_enum}::Done(()))"));
        }
    }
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
    _eid: EventId,
    ev_meta: &crate::types::EventMeta,
    act: &HirStateAction,
) {
    let variant_name = ev_meta.variant_name.as_str();
    let is_unit = ev_meta.is_unit;
    let is_boxed = ev_meta.is_boxed;
    let mut tmp_counter = 0usize;

    match act {
        HirStateAction::Ignore(_) => {
            let pat = if is_unit {
                format!("Event::{variant_name}")
            } else {
                format!("Event::{variant_name}(_)")
            };
            w.writeln(&format!(
                "{pat} => std::result::Result::Ok({flow_enum}::Done(())),"
            ));
        }
        HirStateAction::Defer(_) => {
            let pat = if is_unit {
                format!("__p_tmp_ev @ Event::{variant_name}")
            } else {
                format!("__p_tmp_ev @ Event::{variant_name}(_)")
            };
            w.block(&format!("{pat} =>"), |w| {
                w.block("if from_raise", |w| {
                    w.writeln(&format!(
                        "return std::result::Result::Err(StepError::InvalidOperation(format!(\"cannot raise deferred event '{{}}' in {}::{{}}\", __p_tmp_ev.event_name(), self.state.name())));",
                        m.name.as_str()
                    ));
                });
                w.writeln("self.deferred.push_back(__p_tmp_ev);");
                w.writeln(&format!("std::result::Result::Ok({flow_enum}::Done(()))"));
            });
        }
        HirStateAction::Do { handler, .. } => {
            let Some(hfun) = core.funs.get(handler.0 as usize) else {
                return;
            };
            let hmname = &method_names[handler];
            let param_ty = hfun
                .params
                .first()
                .and_then(|vid| core.vars.get(vid.0 as usize))
                .filter(|v| !v.is_ghost)
                .map(|v| &v.ty);
            let adapted_arg = if !is_unit {
                param_ty.and_then(|pty| {
                    adapt_event_payload(
                        reg,
                        true,
                        "__p_tmp_payload",
                        &ev_meta.payload_ptype,
                        pty,
                        &mut tmp_counter,
                    )
                })
            } else {
                None
            };
            let bind_payload = adapted_arg.is_some();
            let pat = if is_unit {
                format!("Event::{variant_name}")
            } else if bind_payload {
                format!("Event::{variant_name}(__p_tmp_payload)")
            } else {
                format!("Event::{variant_name}(_)")
            };
            w.block(&format!("{pat} =>"), |w| {
                if bind_payload && is_boxed {
                    w.writeln("let __p_tmp_payload = *__p_tmp_payload;");
                }
                let call = if let Some(arg) = adapted_arg {
                    format!("self.{hmname}({arg}, effects)?")
                } else if let Some(pty) = param_ty {
                    let def = reg.default_expr(pty, true);
                    format!("self.{hmname}({def}, effects)?")
                } else {
                    format!("self.{hmname}(effects)?")
                };
                if fun_uses_flow(hfun) {
                    w.writeln(&format!("match {call} {{"));
                    w.indent();
                    w.writeln(&format!(
                        "{flow_enum}::Done(_) => std::result::Result::Ok({flow_enum}::Done(())),"
                    ));
                    w.writeln(&format!(
                        "{flow_enum}::Goto(__p_tmp_g) => std::result::Result::Ok({flow_enum}::Goto(__p_tmp_g)),"
                    ));
                    w.writeln(&format!(
                        "{flow_enum}::Enter(__p_tmp_g) => std::result::Result::Ok({flow_enum}::Enter(__p_tmp_g)),"
                    ));
                    w.writeln(&format!(
                        "{flow_enum}::Raise(__p_tmp_e) => std::result::Result::Ok({flow_enum}::Raise(__p_tmp_e)),"
                    ));
                    w.writeln(&format!(
                        "{flow_enum}::Dispatch(__p_tmp_e) => std::result::Result::Ok({flow_enum}::Dispatch(__p_tmp_e)),"
                    ));
                    w.dedent();
                    w.writeln("}");
                } else {
                    w.writeln(&format!("let _ = {call};"));
                    w.writeln(&format!("std::result::Result::Ok({flow_enum}::Done(()))"));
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
            let adapted_entry = if !is_unit {
                target_entry_ty.as_ref().and_then(|ety| {
                    adapt_event_payload(
                        reg,
                        true,
                        "__p_tmp_payload",
                        &ev_meta.payload_ptype,
                        ety,
                        &mut tmp_counter,
                    )
                })
            } else {
                None
            };

            if let Some(tf_id) = transition_fn
                && let Some(tfun) = core.funs.get(tf_id.0 as usize)
            {
                let tfname = &method_names[tf_id];
                let tf_param_ty = tfun
                    .params
                    .first()
                    .and_then(|vid| core.vars.get(vid.0 as usize))
                    .filter(|v| !v.is_ghost)
                    .map(|v| &v.ty);
                let tf_src_expr = if adapted_entry.is_some() && !reg.is_copy_norm(&ev_meta.payload)
                {
                    "__p_tmp_payload.clone()"
                } else {
                    "__p_tmp_payload"
                };
                let adapted_tf = if !is_unit {
                    tf_param_ty.and_then(|pty| {
                        adapt_event_payload(
                            reg,
                            true,
                            tf_src_expr,
                            &ev_meta.payload_ptype,
                            pty,
                            &mut tmp_counter,
                        )
                    })
                } else {
                    None
                };
                let bind_payload = adapted_tf.is_some() || adapted_entry.is_some();
                let pat = if is_unit {
                    format!("Event::{variant_name}")
                } else if bind_payload {
                    format!("Event::{variant_name}(__p_tmp_payload)")
                } else {
                    format!("Event::{variant_name}(_)")
                };
                w.block(&format!("{pat} =>"), |w| {
                    if bind_payload && is_boxed {
                        w.writeln("let __p_tmp_payload = *__p_tmp_payload;");
                    }
                    w.writeln("self.run_exit(effects)?;");
                    let call = if let Some(arg) = adapted_tf {
                        format!("self.{tfname}({arg}, effects)?")
                    } else if let Some(pty) = tf_param_ty {
                        let def = reg.default_expr(pty, true);
                        format!("self.{tfname}({def}, effects)?")
                    } else {
                        format!("self.{tfname}(effects)?")
                    };
                    let enter_target = if let Some(pty) = &target_entry_ty {
                        if let Some(earg) = adapted_entry {
                            format!("{goto_enum}::{target_name}({earg})")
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
                            "{flow_enum}::Done(_) => std::result::Result::Ok({flow_enum}::Enter({enter_target})),"
                        ));
                        w.writeln(&format!(
                            "{flow_enum}::Goto(_) | {flow_enum}::Enter(_) | {flow_enum}::Raise(_) | {flow_enum}::Dispatch(_) => std::result::Result::Err(StepError::InvalidOperation(\"goto/raise is not permitted inside transition function\".to_string())),"
                        ));
                        w.dedent();
                        w.writeln("}");
                    } else {
                        w.writeln(&format!("let _ = {call};"));
                        w.writeln(&format!(
                            "std::result::Result::Ok({flow_enum}::Enter({enter_target}))"
                        ));
                    }
                });
            } else {
                let bind_payload = adapted_entry.is_some();
                let pat = if is_unit {
                    format!("Event::{variant_name}")
                } else if bind_payload {
                    format!("Event::{variant_name}(__p_tmp_payload)")
                } else {
                    format!("Event::{variant_name}(_)")
                };
                w.block(&format!("{pat} =>"), |w| {
                    if bind_payload && is_boxed {
                        w.writeln("let __p_tmp_payload = *__p_tmp_payload;");
                    }
                    let goto_expr = if let Some(ety) = &target_entry_ty {
                        if let Some(earg) = adapted_entry {
                            format!("{goto_enum}::{target_name}({earg})")
                        } else {
                            let def = reg.default_expr(ety, true);
                            format!("{goto_enum}::{target_name}({def})")
                        }
                    } else {
                        format!("{goto_enum}::{target_name}")
                    };
                    w.writeln(&format!(
                        "std::result::Result::Ok({flow_enum}::Goto({goto_expr}))"
                    ));
                });
            }
        }
    }
}
