//! Machine, spec monitor, state, handler, and statement lowering (`p-ir -> PLean`).

use std::collections::{BTreeMap, BTreeSet};

use p_diag::{Diagnostic, codes};
use p_ir::p_sema::hir::{
    HirExpr, HirExprKind, HirLValue, HirLValueKind, HirStateAction, HirStmt, VarRole,
};
use p_ir::p_sema::ty::PType;
use p_ir::p_sema::{EVENT_HALT, EVENT_NULL, EventId, MachineKind, StateId, Temperature, VarId};
use p_ir::{CoreProgram, IrFun, IrMachine, IrState};

use crate::expr::{
    HandlerExprCtx, PureMeta, SpecExprCtx, resolve_interface_machine_name,
    resolve_interface_payload_type,
};
use crate::types::{TypeRegistry, contains_extensional_container, sanitize_ident};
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
    w.span_marker(format!("machine:{m_name}"), machine.span);

    match machine.kind {
        MachineKind::Machine => {
            w.writeln(&format!("machine {m_name} {{"));
        }
        MachineKind::Spec | MachineKind::Scenario => {
            // `C2`: PLean's `commit` does not dispatch observed or `announce`d events to `spec`/
            // `scenario` monitors, so verifying models with monitors in PLean is unsound.
            let kind_str = if matches!(machine.kind, MachineKind::Spec) {
                "spec"
            } else {
                "scenario"
            };
            diags.push(
                Diagnostic::error(
                    machine.span,
                    format!(
                        "{kind_str} monitor '{}' is not supported by PLean deductive verification (PLean does not dispatch observed/announced events to monitors)",
                        machine.name
                    ),
                )
                .with_code(codes::V_UNSUPPORTED_PLEAN),
            );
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

    // `M7`: Warn when `hot` / `cold` state liveness temperatures are erased (PLean checks safety only).
    if matches!(state.temperature, Temperature::Hot | Temperature::Cold) {
        let temp = match state.temperature {
            Temperature::Hot => "hot",
            Temperature::Cold => "cold",
            Temperature::Warm => unreachable!(),
        };
        diags.push(
            Diagnostic::warning(
                state.span,
                format!(
                    "state '{}.{}' liveness temperature `{temp}` is erased in PLean (PLean verifies safety properties only)",
                    machine.name, state.name
                ),
            )
            .with_code(codes::V_UNSUPPORTED_PLEAN),
        );
    }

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
    let mut handled_eids: BTreeSet<EventId> = BTreeSet::new();

    for (eid, action) in &state.handlers {
        // `H10`: Reject `on null`, `on halt`, `ignore halt`, `defer halt` (unsupported in PLean).
        let act_span = match action {
            HirStateAction::Ignore(sp)
            | HirStateAction::Defer(sp)
            | HirStateAction::Do { span: sp, .. }
            | HirStateAction::Goto { span: sp, .. } => *sp,
        };
        if *eid == EVENT_NULL {
            diags.push(
                Diagnostic::error(
                    act_span,
                    format!(
                        "state '{}.{}' `null` event handler is not supported by PLean deductive verification",
                        machine.name, state.name
                    ),
                )
                .with_code(codes::V_UNSUPPORTED_PLEAN),
            );
            continue;
        }
        if *eid == EVENT_HALT {
            diags.push(
                Diagnostic::error(
                    act_span,
                    format!(
                        "state '{}.{}' explicit `halt` event action (`on`/`ignore`/`defer halt`) is not supported by PLean deductive verification",
                        machine.name, state.name
                    ),
                )
                .with_code(codes::V_UNSUPPORTED_PLEAN),
            );
            continue;
        }

        handled_eids.insert(*eid);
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
                match transition_fn.and_then(|fid| core.funs.get(fid.0 as usize)) {
                    None => {
                        w.writeln(&format!("on {ev_name} goto {tgt_name}"));
                    }
                    Some(tf) => {
                        emit_goto_transition_handler(
                            w, core, types, pures, machine, *eid, &ev_name, *target, &tgt_name, tf,
                            diags,
                        );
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
                    emit_on_header(w, core, types, &ev_name, fun);
                    w.indent();
                    let mut emitter = StmtEmitter::new(core, types, pures, machine, diags);
                    emitter.emit_fun_body(w, fun, None, None);
                    w.dedent();
                    w.writeln("}");
                    emitted_any_item = true;
                }
            }
        }
    }

    // `H10`: Auto-emit `ignore <ghost_ev>` for any `ghost event` not already handled/ignored/
    // deferred in this state so `ghost send` does not trigger spurious `<ghost_ev>_never` failures.
    for ev in &core.events {
        if ev.is_ghost && !ev.is_builtin && !handled_eids.contains(&ev.id) {
            ignored.push(sanitize_ident(&ev.name));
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

/// Emits `on <ev> goto <Target> with { ... }`, ensuring:
/// 1. Every `return;` inside `tf` emits `goto <Target>[, <payload>]` (`C6`),
/// 2. When `Target`'s `entry` expects a payload, the original event payload is captured and
///    forwarded to `goto <Target>, __ev_arg` even if `tf` has no explicit parameter or mutates its
///    parameter (`C6`).
#[allow(clippy::too_many_arguments)]
fn emit_goto_transition_handler(
    w: &mut LeanWriter<'_>,
    core: &CoreProgram,
    types: &TypeRegistry,
    pures: &PureMeta,
    machine: &IrMachine,
    eid: EventId,
    ev_name: &str,
    target: StateId,
    tgt_name: &str,
    tf: &IrFun,
    diags: &mut Vec<Diagnostic>,
) {
    let target_takes_payload = state_entry_param_type(core, machine, target).is_some();
    let ev_payload_ty = core
        .events
        .get(eid.0 as usize)
        .map(|ev| &ev.payload)
        .filter(|ty| !matches!(ty, PType::Null));

    let (prelude_bind, goto_arg) = if target_takes_payload {
        if let Some(&pvid) = tf.params.first()
            && let Some(pvar) = core.vars.get(pvid.0 as usize)
        {
            let pname = sanitize_ident(&pvar.name);
            let pty = types.format_ptype(core, &pvar.ty, false);
            w.writeln(&format!("on {ev_name} ({pname} : {pty}) {{"));
            (
                Some(format!("let __ev_arg := {pname}")),
                Some("__ev_arg".to_string()),
            )
        } else if let Some(pty_raw) = ev_payload_ty {
            let pty = types.format_ptype(core, pty_raw, false);
            w.writeln(&format!("on {ev_name} (__ev_arg : {pty}) {{"));
            (None, Some("__ev_arg".to_string()))
        } else {
            emit_on_header(w, core, types, ev_name, tf);
            (None, None)
        }
    } else {
        emit_on_header(w, core, types, ev_name, tf);
        (None, None)
    };

    w.indent();
    let mut emitter = StmtEmitter::new(core, types, pures, machine, diags);
    emitter.emit_fun_body(
        w,
        tf,
        prelude_bind.as_deref(),
        Some((tgt_name.to_string(), goto_arg)),
    );
    w.dedent();
    w.writeln("}");
}

fn state_entry_param_type<'a>(
    core: &'a CoreProgram,
    machine: &IrMachine,
    sid: StateId,
) -> Option<&'a PType> {
    let st = machine.states.get(sid.0 as usize)?;
    let entry_id = st.entry?;
    let entry_fn = core.funs.get(entry_id.0 as usize)?;
    let &pvid = entry_fn.params.first()?;
    core.vars.get(pvid.0 as usize).map(|v| &v.ty)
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
    if let Some(&pvid) = fun.params.first()
        && let Some(pvar) = core.vars.get(pvid.0 as usize)
    {
        let pname = sanitize_ident(&pvar.name);
        let pty = types.format_ptype(core, &pvar.ty, false);
        w.writeln(&format!("entry ({pname} : {pty}) {{"));
    } else {
        w.writeln("entry {");
    }
    w.indent();
    let mut emitter = StmtEmitter::new(core, types, pures, machine, diags);
    emitter.emit_fun_body(w, fun, None, None);
    w.dedent();
    w.writeln("}");
}

fn emit_on_header(
    w: &mut LeanWriter<'_>,
    core: &CoreProgram,
    types: &TypeRegistry,
    ev_name: &str,
    fun: &IrFun,
) {
    if let Some(&pvid) = fun.params.first()
        && let Some(pvar) = core.vars.get(pvid.0 as usize)
    {
        let pname = sanitize_ident(&pvar.name);
        let pty = types.format_ptype(core, &pvar.ty, false);
        w.writeln(&format!("on {ev_name} ({pname} : {pty}) {{"));
    } else {
        w.writeln(&format!("on {ev_name} {{"));
    }
}

struct StmtEmitter<'a> {
    core: &'a CoreProgram,
    types: &'a TypeRegistry,
    pures: &'a PureMeta,
    machine: &'a IrMachine,
    diags: &'a mut Vec<Diagnostic>,
    var_renames: BTreeMap<VarId, String>,
    /// `foreach` item variables that must bind an immutable `__iter_<x>` loop binder and copy
    /// `{orig_name} = __iter_<x>` on each iteration (`C8` + `M3`).
    foreach_needs_copy: BTreeSet<VarId>,
    /// Active `on e goto Target with { ... }` transition target (+ optional entry payload var)
    /// so every `return;` inside the transition body emits `goto Target[, arg]` (`C6`).
    trailing_goto: Option<(String, Option<String>)>,
    /// Active enclosing function return type (for `H5` `Null -> none` in `return null`).
    cur_fun_ret: PType,
    /// Current nesting depth inside `while`/`foreach` loops (for `H2` `H.new` loop rejection).
    loop_depth: usize,
    /// When inside an unverified `while (cond)` whose condition hoisted monadic effects (`C9`),
    /// tracks `(cond_var, cond_expr)` so `continue` re-evaluates the condition before jumping.
    active_while_recheck: Option<(String, HirExpr)>,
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
        Self {
            core,
            types,
            pures,
            machine,
            diags,
            var_renames: BTreeMap::new(),
            foreach_needs_copy: BTreeSet::new(),
            trailing_goto: None,
            cur_fun_ret: PType::Null,
            loop_depth: 0,
            active_while_recheck: None,
            tmp_counter: 0,
            loop_inv_counter: 0,
        }
    }

    fn emit_fun_body(
        &mut self,
        w: &mut LeanWriter<'_>,
        fun: &IrFun,
        prelude_stmt: Option<&str>,
        trailing_goto: Option<(String, Option<String>)>,
    ) {
        self.trailing_goto = trailing_goto;
        self.cur_fun_ret = fun.ret.clone();

        let mut foreach_items = BTreeSet::new();
        let mut outside_uses = BTreeSet::new();
        let mut assigned_in_foreach = BTreeSet::new();
        let mut active_foreach = BTreeSet::new();
        for s in &fun.body {
            collect_foreach_vars_stmt(
                s,
                self.core,
                &mut active_foreach,
                &mut foreach_items,
                &mut outside_uses,
                &mut assigned_in_foreach,
            );
            report_unsupported_expr_calls_stmt(s, self.core, self.diags);
        }

        // Names of fields belonging to `self.machine` (detects local `foreach` variables that
        // shadow a machine field, which would collide with `handlerPrelude`'s `let mut` if omitted).
        let machine_field_names: BTreeSet<String> = self
            .machine
            .fields
            .iter()
            .filter_map(|fid| self.core.vars.get(fid.0 as usize))
            .map(|v| sanitize_ident(&v.name))
            .collect();

        // Mark every `foreach` item that needs copy-via-`__iter_<x>` (`C8` + `M3`):
        // - used anywhere outside its `foreach` loop,
        // - mutated inside the `foreach` loop body,
        // - is a machine field or handler parameter (not a plain local), or
        // - has a sanitized name shadowing a field of `self.machine`.
        for &vid in &foreach_items {
            let v_info = self.core.vars.get(vid.0 as usize);
            let is_field_or_param =
                v_info.is_some_and(|v| matches!(v.role, VarRole::Field | VarRole::Param));
            let shadows_field =
                v_info.is_some_and(|v| machine_field_names.contains(&sanitize_ident(&v.name)));
            if outside_uses.contains(&vid)
                || assigned_in_foreach.contains(&vid)
                || is_field_or_param
                || shadows_field
            {
                self.foreach_needs_copy.insert(vid);
            }
        }

        let mut emitted = false;
        if let Some(pre) = prelude_stmt {
            w.writeln(pre);
            emitted = true;
        }

        for &vid in &fun.locals {
            if foreach_items.contains(&vid) && !self.foreach_needs_copy.contains(&vid) {
                // `foreach (x in c)` binds `x` itself in PLean when `x` is a non-shadowing,
                // read-only loop-scoped local; omit redundant `var x : T` so Lean 4 does not
                // reject shadowing a `let mut` local.
                continue;
            }
            if let Some(v) = self.core.vars.get(vid.0 as usize) {
                let vname = sanitize_ident(&v.name);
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

        if let Some((ref tgt, ref arg)) = self.trailing_goto {
            if let Some(a) = arg {
                w.writeln(&format!("goto {tgt}, {a}"));
            } else {
                w.writeln(&format!("goto {tgt}"));
            }
            emitted = true;
        }

        if !emitted {
            w.writeln("pure ()");
        }
    }

    fn flush_hoisted(w: &mut LeanWriter<'_>, hoisted: Vec<String>) -> bool {
        let any = !hoisted.is_empty();
        for item in hoisted {
            for line in item.lines() {
                w.writeln(line);
            }
        }
        any
    }

    fn emit_loop_invariants(
        &mut self,
        w: &mut LeanWriter<'_>,
        invariants: &[p_ir::p_sema::hir::HirLoopInvariant],
    ) {
        for inv in invariants {
            let mut sc = SpecExprCtx::new(
                self.core,
                self.types,
                self.pures,
                self.diags,
                Some("s"),
                true,
            )
            .with_var_renames(self.var_renames.clone());
            let body_str = sc.emit_prop(&inv.body);
            if inv.name.is_none() && crate::expr::expr_uses_global_world_in_loop(&inv.body) {
                self.diags.push(
                    Diagnostic::warning(
                        inv.span,
                        "loop invariant references global world state unavailable inside PLean handler loops; emitted as comment",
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

    fn make_ec(&mut self) -> HandlerExprCtx<'_> {
        HandlerExprCtx::new(
            self.core,
            self.types,
            self.pures,
            &self.var_renames,
            &mut self.tmp_counter,
            self.diags,
            self.loop_depth,
        )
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
                let mut ec = self.make_ec();
                let prop = ec.emit_prop(cond);
                let hoisted = ec.hoisted;
                Self::flush_hoisted(w, hoisted);
                w.writeln(&format!("assert ({prop})"));
                true
            }
            HirStmt::Assume { cond, span, .. } => {
                let mut sc = SpecExprCtx::new(
                    self.core,
                    self.types,
                    self.pures,
                    self.diags,
                    Some("s"),
                    true,
                )
                .with_var_renames(self.var_renames.clone());
                let prop = sc.emit_prop(cond);
                self.diags.push(
                    Diagnostic::warning(
                        *span,
                        "handler `assume` statement has no direct PLean equivalent; emitted as comment",
                    )
                    .with_code(codes::V_UNSUPPORTED_PLEAN),
                );
                w.writeln(&format!("-- assume ({prop})"));
                false
            }
            HirStmt::Print { msg, .. } => {
                // `C10`: Evaluate `print` expressions / `format(...)` arguments via `let _ := ...`
                // before the comment so fallible index reads, div-by-zero checks, and `choose`
                // effects are never silently dropped!
                if let HirExprKind::Format { template, args } = &msg.kind {
                    let mut ec = self.make_ec();
                    let arg_strs: Vec<String> = args.iter().map(|a| ec.emit_val(a)).collect();
                    let hoisted = ec.hoisted;
                    let hoisted_any = Self::flush_hoisted(w, hoisted);
                    for a in &arg_strs {
                        w.writeln(&format!("let _ := ({a})"));
                    }
                    if arg_strs.is_empty() {
                        w.writeln(&format!("-- print ({template:?})"));
                        hoisted_any
                    } else {
                        w.writeln(&format!(
                            "-- print (format {template:?}, {})",
                            arg_strs.join(", ")
                        ));
                        true
                    }
                } else {
                    let mut ec = self.make_ec();
                    let m = ec.emit_val(msg);
                    let hoisted = ec.hoisted;
                    Self::flush_hoisted(w, hoisted);
                    w.writeln(&format!("let _ := ({m})"));
                    w.writeln(&format!("-- print ({m})"));
                    true
                }
            }
            HirStmt::Return { value, .. } => {
                if let Some(v) = value {
                    let ret_ty = self.cur_fun_ret.clone();
                    let mut ec = self.make_ec();
                    let val = ec.emit_val_expected(v, Some(&ret_ty));
                    let hoisted = ec.hoisted;
                    Self::flush_hoisted(w, hoisted);
                    w.writeln(&format!("return {val}"));
                } else if let Some((ref tgt, ref arg)) = self.trailing_goto {
                    // `C6`: Inside `on e goto Target with { ... }`, `return;` still transitions
                    // to `Target` (passing the captured event payload if `Target.entry` expects one).
                    if let Some(a) = arg {
                        w.writeln(&format!("goto {tgt}, {a}"));
                    } else {
                        w.writeln(&format!("goto {tgt}"));
                    }
                } else {
                    w.writeln("return");
                }
                true
            }
            HirStmt::Break(_) => {
                w.writeln("break");
                true
            }
            HirStmt::Continue(_) => {
                if let Some((cond_var, cond_expr)) = self.active_while_recheck.clone() {
                    let mut ec = self.make_ec();
                    let cond_prop = ec.emit_prop(&cond_expr);
                    let hoisted = ec.hoisted;
                    Self::flush_hoisted(w, hoisted);
                    w.writeln(&format!("{cond_var} := decide ({cond_prop})"));
                }
                w.writeln("continue");
                true
            }
            HirStmt::Assign { lhs, rhs, .. } => {
                let mut ec = self.make_ec();
                let r = if matches!(lhs.ty, PType::Bool) {
                    ec.emit_bool(rhs)
                } else {
                    ec.emit_val_expected(rhs, Some(&lhs.ty))
                };
                let assign_line = format_lvalue_assign(&mut ec, lhs, &r);
                let hoisted = ec.hoisted;
                Self::flush_hoisted(w, hoisted);
                w.writeln(&assign_line);
                true
            }
            HirStmt::Add {
                lhs, value, span, ..
            } => {
                let elem_ty = match &lhs.ty {
                    PType::Set(inner) => Some(inner.as_ref()),
                    _ => None,
                };
                if let Some(et) = elem_ty
                    && contains_extensional_container(et)
                {
                    self.diags.push(
                        Diagnostic::error(
                            *span,
                            "set insertion (`+=`) with elements containing `set`/`map` is unsound in PLean (structural update-history equality)",
                        )
                        .with_code(codes::V_UNSUPPORTED_PLEAN),
                    );
                }
                let mut ec = self.make_ec();
                let v = ec.emit_val_expected(value, elem_ty);
                let line = if is_simple_container_lvalue(lhs) {
                    let target = format_lvalue_target(&mut ec, lhs);
                    format!("{target} += ({v})")
                } else {
                    // `H11`: Nested lvalue (`rec.s += (v)`, `arr[i] += (v)`, etc.) routed via
                    // `format_lvalue_assign`.
                    let cur = format_lvalue_target(&mut ec, lhs);
                    let tmp = ec.fresh_tmp("cadd");
                    ec.hoisted
                        .push(format!("let {tmp} ← PLean.cadd ({cur}) ({v})"));
                    format_lvalue_assign(&mut ec, lhs, &tmp)
                };
                let hoisted = ec.hoisted;
                Self::flush_hoisted(w, hoisted);
                w.writeln(&line);
                true
            }
            HirStmt::Insert {
                lhs,
                index,
                value,
                span,
            } => {
                let mut ec = self.make_ec();
                let line = match &lhs.ty {
                    PType::Seq(elem_ty) => {
                        // `C4`/`H6`: Bounds-check `0 ≤ idx ∧ idx ≤ length` before `insertIdx`!
                        let idx_raw = ec.emit_val(index);
                        let idx_ref = ec.bind_if_complex(index, idx_raw, "idx", Some("Int"));
                        let val = ec.emit_val_expected(value, Some(elem_ty.as_ref()));
                        let target_expr = format_lvalue_target(&mut ec, lhs);
                        let seq_ref = if matches!(lhs.kind, HirLValueKind::Var(_)) {
                            target_expr
                        } else {
                            let tmp = ec.fresh_tmp("seq");
                            ec.hoisted.push(format!("let {tmp} := ({target_expr})"));
                            tmp
                        };
                        ec.hoisted.push(format!(
                            "assert ((0 : Int) ≤ ({idx_ref}) ∧ ({idx_ref}) ≤ Int.ofNat ({seq_ref}).length)"
                        ));
                        let updated = format!("(({seq_ref}).insertIdx ({idx_ref}).toNat ({val}))");
                        format_lvalue_assign(&mut ec, lhs, &updated)
                    }
                    PType::Map(k_ty, v_ty) => {
                        if contains_extensional_container(k_ty) {
                            ec.diags.push(
                                Diagnostic::error(
                                    *span,
                                    "map insertion (`+=`) with key type containing `set`/`map` is unsound in PLean (structural update-history equality)",
                                )
                                .with_code(codes::V_UNSUPPORTED_PLEAN),
                            );
                        }
                        let idx = ec.emit_val_expected(index, Some(k_ty.as_ref()));
                        let val = ec.emit_val_expected(value, Some(v_ty.as_ref()));
                        if is_simple_container_lvalue(lhs) {
                            let target = format_lvalue_target(&mut ec, lhs);
                            format!("{target} += (({idx}, {val}))")
                        } else {
                            let cur = format_lvalue_target(&mut ec, lhs);
                            let tmp = ec.fresh_tmp("cins");
                            ec.hoisted
                                .push(format!("let {tmp} ← PLean.cadd ({cur}) (({idx}, {val}))"));
                            format_lvalue_assign(&mut ec, lhs, &tmp)
                        }
                    }
                    _ => {
                        let idx = ec.emit_val(index);
                        let val = ec.emit_val(value);
                        let target = format_lvalue_target(&mut ec, lhs);
                        format!("{target} += (({idx}, {val}))")
                    }
                };
                let hoisted = ec.hoisted;
                Self::flush_hoisted(w, hoisted);
                w.writeln(&line);
                true
            }
            HirStmt::Remove { lhs, key, span } => {
                let mut ec = self.make_ec();
                let line = match &lhs.ty {
                    PType::Seq(_) => {
                        // `C4`/`H6`: Bounds-check `0 ≤ k ∧ k < length` and emit `.eraseIdx`
                        // (PLean's `PContainerErase` has no `List` instance!).
                        let k_raw = ec.emit_val(key);
                        let k_ref = ec.bind_if_complex(key, k_raw, "idx", Some("Int"));
                        let target_expr = format_lvalue_target(&mut ec, lhs);
                        let seq_ref = if matches!(lhs.kind, HirLValueKind::Var(_)) {
                            target_expr
                        } else {
                            let tmp = ec.fresh_tmp("seq");
                            ec.hoisted.push(format!("let {tmp} := ({target_expr})"));
                            tmp
                        };
                        ec.hoisted.push(format!(
                            "assert ((0 : Int) ≤ ({k_ref}) ∧ ({k_ref}) < Int.ofNat ({seq_ref}).length)"
                        ));
                        let updated = format!("(({seq_ref}).eraseIdx ({k_ref}).toNat)");
                        format_lvalue_assign(&mut ec, lhs, &updated)
                    }
                    other => {
                        let exp_k = match other {
                            PType::Set(inner) => Some(inner.as_ref()),
                            PType::Map(k, _) => Some(k.as_ref()),
                            _ => None,
                        };
                        if let Some(kt) = exp_k
                            && contains_extensional_container(kt)
                        {
                            ec.diags.push(
                                Diagnostic::error(
                                    *span,
                                    "container removal (`-=`) with key/element type containing `set`/`map` is unsound in PLean (structural update-history equality)",
                                )
                                .with_code(codes::V_UNSUPPORTED_PLEAN),
                            );
                        }
                        let k = ec.emit_val_expected(key, exp_k);
                        if is_simple_container_lvalue(lhs) {
                            let target = format_lvalue_target(&mut ec, lhs);
                            format!("{target} -= ({k})")
                        } else {
                            let cur = format_lvalue_target(&mut ec, lhs);
                            let updated = format!("(PLean.PContainerErase.erase ({cur}) ({k}))");
                            format_lvalue_assign(&mut ec, lhs, &updated)
                        }
                    }
                };
                let hoisted = ec.hoisted;
                Self::flush_hoisted(w, hoisted);
                w.writeln(&line);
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
                        let mut ec = self.make_ec();
                        let c = ec.emit_bool(cond);
                        let hoisted = ec.hoisted;
                        Self::flush_hoisted(w, hoisted);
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
                span,
            } => {
                let mut ec = self.make_ec();
                let cond_prop = ec.emit_prop(cond);
                let cond_hoisted = ec.hoisted;
                let has_annotations =
                    !invariants.is_empty() || done_with.is_some() || decreasing.is_some();

                if !cond_hoisted.is_empty() {
                    if has_annotations {
                        // `C9`: Cannot rewrite a verified `while` header into a mutable condition
                        // local without invalidating `invariant` / `done_with` / `decreasing`.
                        self.diags.push(
                            Diagnostic::error(
                                *span,
                                "monadic effect or checked operation in verified `while` loop condition is not supported by PLean deductive verification",
                            )
                            .with_code(codes::V_UNSUPPORTED_PLEAN),
                        );
                        Self::flush_hoisted(w, cond_hoisted);
                        w.writeln(&format!("while ({cond_prop})"));
                        w.indent();
                        self.emit_loop_invariants(w, invariants);
                        if let Some(dw) = done_with {
                            let mut sc = SpecExprCtx::new(
                                self.core,
                                self.types,
                                self.pures,
                                self.diags,
                                Some("s"),
                                true,
                            )
                            .with_var_renames(self.var_renames.clone());
                            let dw_str = sc.emit_prop(dw);
                            w.writeln(&format!("done_with {dw_str} ;"));
                        }
                        if let Some(decr) = decreasing {
                            let mut sc = SpecExprCtx::new(
                                self.core,
                                self.types,
                                self.pures,
                                self.diags,
                                Some("s"),
                                true,
                            )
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
                        let saved_recheck = self.active_while_recheck.take();
                        self.loop_depth += 1;
                        if !self.emit_stmt(w, body) {
                            w.writeln("pure ()");
                        }
                        self.loop_depth -= 1;
                        self.active_while_recheck = saved_recheck;
                        w.dedent();
                        w.writeln("}");
                    } else {
                        // `C9`: Evaluate condition before loop AND re-evaluate at the end of every
                        // iteration (and before any `continue` in this loop)!
                        let cond_id = self.tmp_counter;
                        self.tmp_counter += 1;
                        let cond_var = format!("__while_cond_{cond_id}");
                        Self::flush_hoisted(w, cond_hoisted);
                        w.writeln(&format!(
                            "let mut {cond_var} : Bool := decide ({cond_prop})"
                        ));
                        w.writeln(&format!("while ({cond_var} = true)"));
                        w.writeln("{");
                        w.indent();
                        let saved_recheck = self
                            .active_while_recheck
                            .replace((cond_var.clone(), cond.clone()));
                        self.loop_depth += 1;
                        let _ = self.emit_stmt(w, body);
                        self.loop_depth -= 1;
                        self.active_while_recheck = saved_recheck;

                        // Re-evaluate `cond` for next iteration.
                        let mut ec2 = self.make_ec();
                        let cond_prop2 = ec2.emit_prop(cond);
                        let hoisted2 = ec2.hoisted;
                        Self::flush_hoisted(w, hoisted2);
                        w.writeln(&format!("{cond_var} := decide ({cond_prop2})"));
                        w.dedent();
                        w.writeln("}");
                    }
                    return true;
                }

                w.writeln(&format!("while ({cond_prop})"));
                w.indent();
                self.emit_loop_invariants(w, invariants);
                if let Some(dw) = done_with {
                    let mut sc = SpecExprCtx::new(
                        self.core,
                        self.types,
                        self.pures,
                        self.diags,
                        Some("s"),
                        true,
                    )
                    .with_var_renames(self.var_renames.clone());
                    let dw_str = sc.emit_prop(dw);
                    w.writeln(&format!("done_with {dw_str} ;"));
                }
                if let Some(decr) = decreasing {
                    let mut sc = SpecExprCtx::new(
                        self.core,
                        self.types,
                        self.pures,
                        self.diags,
                        Some("s"),
                        true,
                    )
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
                let saved_recheck = self.active_while_recheck.take();
                self.loop_depth += 1;
                if !self.emit_stmt(w, body) {
                    w.writeln("pure ()");
                }
                self.loop_depth -= 1;
                self.active_while_recheck = saved_recheck;
                w.dedent();
                w.writeln("}");
                true
            }
            HirStmt::Foreach {
                item,
                collection,
                invariants,
                body,
                ..
            } => {
                let mut ec = self.make_ec();
                // `H3`: Keep `({m}).keySet` directly in `foreach (k in keys(m))` collection position!
                let coll = match &collection.kind {
                    HirExprKind::Keys(inner) => format!("({}).keySet", ec.emit_val(inner)),
                    _ => ec.emit_val(collection),
                };
                let hoisted = ec.hoisted;
                Self::flush_hoisted(w, hoisted);

                let orig_name = self
                    .core
                    .vars
                    .get(item.0 as usize)
                    .map(|v| sanitize_ident(&v.name))
                    .unwrap_or_else(|| format!("it_{}", item.0));
                let needs_copy = self.foreach_needs_copy.contains(item);
                let iter_name = if needs_copy {
                    format!("__iter_{orig_name}")
                } else {
                    orig_name.clone()
                };

                w.writeln(&format!("foreach ({iter_name} in {coll})"));
                w.indent();
                self.emit_loop_invariants(w, invariants);
                w.dedent();
                w.writeln("{");
                w.indent();
                let mut emitted_body = false;
                if needs_copy {
                    // `C8` + `M3`: Copy immutable loop binder into mutable local/field `orig_name`
                    // so post-loop reads, field writes, and in-body reassignments all match P!
                    w.writeln(&format!("{orig_name} = {iter_name}"));
                    emitted_body = true;
                }
                let saved_recheck = self.active_while_recheck.take();
                self.loop_depth += 1;
                if self.emit_stmt(w, body) {
                    emitted_body = true;
                }
                self.loop_depth -= 1;
                self.active_while_recheck = saved_recheck;
                if !emitted_body {
                    w.writeln("pure ()");
                }
                w.dedent();
                w.writeln("}");
                true
            }
            HirStmt::Ctor {
                interface, args, ..
            } => {
                let m_name = resolve_interface_machine_name(self.core, *interface);
                let payload_ty = resolve_interface_payload_type(self.core, *interface);
                let mut ec = self.make_ec();
                if args.is_empty() {
                    let hoisted = ec.hoisted;
                    Self::flush_hoisted(w, hoisted);
                    w.writeln(&format!("pnew {m_name}"));
                } else {
                    let arg_str = ec.emit_payload_arg_expected(args, payload_ty.as_ref());
                    let hoisted = ec.hoisted;
                    Self::flush_hoisted(w, hoisted);
                    w.writeln(&format!("pnew {m_name}, {arg_str}"));
                }
                true
            }
            HirStmt::FunCall { fun, args, span } => {
                let fun_info = self.core.funs.get(fun.0 as usize);
                let is_emitted_lean_fn =
                    fun_info.is_some_and(|f| f.is_foreign && f.owner.is_none());
                let fname = fun_info
                    .map(|f| sanitize_ident(&f.name))
                    .unwrap_or_else(|| format!("fun_{}", fun.0));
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
                let param_tys: Vec<Option<PType>> = fun_info
                    .map(|f| {
                        f.params
                            .iter()
                            .map(|vid| self.core.vars.get(vid.0 as usize).map(|v| v.ty.clone()))
                            .collect()
                    })
                    .unwrap_or_default();
                let mut ec = self.make_ec();
                let arg_strs: Vec<String> = args
                    .iter()
                    .enumerate()
                    .map(|(i, a)| {
                        let exp = param_tys.get(i).and_then(|o| o.as_ref());
                        ec.emit_val_expected(a, exp)
                    })
                    .collect();
                let hoisted = ec.hoisted;
                Self::flush_hoisted(w, hoisted);
                if arg_strs.is_empty() {
                    w.writeln(&format!("let _ := {fname}"));
                } else {
                    w.writeln(&format!("let _ := ({fname} {})", arg_strs.join(" ")));
                }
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
                let ev_payload_ty = event_payload_type_of_expr(self.core, event).cloned();
                let mut ec = self.make_ec();
                let tgt = ec.emit_val(target);
                let ev = ec.emit_val(event);
                if args.is_empty() {
                    let hoisted = ec.hoisted;
                    Self::flush_hoisted(w, hoisted);
                    w.writeln(&format!("send {tgt}, {ev}"));
                } else {
                    let payload = ec.emit_send_payload(args, ev_payload_ty.as_ref());
                    let hoisted = ec.hoisted;
                    Self::flush_hoisted(w, hoisted);
                    w.writeln(&format!("send {tgt}, {ev}, {payload}"));
                }
                true
            }
            HirStmt::Announce {
                is_ghost,
                event,
                args,
                span,
            } => {
                // `C2`: Non-ghost `announce` is unsound in PLean because `commit` drops `hs.obs`
                // without dispatching to any monitor.
                if !*is_ghost {
                    self.diags.push(
                        Diagnostic::error(
                            *span,
                            "non-ghost `announce` statement is not supported by PLean deductive verification (PLean does not dispatch announced events to monitors)",
                        )
                        .with_code(codes::V_UNSUPPORTED_PLEAN),
                    );
                }
                let ev_payload_ty = event_payload_type_of_expr(self.core, event).cloned();
                let mut ec = self.make_ec();
                let ev = ec.emit_val(event);
                if args.is_empty() {
                    let hoisted = ec.hoisted;
                    Self::flush_hoisted(w, hoisted);
                    w.writeln(&format!("announce {ev}"));
                } else {
                    let payload = ec.emit_payload_arg_expected(args, ev_payload_ty.as_ref());
                    let hoisted = ec.hoisted;
                    Self::flush_hoisted(w, hoisted);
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
                    let entry_ty =
                        state_entry_param_type(self.core, self.machine, *target).cloned();
                    let mut ec = self.make_ec();
                    let arg_str = ec.emit_payload_arg_expected(args, entry_ty.as_ref());
                    let hoisted = ec.hoisted;
                    Self::flush_hoisted(w, hoisted);
                    w.writeln(&format!("goto {tgt_name}, {arg_str}"));
                }
                true
            }
            HirStmt::Raise { event, args, .. } => {
                if matches!(event.kind, HirExprKind::EventRef(eid) if eid == EVENT_HALT) {
                    w.writeln("raise halt");
                    return true;
                }
                let ev_payload_ty = event_payload_type_of_expr(self.core, event).cloned();
                let mut ec = self.make_ec();
                let ev = ec.emit_val(event);
                if args.is_empty() {
                    let hoisted = ec.hoisted;
                    Self::flush_hoisted(w, hoisted);
                    w.writeln(&format!("raise {ev}"));
                } else {
                    let payload = ec.emit_payload_arg_expected(args, ev_payload_ty.as_ref());
                    let hoisted = ec.hoisted;
                    Self::flush_hoisted(w, hoisted);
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
                        // `H10`: Reject `case null` and `case halt` inside `receive`.
                        if eid == EVENT_NULL {
                            self.diags.push(
                                Diagnostic::error(
                                    rc.span,
                                    "`case null` inside `receive` is not supported by PLean deductive verification",
                                )
                                .with_code(codes::V_UNSUPPORTED_PLEAN),
                            );
                            continue;
                        }
                        if eid == EVENT_HALT {
                            self.diags.push(
                                Diagnostic::error(
                                    rc.span,
                                    "`case halt` inside `receive` is not supported by PLean deductive verification",
                                )
                                .with_code(codes::V_UNSUPPORTED_PLEAN),
                            );
                            continue;
                        }
                        let ev_name = event_name(self.core, eid);
                        if let Some(f) = fun
                            && let Some(&pvid) = f.params.first()
                            && let Some(pvar) = self.core.vars.get(pvid.0 as usize)
                        {
                            let pname = sanitize_ident(&pvar.name);
                            let pty = self.types.format_ptype(self.core, &pvar.ty, false);
                            w.writeln(&format!("case {ev_name} ({pname} : {pty}) => {{"));
                        } else {
                            w.writeln(&format!("case {ev_name} => {{"));
                        }
                        w.indent();
                        if let Some(f) = fun {
                            let mut sub = StmtEmitter::new(
                                self.core,
                                self.types,
                                self.pures,
                                self.machine,
                                self.diags,
                            );
                            sub.emit_fun_body(w, f, None, None);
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

fn event_payload_type_of_expr<'a>(core: &'a CoreProgram, event: &HirExpr) -> Option<&'a PType> {
    if let HirExprKind::EventRef(eid) = event.kind {
        core.events
            .get(eid.0 as usize)
            .map(|ev| &ev.payload)
            .filter(|ty| !matches!(ty, PType::Null))
    } else {
        None
    }
}

/// Returns `true` if PLean's built-in container statement macros (`v += (e)`, `v -= (e)`,
/// `v[k] += (e)`, `v[k] -= (e)`) directly support `lv`.
fn is_simple_container_lvalue(lv: &HirLValue) -> bool {
    match &lv.kind {
        HirLValueKind::Var(_) => true,
        HirLValueKind::Index(base, _) => {
            matches!(base.kind, HirLValueKind::Var(_)) && matches!(base.ty, PType::Map(_, _))
        }
        _ => false,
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
            let exp_k = match &base.ty {
                PType::Map(k, _) => Some(k.as_ref()),
                _ => None,
            };
            let b = format_lvalue_target(ec, base);
            let i = ec.emit_val_expected(idx, exp_k);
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

fn format_lvalue_assign(ec: &mut HandlerExprCtx<'_>, lv: &HirLValue, rhs: &str) -> String {
    match &lv.kind {
        HirLValueKind::Var(_) => {
            let v = format_lvalue_target(ec, lv);
            format!("{v} = {rhs}")
        }
        HirLValueKind::Index(base, idx) => match (&base.kind, &base.ty) {
            (HirLValueKind::Var(_), PType::Seq(_)) => {
                // `C4`/`H6`: Bounds-check `0 ≤ i ∧ i < length` before `List.set`!
                let i_raw = ec.emit_val(idx);
                let i_ref = ec.bind_if_complex(idx, i_raw, "idx", Some("Int"));
                let b = format_lvalue_target(ec, base);
                ec.hoisted.push(format!(
                    "assert ((0 : Int) ≤ ({i_ref}) ∧ ({i_ref}) < Int.ofNat ({b}).length)"
                ));
                format!("{b} = ({b}).set ({i_ref}).toNat ({rhs})")
            }
            (HirLValueKind::Var(_), PType::Map(k, _)) => {
                if contains_extensional_container(k) {
                    ec.diags.push(
                        Diagnostic::error(
                            lv.span,
                            "map assignment with key type containing `set`/`map` is unsound in PLean (structural update-history equality)",
                        )
                        .with_code(codes::V_UNSUPPORTED_PLEAN),
                    );
                }
                let i = ec.emit_val_expected(idx, Some(k.as_ref()));
                let b = format_lvalue_target(ec, base);
                format!("{b}[{i}] = {rhs}")
            }
            (HirLValueKind::Var(_), _) => {
                let i = ec.emit_val(idx);
                let b = format_lvalue_target(ec, base);
                format!("{b}[{i}] = {rhs}")
            }
            (_, PType::Seq(_)) => {
                let i_raw = ec.emit_val(idx);
                let i_ref = ec.bind_if_complex(idx, i_raw, "idx", Some("Int"));
                let b_expr = format_lvalue_target(ec, base);
                let seq_ref = ec.fresh_tmp("seq");
                ec.hoisted.push(format!("let {seq_ref} := ({b_expr})"));
                ec.hoisted.push(format!(
                    "assert ((0 : Int) ≤ ({i_ref}) ∧ ({i_ref}) < Int.ofNat ({seq_ref}).length)"
                ));
                let updated = format!("(({seq_ref}).set ({i_ref}).toNat ({rhs}))");
                format_lvalue_assign(ec, base, &updated)
            }
            (_, PType::Map(k, _)) => {
                if contains_extensional_container(k) {
                    ec.diags.push(
                        Diagnostic::error(
                            lv.span,
                            "map assignment with key type containing `set`/`map` is unsound in PLean (structural update-history equality)",
                        )
                        .with_code(codes::V_UNSUPPORTED_PLEAN),
                    );
                }
                let i = ec.emit_val_expected(idx, Some(k.as_ref()));
                let b_expr = format_lvalue_target(ec, base);
                let updated = format!("(PLean.PMap.put ({b_expr}) ({i}) ({rhs}))");
                format_lvalue_assign(ec, base, &updated)
            }
            _ => {
                let i = ec.emit_val(idx);
                let b_expr = format_lvalue_target(ec, base);
                let updated = format!("(PLean.PMap.put ({b_expr}) ({i}) ({rhs}))");
                format_lvalue_assign(ec, base, &updated)
            }
        },
        HirLValueKind::NamedField(base, field, _) => {
            let b_expr = format_lvalue_target(ec, base);
            let updated = format!("{{ {b_expr} with {} := {rhs} }}", sanitize_ident(field));
            format_lvalue_assign(ec, base, &updated)
        }
        HirLValueKind::TupleIndex(base, idx) => {
            let b = format_lvalue_target(ec, base);
            ec.diags.push(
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

fn lvalue_root_var(lv: &HirLValue) -> Option<VarId> {
    match &lv.kind {
        HirLValueKind::Var(vid) => Some(*vid),
        HirLValueKind::Index(base, _)
        | HirLValueKind::NamedField(base, _, _)
        | HirLValueKind::TupleIndex(base, _) => lvalue_root_var(base),
        HirLValueKind::Error => None,
    }
}

fn collect_foreach_vars_stmt(
    stmt: &HirStmt,
    core: &CoreProgram,
    active_foreach: &mut BTreeSet<VarId>,
    foreach_items: &mut BTreeSet<VarId>,
    outside_uses: &mut BTreeSet<VarId>,
    assigned_in_foreach: &mut BTreeSet<VarId>,
) {
    match stmt {
        HirStmt::Block(ss, _) => {
            for s in ss {
                collect_foreach_vars_stmt(
                    s,
                    core,
                    active_foreach,
                    foreach_items,
                    outside_uses,
                    assigned_in_foreach,
                );
            }
        }
        HirStmt::Foreach {
            item,
            collection,
            invariants,
            body,
            ..
        } => {
            collect_var_uses_expr(collection, active_foreach, outside_uses);
            foreach_items.insert(*item);
            let inserted = active_foreach.insert(*item);
            for inv in invariants {
                collect_var_uses_expr(&inv.body, active_foreach, outside_uses);
            }
            collect_foreach_vars_stmt(
                body,
                core,
                active_foreach,
                foreach_items,
                outside_uses,
                assigned_in_foreach,
            );
            if inserted {
                active_foreach.remove(item);
            }
        }
        HirStmt::While {
            cond,
            invariants,
            done_with,
            decreasing,
            body,
            ..
        } => {
            collect_var_uses_expr(cond, active_foreach, outside_uses);
            for inv in invariants {
                collect_var_uses_expr(&inv.body, active_foreach, outside_uses);
            }
            if let Some(d) = done_with {
                collect_var_uses_expr(d, active_foreach, outside_uses);
            }
            if let Some(d) = decreasing {
                collect_var_uses_expr(d, active_foreach, outside_uses);
            }
            collect_foreach_vars_stmt(
                body,
                core,
                active_foreach,
                foreach_items,
                outside_uses,
                assigned_in_foreach,
            );
        }
        HirStmt::If {
            cond,
            then_branch,
            else_branch,
            ..
        } => {
            collect_var_uses_expr(cond, active_foreach, outside_uses);
            collect_foreach_vars_stmt(
                then_branch,
                core,
                active_foreach,
                foreach_items,
                outside_uses,
                assigned_in_foreach,
            );
            if let Some(eb) = else_branch {
                collect_foreach_vars_stmt(
                    eb,
                    core,
                    active_foreach,
                    foreach_items,
                    outside_uses,
                    assigned_in_foreach,
                );
            }
        }
        HirStmt::Assign { lhs, rhs, .. } => {
            if let Some(root) = lvalue_root_var(lhs)
                && active_foreach.contains(&root)
            {
                assigned_in_foreach.insert(root);
            }
            collect_var_uses_lv(lhs, active_foreach, outside_uses);
            collect_var_uses_expr(rhs, active_foreach, outside_uses);
        }
        HirStmt::Insert {
            lhs, index, value, ..
        } => {
            if let Some(root) = lvalue_root_var(lhs)
                && active_foreach.contains(&root)
            {
                assigned_in_foreach.insert(root);
            }
            collect_var_uses_lv(lhs, active_foreach, outside_uses);
            collect_var_uses_expr(index, active_foreach, outside_uses);
            collect_var_uses_expr(value, active_foreach, outside_uses);
        }
        HirStmt::Add { lhs, value, .. } => {
            if let Some(root) = lvalue_root_var(lhs)
                && active_foreach.contains(&root)
            {
                assigned_in_foreach.insert(root);
            }
            collect_var_uses_lv(lhs, active_foreach, outside_uses);
            collect_var_uses_expr(value, active_foreach, outside_uses);
        }
        HirStmt::Remove { lhs, key, .. } => {
            if let Some(root) = lvalue_root_var(lhs)
                && active_foreach.contains(&root)
            {
                assigned_in_foreach.insert(root);
            }
            collect_var_uses_lv(lhs, active_foreach, outside_uses);
            collect_var_uses_expr(key, active_foreach, outside_uses);
        }
        HirStmt::Assert { cond, msg, .. } | HirStmt::Assume { cond, msg, .. } => {
            collect_var_uses_expr(cond, active_foreach, outside_uses);
            if let Some(m) = msg {
                collect_var_uses_expr(m, active_foreach, outside_uses);
            }
        }
        HirStmt::Print { msg, .. } => collect_var_uses_expr(msg, active_foreach, outside_uses),
        HirStmt::Return { value: Some(v), .. } => {
            collect_var_uses_expr(v, active_foreach, outside_uses);
        }
        HirStmt::Send {
            target,
            event,
            args,
            ..
        } => {
            collect_var_uses_expr(target, active_foreach, outside_uses);
            collect_var_uses_expr(event, active_foreach, outside_uses);
            for a in args {
                collect_var_uses_expr(a, active_foreach, outside_uses);
            }
        }
        HirStmt::Announce { event, args, .. } | HirStmt::Raise { event, args, .. } => {
            collect_var_uses_expr(event, active_foreach, outside_uses);
            for a in args {
                collect_var_uses_expr(a, active_foreach, outside_uses);
            }
        }
        HirStmt::Ctor { args, .. } | HirStmt::FunCall { args, .. } | HirStmt::Goto { args, .. } => {
            for a in args {
                collect_var_uses_expr(a, active_foreach, outside_uses);
            }
        }
        HirStmt::Receive { cases, .. } => {
            for rc in cases {
                if let Some(f) = core.funs.get(rc.handler.0 as usize) {
                    for s in &f.body {
                        collect_foreach_vars_stmt(
                            s,
                            core,
                            active_foreach,
                            foreach_items,
                            outside_uses,
                            assigned_in_foreach,
                        );
                    }
                }
            }
        }
        _ => {}
    }
}

fn collect_var_uses_lv(
    lv: &HirLValue,
    active_foreach: &BTreeSet<VarId>,
    outside_uses: &mut BTreeSet<VarId>,
) {
    match &lv.kind {
        HirLValueKind::Var(vid) => {
            if !active_foreach.contains(vid) {
                outside_uses.insert(*vid);
            }
        }
        HirLValueKind::Index(base, idx) => {
            collect_var_uses_lv(base, active_foreach, outside_uses);
            collect_var_uses_expr(idx, active_foreach, outside_uses);
        }
        HirLValueKind::NamedField(base, _, _) | HirLValueKind::TupleIndex(base, _) => {
            collect_var_uses_lv(base, active_foreach, outside_uses);
        }
        HirLValueKind::Error => {}
    }
}

fn collect_var_uses_expr(
    e: &HirExpr,
    active_foreach: &BTreeSet<VarId>,
    outside_uses: &mut BTreeSet<VarId>,
) {
    match &e.kind {
        HirExprKind::Var(vid) => {
            if !active_foreach.contains(vid) {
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
        | HirExprKind::Sent(expr)
        | HirExprKind::Received(expr)
        | HirExprKind::StateOf(expr)
        | HirExprKind::Is { expr, .. } => {
            collect_var_uses_expr(expr, active_foreach, outside_uses);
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
            collect_var_uses_expr(lhs, active_foreach, outside_uses);
            collect_var_uses_expr(rhs, active_foreach, outside_uses);
        }
        HirExprKind::Tuple(es)
        | HirExprKind::Format { args: es, .. }
        | HirExprKind::New { args: es, .. }
        | HirExprKind::Call { args: es, .. }
        | HirExprKind::PureCall { args: es, .. } => {
            for a in es {
                collect_var_uses_expr(a, active_foreach, outside_uses);
            }
        }
        HirExprKind::NamedTuple(fs) => {
            for (_, v) in fs {
                collect_var_uses_expr(v, active_foreach, outside_uses);
            }
        }
        HirExprKind::Choose(Some(x)) => collect_var_uses_expr(x, active_foreach, outside_uses),
        HirExprKind::NewSends { body, .. } | HirExprKind::Quant { body, .. } => {
            collect_var_uses_expr(body, active_foreach, outside_uses);
        }
        _ => {}
    }
}
