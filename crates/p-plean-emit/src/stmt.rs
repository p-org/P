//! Machine, spec monitor, state, handler, and statement lowering (`p-ir -> PLean`).

use std::collections::{BTreeMap, BTreeSet};

use p_diag::{Diagnostic, codes};
use p_ir::p_sema::hir::{HirExpr, HirExprKind, HirLValue, HirLValueKind, HirStateAction, HirStmt};
use p_ir::p_sema::ty::PType;
use p_ir::p_sema::{EVENT_HALT, EventId, MachineKind, StateId, Temperature, VarId};
use p_ir::{CoreProgram, IrFun, IrMachine, IrState};

use crate::checks::can_fail;
use crate::expr::{HandlerExprCtx, PureMeta, SpecExprCtx, resolve_interface_machine_name};
use crate::types::{TypeRegistry, sanitize_ident};
use crate::writer::LeanWriter;

pub(crate) fn emit_machine(
    w: &mut LeanWriter<'_>,
    core: &CoreProgram,
    types: &TypeRegistry,
    pures: &PureMeta,
    machine: &IrMachine,
    diags: &mut Vec<Diagnostic>,
) {
    let m_name = sanitize_ident(&machine.name);
    // PLean's own specs only serve liveness proofs written by hand.
    if machine.kind != MachineKind::Machine
        && machine
            .states
            .iter()
            .all(|s| s.temperature == Temperature::Warm)
    {
        return;
    }
    w.blank();
    w.span_marker(format!("machine:{m_name}"), machine.span);

    match machine.kind {
        MachineKind::Machine => {
            w.writeln(&format!("machine {m_name} {{"));
        }
        MachineKind::Spec | MachineKind::Scenario => {
            let obs: Vec<String> = machine
                .observes
                .iter()
                .filter_map(|eid| core.events.get(eid.0 as usize))
                .filter(|ev| !ev.is_builtin)
                .map(|ev| sanitize_ident(&ev.name))
                .collect();
            w.writeln(&format!("spec {m_name} observes [{}] {{", obs.join(", ")));
        }
    }
    w.indent();

    // Emit machine fields in deterministic declaration order.
    // Ghost fields (`is_ghost: true`) are lowered to standard PLean `var` declarations.
    for &vid in &machine.fields {
        if let Some(v) = core.vars.get(vid.0 as usize) {
            let vname = sanitize_ident(&v.name);
            let vty = types.format_ptype(core, &v.ty, false);
            w.writeln(&format!("var {vname} : {vty}"));
        }
    }
    if !machine.fields.is_empty() && !machine.states.is_empty() {
        w.blank();
    }

    // Emit states in deterministic source-span order.
    for (idx, st) in machine.states.iter().enumerate() {
        if idx > 0 {
            w.blank();
        }
        emit_state(w, core, types, pures, machine, st, diags);
    }

    w.dedent();
    w.writeln("}");
}

fn emit_state(
    w: &mut LeanWriter<'_>,
    core: &CoreProgram,
    types: &TypeRegistry,
    pures: &PureMeta,
    machine: &IrMachine,
    state: &IrState,
    diags: &mut Vec<Diagnostic>,
) {
    let m_name = sanitize_ident(&machine.name);
    let s_name = sanitize_ident(&state.name);
    w.span_marker(format!("state:{m_name}.{s_name}"), state.span);
    let prefix = if state.is_start {
        "start state"
    } else {
        "state"
    };
    w.writeln(&format!("{prefix} {s_name} {{"));
    w.indent();

    let mut emitted_any_item = false;

    // 1. Entry handler (if present).
    if let Some(entry_id) = state.entry
        && let Some(fun) = core.funs.get(entry_id.0 as usize)
    {
        w.span_marker(format!("handler:{m_name}.{s_name}.entry"), fun.span);
        emit_entry_handler(w, core, types, pures, machine, fun, diags);
        emitted_any_item = true;
    }

    // 1b. Exit handler: PLean has no state `exit` handlers; report V0101 instead of silently dropping.
    if let Some(exit_id) = state.exit
        && let Some(fun) = core.funs.get(exit_id.0 as usize)
        && !fun.body.is_empty()
    {
        diags.push(
            Diagnostic::error(
                fun.span,
                format!(
                    "state '{}.{}' exit handler is not supported by PLean deductive verification",
                    machine.name, state.name
                ),
            )
            .with_code(codes::V_UNSUPPORTED_PLEAN),
        );
    }

    // 2. Event handlers (`Do` and `Goto`) in strictly deterministic `state.handlers` order.
    //    `Ignore` and `Defer` are collected in deterministic order and emitted cleanly.
    let mut ignored: Vec<String> = Vec::new();
    let mut deferred: Vec<String> = Vec::new();

    for (eid, action) in &state.handlers {
        let ev_name = event_name(core, *eid);
        match action {
            HirStateAction::Ignore(_) => {
                ignored.push(ev_name);
            }
            HirStateAction::Defer(_) => {
                deferred.push(ev_name);
            }
            HirStateAction::Goto {
                target,
                transition_fn,
                span,
            } => {
                if emitted_any_item {
                    w.blank();
                }
                let tgt_name = machine
                    .states
                    .get(target.0 as usize)
                    .map(|s| sanitize_ident(&s.name))
                    .unwrap_or_else(|| format!("S_{}", target.0));
                w.span_marker(format!("handler:{m_name}.{s_name}.{ev_name}"), *span);
                let mut emitter = StmtEmitter::new(core, types, pures, machine, diags);
                // The event's payload goes to the entry code of the target state, if that wants one.
                let payload_ty = (core.events.get(eid.0 as usize))
                    .map(|e| &e.payload)
                    .filter(|_| state_entry_takes_payload(core, machine, *target));
                match transition_fn.and_then(|fid| core.funs.get(fid.0 as usize)) {
                    None => match payload_ty {
                        None => w.writeln(&format!("on {ev_name} goto {tgt_name}")),
                        Some(ty) => {
                            let p = emitter.unused_name("payload");
                            let ty = types.format_ptype(core, ty, false);
                            w.writeln(&format!("on {ev_name} ({p} : {ty}) {{"));
                            w.indent();
                            w.writeln(&format!("goto {tgt_name}, {p}"));
                            w.dedent();
                            w.writeln("}");
                        }
                    },
                    Some(tf) => {
                        let mut param = emitter.bind_param(tf);
                        if param.is_none()
                            && let Some(ty) = payload_ty
                        {
                            let p = emitter.unused_name("payload");
                            param = Some((p, types.format_ptype(core, ty, false)));
                        }
                        write_header(w, &format!("on {ev_name}"), param.as_ref(), "{");
                        w.indent();
                        emitter.on_return = Some(match (&param, payload_ty) {
                            (Some((p, _)), Some(_)) => format!("goto {tgt_name}, {p}"),
                            _ => format!("goto {tgt_name}"),
                        });
                        emitter.emit_fun_body(w, tf);
                        w.dedent();
                        w.writeln("}");
                    }
                }
                emitted_any_item = true;
            }
            HirStateAction::Do { handler, span } => {
                if emitted_any_item {
                    w.blank();
                }
                if let Some(fun) = core.funs.get(handler.0 as usize) {
                    w.span_marker(format!("handler:{m_name}.{s_name}.{ev_name}"), *span);
                    let mut emitter = StmtEmitter::new(core, types, pures, machine, diags);
                    let param = emitter.bind_param(fun);
                    write_header(w, &format!("on {ev_name}"), param.as_ref(), "{");
                    w.indent();
                    emitter.emit_fun_body(w, fun);
                    w.dedent();
                    w.writeln("}");
                    emitted_any_item = true;
                }
            }
        }
    }

    if !deferred.is_empty() {
        if emitted_any_item {
            w.blank();
        }
        w.writeln(&format!("defer {}", deferred.join(", ")));
        emitted_any_item = true;
    }

    if !ignored.is_empty() {
        if emitted_any_item {
            w.blank();
        }
        w.writeln(&format!("ignore {}", ignored.join(", ")));
    }

    w.dedent();
    w.writeln("}");
}

fn emit_entry_handler(
    w: &mut LeanWriter<'_>,
    core: &CoreProgram,
    types: &TypeRegistry,
    pures: &PureMeta,
    machine: &IrMachine,
    fun: &IrFun,
    diags: &mut Vec<Diagnostic>,
) {
    let mut emitter = StmtEmitter::new(core, types, pures, machine, diags);
    let param = emitter.bind_param(fun);
    write_header(w, "entry", param.as_ref(), "{");
    w.indent();
    emitter.emit_fun_body(w, fun);
    w.dedent();
    w.writeln("}");
}

/// Writes `<head> (<param> : <type>) <open>`.
fn write_header(w: &mut LeanWriter<'_>, head: &str, param: Option<&(String, String)>, open: &str) {
    match param {
        Some((name, ty)) => w.writeln(&format!("{head} ({name} : {ty}) {open}")),
        None => w.writeln(&format!("{head} {open}")),
    }
}

fn state_entry_takes_payload(core: &CoreProgram, machine: &IrMachine, state: StateId) -> bool {
    (machine.states.get(state.0 as usize))
        .and_then(|s| s.entry)
        .and_then(|f| core.funs.get(f.0 as usize))
        .is_some_and(|f| !f.params.is_empty())
}

/// Names that Lean or PLean gives a meaning inside a handler.
const HANDLER_NAMES: &[&str] = &[
    "this", "hs", "exit", "pref", "suff", "some", "none", "default", "decide", "choose", "not",
    "PLean", "PSet", "PMap", "Int", "stateOf",
];

struct StmtEmitter<'a> {
    core: &'a CoreProgram,
    types: &'a TypeRegistry,
    pures: &'a PureMeta,
    machine: &'a IrMachine,
    diags: &'a mut Vec<Diagnostic>,
    /// The Lean name of every parameter and local in scope. No two have the same one, and none
    /// hides a field or a top-level name, whatever the P names are.
    var_renames: BTreeMap<VarId, String>,
    used_names: BTreeSet<String>,
    /// How the handler ends, if not by plain `return`.
    on_return: Option<String>,
    foreach_shadowed: BTreeSet<VarId>,
    active_foreach: Vec<VarId>,
    tmp_counter: usize,
    loop_inv_counter: usize,
}

impl<'a> StmtEmitter<'a> {
    fn new(
        core: &'a CoreProgram,
        types: &'a TypeRegistry,
        pures: &'a PureMeta,
        machine: &'a IrMachine,
        diags: &'a mut Vec<Diagnostic>,
    ) -> Self {
        let mut used_names = pures.global_names.clone();
        used_names.extend(HANDLER_NAMES.iter().map(|n| n.to_string()));
        used_names.extend(
            (machine.fields.iter())
                .filter_map(|f| core.vars.get(f.0 as usize))
                .map(|v| sanitize_ident(&v.name)),
        );
        Self {
            core,
            types,
            pures,
            machine,
            diags,
            var_renames: BTreeMap::new(),
            used_names,
            on_return: None,
            active_foreach: Vec::new(),
            foreach_shadowed: BTreeSet::new(),
            tmp_counter: 0,
            loop_inv_counter: 0,
        }
    }

    fn unused_name(&mut self, base: &str) -> String {
        let mut name = base.to_string();
        let mut n = 1usize;
        while !self.used_names.insert(name.clone()) {
            name = format!("{base}_{n}");
            n += 1;
        }
        name
    }

    /// Gives a parameter or local its Lean name.
    fn bind(&mut self, vid: VarId) -> String {
        if let Some(name) = self.var_renames.get(&vid) {
            return name.clone();
        }
        let base = (self.core.vars.get(vid.0 as usize))
            .map(|v| sanitize_ident(&v.name))
            .unwrap_or_else(|| format!("v_{}", vid.0));
        let name = self.unused_name(&base);
        self.var_renames.insert(vid, name.clone());
        name
    }

    /// The Lean name and type of the payload parameter of `fun`.
    fn bind_param(&mut self, fun: &IrFun) -> Option<(String, String)> {
        let vid = *fun.params.first()?;
        let ty = &self.core.vars.get(vid.0 as usize)?.ty;
        let ty = self.types.format_ptype(self.core, ty, false);
        Some((self.bind(vid), ty))
    }

    /// The body of a `receive` case: when it ends, the handler goes on.
    fn emit_case_body(&mut self, w: &mut LeanWriter<'_>, fun: &IrFun) {
        if !self.emit_locals_and_body(w, fun) {
            w.writeln("pure ()");
        }
    }

    fn emit_fun_body(&mut self, w: &mut LeanWriter<'_>, fun: &IrFun) {
        let mut emitted = self.emit_locals_and_body(w, fun);
        if let Some(last) = &self.on_return {
            w.writeln(last);
            emitted = true;
        }
        if !emitted {
            w.writeln("pure ()");
        }
    }

    fn emit_locals_and_body(&mut self, w: &mut LeanWriter<'_>, fun: &IrFun) -> bool {
        let mut foreach_items = BTreeSet::new();
        let mut outside_uses = BTreeSet::new();
        for s in &fun.body {
            collect_foreach_vars_stmt(s, None, &mut foreach_items, &mut outside_uses);
            report_unsupported_expr_calls_stmt(s, self.core, self.diags);
        }

        let mut emitted = false;
        for &vid in &fun.locals {
            if foreach_items.contains(&vid) && !outside_uses.contains(&vid) {
                // `foreach (x in c)` binds `x` itself in PLean; omit redundant `var x : T`
                // so Lean 4 does not reject shadowing a `let mut` local.
                continue;
            }
            if foreach_items.contains(&vid) && outside_uses.contains(&vid) {
                self.foreach_shadowed.insert(vid);
            }
            if let Some(v) = self.core.vars.get(vid.0 as usize) {
                let vname = self.bind(vid);
                let vty = self.types.format_ptype(self.core, &v.ty, false);
                w.writeln(&format!("var {vname} : {vty}"));
                emitted = true;
            }
        }

        for s in &fun.body {
            if self.emit_stmt(w, s) {
                emitted = true;
            }
        }

        emitted
    }

    fn flush_hoisted(w: &mut LeanWriter<'_>, hoisted: Vec<String>) -> bool {
        let any = !hoisted.is_empty();
        for line in hoisted {
            w.writeln(&line);
        }
        any
    }

    fn emit_loop_invariants(
        &mut self,
        w: &mut LeanWriter<'_>,
        invariants: &[p_ir::p_sema::hir::HirLoopInvariant],
    ) {
        for inv in invariants {
            let mut sc = SpecExprCtx::new(self.core, self.types, self.pures, Some("s"), true)
                .with_var_renames(self.var_renames.clone());
            let body_str = sc.emit_prop_open(&inv.body);
            if crate::expr::expr_uses_global_world_in_loop(&inv.body) {
                self.diags.push(
                    Diagnostic::warning(
                        inv.span,
                        "PLean cannot check a loop invariant that reads other machines or messages in flight",
                    )
                    .with_code(codes::V_UNSUPPORTED_PLEAN),
                );
                w.writeln(&format!("-- invariant : {body_str}"));
                continue;
            }
            let inv_name = match &inv.name {
                Some(n) => sanitize_ident(n),
                None => {
                    let id = self.loop_inv_counter;
                    self.loop_inv_counter += 1;
                    format!("loop_inv_{id}")
                }
            };
            w.writeln(&format!("invariant {inv_name} : {body_str} ;"));
        }
    }

    /// Emits a single `HirStmt`, returning `true` if at least one executable Lean `doElem`
    /// was emitted.
    fn emit_stmt(&mut self, w: &mut LeanWriter<'_>, stmt: &HirStmt) -> bool {
        match stmt {
            HirStmt::Block(stmts, _) => {
                let mut any = false;
                for s in stmts {
                    if self.emit_stmt(w, s) {
                        any = true;
                    }
                }
                any
            }
            HirStmt::Empty(_) | HirStmt::Error(_) => false,
            HirStmt::Assert { cond, .. } => {
                let mut ec = HandlerExprCtx::new(
                    self.core,
                    self.types,
                    self.pures,
                    &self.var_renames,
                    &mut self.tmp_counter,
                );
                let prop = ec.emit_prop(cond);
                Self::flush_hoisted(w, ec.hoisted);
                w.writeln(&format!("assert ({prop})"));
                true
            }
            HirStmt::Assume { cond, span, .. } => {
                let mut sc = SpecExprCtx::new(self.core, self.types, self.pures, Some("s"), true)
                    .with_var_renames(self.var_renames.clone());
                let prop = sc.emit_prop_open(cond);
                self.diags.push(
                    Diagnostic::warning(
                        *span,
                        "handler `assume` statement is ignored by PLean: the proof also covers the runs it would discard",
                    )
                    .with_code(codes::V_UNSUPPORTED_PLEAN),
                );
                w.writeln(&format!("-- assume ({prop})"));
                false
            }
            HirStmt::Print { msg, .. } => {
                let mut ec = HandlerExprCtx::new(
                    self.core,
                    self.types,
                    self.pures,
                    &self.var_renames,
                    &mut self.tmp_counter,
                );
                let args = match &msg.kind {
                    HirExprKind::Format { args, .. } => args.as_slice(),
                    _ => std::slice::from_ref(msg),
                };
                let fallible: Vec<String> = (args.iter())
                    .filter(|a| can_fail(a))
                    .map(|a| ec.emit_val(a))
                    .collect();
                let mut any = Self::flush_hoisted(w, ec.hoisted);
                for value in fallible {
                    w.writeln(&format!("let _ := ({value})"));
                    any = true;
                }
                any
            }
            HirStmt::Return { value, .. } => {
                if let Some(v) = value {
                    let mut ec = HandlerExprCtx::new(
                        self.core,
                        self.types,
                        self.pures,
                        &self.var_renames,
                        &mut self.tmp_counter,
                    );
                    let val = ec.emit_val(v);
                    Self::flush_hoisted(w, ec.hoisted);
                    w.writeln(&format!("return {val}"));
                } else {
                    w.writeln(self.on_return.as_deref().unwrap_or("return"));
                }
                true
            }
            HirStmt::Break(_) => {
                w.writeln("break");
                true
            }
            HirStmt::Continue(_) => {
                w.writeln("continue");
                true
            }
            HirStmt::Assign { lhs, rhs, .. } => {
                let mut ec = HandlerExprCtx::new(
                    self.core,
                    self.types,
                    self.pures,
                    &self.var_renames,
                    &mut self.tmp_counter,
                );
                let r = if matches!(lhs.ty, PType::Bool) {
                    ec.emit_bool(rhs)
                } else {
                    ec.emit_val(rhs)
                };
                let assign_line = format_lvalue_assign(&mut ec, lhs, &r, self.diags);
                Self::flush_hoisted(w, ec.hoisted);
                w.writeln(&assign_line);
                true
            }
            HirStmt::Add { lhs, value, .. } => {
                let mut ec = HandlerExprCtx::new(
                    self.core,
                    self.types,
                    self.pures,
                    &self.var_renames,
                    &mut self.tmp_counter,
                );
                let v = ec.emit_val(value);
                let target = format_lvalue_target(&mut ec, lhs);
                Self::flush_hoisted(w, ec.hoisted);
                w.writeln(&format!("{target} += ({v})"));
                true
            }
            HirStmt::Insert {
                lhs, index, value, ..
            } => {
                let mut ec = HandlerExprCtx::new(
                    self.core,
                    self.types,
                    self.pures,
                    &self.var_renames,
                    &mut self.tmp_counter,
                );
                let idx = ec.emit_val(index);
                let val = ec.emit_val(value);
                let line = match &lhs.ty {
                    PType::Seq(_) => {
                        let target = format_lvalue_target(&mut ec, lhs);
                        ec.hoisted.push(format!(
                            "assert (0 ≤ ({idx} : Int) ∧ ({idx} : Int) ≤ Int.ofNat ({target}).length)"
                        ));
                        format!("{target} = ({target}).insertIdx ({idx} : Int).toNat {val}")
                    }
                    _ => {
                        let target = format_lvalue_target(&mut ec, lhs);
                        format!("{target} += (({idx}, {val}))")
                    }
                };
                Self::flush_hoisted(w, ec.hoisted);
                w.writeln(&line);
                true
            }
            HirStmt::Remove { lhs, key, .. } => {
                let mut ec = HandlerExprCtx::new(
                    self.core,
                    self.types,
                    self.pures,
                    &self.var_renames,
                    &mut self.tmp_counter,
                );
                let k = ec.emit_val(key);
                let target = format_lvalue_target(&mut ec, lhs);
                Self::flush_hoisted(w, ec.hoisted);
                w.writeln(&format!("{target} -= ({k})"));
                true
            }
            HirStmt::If {
                cond,
                then_branch,
                else_branch,
                ..
            } => {
                let header = match &cond.kind {
                    HirExprKind::Nondet => "if ($) then do".to_string(),
                    HirExprKind::FairNondet => "if ($$) then do".to_string(),
                    _ => {
                        let mut ec = HandlerExprCtx::new(
                            self.core,
                            self.types,
                            self.pures,
                            &self.var_renames,
                            &mut self.tmp_counter,
                        );
                        let c = ec.emit_bool(cond);
                        Self::flush_hoisted(w, ec.hoisted);
                        format!("if ({c}) then do")
                    }
                };
                w.writeln(&header);
                w.indent();
                if !self.emit_stmt(w, then_branch) {
                    w.writeln("pure ()");
                }
                w.dedent();
                if let Some(eb) = else_branch {
                    w.writeln("else do");
                    w.indent();
                    if !self.emit_stmt(w, eb) {
                        w.writeln("pure ()");
                    }
                    w.dedent();
                }
                true
            }
            HirStmt::While {
                cond,
                invariants,
                done_with,
                decreasing,
                body,
                ..
            } => {
                let mut ec = HandlerExprCtx::new(
                    self.core,
                    self.types,
                    self.pures,
                    &self.var_renames,
                    &mut self.tmp_counter,
                );
                let cond_prop = ec.emit_prop(cond);
                if !ec.hoisted.is_empty() {
                    self.diags.push(
                        Diagnostic::error(
                            cond.span,
                            "PLean would evaluate this loop condition only once; compute the \
                             part that chooses, creates or divides inside the loop",
                        )
                        .with_code(codes::V_UNSUPPORTED_PLEAN),
                    );
                }
                Self::flush_hoisted(w, ec.hoisted);
                w.writeln(&format!("while ({cond_prop})"));
                w.indent();
                self.emit_loop_invariants(w, invariants);
                if let Some(dw) = done_with {
                    let mut sc =
                        SpecExprCtx::new(self.core, self.types, self.pures, Some("s"), true)
                            .with_var_renames(self.var_renames.clone());
                    let dw_str = sc.emit_prop_open(dw);
                    w.writeln(&format!("done_with {dw_str} ;"));
                }
                if let Some(decr) = decreasing {
                    let mut sc =
                        SpecExprCtx::new(self.core, self.types, self.pures, Some("s"), true)
                            .with_var_renames(self.var_renames.clone());
                    let m_str = sc.emit_val(decr);
                    if matches!(decr.ty, PType::Int) {
                        w.writeln(&format!("decreasing ({m_str}).toNat ;"));
                    } else {
                        w.writeln(&format!("decreasing {m_str} ;"));
                    }
                }
                w.dedent();
                w.writeln("{");
                w.indent();
                if !self.emit_stmt(w, body) {
                    w.writeln("pure ()");
                }
                w.dedent();
                w.writeln("}");
                true
            }
            HirStmt::Foreach {
                item,
                collection,
                invariants,
                body,
                span,
            } => {
                let mut ec = HandlerExprCtx::new(
                    self.core,
                    self.types,
                    self.pures,
                    &self.var_renames,
                    &mut self.tmp_counter,
                );
                let coll = ec.emit_val(collection);
                Self::flush_hoisted(w, ec.hoisted);

                if self.active_foreach.contains(item) {
                    self.diags.push(
                        Diagnostic::error(
                            *span,
                            "PLean cannot model nested 'foreach' loops over the same variable",
                        )
                        .with_code(codes::V_UNSUPPORTED_PLEAN),
                    );
                }
                self.active_foreach.push(*item);
                // P's loop variable keeps its last value after the loop. Lean's ends with it.
                let outer = (self.foreach_shadowed.contains(item)).then(|| self.bind(*item));
                let item_name = match &outer {
                    Some(name) => self.unused_name(&format!("__iter_{name}")),
                    None => self.bind(*item),
                };

                w.writeln(&format!("foreach ({item_name} in {coll})"));
                w.indent();
                self.emit_loop_invariants(w, invariants);
                w.dedent();
                self.var_renames.insert(*item, item_name.clone());
                w.writeln("{");
                w.indent();
                if let Some(name) = &outer {
                    w.writeln(&format!("{name} = {item_name}"));
                }
                if !self.emit_stmt(w, body) && outer.is_none() {
                    w.writeln("pure ()");
                }
                w.dedent();
                w.writeln("}");

                self.active_foreach.pop();
                if let Some(name) = outer {
                    self.var_renames.insert(*item, name);
                }
                true
            }
            HirStmt::Ctor {
                interface, args, ..
            } => {
                let m_name = resolve_interface_machine_name(self.core, *interface);
                let mut ec = HandlerExprCtx::new(
                    self.core,
                    self.types,
                    self.pures,
                    &self.var_renames,
                    &mut self.tmp_counter,
                );
                if args.is_empty() {
                    Self::flush_hoisted(w, ec.hoisted);
                    w.writeln(&format!("pnew {m_name}"));
                } else {
                    let arg_str = ec.emit_payload_arg(args);
                    Self::flush_hoisted(w, ec.hoisted);
                    w.writeln(&format!("pnew {m_name}, {arg_str}"));
                }
                true
            }
            HirStmt::FunCall { fun, args, span } => {
                let fun_info = self.core.funs.get(fun.0 as usize);
                let is_emitted_lean_fn =
                    fun_info.is_some_and(|f| f.is_foreign && f.owner.is_none());
                if !is_emitted_lean_fn {
                    let raw_name = fun_info.map(|f| f.name.as_str()).unwrap_or("<unknown>");
                    self.diags.push(
                        Diagnostic::error(
                            *span,
                            format!(
                                "call to non-inlined function '{raw_name}' is not supported by PLean deductive verification"
                            ),
                        )
                        .with_code(codes::V_UNSUPPORTED_PLEAN),
                    );
                }
                let mut ec = HandlerExprCtx::new(
                    self.core,
                    self.types,
                    self.pures,
                    &self.var_renames,
                    &mut self.tmp_counter,
                );
                let call = ec.emit_foreign_call(*fun, args);
                Self::flush_hoisted(w, ec.hoisted);
                w.writeln(&format!("let _ := {call}"));
                true
            }
            HirStmt::Send {
                // `ghost send` lowers directly to standard PLean `send` (PLean has no `ghost` keyword).
                is_ghost: _,
                target,
                event,
                args,
                ..
            } => {
                let mut ec = HandlerExprCtx::new(
                    self.core,
                    self.types,
                    self.pures,
                    &self.var_renames,
                    &mut self.tmp_counter,
                );
                let tgt = ec.emit_val(target);
                let ev = ec.emit_val(event);
                if args.is_empty() {
                    Self::flush_hoisted(w, ec.hoisted);
                    w.writeln(&format!("send {tgt}, {ev}"));
                } else {
                    let payload = ec.emit_send_payload(args);
                    Self::flush_hoisted(w, ec.hoisted);
                    w.writeln(&format!("send {tgt}, {ev}, {payload}"));
                }
                true
            }
            HirStmt::Announce {
                // `ghost announce` lowers directly to standard PLean `announce`.
                is_ghost: _,
                event,
                args,
                ..
            } => {
                let mut ec = HandlerExprCtx::new(
                    self.core,
                    self.types,
                    self.pures,
                    &self.var_renames,
                    &mut self.tmp_counter,
                );
                let ev = ec.emit_val(event);
                if args.is_empty() {
                    Self::flush_hoisted(w, ec.hoisted);
                    w.writeln(&format!("announce {ev}"));
                } else {
                    let payload = ec.emit_payload_arg(args);
                    Self::flush_hoisted(w, ec.hoisted);
                    w.writeln(&format!("announce {ev}, {payload}"));
                }
                true
            }
            HirStmt::Goto { target, args, .. } => {
                let tgt_name = self
                    .machine
                    .states
                    .get(target.0 as usize)
                    .map(|s| sanitize_ident(&s.name))
                    .unwrap_or_else(|| format!("S_{}", target.0));
                if args.is_empty() {
                    w.writeln(&format!("goto {tgt_name}"));
                } else {
                    let mut ec = HandlerExprCtx::new(
                        self.core,
                        self.types,
                        self.pures,
                        &self.var_renames,
                        &mut self.tmp_counter,
                    );
                    let arg_str = ec.emit_payload_arg(args);
                    Self::flush_hoisted(w, ec.hoisted);
                    w.writeln(&format!("goto {tgt_name}, {arg_str}"));
                }
                true
            }
            HirStmt::Raise { event, args, .. } => {
                if matches!(event.kind, HirExprKind::EventRef(eid) if eid == EVENT_HALT) {
                    w.writeln("raise halt");
                    return true;
                }
                let mut ec = HandlerExprCtx::new(
                    self.core,
                    self.types,
                    self.pures,
                    &self.var_renames,
                    &mut self.tmp_counter,
                );
                let ev = ec.emit_val(event);
                if args.is_empty() {
                    Self::flush_hoisted(w, ec.hoisted);
                    w.writeln(&format!("raise {ev}"));
                } else {
                    let payload = ec.emit_payload_arg(args);
                    Self::flush_hoisted(w, ec.hoisted);
                    w.writeln(&format!("raise {ev}, {payload}"));
                }
                true
            }
            HirStmt::Receive { cases, .. } => {
                // Emit `receive` cases in strictly deterministic source order so PLean's
                // positional `<M>.<S>.recv<k>_<ev>` obligation names never shift.
                w.writeln("receive {");
                w.indent();
                for rc in cases {
                    let fun = self.core.funs.get(rc.handler.0 as usize);
                    for &eid in &rc.events {
                        let ev_name = event_name(self.core, eid);
                        // A case sees the locals of the handler around it. `return` in a case ends
                        // the whole handler.
                        let mut sub = StmtEmitter::new(
                            self.core,
                            self.types,
                            self.pures,
                            self.machine,
                            self.diags,
                        );
                        sub.var_renames = self.var_renames.clone();
                        sub.used_names = self.used_names.clone();
                        sub.tmp_counter = self.tmp_counter;
                        let param = fun.and_then(|f| sub.bind_param(f));
                        write_header(w, &format!("case {ev_name}"), param.as_ref(), "=> {");
                        w.indent();
                        if let Some(f) = fun {
                            sub.on_return = self.on_return.clone();
                            sub.emit_case_body(w, f);
                        } else {
                            w.writeln("pure ()");
                        }
                        w.dedent();
                        w.writeln("}");
                    }
                }
                w.dedent();
                w.writeln("}");
                true
            }
        }
    }
}

fn format_lvalue_target(ec: &mut HandlerExprCtx<'_>, lv: &HirLValue) -> String {
    match &lv.kind {
        HirLValueKind::Var(vid) => ec.emit_val(&HirExpr {
            kind: HirExprKind::Var(*vid),
            ty: lv.ty.clone(),
            span: lv.span,
        }),
        HirLValueKind::Index(base, idx) => {
            let b = format_lvalue_target(ec, base);
            let i = ec.emit_val(idx);
            format!("{b}[{i}]")
        }
        HirLValueKind::NamedField(base, field, _) => {
            let b = format_lvalue_target(ec, base);
            format!("{b}.{}", sanitize_ident(field))
        }
        HirLValueKind::TupleIndex(base, idx) => {
            let b = format_lvalue_target(ec, base);
            format!("{b}.{}", idx + 1)
        }
        HirLValueKind::Error => "_".to_string(),
    }
}

/// `s[i] = v` fails unless `s[i]` exists.
fn require_index(ec: &mut HandlerExprCtx<'_>, index: &str, seq: &str) {
    ec.hoisted.push(format!(
        "assert (0 ≤ ({index} : Int) ∧ ({index} : Int) < Int.ofNat ({seq}).length)"
    ));
}

fn format_lvalue_assign(
    ec: &mut HandlerExprCtx<'_>,
    lv: &HirLValue,
    rhs: &str,
    diags: &mut Vec<Diagnostic>,
) -> String {
    match &lv.kind {
        HirLValueKind::Var(_) => {
            let v = format_lvalue_target(ec, lv);
            format!("{v} = {rhs}")
        }
        HirLValueKind::Index(base, idx) => {
            let i = ec.emit_val(idx);
            match (&base.kind, &base.ty) {
                (HirLValueKind::Var(_), PType::Seq(_)) => {
                    let b = format_lvalue_target(ec, base);
                    require_index(ec, &i, &b);
                    format!("{b} = ({b}).set ({i} : Int).toNat {rhs}")
                }
                (HirLValueKind::Var(_), _) => {
                    let b = format_lvalue_target(ec, base);
                    format!("{b}[{i}] = {rhs}")
                }
                (_, PType::Seq(_)) => {
                    let b_expr = format_lvalue_target(ec, base);
                    require_index(ec, &i, &b_expr);
                    let updated = format!("(({b_expr}).set ({i} : Int).toNat {rhs})");
                    format_lvalue_assign(ec, base, &updated, diags)
                }
                _ => {
                    let b_expr = format_lvalue_target(ec, base);
                    let updated = format!("(PLean.PMap.put {b_expr} {i} {rhs})");
                    format_lvalue_assign(ec, base, &updated, diags)
                }
            }
        }
        HirLValueKind::NamedField(base, field, _) => {
            let b_expr = format_lvalue_target(ec, base);
            let updated = format!("{{ {b_expr} with {} := {rhs} }}", sanitize_ident(field));
            format_lvalue_assign(ec, base, &updated, diags)
        }
        HirLValueKind::TupleIndex(base, idx) => {
            let b = format_lvalue_target(ec, base);
            diags.push(
                Diagnostic::error(
                    lv.span,
                    format!(
                        "positional tuple element assignment '{b}.{idx}' is not supported by PLean deductive verification"
                    ),
                )
                .with_code(codes::V_UNSUPPORTED_PLEAN),
            );
            format!("let _ := {rhs}")
        }
        HirLValueKind::Error => format!("let _ := {rhs}"),
    }
}

fn report_unsupported_expr_calls_stmt(
    stmt: &HirStmt,
    core: &CoreProgram,
    diags: &mut Vec<Diagnostic>,
) {
    match stmt {
        HirStmt::Block(ss, _) => {
            for s in ss {
                report_unsupported_expr_calls_stmt(s, core, diags);
            }
        }
        HirStmt::Assert { cond, msg, .. } | HirStmt::Assume { cond, msg, .. } => {
            report_unsupported_expr_calls_expr(cond, core, diags);
            if let Some(m) = msg {
                report_unsupported_expr_calls_expr(m, core, diags);
            }
        }
        HirStmt::Print { msg, .. } => report_unsupported_expr_calls_expr(msg, core, diags),
        HirStmt::Return { value: Some(v), .. } => {
            report_unsupported_expr_calls_expr(v, core, diags);
        }
        HirStmt::Assign { lhs, rhs, .. } => {
            report_unsupported_expr_calls_lv(lhs, core, diags);
            report_unsupported_expr_calls_expr(rhs, core, diags);
        }
        HirStmt::Insert {
            lhs, index, value, ..
        } => {
            report_unsupported_expr_calls_lv(lhs, core, diags);
            report_unsupported_expr_calls_expr(index, core, diags);
            report_unsupported_expr_calls_expr(value, core, diags);
        }
        HirStmt::Add { lhs, value, .. } => {
            report_unsupported_expr_calls_lv(lhs, core, diags);
            report_unsupported_expr_calls_expr(value, core, diags);
        }
        HirStmt::Remove { lhs, key, .. } => {
            report_unsupported_expr_calls_lv(lhs, core, diags);
            report_unsupported_expr_calls_expr(key, core, diags);
        }
        HirStmt::While {
            cond,
            done_with,
            decreasing,
            body,
            ..
        } => {
            report_unsupported_expr_calls_expr(cond, core, diags);
            if let Some(d) = done_with {
                report_unsupported_expr_calls_expr(d, core, diags);
            }
            if let Some(d) = decreasing {
                report_unsupported_expr_calls_expr(d, core, diags);
            }
            report_unsupported_expr_calls_stmt(body, core, diags);
        }
        HirStmt::Foreach {
            collection, body, ..
        } => {
            report_unsupported_expr_calls_expr(collection, core, diags);
            report_unsupported_expr_calls_stmt(body, core, diags);
        }
        HirStmt::If {
            cond,
            then_branch,
            else_branch,
            ..
        } => {
            report_unsupported_expr_calls_expr(cond, core, diags);
            report_unsupported_expr_calls_stmt(then_branch, core, diags);
            if let Some(eb) = else_branch {
                report_unsupported_expr_calls_stmt(eb, core, diags);
            }
        }
        HirStmt::Ctor { args, .. } | HirStmt::FunCall { args, .. } | HirStmt::Goto { args, .. } => {
            for a in args {
                report_unsupported_expr_calls_expr(a, core, diags);
            }
        }
        HirStmt::Raise { event, args, .. } | HirStmt::Announce { event, args, .. } => {
            report_unsupported_expr_calls_expr(event, core, diags);
            for a in args {
                report_unsupported_expr_calls_expr(a, core, diags);
            }
        }
        HirStmt::Send {
            target,
            event,
            args,
            ..
        } => {
            report_unsupported_expr_calls_expr(target, core, diags);
            report_unsupported_expr_calls_expr(event, core, diags);
            for a in args {
                report_unsupported_expr_calls_expr(a, core, diags);
            }
        }
        HirStmt::Return { value: None, .. }
        | HirStmt::Break(_)
        | HirStmt::Continue(_)
        | HirStmt::Receive { .. }
        | HirStmt::Empty(_)
        | HirStmt::Error(_) => {}
    }
}

fn report_unsupported_expr_calls_lv(
    lv: &HirLValue,
    core: &CoreProgram,
    diags: &mut Vec<Diagnostic>,
) {
    match &lv.kind {
        HirLValueKind::Index(base, idx) => {
            report_unsupported_expr_calls_lv(base, core, diags);
            report_unsupported_expr_calls_expr(idx, core, diags);
        }
        HirLValueKind::NamedField(base, _, _) | HirLValueKind::TupleIndex(base, _) => {
            report_unsupported_expr_calls_lv(base, core, diags);
        }
        HirLValueKind::Var(_) | HirLValueKind::Error => {}
    }
}

fn report_unsupported_expr_calls_expr(
    e: &HirExpr,
    core: &CoreProgram,
    diags: &mut Vec<Diagnostic>,
) {
    match &e.kind {
        HirExprKind::Call { fun, args } => {
            let fun_info = core.funs.get(fun.0 as usize);
            let is_emitted_lean_fn = fun_info.is_some_and(|f| f.is_foreign && f.owner.is_none());
            if !is_emitted_lean_fn {
                let raw_name = fun_info.map(|f| f.name.as_str()).unwrap_or("<unknown>");
                diags.push(
                    Diagnostic::error(
                        e.span,
                        format!(
                            "call to non-inlined function '{raw_name}' is not supported by PLean deductive verification"
                        ),
                    )
                    .with_code(codes::V_UNSUPPORTED_PLEAN),
                );
            }
            for a in args {
                report_unsupported_expr_calls_expr(a, core, diags);
            }
        }
        HirExprKind::Unary { expr, .. }
        | HirExprKind::FieldAccess { base: expr, .. }
        | HirExprKind::MachineFieldAccess { base: expr, .. }
        | HirExprKind::EventPayloadAccess { base: expr, .. }
        | HirExprKind::TupleAccess { base: expr, .. }
        | HirExprKind::Keys(expr)
        | HirExprKind::Values(expr)
        | HirExprKind::Sizeof(expr)
        | HirExprKind::Cast { expr, .. }
        | HirExprKind::Inflight(expr)
        | HirExprKind::Unsent(expr)
        | HirExprKind::Sent(expr)
        | HirExprKind::Received(expr)
        | HirExprKind::StateOf(expr)
        | HirExprKind::Is { expr, .. } => report_unsupported_expr_calls_expr(expr, core, diags),
        HirExprKind::Binary { lhs, rhs, .. }
        | HirExprKind::Index {
            base: lhs,
            index: rhs,
        }
        | HirExprKind::Targets {
            expr: lhs,
            target: rhs,
        } => {
            report_unsupported_expr_calls_expr(lhs, core, diags);
            report_unsupported_expr_calls_expr(rhs, core, diags);
        }
        HirExprKind::Tuple(es)
        | HirExprKind::Format { args: es, .. }
        | HirExprKind::New { args: es, .. }
        | HirExprKind::PureCall { args: es, .. } => {
            for a in es {
                report_unsupported_expr_calls_expr(a, core, diags);
            }
        }
        HirExprKind::NamedTuple(fs) => {
            for (_, a) in fs {
                report_unsupported_expr_calls_expr(a, core, diags);
            }
        }
        HirExprKind::Choose(Some(x)) => report_unsupported_expr_calls_expr(x, core, diags),
        HirExprKind::NewSends { body, .. } | HirExprKind::Quant { body, .. } => {
            report_unsupported_expr_calls_expr(body, core, diags);
        }
        _ => {}
    }
}

fn event_name(core: &CoreProgram, eid: EventId) -> String {
    core.events
        .get(eid.0 as usize)
        .map(|ev| sanitize_ident(&ev.name))
        .unwrap_or_else(|| format!("e_{}", eid.0))
}

fn collect_foreach_vars_stmt(
    stmt: &HirStmt,
    active_foreach_var: Option<VarId>,
    foreach_items: &mut BTreeSet<VarId>,
    outside_uses: &mut BTreeSet<VarId>,
) {
    match stmt {
        HirStmt::Block(ss, _) => {
            for s in ss {
                collect_foreach_vars_stmt(s, active_foreach_var, foreach_items, outside_uses);
            }
        }
        HirStmt::Foreach {
            item,
            collection,
            invariants,
            body,
            ..
        } => {
            collect_var_uses_expr(collection, active_foreach_var, outside_uses);
            foreach_items.insert(*item);
            // The invariant holds between iterations, where the item is the previous one.
            for inv in invariants {
                collect_var_uses_expr(&inv.body, None, outside_uses);
            }
            collect_foreach_vars_stmt(body, Some(*item), foreach_items, outside_uses);
        }
        HirStmt::While {
            cond,
            invariants,
            done_with,
            decreasing,
            body,
            ..
        } => {
            collect_var_uses_expr(cond, active_foreach_var, outside_uses);
            for inv in invariants {
                collect_var_uses_expr(&inv.body, active_foreach_var, outside_uses);
            }
            if let Some(d) = done_with {
                collect_var_uses_expr(d, active_foreach_var, outside_uses);
            }
            if let Some(d) = decreasing {
                collect_var_uses_expr(d, active_foreach_var, outside_uses);
            }
            collect_foreach_vars_stmt(body, active_foreach_var, foreach_items, outside_uses);
        }
        HirStmt::If {
            cond,
            then_branch,
            else_branch,
            ..
        } => {
            collect_var_uses_expr(cond, active_foreach_var, outside_uses);
            collect_foreach_vars_stmt(then_branch, active_foreach_var, foreach_items, outside_uses);
            if let Some(eb) = else_branch {
                collect_foreach_vars_stmt(eb, active_foreach_var, foreach_items, outside_uses);
            }
        }
        HirStmt::Assign { lhs, rhs, .. } => {
            collect_var_uses_lv(lhs, active_foreach_var, outside_uses);
            collect_var_uses_expr(rhs, active_foreach_var, outside_uses);
        }
        HirStmt::Insert {
            lhs, index, value, ..
        } => {
            collect_var_uses_lv(lhs, active_foreach_var, outside_uses);
            collect_var_uses_expr(index, active_foreach_var, outside_uses);
            collect_var_uses_expr(value, active_foreach_var, outside_uses);
        }
        HirStmt::Add { lhs, value, .. } => {
            collect_var_uses_lv(lhs, active_foreach_var, outside_uses);
            collect_var_uses_expr(value, active_foreach_var, outside_uses);
        }
        HirStmt::Remove { lhs, key, .. } => {
            collect_var_uses_lv(lhs, active_foreach_var, outside_uses);
            collect_var_uses_expr(key, active_foreach_var, outside_uses);
        }
        HirStmt::Assert { cond, msg, .. } | HirStmt::Assume { cond, msg, .. } => {
            collect_var_uses_expr(cond, active_foreach_var, outside_uses);
            if let Some(m) = msg {
                collect_var_uses_expr(m, active_foreach_var, outside_uses);
            }
        }
        HirStmt::Print { msg, .. } => collect_var_uses_expr(msg, active_foreach_var, outside_uses),
        HirStmt::Return { value: Some(v), .. } => {
            collect_var_uses_expr(v, active_foreach_var, outside_uses);
        }
        HirStmt::Send {
            target,
            event,
            args,
            ..
        } => {
            collect_var_uses_expr(target, active_foreach_var, outside_uses);
            collect_var_uses_expr(event, active_foreach_var, outside_uses);
            for a in args {
                collect_var_uses_expr(a, active_foreach_var, outside_uses);
            }
        }
        HirStmt::Announce { event, args, .. } | HirStmt::Raise { event, args, .. } => {
            collect_var_uses_expr(event, active_foreach_var, outside_uses);
            for a in args {
                collect_var_uses_expr(a, active_foreach_var, outside_uses);
            }
        }
        HirStmt::Ctor { args, .. } | HirStmt::FunCall { args, .. } | HirStmt::Goto { args, .. } => {
            for a in args {
                collect_var_uses_expr(a, active_foreach_var, outside_uses);
            }
        }
        _ => {}
    }
}

fn collect_var_uses_lv(
    lv: &HirLValue,
    active_foreach_var: Option<VarId>,
    outside_uses: &mut BTreeSet<VarId>,
) {
    match &lv.kind {
        HirLValueKind::Var(vid) => {
            if active_foreach_var != Some(*vid) {
                outside_uses.insert(*vid);
            }
        }
        HirLValueKind::Index(base, idx) => {
            collect_var_uses_lv(base, active_foreach_var, outside_uses);
            collect_var_uses_expr(idx, active_foreach_var, outside_uses);
        }
        HirLValueKind::NamedField(base, _, _) | HirLValueKind::TupleIndex(base, _) => {
            collect_var_uses_lv(base, active_foreach_var, outside_uses);
        }
        HirLValueKind::Error => {}
    }
}

fn collect_var_uses_expr(
    e: &HirExpr,
    active_foreach_var: Option<VarId>,
    outside_uses: &mut BTreeSet<VarId>,
) {
    match &e.kind {
        HirExprKind::Var(vid) => {
            if active_foreach_var != Some(*vid) {
                outside_uses.insert(*vid);
            }
        }
        HirExprKind::Unary { expr, .. }
        | HirExprKind::FieldAccess { base: expr, .. }
        | HirExprKind::MachineFieldAccess { base: expr, .. }
        | HirExprKind::EventPayloadAccess { base: expr, .. }
        | HirExprKind::TupleAccess { base: expr, .. }
        | HirExprKind::Keys(expr)
        | HirExprKind::Values(expr)
        | HirExprKind::Sizeof(expr)
        | HirExprKind::Cast { expr, .. }
        | HirExprKind::Inflight(expr)
        | HirExprKind::Unsent(expr)
        | HirExprKind::Sent(expr)
        | HirExprKind::Received(expr)
        | HirExprKind::StateOf(expr)
        | HirExprKind::Is { expr, .. } => {
            collect_var_uses_expr(expr, active_foreach_var, outside_uses);
        }
        HirExprKind::Binary { lhs, rhs, .. }
        | HirExprKind::Index {
            base: lhs,
            index: rhs,
        }
        | HirExprKind::Targets {
            expr: lhs,
            target: rhs,
        } => {
            collect_var_uses_expr(lhs, active_foreach_var, outside_uses);
            collect_var_uses_expr(rhs, active_foreach_var, outside_uses);
        }
        HirExprKind::Tuple(es)
        | HirExprKind::Format { args: es, .. }
        | HirExprKind::New { args: es, .. }
        | HirExprKind::Call { args: es, .. }
        | HirExprKind::PureCall { args: es, .. } => {
            for a in es {
                collect_var_uses_expr(a, active_foreach_var, outside_uses);
            }
        }
        HirExprKind::NamedTuple(fs) => {
            for (_, v) in fs {
                collect_var_uses_expr(v, active_foreach_var, outside_uses);
            }
        }
        HirExprKind::Choose(Some(x)) => collect_var_uses_expr(x, active_foreach_var, outside_uses),
        HirExprKind::NewSends { body, .. } | HirExprKind::Quant { body, .. } => {
            collect_var_uses_expr(body, active_foreach_var, outside_uses);
        }
        _ => {}
    }
}
