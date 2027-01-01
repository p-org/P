//! Pass 2: Machine validation, expression & statement type checking, control-flow analysis,
//! capability propagation, and `SemanticIndex` population.

use std::collections::BTreeSet;

use p_diag::{Diagnostic, DiagnosticBag, StrictAbort, codes};
use p_span::Span;
use p_syntax::ast::{
    self, BinOp, CastKind, Expr, ForOver, Ident, LValue, ProgramFile, QuantBinder, Stmt, UnaryOp,
};
use rustc_hash::{FxHashMap, FxHashSet};
use smol_str::SmolStr;

use crate::constants::{check_constants, check_field_values};
use crate::env::{
    AstIndex, alloc_var, check_constant_collision, check_global_param_collision,
    handler_param_type, lookup_action_condition, lookup_fun_body, resolve_event_ref,
    resolve_type_expr,
};
use crate::hir::{
    EVENT_HALT, EVENT_NULL, EventId, FunId, FunRole, HirExpr, HirExprKind, HirFun, HirLValue,
    HirLValueKind, HirRecvCase, HirStateAction, HirStmt, InterfaceId, MachineId, Program, ReadOnly,
    StateId, VarId, VarRole,
};
use crate::index::SymbolRef;
use crate::literals::has_literal;
use crate::methods::{FOUND_HELP, Pop, is_index_of, no_place};
use crate::slips::{TEXT, hint_for_fields, hint_for_name, hint_for_record};
use crate::ty::{PType, allowed_permissions, format_type, is_assignable_from, is_same_type};
use crate::values::plain_text;

/// What errors call a variable of `forall` or `exists`.
pub(crate) const QUANTIFIED: &str = "quantifier variable";

/// Runs Pass 2A: per-machine structural validation (`start` state, handler arity, payload matching,
/// static/foreign handler prohibition).
pub fn validate_machines(prog: &mut Program, diag: &mut DiagnosticBag) -> Result<(), StrictAbort> {
    let machine_count = prog.machines.len();
    for m_idx in 0..machine_count {
        let mid = MachineId(m_idx as u32);
        validate_single_machine(mid, prog, diag)?;
    }
    Ok(())
}

fn validate_single_machine(
    mid: MachineId,
    prog: &mut Program,
    diag: &mut DiagnosticBag,
) -> Result<(), StrictAbort> {
    let m_name = prog.machines[mid.0 as usize].name.clone();
    let m_span = prog.machines[mid.0 as usize].span;
    let is_monitor = prog.machines[mid.0 as usize].is_monitor();
    let implicit_iface = prog.machines[mid.0 as usize].implicit_interface;

    // 1. Find exactly one `start` state.
    let mut start_states: Vec<(StateId, Span)> = Vec::new();
    for st in &prog.machines[mid.0 as usize].states {
        if st.is_start {
            start_states.push((st.id, st.span));
        }
    }
    let start_sid = if start_states.is_empty() {
        diag.report(
            Diagnostic::error(
                m_span,
                format!("machine '{m_name}' does not have a start state"),
            )
            .with_code(codes::E_MISSING_START_STATE)
            .with_help("write `start state` for the state in which it begins"),
        )?;
        None
    } else {
        if start_states.len() > 1 {
            for &(_, sp) in &start_states[1..] {
                diag.report(
                    Diagnostic::error(sp, format!("machine '{m_name}' has multiple start states"))
                        .with_code(codes::E_MULTIPLE_START_STATES)
                        .with_secondary(start_states[0].1, "first start state declared here"),
                )?;
            }
        }
        Some(start_states[0].0)
    };
    prog.machines[mid.0 as usize].start_state = start_sid;

    // 2. Initialize machine & implicit interface payload type from start state's entry handler.
    if let Some(sid) = start_sid {
        let m = &prog.machines[mid.0 as usize];
        let entry_fid = m.states[sid.0 as usize].entry;
        let payload = if !m.params.is_empty() {
            if let Some(&param) = entry_fid.and_then(|f| prog.funs[f.0 as usize].params.first()) {
                diag.report(
                    Diagnostic::error(
                        prog.vars[param.0 as usize].span,
                        format!(
                            "machine '{m_name}' has parameters, so the entry code of its start \
                             state takes none"
                        ),
                    )
                    .with_code(codes::E_INVALID_HANDLER_SIG)
                    .with_help(
                        "add this to the parameters of the machine; all its code can read them",
                    ),
                )?;
            }
            let var = |&v: &VarId| &prog.vars[v.0 as usize];
            let fields = m.params.iter().map(var);
            PType::NamedTuple(fields.map(|v| (v.name.clone(), v.ty.clone())).collect())
        } else if let Some(fid) = entry_fid {
            let params = &prog.funs[fid.0 as usize].params;
            if is_monitor && !params.is_empty() {
                let st_span = prog.machines[mid.0 as usize].states[sid.0 as usize].span;
                diag.report(
                    Diagnostic::error(
                        st_span,
                        format!(
                            "spec/scenario monitor '{m_name}' start state entry handler cannot take parameters"
                        ),
                    )
                    .with_code(codes::E_INVALID_HANDLER_SIG),
                )?;
                PType::Null
            } else if params.len() == 1 {
                prog.vars[params[0].0 as usize].ty.clone()
            } else {
                PType::Null
            }
        } else {
            PType::Null
        };
        prog.machines[mid.0 as usize].payload = payload.clone();
        if let Some(iid) = implicit_iface {
            prog.interfaces[iid.0 as usize].payload = payload;
        }
    }

    // 3. Validate handlers & transitions in every state.
    let state_count = prog.machines[mid.0 as usize].states.len();
    for s_idx in 0..state_count {
        let st_span = prog.machines[mid.0 as usize].states[s_idx].span;
        let entry = prog.machines[mid.0 as usize].states[s_idx].entry;
        let exit = prog.machines[mid.0 as usize].states[s_idx].exit;

        if let Some(fid) = entry {
            check_handler_not_static_or_foreign(fid, st_span, prog, diag)?;
            let param_count = prog.funs[fid.0 as usize].params.len();
            if param_count > 1 {
                diag.report(
                    Diagnostic::error(
                        st_span,
                        format!("entry handler cannot have {param_count} parameters (at most 1)"),
                    )
                    .with_code(codes::E_INVALID_HANDLER_SIG),
                )?;
            }
        }
        if let Some(fid) = exit {
            check_handler_not_static_or_foreign(fid, st_span, prog, diag)?;
            let param_count = prog.funs[fid.0 as usize].params.len();
            if param_count > 0 {
                diag.report(
                    Diagnostic::error(
                        st_span,
                        format!("exit handler cannot take parameters (found {param_count})"),
                    )
                    .with_code(codes::E_INVALID_HANDLER_SIG),
                )?;
            }
        }

        // Snapshot handlers to avoid borrow conflict with `prog`.
        let handlers: Vec<(EventId, HirStateAction)> = prog.machines[mid.0 as usize].states[s_idx]
            .handlers
            .iter()
            .map(|(k, v)| (*k, v.clone()))
            .collect();

        for (ev_id, action) in handlers {
            let ev_payload = prog.events[ev_id.0 as usize].payload.clone();
            match action {
                HirStateAction::Do { handler, span } => {
                    check_handler_not_static_or_foreign(handler, span, prog, diag)?;
                    validate_event_handler_sig(handler, &ev_payload, span, prog, diag)?;
                }
                HirStateAction::Goto {
                    target,
                    transition_fn,
                    span,
                } => {
                    if let Some(tfid) = transition_fn {
                        check_handler_not_static_or_foreign(tfid, span, prog, diag)?;
                        validate_event_handler_sig(tfid, &ev_payload, span, prog, diag)?;
                    }
                    let target_entry =
                        prog.machines[mid.0 as usize].states[target.0 as usize].entry;
                    if let Some(efid) = target_entry {
                        validate_event_handler_sig(efid, &ev_payload, span, prog, diag)?;
                    }
                }
                HirStateAction::Defer(_) | HirStateAction::Ignore(_) => {}
            }
        }
    }

    Ok(())
}

pub(crate) fn action_span(a: &HirStateAction) -> Span {
    match a {
        HirStateAction::Defer(s)
        | HirStateAction::Ignore(s)
        | HirStateAction::Do { span: s, .. }
        | HirStateAction::Goto { span: s, .. } => *s,
    }
}

fn check_handler_not_static_or_foreign(
    fid: FunId,
    span: Span,
    prog: &Program,
    diag: &mut DiagnosticBag,
) -> Result<(), StrictAbort> {
    let f = &prog.funs[fid.0 as usize];
    if f.owner.is_none() || f.is_foreign {
        diag.report(
            Diagnostic::error(
                span,
                format!(
                    "static or foreign function '{}' cannot be used as a state handler",
                    f.name
                ),
            )
            .with_code(codes::E_INVALID_HANDLER_SIG),
        )?;
    }
    Ok(())
}

fn validate_event_handler_sig(
    fid: FunId,
    ev_payload: &PType,
    span: Span,
    prog: &Program,
    diag: &mut DiagnosticBag,
) -> Result<(), StrictAbort> {
    let params = &prog.funs[fid.0 as usize].params;
    if params.is_empty() {
        return Ok(());
    }
    if params.len() > 1 {
        diag.report(
            Diagnostic::error(
                span,
                format!(
                    "event handler cannot have {} parameters (at most 1)",
                    params.len()
                ),
            )
            .with_code(codes::E_INVALID_HANDLER_SIG),
        )?;
        return Ok(());
    }
    let param_ty = &prog.vars[params[0].0 as usize].ty;
    if is_assignable_from(param_ty, ev_payload, prog) {
        return Ok(());
    }
    if let PType::Tuple(elems) = ev_payload
        && elems.len() == 1
        && is_assignable_from(param_ty, &elems[0], prog)
    {
        return Ok(());
    }
    diag.report(
        Diagnostic::error(
            span,
            format!(
                "type mismatch: handler expects '{}', but event payload has type '{}'",
                format_type(param_ty, prog),
                format_type(ev_payload, prog)
            ),
        )
        .with_code(codes::E_TYPE_MISMATCH),
    )?;
    Ok(())
}

/// Runs Pass 2B: type-checks all function and anonymous handler bodies, checks return paths and
/// loop control flow, then propagates capabilities & `creates` sets when bodies are error-free.
pub fn check_function_bodies(
    files: &[ProgramFile],
    ast_index: &AstIndex,
    prog: &mut Program,
    diag: &mut DiagnosticBag,
) -> Result<(), StrictAbort> {
    // The bodies need the types that these give to fields.
    check_constants(files, ast_index, prog, diag)?;
    check_field_values(files, ast_index, prog, diag)?;

    let fun_count = prog.funs.len();
    for f_idx in 0..fun_count {
        let fid = FunId(f_idx as u32);
        let Some(&ast_ref) = ast_index.fun_ast.get(&fid) else {
            continue;
        };
        if let Some(cond) = lookup_action_condition(files, ast_ref) {
            check_action_condition(fid, cond, prog, diag)?;
            continue;
        }
        let Some(body) = lookup_fun_body(files, ast_ref) else {
            continue; // Foreign / abstract function
        };
        check_single_fun_body(fid, body, prog, diag)?;
    }
    Ok(())
}

/// Runs Pass 2C: call-graph capability propagation, capability restrictions, and `creates` inference.
/// Only runs if no earlier errors were collected (matches P 3.0+ gathering->analysis boundary).
pub fn check_capabilities_and_creates(
    prog: &mut Program,
    diag: &mut DiagnosticBag,
) -> Result<(), StrictAbort> {
    let n = prog.funs.len();
    // Build reverse call graph (callee -> callers).
    let mut callers: Vec<Vec<FunId>> = vec![Vec::new(); n];
    for f in &prog.funs {
        for &callee in &f.callees {
            callers[callee.0 as usize].push(f.id);
        }
    }

    // Fixed-point propagation of boolean capabilities and `creates` sets.
    let mut changed = true;
    while changed {
        changed = false;
        for f_idx in 0..n {
            let caps = prog.funs[f_idx].caps.clone();
            let creates_snapshot: Vec<InterfaceId> =
                prog.funs[f_idx].creates.iter().copied().collect();
            for &caller_id in &callers[f_idx] {
                let c = &mut prog.funs[caller_id.0 as usize];
                if caps.can_change_state && !c.caps.can_change_state {
                    c.caps.can_change_state = true;
                    changed = true;
                }
                if caps.can_raise && !c.caps.can_raise {
                    c.caps.can_raise = true;
                    changed = true;
                }
                if caps.can_receive && !c.caps.can_receive {
                    c.caps.can_receive = true;
                    changed = true;
                }
                if caps.can_send && !c.caps.can_send {
                    c.caps.can_send = true;
                    changed = true;
                }
                if caps.can_create && !c.caps.can_create {
                    c.caps.can_create = true;
                    changed = true;
                }
                if caps.is_nondet && !c.caps.is_nondet {
                    c.caps.is_nondet = true;
                    changed = true;
                }
                for &iid in &creates_snapshot {
                    if c.creates.insert(iid) {
                        changed = true;
                    }
                }
            }
        }
    }

    // Enforce capability rules.
    for f_idx in 0..n {
        let f = &prog.funs[f_idx];
        let owner_is_monitor = f
            .owner
            .is_some_and(|mid| prog.machines[mid.0 as usize].is_monitor());
        let has_impure_op =
            f.caps.is_nondet || f.caps.can_create || f.caps.can_send || f.caps.can_receive;

        if owner_is_monitor && has_impure_op {
            diag.report(
                Diagnostic::error(
                    f.span,
                    format!(
                        "function '{}' in spec/scenario monitor performs illegal impure or nondeterministic operation",
                        f.name
                    ),
                )
                .with_code(codes::E_SPEC_PURITY),
            )?;
        }

        if f.owner.is_none() && has_impure_op {
            for &caller_id in &callers[f_idx] {
                let caller = &prog.funs[caller_id.0 as usize];
                if caller
                    .owner
                    .is_some_and(|mid| prog.machines[mid.0 as usize].is_monitor())
                {
                    diag.report(
                        Diagnostic::error(
                            caller.span,
                            format!(
                                "spec/scenario monitor cannot call impure or nondeterministic global function '{}'",
                                f.name
                            ),
                        )
                        .with_code(codes::E_SPEC_PURITY),
                    )?;
                }
            }
        }

        if (f.caps.can_change_state || f.caps.can_raise)
            && matches!(f.role, FunRole::ExitHandler | FunRole::TransitionFunction)
        {
            diag.report(
                Diagnostic::error(
                    f.span,
                    format!(
                        "function '{}' cannot change state or raise events inside an exit handler or transition function",
                        f.name
                    ),
                )
                .with_code(codes::E_FUN_CAPABILITY),
            )?;
        }

        if (f.caps.can_change_state || f.caps.can_raise)
            && !f.ret.is_error()
            && !is_same_type(&f.ret, &PType::Null, prog)
        {
            diag.report(
                Diagnostic::error(
                    f.span,
                    format!(
                        "function '{}' with non-void return type cannot change state or raise events",
                        f.name
                    ),
                )
                .with_code(codes::E_FUN_CAPABILITY),
            )?;
        }
    }

    // Propagate inferred `creates` sets onto owning machines.
    for f_idx in 0..n {
        if let Some(mid) = prog.funs[f_idx].owner {
            let creates: Vec<InterfaceId> = prog.funs[f_idx].creates.iter().copied().collect();
            prog.machines[mid.0 as usize].creates.extend(creates);
        }
    }

    Ok(())
}

/// Checks code that a test contains, with the parameters of the test as `locals`.
pub(crate) fn check_test_code<T>(
    fid: FunId,
    locals: FxHashMap<SmolStr, VarId>,
    prog: &mut Program,
    diag: &mut DiagnosticBag,
    check: impl FnOnce(&mut BodyChecker<'_>) -> Result<T, StrictAbort>,
) -> Result<T, StrictAbort> {
    check(&mut BodyChecker {
        fid,
        owner: None,
        locals,
        loop_depth: 0,
        alias: None,
        verif_mode: false,
        quant_binders: Vec::new(),
        prog,
        diag,
    })
}

/// Turns the condition into the body `return cond;`.
fn check_action_condition(
    fid: FunId,
    cond: &Expr,
    prog: &mut Program,
    diag: &mut DiagnosticBag,
) -> Result<(), StrictAbort> {
    let mut ctx = BodyChecker {
        fid,
        owner: prog.funs[fid.0 as usize].owner,
        locals: FxHashMap::default(),
        loop_depth: 0,
        alias: None,
        verif_mode: false,
        quant_binders: Vec::new(),
        prog,
        diag,
    };
    let value = ctx.check_expr(cond)?;
    if !value.ty.is_error() && !is_same_type(&value.ty, &PType::Bool, prog) {
        diag.report(
            Diagnostic::error(
                value.span,
                format!(
                    "a `when` condition is a 'bool', but this has type '{}'",
                    format_type(&value.ty, prog)
                ),
            )
            .with_code(codes::E_TYPE_MISMATCH),
        )?;
    }
    let span = value.span;
    prog.funs[fid.0 as usize].body = vec![HirStmt::Return {
        value: Some(value),
        span,
    }];
    Ok(())
}

fn check_single_fun_body(
    fid: FunId,
    body: &ast::FunBody,
    prog: &mut Program,
    diag: &mut DiagnosticBag,
) -> Result<(), StrictAbort> {
    let owner = prog.funs[fid.0 as usize].owner;
    let mut locals_map: FxHashMap<SmolStr, VarId> = FxHashMap::default();

    // Seed parameters into local scope.
    let params = prog.funs[fid.0 as usize].params.clone();
    for vid in params {
        let name = prog.vars[vid.0 as usize].name.clone();
        locals_map.insert(name, vid);
    }
    if let Some(rv) = prog.funs[fid.0 as usize].ret_var {
        let name = prog.vars[rv.0 as usize].name.clone();
        locals_map.insert(name, rv);
    }

    // Declare local variables.
    let mut local_ids = Vec::new();
    for vd in &body.vars {
        let ty = leading_var_type(vd, prog, diag)?;
        for name in &vd.names {
            if check_global_param_collision(name, "local variable", prog, diag)? {
                continue;
            }
            if let Some(&prev) = locals_map.get(&name.name) {
                let prev_span = prog.vars[prev.0 as usize].span;
                diag.report(
                    Diagnostic::error(
                        name.span,
                        format!("duplicate local variable '{}'", name.as_str()),
                    )
                    .with_code(codes::E_DUP_DECL)
                    .with_secondary(prev_span, "previous declaration here"),
                )?;
                continue;
            }
            let vid = alloc_var(
                prog,
                name.name.clone(),
                ty.clone(),
                vd.is_ghost,
                VarRole::Local,
                owner,
                name.span,
            );
            locals_map.insert(name.name.clone(), vid);
            local_ids.push(vid);
        }
    }
    prog.funs[fid.0 as usize].locals = local_ids;

    // Check statements.
    let mut ctx = BodyChecker {
        fid,
        owner,
        locals: locals_map,
        loop_depth: 0,
        alias: None,
        verif_mode: false,
        quant_binders: Vec::new(),
        prog,
        diag,
    };

    let mut hir_stmts = Vec::with_capacity(body.stmts.len());
    for stmt in &body.stmts {
        hir_stmts.push(ctx.check_stmt(stmt)?);
    }

    let ret_ty = ctx.prog.funs[fid.0 as usize].ret.clone();
    let fun_span = ctx.prog.funs[fid.0 as usize].span;
    let fun_name = ctx.prog.funs[fid.0 as usize].name.clone();
    let is_foreign = ctx.prog.funs[fid.0 as usize].is_foreign;

    if !is_foreign
        && !ret_ty.is_error()
        && !is_same_type(&ret_ty, &PType::Null, ctx.prog)
        && !surely_returns_slice(&hir_stmts, &ctx.prog.funs)
    {
        ctx.diag.report(
            Diagnostic::error(
                fun_span,
                format!("not all code paths in function '{fun_name}' return a value"),
            )
            .with_code(codes::E_INVALID_RETURN),
        )?;
    }

    ctx.prog.funs[fid.0 as usize].body = hir_stmts;
    Ok(())
}

/// The type of a declaration without a value, which the parser rejects if it has no type either.
fn leading_var_type(
    vd: &ast::VarDecl,
    prog: &mut Program,
    diag: &mut DiagnosticBag,
) -> Result<PType, StrictAbort> {
    match &vd.ty {
        Some(ty) => resolve_type_expr(ty, prog, diag),
        None => Ok(PType::Error),
    }
}

/// Shared expression & statement checker (also reused by `verif.rs` with `verif_mode = true`).
pub struct BodyChecker<'a> {
    pub fid: FunId,
    pub owner: Option<MachineId>,
    pub locals: FxHashMap<SmolStr, VarId>,
    pub loop_depth: u32,
    /// In the invariants of a range loop, the first variable stands for the second.
    pub alias: Option<(VarId, VarId)>,
    pub verif_mode: bool,
    pub quant_binders: Vec<FxHashMap<SmolStr, VarId>>,
    pub prog: &'a mut Program,
    pub diag: &'a mut DiagnosticBag,
}

impl<'a> BodyChecker<'a> {
    pub(crate) fn owner_is_monitor(&self) -> bool {
        self.owner
            .is_some_and(|mid| self.prog.machines[mid.0 as usize].is_monitor())
    }

    pub(crate) fn record_expr_type(&mut self, span: Span, ty: &PType) {
        if !ty.is_error() {
            let tid = self.prog.types.intern(ty.clone());
            self.prog.index.record_type(span, tid);
        }
    }

    fn check_not_read_only(&mut self, vid: VarId, span: Span) -> Result<(), StrictAbort> {
        let var = &self.prog.vars[vid.0 as usize];
        let what = match var.read_only {
            None => return Ok(()),
            Some(ReadOnly::Loop) => "the variable of a 'for' loop",
            Some(ReadOnly::InsideOption) => "a copy of the value in the option",
        };
        let text = format!(
            "'{0}' is {what} and cannot be changed; copy it first, with 'var copy = {0};'",
            var.name
        );
        self.diag
            .report(Diagnostic::error(span, text).with_code(codes::E_INVALID_LVALUE))
    }

    pub(crate) fn check_assignable(
        &mut self,
        expected: &PType,
        actual: &PType,
        span: Span,
    ) -> Result<bool, StrictAbort> {
        if expected.is_error() || actual.is_error() {
            return Ok(true);
        }
        if is_assignable_from(expected, actual, self.prog) {
            return Ok(true);
        }
        let exp_s = format_type(expected, self.prog);
        let act_s = format_type(actual, self.prog);
        let text = format!("type mismatch: expected '{exp_s}', found '{act_s}'");
        let error = Diagnostic::error(span, text).with_code(codes::E_TYPE_MISMATCH);
        let hint = self.hint_for_value(expected, actual);
        self.diag.report(error.with_hint(hint))?;
        Ok(false)
    }

    /// The arguments of a `send`, `raise`, `new` or `goto` for a `payload` of this type.
    pub(crate) fn check_payload(
        &mut self,
        args: &[Expr],
        payload: Option<&PType>,
    ) -> Result<Vec<HirExpr>, StrictAbort> {
        let types = match payload {
            Some(PType::Tuple(ts)) if args.len() > 1 => ts.as_slice(),
            Some(ty) => std::slice::from_ref(ty),
            None => return args.iter().map(|a| self.check_expr(a)).collect(),
        };
        self.check_values(args, types)
    }

    fn check_values(
        &mut self,
        args: &[Expr],
        types: &[PType],
    ) -> Result<Vec<HirExpr>, StrictAbort> {
        // Too many arguments are an error, and one message is enough.
        (args.iter().enumerate())
            .map(|(i, a)| self.check_expr_with(a, types.get(i).or(Some(&PType::Error))))
            .collect()
    }

    /// `None` if `event` is a variable, which can hold any event.
    pub(crate) fn payload_of_event(&self, event: &HirExpr) -> Option<PType> {
        match event.kind {
            HirExprKind::EventRef(id) => Some(self.prog.events[id.0 as usize].payload.clone()),
            _ if event.ty == PType::Event => None,
            _ => Some(PType::Error),
        }
    }

    /// The arguments of `new M(...)`, where M may not exist.
    fn check_new_values(
        &mut self,
        interface: &Ident,
        names: &[Ident],
        args: &[Expr],
    ) -> Result<Vec<HirExpr>, StrictAbort> {
        let Some(id) = self
            .prog
            .interface_by_name
            .get(&self.prog.full_name(interface))
        else {
            return self.check_payload(args, Some(&PType::Error));
        };
        let interface = &self.prog.interfaces[id.0 as usize];
        let machine = interface.implicit_machine;
        if let Some(mid) = machine.filter(|m| !self.prog.machines[m.0 as usize].params.is_empty()) {
            return self.check_argument_values(mid, names, args);
        }
        let payload = interface.payload.clone();
        self.check_payload(args, Some(&payload))
    }

    /// The arguments for the parameters of a machine or spec, for `check_arguments`.
    pub(crate) fn check_argument_values(
        &mut self,
        mid: MachineId,
        names: &[Ident],
        args: &[Expr],
    ) -> Result<Vec<HirExpr>, StrictAbort> {
        let m = &self.prog.machines[mid.0 as usize];
        let params: Vec<(SmolStr, PType)> = (m.params.iter())
            .map(|v| &self.prog.vars[v.0 as usize])
            .map(|v| (v.name.clone(), v.ty.clone()))
            .collect();
        let types: Vec<PType> = (0..args.len())
            .map(|i| {
                let param = match names.get(i) {
                    Some(name) => params.iter().find(|(n, _)| *n == name.name),
                    None => params.get(i),
                };
                param.map_or(PType::Error, |(_, ty)| ty.clone())
            })
            .collect();
        self.check_values(args, &types)
    }

    /// The arguments of the function `name`, which may not exist.
    fn check_call_values(
        &mut self,
        name: &Ident,
        args: &[Expr],
    ) -> Result<Vec<HirExpr>, StrictAbort> {
        let own = self.owner.and_then(|mid| {
            let funs = &self.prog.machines[mid.0 as usize].fun_by_name;
            funs.get(&name.name)
        });
        let params = match self.prog.pure_by_name.get(&self.prog.full_name(name)) {
            Some(pure) => &self.prog.pures[pure.0 as usize].params,
            None => {
                match own.or_else(|| self.prog.global_fun_by_name.get(&self.prog.full_name(name))) {
                    Some(fun) => &self.prog.funs[fun.0 as usize].params,
                    None => &Vec::new(),
                }
            }
        };
        let types: Vec<PType> = (params.iter())
            .map(|v| self.prog.vars[v.0 as usize].ty.clone())
            .collect();
        self.check_values(args, &types)
    }

    pub(crate) fn validate_payload_types(
        &mut self,
        payload_ty: &PType,
        args: &[HirExpr],
        span: Span,
    ) -> Result<(), StrictAbort> {
        if payload_ty.is_error() {
            return Ok(());
        }
        if args.is_empty() {
            if !is_same_type(payload_ty, &PType::Null, self.prog) {
                let exp_s = format_type(payload_ty, self.prog);
                self.diag.report(
                    Diagnostic::error(
                        span,
                        format!("missing payload argument: expected '{exp_s}', found none"),
                    )
                    .with_code(codes::E_ARITY_MISMATCH)
                    .with_hint(hint_for_record(payload_ty)),
                )?;
            }
        } else if args.len() == 1 {
            self.check_assignable(payload_ty, &args[0].ty, args[0].span)?;
        } else if let PType::Tuple(elems) = payload_ty.clone() {
            if elems.len() != args.len() {
                self.diag.report(
                    Diagnostic::error(
                        span,
                        format!(
                            "incorrect argument count: expected {}, found {}",
                            elems.len(),
                            args.len()
                        ),
                    )
                    .with_code(codes::E_ARITY_MISMATCH),
                )?;
                return Ok(());
            }
            for (exp, arg) in elems.iter().zip(args.iter()) {
                self.check_assignable(exp, &arg.ty, arg.span)?;
            }
        } else {
            self.diag.report(
                Diagnostic::error(
                    span,
                    format!("incorrect argument count: expected 1, found {}", args.len()),
                )
                .with_code(codes::E_ARITY_MISMATCH)
                .with_hint(hint_for_record(payload_ty)),
            )?;
        }
        Ok(())
    }

    /// Reports a change to a parameter of a machine.
    fn check_not_a_parameter(&mut self, var: VarId, ident: &Ident) -> Result<(), StrictAbort> {
        let owner = self.prog.vars[var.0 as usize].owner_machine;
        let Some(m) = owner.map(|m| &self.prog.machines[m.0 as usize]) else {
            return Ok(());
        };
        if !m.params.contains(&var) {
            return Ok(());
        }
        let message = format!(
            "'{}' is a parameter of {} '{}', and a parameter never changes",
            ident.as_str(),
            m.kind_word(),
            m.name
        );
        self.diag.report(
            Diagnostic::error(ident.span, message)
                .with_code(codes::E_INVALID_LVALUE)
                .with_help("use a `var` for a value that changes"),
        )
    }

    /// Checks the arguments of `new`. For a machine with parameters, they become one named tuple in
    /// the order of the parameters.
    fn check_new_args(
        &mut self,
        iid: InterfaceId,
        names: &[Ident],
        args: Vec<HirExpr>,
        span: Span,
    ) -> Result<Vec<HirExpr>, StrictAbort> {
        let interface = &self.prog.interfaces[iid.0 as usize];
        if let Some(mid) = interface.implicit_machine
            && !self.prog.machines[mid.0 as usize].params.is_empty()
        {
            return Ok(vec![self.check_arguments(mid, names, args, span)?]);
        }
        let callee = interface.name.clone();
        let payload = interface.payload.clone();
        if let Some(first) = names.first() {
            let message = format!("'{callee}' has no parameters, so its argument has no name");
            self.diag.report(
                Diagnostic::error(first.span, message)
                    .with_code(codes::E_ARITY_MISMATCH)
                    .with_help(format!(
                        "declare the parameters after the name: `machine {callee}({}: ...)`",
                        first.as_str()
                    )),
            )?;
        } else {
            self.validate_payload_types(&payload, &args, span)?;
        }
        Ok(args)
    }

    /// Checks one argument for each parameter of a machine or spec. They become one named tuple in
    /// the order of the parameters.
    pub(crate) fn check_arguments(
        &mut self,
        mid: MachineId,
        names: &[Ident],
        args: Vec<HirExpr>,
        span: Span,
    ) -> Result<HirExpr, StrictAbort> {
        let m = &self.prog.machines[mid.0 as usize];
        let (callee, kind) = (m.name.clone(), m.kind_word());
        let (params, payload) = (m.params.clone(), m.payload.clone());
        let param = |i: usize| &self.prog.vars[params[i].0 as usize];
        let signature = || {
            let one = |i| {
                format!(
                    "{}: {}",
                    param(i).name,
                    format_type(&param(i).ty, self.prog)
                )
            };
            let all: Vec<String> = (0..params.len()).map(one).collect();
            format!("{kind} {callee}({})", all.join(", "))
        };

        // In a test, no argument has an effect (E0412).
        let in_test = self.prog.funs[self.fid.0 as usize].role == FunRole::TestArguments;
        // The place of each argument among the parameters.
        let mut places = Vec::with_capacity(args.len());
        let mut errors = Vec::new();
        for (i, name) in names.iter().enumerate() {
            let place = (0..params.len()).find(|&p| param(p).name == name.name);
            let Some(place) = place else {
                let message = format!("{kind} '{callee}' has no parameter '{}'", name.as_str());
                let candidates = (0..params.len()).map(|p| param(p).name.as_str());
                errors.push(crate::with_did_you_mean(
                    Diagnostic::error(name.span, message)
                        .with_code(codes::E_UNDEF_VAR)
                        .with_help(signature()),
                    name.as_str(),
                    candidates,
                ));
                continue;
            };
            if places.contains(&place) {
                let message = format!("'{}' is given twice", name.as_str());
                errors.push(Diagnostic::error(name.span, message).with_code(codes::E_DUP_DECL));
            }
            if !in_test
                && places.last().is_some_and(|&last| last > place)
                && args
                    .iter()
                    .any(|arg| !crate::desugar::can_repeat(arg, false, self.prog))
            {
                let message = "these arguments are not in the order of the parameters, and one of \
                               them calls a function, creates a machine or makes a choice";
                errors.push(
                    Diagnostic::error(args[i].span, message)
                        .with_code(codes::E_ARGUMENT_ORDER)
                        .with_help(signature()),
                );
                break;
            }
            places.push(place);
        }
        if errors.is_empty() {
            if names.is_empty() {
                places = (0..args.len()).collect();
            }
            let missing: Vec<String> = (0..params.len())
                .filter(|p| !places.contains(p))
                .map(|p| format!("'{}'", param(p).name))
                .collect();
            if !missing.is_empty() || args.len() > params.len() {
                let message = if missing.is_empty() {
                    format!(
                        "incorrect argument count: expected {}, found {}",
                        params.len(),
                        args.len()
                    )
                } else {
                    format!("no value for {} of {kind} '{callee}'", missing.join(", "))
                };
                errors.push(
                    Diagnostic::error(span, message)
                        .with_code(codes::E_ARITY_MISMATCH)
                        .with_help(signature()),
                );
            }
        }
        for (name, &place) in names.iter().zip(&places) {
            let symbol = SymbolRef::Var(params[place]);
            self.prog.index.record_ref(symbol, name.span);
        }
        if !errors.is_empty() {
            for error in errors {
                self.diag.report(error)?;
            }
            return Ok(err_expr(span));
        }

        let mut fields: Vec<(usize, HirExpr)> = places.into_iter().zip(args).collect();
        fields.sort_by_key(|(place, _)| *place);
        for (place, arg) in &fields {
            let ty = self.prog.vars[params[*place].0 as usize].ty.clone();
            self.check_assignable(&ty, &arg.ty, arg.span)?;
        }
        let name = |place: usize| self.prog.vars[params[place].0 as usize].name.clone();
        let fields = fields.into_iter().map(|(p, arg)| (name(p), arg)).collect();
        Ok(HirExpr {
            kind: HirExprKind::NamedTuple(fields),
            ty: payload,
            span,
        })
    }

    /// Checks a constant event that the machine's own code sends or announces against its `sends`
    /// list. `effects.rs` does the same for events sent by helpers.
    pub(crate) fn check_sends_list(&mut self, eid: EventId, span: Span) -> Result<(), StrictAbort> {
        let Some(mid) = self.owner else {
            return Ok(());
        };
        let m = &self.prog.machines[mid.0 as usize];
        if eid == EVENT_HALT || !m.has_explicit_sends || m.sends.contains(&eid) {
            return Ok(());
        }
        self.diag.report(undeclared_send(self.prog, mid, eid, span))
    }

    fn lookup_var(&mut self, ident: &Ident) -> Option<VarId> {
        let vid = self.find_var(ident)?;
        self.prog.index.record_ref(SymbolRef::Var(vid), ident.span);
        Some(vid)
    }

    pub(crate) fn find_var(&self, ident: &Ident) -> Option<VarId> {
        let name = &ident.name;
        let field = || {
            let mid = self.owner?;
            self.prog.machines[mid.0 as usize].var_by_name.get(name)
        };
        let global = self.prog.full_name(ident);
        (self.quant_binders.iter().rev())
            .find_map(|frame| frame.get(name))
            .or_else(|| self.locals.get(name))
            .or_else(field)
            .or_else(|| self.prog.global_param_by_name.get(&global))
            .copied()
    }

    /// What else has this name: an event, an enum value or a global param.
    pub(crate) fn taken_by_constant(&self, ident: &Ident) -> Option<(&'static str, Span)> {
        let prog = &*self.prog;
        let name = &prog.full_name(ident);
        if let Some(vid) = prog.global_param_by_name.get(name) {
            return Some(("a global param", prog.vars[vid.0 as usize].span));
        }
        if let Some(eid) = prog.event_by_name.get(name) {
            return Some(("an event", prog.events[eid.0 as usize].span));
        }
        if let Some(span) = prog.span_of_const(ident) {
            return Some(("a constant", span));
        }
        let (eid, elem) = prog.enum_elem_by_name.get(name)?;
        let elem = &prog.enums[eid.0 as usize].elements[elem.0 as usize];
        Some(("an enum value", elem.span))
    }

    pub(crate) fn report_taken(
        &mut self,
        name: &Ident,
        what: &str,
        span: Span,
    ) -> Result<(), StrictAbort> {
        let mut d = Diagnostic::error(
            name.span,
            format!("'{}' is already {what}; choose another name", name.as_str()),
        )
        .with_code(codes::E_DUP_DECL);
        if !span.is_dummy() {
            d = d.with_secondary(span, "declared here");
        }
        self.diag.report(d)
    }

    /// Reports a new variable that would hide another name.
    pub(crate) fn report_if_taken(&mut self, name: &Ident) -> Result<(), StrictAbort> {
        let field = |mid: MachineId| {
            let vid = self.prog.machines[mid.0 as usize]
                .var_by_name
                .get(&name.name);
            vid.copied()
        };
        let bound = self
            .quant_binders
            .iter()
            .rev()
            .find_map(|b| b.get(&name.name));
        let var = (bound.or_else(|| self.locals.get(&name.name)).copied())
            .or_else(|| self.owner.and_then(field));
        let is_param = |vid: VarId| {
            let machine = self.owner.map(|mid| &self.prog.machines[mid.0 as usize]);
            machine.is_some_and(|m| m.params.contains(&vid))
        };
        let taken = match var.map(|v| &self.prog.vars[v.0 as usize]) {
            Some(v) => {
                let what = match v.role {
                    VarRole::Field if !is_param(v.id) => "a field",
                    VarRole::Field | VarRole::Param | VarRole::TestParam => "a parameter",
                    _ => "a variable",
                };
                Some((what, v.span))
            }
            None => self.taken_by_constant(name),
        };
        match taken {
            Some((what, span)) => self.report_taken(name, what, span),
            None => Ok(()),
        }
    }

    /// Declares a variable that is visible from here on. It must not hide another name.
    pub(crate) fn declare_local(
        &mut self,
        name: &Ident,
        ty: PType,
        is_ghost: bool,
    ) -> Result<VarId, StrictAbort> {
        self.report_if_taken(name)?;
        let vid = alloc_var(
            self.prog,
            name.name.clone(),
            ty,
            is_ghost,
            VarRole::Local,
            self.owner,
            name.span,
        );
        self.locals.insert(name.name.clone(), vid);
        self.prog.funs[self.fid.0 as usize].locals.push(vid);
        Ok(vid)
    }

    /// Lowers a declaration to an assignment, so that it gives a new value each time it runs.
    #[inline(never)]
    fn check_var_decl(&mut self, decl: &ast::VarDecl) -> Result<HirStmt, StrictAbort> {
        let declared = match &decl.ty {
            Some(ty) => Some(resolve_type_expr(ty, self.prog, self.diag)?),
            None => None,
        };
        if let Some(pop) = decl.init.as_ref().and_then(Pop::of) {
            return self.pop_declare(decl, declared, pop);
        }
        let init = match &decl.init {
            Some(e) => Some(self.check_expr_with(e, declared.as_ref())?),
            None => None,
        };
        let ty = match (declared, &init) {
            (Some(ty), Some(value)) => {
                self.check_assignable(&ty, &value.ty, value.span)?;
                ty
            }
            (Some(ty), None) => ty,
            (None, Some(value)) if value.ty == PType::Null => {
                let name = decl.names[0].as_str();
                self.diag.report(
                    Diagnostic::error(
                        value.span,
                        format!("this gives '{name}' no type; write 'var {name}: <type> = ...;'"),
                    )
                    .with_code(codes::E_TYPE_MISMATCH),
                )?;
                PType::Error
            }
            (None, value) => value.as_ref().map_or(PType::Error, |v| v.ty.clone()),
        };
        let mut out = Vec::with_capacity(decl.names.len());
        for name in &decl.names {
            let vid = self.declare_local(name, ty.clone(), decl.is_ghost)?;
            let rhs = init.clone().unwrap_or_else(|| HirExpr {
                kind: HirExprKind::Default(ty.clone()),
                ty: ty.clone(),
                span: name.span,
            });
            out.push(assign_var(vid, ty.clone(), rhs, name.span, decl.span));
        }
        Ok(match out.len() {
            1 => out.remove(0),
            _ => HirStmt::Block(out, decl.span),
        })
    }

    pub(crate) fn lookup_fun(&mut self, ident: &Ident) -> Option<FunId> {
        if let Some(mid) = self.owner
            && let Some(&fid) = self.prog.machines[mid.0 as usize]
                .fun_by_name
                .get(&ident.name)
        {
            self.prog.index.record_ref(SymbolRef::Fun(fid), ident.span);
            return Some(fid);
        }
        if let Some(&fid) = self
            .prog
            .global_fun_by_name
            .get(&self.prog.full_name(ident))
        {
            self.prog.index.record_ref(SymbolRef::Fun(fid), ident.span);
            return Some(fid);
        }
        None
    }

    /// `f(x, y)`, if `name` is a function here.
    fn example_call(&self, name: &Ident) -> Option<String> {
        let prog = &self.prog;
        let of_machine =
            (self.owner).and_then(|mid| prog.machines[mid.0 as usize].fun_by_name.get(&name.name));
        let params = match prog.pure_by_name.get(&prog.full_name(name)) {
            Some(pure) => &prog.pures[pure.0 as usize].params,
            None => {
                let fun =
                    of_machine.or_else(|| prog.global_fun_by_name.get(&prog.full_name(name)))?;
                &prog.funs[fun.0 as usize].params
            }
        };
        let names: Vec<&str> = (params.iter())
            .map(|p| prog.vars[p.0 as usize].name.as_str())
            .collect();
        Some(format!("{}({})", name.as_str(), names.join(", ")))
    }

    fn undefined_function<'n>(
        &self,
        name: &Ident,
        candidates: impl IntoIterator<Item = &'n str>,
    ) -> Diagnostic {
        let error = Diagnostic::error(name.span, format!("undefined function '{}'", name.as_str()))
            .with_code(codes::E_UNDEF_FUN);
        if self.prog.span_of_const(name).is_some() {
            return error.with_help("this is a constant; write it without parentheses");
        }
        if let Some(hint) = self.hint_for_call(name) {
            return error.with_help(hint);
        }
        crate::with_did_you_mean(error, name.as_str(), candidates)
    }

    fn record_callee(&mut self, callee: FunId) {
        if !self.verif_mode {
            let f = &mut self.prog.funs[self.fid.0 as usize];
            if !f.callees.contains(&callee) {
                f.callees.push(callee);
            }
        }
    }

    pub fn check_stmt(&mut self, stmt: &Stmt) -> Result<HirStmt, StrictAbort> {
        match stmt {
            Stmt::Block(stmts, sp) => {
                let declares = stmts.iter().any(|s| matches!(s, Stmt::Var(_)));
                let outer = declares.then(|| self.locals.clone());
                let mut out = Vec::with_capacity(stmts.len());
                for s in stmts {
                    out.push(self.check_stmt(s)?);
                }
                if let Some(outer) = outer {
                    self.locals = outer;
                }
                Ok(HirStmt::Block(out, *sp))
            }
            Stmt::Var(decl) => self.check_var_decl(decl),
            Stmt::Define(d) => self.check_define(d),
            Stmt::Assert { cond, msg, span } => {
                let prev_vm = self.verif_mode;
                if self.expr_uses_verif_syntax(cond) {
                    self.verif_mode = true;
                }
                let c = self.check_expr(cond)?;
                self.verif_mode = prev_vm;
                self.check_assignable(&PType::Bool, &c.ty, c.span)?;
                let m = match msg {
                    Some(me) => {
                        let hm = self.check_expr(me)?;
                        self.check_assignable(&PType::String, &hm.ty, hm.span)?;
                        Some(hm)
                    }
                    None => None,
                };
                Ok(HirStmt::Assert {
                    cond: c,
                    msg: m,
                    span: *span,
                })
            }
            Stmt::Assume { cond, msg, span } => {
                let prev_vm = self.verif_mode;
                if self.expr_uses_verif_syntax(cond) {
                    self.verif_mode = true;
                }
                let c = self.check_expr(cond)?;
                self.verif_mode = prev_vm;
                self.check_assignable(&PType::Bool, &c.ty, c.span)?;
                let m = match msg {
                    Some(me) => {
                        let hm = self.check_expr(me)?;
                        self.check_assignable(&PType::String, &hm.ty, hm.span)?;
                        Some(hm)
                    }
                    None => None,
                };
                Ok(HirStmt::Assume {
                    cond: c,
                    msg: m,
                    span: *span,
                })
            }
            Stmt::Print { msg, span } => {
                let hm = self.check_expr(msg)?;
                self.check_assignable(&PType::String, &hm.ty, hm.span)?;
                Ok(HirStmt::Print {
                    msg: hm,
                    span: *span,
                })
            }
            Stmt::Return { value, span } => {
                let ret_ty = self.prog.funs[self.fid.0 as usize].ret.clone();
                let hv = match value {
                    Some(e) => {
                        let he = self.check_expr_with(e, Some(&ret_ty))?;
                        if is_same_type(&ret_ty, &PType::Null, self.prog) && !ret_ty.is_error() {
                            self.diag.report(
                                Diagnostic::error(*span, "void function cannot return a value")
                                    .with_code(codes::E_INVALID_RETURN)
                                    .with_help(
                                        "a function with a result has its type: `fun f(): int`",
                                    ),
                            )?;
                        } else {
                            self.check_assignable(&ret_ty, &he.ty, he.span)?;
                        }
                        Some(he)
                    }
                    None => {
                        if !ret_ty.is_error() && !is_same_type(&ret_ty, &PType::Null, self.prog) {
                            self.diag.report(
                                Diagnostic::error(
                                    *span,
                                    format!(
                                        "missing return value (expected '{}')",
                                        format_type(&ret_ty, self.prog)
                                    ),
                                )
                                .with_code(codes::E_INVALID_RETURN),
                            )?;
                        }
                        None
                    }
                };
                Ok(HirStmt::Return {
                    value: hv,
                    span: *span,
                })
            }
            Stmt::Break(sp) => {
                if self.loop_depth == 0 {
                    self.diag.report(
                        Diagnostic::error(*sp, "'break' statement outside of loop")
                            .with_code(codes::E_INVALID_LOOP_CTRL),
                    )?;
                }
                Ok(HirStmt::Break(*sp))
            }
            Stmt::Continue(sp) => {
                if self.loop_depth == 0 {
                    self.diag.report(
                        Diagnostic::error(*sp, "'continue' statement outside of loop")
                            .with_code(codes::E_INVALID_LOOP_CTRL),
                    )?;
                }
                Ok(HirStmt::Continue(*sp))
            }
            Stmt::Assign { lhs, rhs, span } => {
                let hl = self.check_lvalue(lhs)?;
                if let Some(pop) = Pop::of(rhs) {
                    return self.pop_assign(hl, pop, *span);
                }
                let hr = self.check_expr_with(rhs, Some(&hl.ty))?;
                self.check_assignable(&hl.ty, &hr.ty, *span)?;
                Ok(HirStmt::Assign {
                    lhs: hl,
                    rhs: hr,
                    span: *span,
                })
            }
            Stmt::MethodCall {
                base,
                method,
                args,
                span,
            } => self.method_stmt(base, method, args, *span),
            Stmt::OpAssign { op, lhs, rhs, span } => {
                let hl = self.check_lvalue(lhs)?;
                let hr = self.check_expr(rhs)?;
                self.op_assign(*op, hl, hr, *span)
            }
            Stmt::Insert {
                lhs,
                index,
                value,
                span,
            } => {
                let hl = self.check_lvalue(lhs)?;
                let (key_ty, elem_ty) = key_and_element(&hl.ty);
                let hi = self.check_expr_with(index, key_ty)?;
                let hv = self.check_expr_with(value, elem_ty)?;
                match hl.ty.clone() {
                    PType::Seq(elem) => {
                        self.check_assignable(&PType::Int, &hi.ty, hi.span)?;
                        self.check_assignable(&elem, &hv.ty, hv.span)?;
                    }
                    PType::Map(k, v) => {
                        self.check_assignable(&k, &hi.ty, hi.span)?;
                        self.check_assignable(&v, &hv.ty, hv.span)?;
                    }
                    PType::Error => {}
                    other => {
                        self.diag.report(
                            Diagnostic::error(
                                *span,
                                format!(
                                    "insert '+=(index, value)' requires seq or map, found '{}'",
                                    format_type(&other, self.prog)
                                ),
                            )
                            .with_code(codes::E_INVALID_COLLECTION_OP),
                        )?;
                    }
                }
                Ok(HirStmt::Insert {
                    lhs: hl,
                    index: hi,
                    value: hv,
                    span: *span,
                })
            }
            Stmt::Add { lhs, value, span } => {
                let hl = self.check_lvalue(lhs)?;
                let hv = self.check_expr_with(value, key_and_element(&hl.ty).1)?;
                match hl.ty.clone() {
                    PType::Int | PType::Float | PType::String => {
                        return self.op_assign(BinOp::Add, hl, hv, *span);
                    }
                    PType::Set(elem) => {
                        self.check_assignable(&elem, &hv.ty, hv.span)?;
                    }
                    PType::Error => {}
                    other => {
                        self.diag.report(
                            Diagnostic::error(
                                *span,
                                format!(
                                    "add '+=(value)' requires set, found '{}'",
                                    format_type(&other, self.prog)
                                ),
                            )
                            .with_code(codes::E_INVALID_COLLECTION_OP),
                        )?;
                    }
                }
                Ok(HirStmt::Add {
                    lhs: hl,
                    value: hv,
                    span: *span,
                })
            }
            Stmt::Remove { lhs, key, span } => {
                let hl = self.check_lvalue(lhs)?;
                let hk = self.check_expr_with(key, key_and_element(&hl.ty).0)?;
                match hl.ty.clone() {
                    PType::Int | PType::Float => {
                        return self.op_assign(BinOp::Sub, hl, hk, *span);
                    }
                    PType::Seq(_) => {
                        self.check_assignable(&PType::Int, &hk.ty, hk.span)?;
                    }
                    PType::Set(elem) => {
                        self.check_assignable(&elem, &hk.ty, hk.span)?;
                    }
                    PType::Map(k, _) => {
                        self.check_assignable(&k, &hk.ty, hk.span)?;
                    }
                    PType::Error => {}
                    other => {
                        self.diag.report(
                            Diagnostic::error(
                                *span,
                                format!(
                                    "remove '-=' requires seq, set, or map, found '{}'",
                                    format_type(&other, self.prog)
                                ),
                            )
                            .with_code(codes::E_INVALID_COLLECTION_OP),
                        )?;
                    }
                }
                Ok(HirStmt::Remove {
                    lhs: hl,
                    key: hk,
                    span: *span,
                })
            }
            Stmt::While {
                cond,
                invariants,
                done_with,
                decreasing,
                body,
                span,
            } => {
                let hc = self.check_expr(cond)?;
                self.check_assignable(&PType::Bool, &hc.ty, hc.span)?;
                let hinvs = self.check_loop_invariants(invariants)?;
                let prev_vm = self.verif_mode;
                self.verif_mode = true;
                let hdone = match done_with {
                    Some(e) => {
                        let he = self.check_expr(e)?;
                        self.check_assignable(&PType::Bool, &he.ty, he.span)?;
                        Some(he)
                    }
                    None => None,
                };
                let hdec = match decreasing {
                    Some(e) => {
                        let he = self.check_expr(e)?;
                        self.check_assignable(&PType::Int, &he.ty, he.span)?;
                        Some(he)
                    }
                    None => None,
                };
                self.verif_mode = prev_vm;

                self.loop_depth += 1;
                let hb = self.check_stmt(body)?;
                self.loop_depth -= 1;
                Ok(HirStmt::While {
                    cond: hc,
                    invariants: hinvs,
                    done_with: hdone,
                    decreasing: hdec,
                    body: Box::new(hb),
                    span: *span,
                })
            }
            Stmt::Foreach {
                item,
                collection,
                invariants,
                body,
                span,
            } => {
                let item_vid = match self.lookup_var(item) {
                    Some(vid) => {
                        self.check_not_read_only(vid, item.span)?;
                        if self.prog.vars[vid.0 as usize].role == VarRole::GlobalParam {
                            self.diag.report(
                                Diagnostic::error(
                                    item.span,
                                    format!(
                                        "foreach iterator '{}' cannot be a global param",
                                        item.as_str()
                                    ),
                                )
                                .with_code(codes::E_FOREACH_ITERATOR),
                            )?;
                        }
                        self.check_not_a_parameter(vid, item)?;
                        Some(vid)
                    }
                    None => {
                        let var_cands = self
                            .locals
                            .keys()
                            .chain(self.prog.global_param_by_name.keys())
                            .chain(self.owner.into_iter().flat_map(|mid| {
                                self.prog.machines[mid.0 as usize].var_by_name.keys()
                            }))
                            .map(SmolStr::as_str);
                        self.diag.report(crate::with_did_you_mean(
                            Diagnostic::error(
                                item.span,
                                format!("undefined variable '{}'", item.as_str()),
                            )
                            .with_code(codes::E_UNDEF_VAR),
                            item.as_str(),
                            var_cands,
                        ))?;
                        None
                    }
                };
                let hcoll = self.check_expr(collection)?;
                let elem_ty = match &hcoll.ty {
                    PType::Seq(t) | PType::Set(t) => Some((**t).clone()),
                    PType::Map(k, _) => Some((**k).clone()),
                    PType::Error => None,
                    other => {
                        self.diag.report(
                            Diagnostic::error(
                                hcoll.span,
                                format!(
                                    "foreach requires a seq, set, or map, found '{}'",
                                    format_type(other, self.prog)
                                ),
                            )
                            .with_code(codes::E_FOREACH_ITERATOR),
                        )?;
                        None
                    }
                };
                if let (Some(vid), Some(ety)) = (item_vid, elem_ty) {
                    let item_ty = self.prog.vars[vid.0 as usize].ty.clone();
                    self.check_assignable(&item_ty, &ety, item.span)?;
                }

                // Record foreach with loop invariants for Wave 2B `p-lint` (W0101).
                if !invariants.is_empty() {
                    self.prog.verif.verifiable_foreach_spans.push(*span);
                }

                let hinvs = self.check_loop_invariants(invariants)?;

                // Always visit the foreach body so body-internal errors surface in collecting mode!
                self.loop_depth += 1;
                let hb = self.check_stmt(body)?;
                self.loop_depth -= 1;

                match item_vid {
                    Some(vid) => Ok(HirStmt::Foreach {
                        item: vid,
                        collection: hcoll,
                        is_send_all: false,
                        invariants: hinvs,
                        body: Box::new(hb),
                        span: *span,
                    }),
                    None => Ok(HirStmt::Error(*span)),
                }
            }
            Stmt::For {
                vars,
                over,
                invariants,
                body,
                span,
            } => self.check_for(vars, over, invariants, body, *span),
            Stmt::If {
                cond,
                then_branch,
                else_branch,
                span,
            } => {
                let hc = self.check_expr(cond)?;
                self.check_assignable(&PType::Bool, &hc.ty, hc.span)?;
                let ht = self.check_stmt(then_branch)?;
                let he = match else_branch {
                    Some(eb) => Some(Box::new(self.check_stmt(eb)?)),
                    None => None,
                };
                Ok(HirStmt::If {
                    cond: hc,
                    then_branch: Box::new(ht),
                    else_branch: he,
                    span: *span,
                })
            }
            Stmt::IfVar {
                name,
                value,
                then_branch,
                else_branch,
                span,
            } => self.check_if_var(name, value, then_branch, else_branch.as_deref(), *span),
            Stmt::Switch {
                value,
                cases,
                default,
                span,
            } => self.check_switch(value, cases, default.as_deref(), *span),
            Stmt::Ctor {
                interface,
                names,
                args,
                span,
            } => {
                // Always visit args BEFORE looking up interface!
                let hargs = self.check_new_values(interface, names, args)?;
                if self.owner_is_monitor() {
                    self.diag.report(
                        Diagnostic::error(
                            *span,
                            "cannot create machines with 'new' inside a spec/scenario monitor",
                        )
                        .with_code(codes::E_SPEC_PURITY),
                    )?;
                }
                let Some(&iid) = self
                    .prog
                    .interface_by_name
                    .get(&self.prog.full_name(interface))
                else {
                    self.diag.report(crate::with_did_you_mean(
                        Diagnostic::error(
                            interface.span,
                            format!("undefined interface or machine '{}'", interface.as_str()),
                        )
                        .with_code(codes::E_UNDEF_INTERFACE),
                        interface.as_str(),
                        self.prog.interface_by_name.keys().map(SmolStr::as_str),
                    ))?;
                    return Ok(HirStmt::Error(*span));
                };
                self.prog
                    .index
                    .record_ref(SymbolRef::Interface(iid), interface.span);
                let hargs = self.check_new_args(iid, names, hargs, *span)?;
                self.prog.funs[self.fid.0 as usize].caps.can_create = true;
                self.prog.funs[self.fid.0 as usize].creates.insert(iid);
                Ok(HirStmt::Ctor {
                    interface: iid,
                    args: hargs,
                    span: *span,
                })
            }
            Stmt::FunCall { name, args, span } => {
                let gives_value = self.built_in_function(name, args, *span)?.is_some()
                    || self
                        .prog
                        .pure_by_name
                        .contains_key(&self.prog.full_name(name));
                if gives_value {
                    let text = format!("nothing uses the value that '{}' gives", name.as_str());
                    let error = Diagnostic::error(name.span, text);
                    self.diag.report(error.with_code(codes::E_TYPE_MISMATCH))?;
                    return Ok(HirStmt::Error(*span));
                }
                // Always visit args BEFORE looking up function!
                let hargs = self.check_call_values(name, args)?;
                let Some(callee) = self.lookup_fun(name) else {
                    let fun_cands =
                        self.prog
                            .global_fun_by_name
                            .keys()
                            .chain(self.prog.pure_by_name.keys())
                            .chain(self.owner.into_iter().flat_map(|mid| {
                                self.prog.machines[mid.0 as usize].fun_by_name.keys()
                            }))
                            .map(SmolStr::as_str);
                    self.diag.report(self.undefined_function(name, fun_cands))?;
                    return Ok(HirStmt::Error(*span));
                };
                self.record_callee(callee);
                self.check_call_args(callee, &hargs, *span)?;
                Ok(HirStmt::FunCall {
                    fun: callee,
                    args: hargs,
                    span: *span,
                })
            }
            Stmt::Raise { event, args, span } => {
                let ret_ty = self.prog.funs[self.fid.0 as usize].ret.clone();
                if !ret_ty.is_error() && !is_same_type(&ret_ty, &PType::Null, self.prog) {
                    self.diag.report(
                        Diagnostic::error(
                            *span,
                            "'raise' statement is not allowed inside a function with a non-void return type",
                        )
                        .with_code(codes::E_FUN_CAPABILITY),
                    )?;
                }
                let hev = self.check_expr(event)?;
                if !hev.ty.is_error() {
                    if is_null_event_expr(&hev) {
                        self.diag.report(
                            Diagnostic::error(hev.span, "cannot raise 'null' event")
                                .with_code(codes::E_TYPE_MISMATCH),
                        )?;
                    } else {
                        self.check_assignable(&PType::Event, &hev.ty, hev.span)?;
                    }
                }
                let payload = self.payload_of_event(&hev);
                let hargs = self.check_payload(args, payload.as_ref())?;
                if let HirExprKind::EventRef(eid) = hev.kind {
                    let payload = self.prog.events[eid.0 as usize].payload.clone();
                    self.validate_payload_types(&payload, &hargs, *span)?;
                }
                self.prog.funs[self.fid.0 as usize].caps.can_raise = true;
                Ok(HirStmt::Raise {
                    event: hev,
                    args: hargs,
                    span: *span,
                })
            }
            Stmt::Send {
                is_ghost,
                all,
                target,
                event,
                args,
                span,
            } => self.check_send(*is_ghost, all.is_some(), target, event, args, *span),
            Stmt::Announce {
                is_ghost,
                event,
                args,
                span,
            } => {
                if self.owner_is_monitor() {
                    self.diag.report(
                        Diagnostic::error(
                            *span,
                            "'announce' is not allowed inside a spec/scenario monitor",
                        )
                        .with_code(codes::E_SPEC_PURITY),
                    )?;
                    let _ = self.check_expr(event)?;
                    self.check_payload(args, Some(&PType::Error))?;
                    return Ok(HirStmt::Error(*span));
                }
                let hev = self.check_expr(event)?;
                if !hev.ty.is_error() {
                    if is_null_event_expr(&hev)
                        || matches!(hev.kind, HirExprKind::EventRef(EVENT_HALT))
                    {
                        self.diag.report(
                            Diagnostic::error(hev.span, "cannot announce 'null' or 'halt' event")
                                .with_code(codes::E_TYPE_MISMATCH),
                        )?;
                    } else {
                        self.check_assignable(&PType::Event, &hev.ty, hev.span)?;
                    }
                }
                let payload = self.payload_of_event(&hev);
                let hargs = self.check_payload(args, payload.as_ref())?;
                if let HirExprKind::EventRef(eid) = hev.kind {
                    let payload = self.prog.events[eid.0 as usize].payload.clone();
                    self.validate_payload_types(&payload, &hargs, *span)?;
                    self.check_sends_list(eid, *span)?;
                }
                self.prog.funs[self.fid.0 as usize].caps.can_send = true;
                Ok(HirStmt::Announce {
                    is_ghost: *is_ghost,
                    event: hev,
                    args: hargs,
                    span: *span,
                })
            }
            Stmt::Goto { target, args, span } => {
                let ret_ty = self.prog.funs[self.fid.0 as usize].ret.clone();
                if !ret_ty.is_error() && !is_same_type(&ret_ty, &PType::Null, self.prog) {
                    self.diag.report(
                        Diagnostic::error(
                            *span,
                            "'goto' statement is not allowed inside a function with a non-void return type",
                        )
                        .with_code(codes::E_FUN_CAPABILITY),
                    )?;
                }
                let Some(mid) = self.owner else {
                    self.diag.report(
                        Diagnostic::error(*span, "'goto' is not allowed inside a global function")
                            .with_code(codes::E_FUN_CAPABILITY),
                    )?;
                    self.check_payload(args, Some(&PType::Error))?;
                    return Ok(HirStmt::Error(*span));
                };
                let state_opt = self.prog.machines[mid.0 as usize]
                    .state_by_name
                    .get(&target.name)
                    .copied();
                let Some(sid) = state_opt else {
                    self.diag.report(crate::with_did_you_mean(
                        Diagnostic::error(
                            target.span,
                            format!("undefined target state '{}'", target.as_str()),
                        )
                        .with_code(codes::E_UNDEF_STATE),
                        target.as_str(),
                        self.prog.machines[mid.0 as usize]
                            .state_by_name
                            .keys()
                            .map(SmolStr::as_str),
                    ))?;
                    // Recovery rule (GotoRecoveryErrors): visit args AFTER reporting missing state!
                    self.check_payload(args, Some(&PType::Error))?;
                    return Ok(HirStmt::Error(*span));
                };
                self.prog
                    .index
                    .record_ref(SymbolRef::State(mid, sid), target.span);

                let entry_fid = self.prog.machines[mid.0 as usize].states[sid.0 as usize].entry;
                let entry_params: Vec<PType> = match entry_fid {
                    Some(efid) => self.prog.funs[efid.0 as usize]
                        .params
                        .iter()
                        .map(|v| self.prog.vars[v.0 as usize].ty.clone())
                        .collect(),
                    None => Vec::new(),
                };
                let payload = entry_params.first().unwrap_or(&PType::Error);
                let hargs = self.check_payload(args, Some(payload))?;
                if entry_params.is_empty() {
                    if !hargs.is_empty() {
                        self.diag.report(
                            Diagnostic::error(
                                *span,
                                format!(
                                    "incorrect argument count for goto '{}': expected 0, found {}",
                                    target.as_str(),
                                    hargs.len()
                                ),
                            )
                            .with_code(codes::E_ARITY_MISMATCH),
                        )?;
                    }
                } else if entry_params.len() == 1 {
                    self.validate_payload_types(&entry_params[0], &hargs, *span)?;
                }

                self.prog.funs[self.fid.0 as usize].caps.can_change_state = true;
                Ok(HirStmt::Goto {
                    target: sid,
                    args: hargs,
                    span: *span,
                })
            }
            Stmt::Receive { cases, span } => {
                let is_mon = self.owner_is_monitor();
                if is_mon {
                    self.diag.report(
                        Diagnostic::error(
                            *span,
                            "'receive' is not allowed inside a spec/scenario monitor",
                        )
                        .with_code(codes::E_SPEC_PURITY),
                    )?;
                }

                let mut seen_events: FxHashSet<EventId> = FxHashSet::default();
                let mut hcases = Vec::with_capacity(cases.len());

                for c in cases {
                    let mut case_events = Vec::new();
                    for er in &c.events {
                        if let Some(eid) = resolve_event_ref(er, self.prog, true, self.diag)? {
                            if !seen_events.insert(eid) {
                                let ev_name = self.prog.handled_name(eid).to_string();
                                self.diag.report(
                                    Diagnostic::error(
                                        er.span(),
                                        format!("duplicate event '{ev_name}' in receive statement"),
                                    )
                                    .with_code(codes::E_DUP_HANDLER),
                                )?;
                            } else {
                                case_events.push(eid);
                            }
                        }
                    }

                    // Allocate an anonymous receive handler function and check its body.
                    let rfid = FunId(self.prog.funs.len() as u32);
                    let mut r_params = Vec::new();
                    let mut child_locals = self.locals.clone();
                    if let Some(p) = &c.handler.param {
                        check_global_param_collision(&p.name, "parameter", self.prog, self.diag)?;
                        let pty = handler_param_type(p, &c.events, self.prog, self.diag)?;
                        let vid = alloc_var(
                            self.prog,
                            p.name.name.clone(),
                            pty.clone(),
                            false,
                            VarRole::Param,
                            self.owner,
                            p.name.span,
                        );
                        r_params.push(vid);
                        child_locals.insert(p.name.name.clone(), vid);
                        // Validate parameter against each case event's payload.
                        for &eid in &case_events {
                            let ev_payload = self.prog.events[eid.0 as usize].payload.clone();
                            if !is_assignable_from(&pty, &ev_payload, self.prog) {
                                let ok_single = matches!(&ev_payload, PType::Tuple(es) if es.len() == 1 && is_assignable_from(&pty, &es[0], self.prog));
                                if !ok_single {
                                    self.check_assignable(&pty, &ev_payload, c.span)?;
                                }
                            }
                        }
                    }

                    // Declare receive-handler locals.
                    let mut r_locals = Vec::new();
                    let mut local_names: FxHashSet<SmolStr> = FxHashSet::default();
                    if let Some(p) = &c.handler.param {
                        local_names.insert(p.name.name.clone());
                    }
                    for vd in &c.handler.body.vars {
                        let ty = leading_var_type(vd, self.prog, self.diag)?;
                        for name in &vd.names {
                            if check_global_param_collision(
                                name,
                                "local variable",
                                self.prog,
                                self.diag,
                            )? {
                                continue;
                            }
                            if !local_names.insert(name.name.clone()) {
                                self.diag.report(
                                    Diagnostic::error(
                                        name.span,
                                        format!("duplicate local variable '{}'", name.as_str()),
                                    )
                                    .with_code(codes::E_DUP_DECL),
                                )?;
                                continue;
                            }
                            let vid = alloc_var(
                                self.prog,
                                name.name.clone(),
                                ty.clone(),
                                vd.is_ghost,
                                VarRole::Local,
                                self.owner,
                                name.span,
                            );
                            child_locals.insert(name.name.clone(), vid);
                            r_locals.push(vid);
                        }
                    }

                    let parent_ret = self.prog.funs[self.fid.0 as usize].ret.clone();
                    self.prog.funs.push(HirFun {
                        id: rfid,
                        name: SmolStr::new(format!("__recv_{}", rfid.0)),
                        owner: self.owner,
                        role: FunRole::ReceiveHandler,
                        is_anon: true,
                        is_foreign: false,
                        params: r_params,
                        ret: parent_ret,
                        ret_var: None,
                        declared_creates: None,
                        creates: BTreeSet::new(),
                        locals: r_locals,
                        body: Vec::new(),
                        requires: Vec::new(),
                        ensures: Vec::new(),
                        caps: Default::default(),
                        callees: Vec::new(),
                        span: c.handler.span,
                    });
                    if let Some(mid) = self.owner {
                        self.prog.machines[mid.0 as usize].funs.push(rfid);
                    }
                    self.record_callee(rfid);

                    let mut sub = BodyChecker {
                        fid: rfid,
                        owner: self.owner,
                        locals: child_locals,
                        // 'break' in a case leaves the loop around the 'receive'.
                        loop_depth: self.loop_depth,
                        alias: None,
                        verif_mode: self.verif_mode,
                        quant_binders: self.quant_binders.clone(),
                        prog: self.prog,
                        diag: self.diag,
                    };
                    let mut r_stmts = Vec::with_capacity(c.handler.body.stmts.len());
                    for s in &c.handler.body.stmts {
                        r_stmts.push(sub.check_stmt(s)?);
                    }
                    sub.prog.funs[rfid.0 as usize].body = r_stmts;

                    hcases.push(HirRecvCase {
                        events: case_events,
                        handler: rfid,
                        span: c.span,
                    });
                }

                self.prog.funs[self.fid.0 as usize].caps.can_receive = true;
                Ok(HirStmt::Receive {
                    cases: hcases,
                    span: *span,
                })
            }
            Stmt::Empty(sp) => Ok(HirStmt::Empty(*sp)),
            Stmt::Error(sp) => Ok(HirStmt::Error(*sp)),
        }
    }

    pub(crate) fn check_lvalue(&mut self, lv: &LValue) -> Result<HirLValue, StrictAbort> {
        match lv {
            LValue::Var(ident) => match self.lookup_var(ident) {
                Some(vid) => {
                    self.check_not_read_only(vid, ident.span)?;
                    let var = &self.prog.vars[vid.0 as usize];
                    let ty = var.ty.clone();
                    if var.role == VarRole::GlobalParam {
                        self.diag.report(
                            Diagnostic::error(
                                ident.span,
                                format!("cannot assign to global param '{}'", ident.as_str()),
                            )
                            .with_code(codes::E_INVALID_LVALUE),
                        )?;
                    }
                    self.check_not_a_parameter(vid, ident)?;
                    self.record_expr_type(ident.span, &ty);
                    Ok(HirLValue {
                        kind: HirLValueKind::Var(vid),
                        ty,
                        span: ident.span,
                    })
                }
                None if self.taken_by_constant(ident).is_some() => {
                    let text = format!("cannot assign to constant '{}'", ident.as_str());
                    self.diag.report(
                        Diagnostic::error(ident.span, text).with_code(codes::E_INVALID_LVALUE),
                    )?;
                    Ok(HirLValue {
                        kind: HirLValueKind::Error,
                        ty: PType::Error,
                        span: ident.span,
                    })
                }
                None => {
                    let var_cands =
                        self.locals
                            .keys()
                            .chain(self.prog.global_param_by_name.keys())
                            .chain(self.owner.into_iter().flat_map(|mid| {
                                self.prog.machines[mid.0 as usize].var_by_name.keys()
                            }))
                            .map(SmolStr::as_str);
                    let text = format!("undefined variable '{}'", ident.as_str());
                    let error = Diagnostic::error(ident.span, text).with_code(codes::E_UNDEF_VAR);
                    self.diag.report(match hint_for_name(ident.as_str()) {
                        Some(hint) => error.with_help(hint),
                        None => crate::with_did_you_mean(error, ident.as_str(), var_cands),
                    })?;
                    Ok(HirLValue {
                        kind: HirLValueKind::Error,
                        ty: PType::Error,
                        span: ident.span,
                    })
                }
            },
            LValue::NamedField(base, field, span) => {
                let hb = self.check_lvalue(base)?;
                match hb.ty.clone() {
                    PType::NamedTuple(fields) => {
                        if let Some((idx, (_, fty))) = fields
                            .iter()
                            .enumerate()
                            .find(|(_, (n, _))| n == &field.name)
                        {
                            let ty = fty.clone();
                            self.record_expr_type(*span, &ty);
                            Ok(HirLValue {
                                kind: HirLValueKind::NamedField(
                                    Box::new(hb),
                                    field.name.clone(),
                                    idx,
                                ),
                                ty,
                                span: *span,
                            })
                        } else {
                            self.diag.report(
                                Diagnostic::error(
                                    field.span,
                                    format!("unknown field '{}' on named tuple", field.as_str()),
                                )
                                .with_code(codes::E_INVALID_FIELD)
                                .with_hint(hint_for_fields(&hb.ty)),
                            )?;
                            Ok(HirLValue {
                                kind: HirLValueKind::Error,
                                ty: PType::Error,
                                span: *span,
                            })
                        }
                    }
                    PType::Error => Ok(HirLValue {
                        kind: HirLValueKind::Error,
                        ty: PType::Error,
                        span: *span,
                    }),
                    other => {
                        self.diag.report(
                            Diagnostic::error(
                                field.span,
                                format!(
                                    "cannot access field '{}' on non-named-tuple type '{}'",
                                    field.as_str(),
                                    format_type(&other, self.prog)
                                ),
                            )
                            .with_code(codes::E_INVALID_FIELD),
                        )?;
                        Ok(HirLValue {
                            kind: HirLValueKind::Error,
                            ty: PType::Error,
                            span: *span,
                        })
                    }
                }
            }
            LValue::TupleIndex(base, idx, span) => {
                let hb = self.check_lvalue(base)?;
                match hb.ty.clone() {
                    PType::Tuple(elems) => {
                        let i = *idx as usize;
                        if i < elems.len() {
                            let ty = elems[i].clone();
                            self.record_expr_type(*span, &ty);
                            Ok(HirLValue {
                                kind: HirLValueKind::TupleIndex(Box::new(hb), i),
                                ty,
                                span: *span,
                            })
                        } else {
                            self.diag.report(
                                Diagnostic::error(
                                    *span,
                                    format!(
                                        "tuple index {i} out of bounds for tuple of length {}",
                                        elems.len()
                                    ),
                                )
                                .with_code(codes::E_INVALID_INDEX),
                            )?;
                            Ok(HirLValue {
                                kind: HirLValueKind::Error,
                                ty: PType::Error,
                                span: *span,
                            })
                        }
                    }
                    PType::Error => Ok(HirLValue {
                        kind: HirLValueKind::Error,
                        ty: PType::Error,
                        span: *span,
                    }),
                    other => {
                        self.diag.report(
                            Diagnostic::error(
                                *span,
                                format!(
                                    "cannot index tuple field on non-tuple type '{}'",
                                    format_type(&other, self.prog)
                                ),
                            )
                            .with_code(codes::E_INVALID_INDEX),
                        )?;
                        Ok(HirLValue {
                            kind: HirLValueKind::Error,
                            ty: PType::Error,
                            span: *span,
                        })
                    }
                }
            }
            LValue::Index(base, index, span) => {
                let hb = self.check_lvalue(base)?;
                let hi = self.check_expr_with(index, key_and_element(&hb.ty).0)?;
                match hb.ty.clone() {
                    PType::Seq(elem) => {
                        self.check_assignable(&PType::Int, &hi.ty, hi.span)?;
                        let ty = (*elem).clone();
                        self.record_expr_type(*span, &ty);
                        Ok(HirLValue {
                            kind: HirLValueKind::Index(Box::new(hb), Box::new(hi)),
                            ty,
                            span: *span,
                        })
                    }
                    PType::Map(k, v) => {
                        self.check_assignable(&k, &hi.ty, hi.span)?;
                        let ty = (*v).clone();
                        self.record_expr_type(*span, &ty);
                        Ok(HirLValue {
                            kind: HirLValueKind::Index(Box::new(hb), Box::new(hi)),
                            ty,
                            span: *span,
                        })
                    }
                    PType::Error => Ok(HirLValue {
                        kind: HirLValueKind::Error,
                        ty: PType::Error,
                        span: *span,
                    }),
                    other => {
                        self.diag.report(
                            Diagnostic::error(
                                *span,
                                format!(
                                    "cannot assign through index on type '{}'",
                                    format_type(&other, self.prog)
                                ),
                            )
                            .with_code(codes::E_INVALID_INDEX),
                        )?;
                        Ok(HirLValue {
                            kind: HirLValueKind::Error,
                            ty: PType::Error,
                            span: *span,
                        })
                    }
                }
            }
        }
    }

    pub fn check_expr(&mut self, expr: &Expr) -> Result<HirExpr, StrictAbort> {
        self.check_expr_with(expr, None)
    }

    /// `expected` is the type that the place of `expr` asks for, if it is known. It only says what
    /// the collections written in `expr` hold: the caller still checks the type of the result.
    pub(crate) fn check_expr_with(
        &mut self,
        expr: &Expr,
        expected: Option<&PType>,
    ) -> Result<HirExpr, StrictAbort> {
        let res = self.check_expr_inner(expr, self.expected_inside(expr, expected))?;
        self.record_expr_type(res.span, &res.ty);
        Ok(self.as_option(res, expected))
    }

    fn check_expr_inner(
        &mut self,
        expr: &Expr,
        expected: Option<&PType>,
    ) -> Result<HirExpr, StrictAbort> {
        match expr {
            Expr::Ident(ident) => {
                if let Some(mut vid) = self.lookup_var(ident) {
                    if let Some((var, meant)) = self.alias
                        && var == vid
                    {
                        vid = meant;
                    }
                    let ty = self.prog.vars[vid.0 as usize].ty.clone();
                    return Ok(HirExpr {
                        kind: HirExprKind::Var(vid),
                        ty,
                        span: ident.span,
                    });
                }
                if self
                    .prog
                    .enum_elem_by_name
                    .contains_key(&self.prog.full_name(ident))
                {
                    return self.enum_value(ident, expected);
                }
                if let Some(&id) = self.prog.const_by_name.get(&self.prog.full_name(ident)) {
                    return Ok(self.constant(id, ident.span));
                }
                if let Some(&pure) = self
                    .prog
                    .open_const_by_name
                    .get(&self.prog.full_name(ident))
                {
                    self.prog
                        .index
                        .record_ref(SymbolRef::Pure(pure), ident.span);
                    return Ok(HirExpr {
                        kind: HirExprKind::PureCall {
                            pure,
                            args: Vec::new(),
                        },
                        ty: self.prog.pures[pure.0 as usize].ret.clone(),
                        span: ident.span,
                    });
                }
                if let Some(&evid) = self.prog.event_by_name.get(&self.prog.full_name(ident)) {
                    self.prog
                        .index
                        .record_ref(SymbolRef::Event(evid), ident.span);
                    return Ok(HirExpr {
                        kind: HirExprKind::EventRef(evid),
                        ty: PType::Event,
                        span: ident.span,
                    });
                }
                if self.is_none(expr) {
                    return self.none_value(ident.span, expected);
                }
                if self.verif_mode
                    && let Some(&mid) = self.prog.machine_by_name.get(&self.prog.full_name(ident))
                {
                    self.prog
                        .index
                        .record_ref(SymbolRef::Machine(mid), ident.span);
                    return Ok(HirExpr {
                        kind: HirExprKind::SpecRef(mid),
                        ty: PType::NamedMachine(mid),
                        span: ident.span,
                    });
                }
                let id_cands = self
                    .locals
                    .keys()
                    .chain(self.quant_binders.iter().flat_map(|s| s.keys()))
                    .chain(self.prog.global_param_by_name.keys())
                    .chain(self.prog.enum_elem_by_name.keys())
                    .chain(self.prog.const_by_name.keys())
                    .chain(self.prog.open_const_by_name.keys())
                    .chain(self.prog.event_by_name.keys())
                    .chain(
                        self.owner
                            .into_iter()
                            .flat_map(|mid| self.prog.machines[mid.0 as usize].var_by_name.keys()),
                    )
                    .chain(
                        self.verif_mode
                            .then(|| self.prog.machine_by_name.keys())
                            .into_iter()
                            .flatten(),
                    )
                    .map(SmolStr::as_str);
                let error = Diagnostic::error(
                    ident.span,
                    format!("undefined identifier '{}'", ident.as_str()),
                )
                .with_code(codes::E_UNDEF_VAR);
                let hint = (self.example_call(ident))
                    .map(|call| format!("this is a function; write `{call}`"))
                    .or_else(|| hint_for_name(ident.as_str()).map(str::to_string));
                self.diag.report(match hint {
                    Some(hint) => error.with_help(hint),
                    None => crate::with_did_you_mean(error, ident.as_str(), id_cands),
                })?;
                Ok(err_expr(ident.span))
            }
            Expr::Bool(b, sp) => Ok(HirExpr {
                kind: HirExprKind::Bool(*b),
                ty: PType::Bool,
                span: *sp,
            }),
            Expr::Int(i, sp) => {
                if *i < i32::MIN as i64 || *i > i32::MAX as i64 {
                    self.diag.report(
                        Diagnostic::error(
                            *sp,
                            format!("integer literal '{i}' is out of 32-bit signed range"),
                        )
                        .with_code(codes::E_TYPE_MISMATCH),
                    )?;
                    return Ok(err_expr(*sp));
                }
                Ok(HirExpr {
                    kind: HirExprKind::Int(*i),
                    ty: PType::Int,
                    span: *sp,
                })
            }
            Expr::Float(f, sp) => Ok(HirExpr {
                kind: HirExprKind::Float(*f),
                ty: PType::Float,
                span: *sp,
            }),
            Expr::Null(sp) => Ok(HirExpr {
                kind: HirExprKind::Null,
                ty: PType::Null,
                span: *sp,
            }),
            Expr::String(s, sp) => Ok(HirExpr {
                kind: HirExprKind::String(s.clone()),
                ty: PType::String,
                span: *sp,
            }),
            Expr::Format {
                template,
                args,
                is_fstring: true,
                span,
            } if args.is_empty() => Ok(HirExpr {
                kind: HirExprKind::String(plain_text(template)),
                ty: PType::String,
                span: *span,
            }),
            Expr::If {
                cond,
                then,
                other,
                span,
            } => self.check_if_expr([cond, then, other], expected, *span),
            Expr::With { base, fields, span } => self.check_with(base, fields, expected, *span),
            Expr::Format {
                template,
                args,
                span,
                ..
            } => {
                let mut hargs = Vec::with_capacity(args.len());
                for a in args {
                    hargs.push(self.check_expr(a)?);
                }
                match format_num_args(template) {
                    None => {
                        self.diag.report(
                            Diagnostic::error(
                                *span,
                                format!("malformed format string '{template}'"),
                            )
                            .with_code(codes::E_INVALID_FORMAT),
                        )?;
                    }
                    Some(needed) if needed != hargs.len() => {
                        self.diag.report(
                            Diagnostic::error(
                                *span,
                                format!(
                                    "format string expects {needed} argument(s), found {}",
                                    hargs.len()
                                ),
                            )
                            .with_code(codes::E_INVALID_FORMAT),
                        )?;
                    }
                    _ => {}
                }
                Ok(HirExpr {
                    kind: HirExprKind::Format {
                        template: template.clone(),
                        args: hargs,
                    },
                    ty: PType::String,
                    span: *span,
                })
            }
            Expr::This(sp) => {
                if let Some(mid) = self.owner {
                    if self.prog.machines[mid.0 as usize].is_monitor() {
                        self.diag.report(
                            Diagnostic::error(
                                *sp,
                                "'this' is not allowed inside a spec/scenario monitor",
                            )
                            .with_code(codes::E_SPEC_PURITY),
                        )?;
                        return Ok(err_expr(*sp));
                    }
                    Ok(HirExpr {
                        kind: HirExprKind::This(mid),
                        ty: PType::NamedMachine(mid),
                        span: *sp,
                    })
                } else {
                    self.diag.report(
                        Diagnostic::error(*sp, "'this' is not allowed inside a global function")
                            .with_code(codes::E_FUN_CAPABILITY),
                    )?;
                    Ok(err_expr(*sp))
                }
            }
            Expr::Halt(sp) => Ok(HirExpr {
                kind: HirExprKind::EventRef(EVENT_HALT),
                ty: PType::Event,
                span: *sp,
            }),
            Expr::Nondet(sp) => {
                if self.verif_mode {
                    self.diag.report(
                        Diagnostic::error(
                            *sp,
                            "nondeterministic '$' is not allowed in verification or pure expressions",
                        )
                        .with_code(codes::E_VERIF_TYPE),
                    )?;
                } else if self.owner_is_monitor() {
                    self.diag.report(
                        Diagnostic::error(
                            *sp,
                            "nondeterministic '$' is not allowed in a spec/scenario monitor",
                        )
                        .with_code(codes::E_SPEC_PURITY),
                    )?;
                }
                if !self.verif_mode {
                    self.prog.funs[self.fid.0 as usize].caps.is_nondet = true;
                }
                Ok(HirExpr {
                    kind: HirExprKind::Nondet,
                    ty: PType::Bool,
                    span: *sp,
                })
            }
            Expr::FairNondet(sp) => {
                if self.verif_mode {
                    self.diag.report(
                        Diagnostic::error(
                            *sp,
                            "nondeterministic '$$' is not allowed in verification or pure expressions",
                        )
                        .with_code(codes::E_VERIF_TYPE),
                    )?;
                } else if self.owner_is_monitor() {
                    self.diag.report(
                        Diagnostic::error(
                            *sp,
                            "nondeterministic '$$' is not allowed in a spec/scenario monitor",
                        )
                        .with_code(codes::E_SPEC_PURITY),
                    )?;
                }
                if !self.verif_mode {
                    self.prog.funs[self.fid.0 as usize].caps.is_nondet = true;
                }
                Ok(HirExpr {
                    kind: HirExprKind::FairNondet,
                    ty: PType::Bool,
                    span: *sp,
                })
            }
            Expr::Tuple(elems, sp) => {
                let mut helems = Vec::with_capacity(elems.len());
                let mut types = Vec::with_capacity(elems.len());
                let expected = match expected {
                    Some(PType::Tuple(ts)) if ts.len() == elems.len() => ts.as_slice(),
                    _ => &[],
                };
                for (i, e) in elems.iter().enumerate() {
                    let he = self.check_expr_with(e, expected.get(i))?;
                    types.push(he.ty.clone());
                    helems.push(he);
                }
                let ty = if types.iter().any(PType::is_error) {
                    PType::Error
                } else {
                    PType::Tuple(types)
                };
                Ok(HirExpr {
                    kind: HirExprKind::Tuple(helems),
                    ty,
                    span: *sp,
                })
            }
            Expr::NamedTuple(fields, sp) => {
                let mut hfields = Vec::with_capacity(fields.len());
                let mut ftypes = Vec::with_capacity(fields.len());
                let mut seen = FxHashSet::default();
                let mut has_err = false;
                for (name, e) in fields {
                    if !seen.insert(name.name.clone()) {
                        self.diag.report(
                            Diagnostic::error(
                                name.span,
                                format!(
                                    "duplicate field '{}' in named tuple literal",
                                    name.as_str()
                                ),
                            )
                            .with_code(codes::E_DUP_DECL),
                        )?;
                        has_err = true;
                    }
                    let field = match expected {
                        Some(PType::NamedTuple(fs)) => fs.iter().find(|(n, _)| *n == name.name),
                        _ => None,
                    };
                    let he = self.check_expr_with(e, field.map(|(_, ty)| ty))?;
                    if he.ty.is_error() {
                        has_err = true;
                    }
                    ftypes.push((name.name.clone(), he.ty.clone()));
                    hfields.push((name.name.clone(), he));
                }
                let ty = if has_err {
                    PType::Error
                } else {
                    PType::NamedTuple(ftypes)
                };
                Ok(HirExpr {
                    kind: HirExprKind::NamedTuple(hfields),
                    ty,
                    span: *sp,
                })
            }
            Expr::Seq(..) | Expr::Set(..) | Expr::Map(..) => self.check_literal(expr, expected),
            Expr::FieldAccess { base, field, span } => {
                if let Some(value) = self.qualified_enum_value(base, field, *span)? {
                    return Ok(value);
                }
                let hb = self.check_expr(base)?;
                match hb.ty.clone() {
                    PType::NamedTuple(fields) => {
                        if let Some((idx, (_, fty))) = fields
                            .iter()
                            .enumerate()
                            .find(|(_, (n, _))| n == &field.name)
                        {
                            Ok(HirExpr {
                                kind: HirExprKind::FieldAccess {
                                    base: Box::new(hb),
                                    field: field.name.clone(),
                                    index: idx,
                                },
                                ty: fty.clone(),
                                span: *span,
                            })
                        } else {
                            self.diag.report(
                                Diagnostic::error(
                                    field.span,
                                    format!("unknown field '{}' on named tuple", field.as_str()),
                                )
                                .with_code(codes::E_INVALID_FIELD)
                                .with_hint(hint_for_fields(&hb.ty)),
                            )?;
                            Ok(err_expr(*span))
                        }
                    }
                    // Verification-mode machine field access: `n.count`
                    PType::NamedMachine(mid) if self.verif_mode => {
                        if let Some(&vid) = self.prog.machines[mid.0 as usize]
                            .var_by_name
                            .get(&field.name)
                        {
                            self.prog.index.record_ref(SymbolRef::Var(vid), field.span);
                            let vty = self.prog.vars[vid.0 as usize].ty.clone();
                            Ok(HirExpr {
                                kind: HirExprKind::MachineFieldAccess {
                                    base: Box::new(hb),
                                    machine: mid,
                                    var: vid,
                                },
                                ty: vty,
                                span: *span,
                            })
                        } else {
                            let m_name = self.prog.machines[mid.0 as usize].name.clone();
                            self.diag.report(
                                Diagnostic::error(
                                    field.span,
                                    format!(
                                        "unknown field '{}' on machine '{m_name}'",
                                        field.as_str()
                                    ),
                                )
                                .with_code(codes::E_INVALID_FIELD),
                            )?;
                            Ok(err_expr(*span))
                        }
                    }
                    // Verification-mode event payload field access: `e.field` or `e.payload`
                    PType::EventInstance(evid) if self.verif_mode => {
                        let payload = self.prog.events[evid.0 as usize].payload.clone();
                        let of_field = match &payload {
                            PType::NamedTuple(fields) => {
                                (fields.iter().find(|(n, _)| n == &field.name))
                                    .map(|(_, ty)| ty.clone())
                            }
                            _ => None,
                        };
                        // `payload` is the whole payload, unless that has a field of this name.
                        if let Some(ty) =
                            of_field.or((field.as_str() == "payload").then_some(payload))
                        {
                            return Ok(HirExpr {
                                kind: HirExprKind::EventPayloadAccess {
                                    base: Box::new(hb),
                                    field: field.name.clone(),
                                },
                                ty,
                                span: *span,
                            });
                        }
                        self.diag.report(
                            Diagnostic::error(
                                field.span,
                                format!("unknown payload field '{}' on event", field.as_str()),
                            )
                            .with_code(codes::E_INVALID_FIELD),
                        )?;
                        Ok(err_expr(*span))
                    }
                    // Generic `event` in verification mode (e.g., `new_sends e => e.field`)
                    PType::Event if self.verif_mode => Ok(HirExpr {
                        kind: HirExprKind::EventPayloadAccess {
                            base: Box::new(hb),
                            field: field.name.clone(),
                        },
                        ty: PType::Any,
                        span: *span,
                    }),
                    PType::Error => Ok(err_expr(*span)),
                    other => {
                        let hint = self.hint_for_field(base, &other, field.as_str());
                        self.diag.report(
                            Diagnostic::error(
                                field.span,
                                format!(
                                    "cannot access field '{}' on type '{}'",
                                    field.as_str(),
                                    format_type(&other, self.prog)
                                ),
                            )
                            .with_code(codes::E_INVALID_FIELD)
                            .with_hint(hint),
                        )?;
                        Ok(err_expr(*span))
                    }
                }
            }
            Expr::TupleAccess { base, index, span } => {
                let hb = self.check_expr(base)?;
                match hb.ty.clone() {
                    PType::Tuple(elems) => {
                        let i = *index as usize;
                        if i < elems.len() {
                            Ok(HirExpr {
                                kind: HirExprKind::TupleAccess {
                                    base: Box::new(hb),
                                    index: i,
                                },
                                ty: elems[i].clone(),
                                span: *span,
                            })
                        } else {
                            self.diag.report(
                                Diagnostic::error(
                                    *span,
                                    format!(
                                        "tuple index {i} out of bounds for tuple of length {}",
                                        elems.len()
                                    ),
                                )
                                .with_code(codes::E_INVALID_INDEX),
                            )?;
                            Ok(err_expr(*span))
                        }
                    }
                    PType::Error => Ok(err_expr(*span)),
                    other => {
                        self.diag.report(
                            Diagnostic::error(
                                *span,
                                format!(
                                    "cannot access tuple index on non-tuple type '{}'",
                                    format_type(&other, self.prog)
                                ),
                            )
                            .with_code(codes::E_INVALID_INDEX)
                            .with_hint(hint_for_fields(&other)),
                        )?;
                        Ok(err_expr(*span))
                    }
                }
            }
            Expr::Index { base, index, span } => {
                let hb = self.check_expr(base)?;
                let hi = self.check_expr_with(index, key_and_element(&hb.ty).0)?;
                match hb.ty.clone() {
                    PType::Seq(elem) => {
                        self.check_assignable(&PType::Int, &hi.ty, hi.span)?;
                        Ok(HirExpr {
                            kind: HirExprKind::Index {
                                base: Box::new(hb),
                                index: Box::new(hi),
                            },
                            ty: (*elem).clone(),
                            span: *span,
                        })
                    }
                    PType::Set(elem) => {
                        self.check_assignable(&PType::Int, &hi.ty, hi.span)?;
                        Ok(HirExpr {
                            kind: HirExprKind::Index {
                                base: Box::new(hb),
                                index: Box::new(hi),
                            },
                            ty: (*elem).clone(),
                            span: *span,
                        })
                    }
                    PType::Map(k, v) => {
                        self.check_assignable(&k, &hi.ty, hi.span)?;
                        Ok(HirExpr {
                            kind: HirExprKind::Index {
                                base: Box::new(hb),
                                index: Box::new(hi),
                            },
                            ty: (*v).clone(),
                            span: *span,
                        })
                    }
                    PType::Error => Ok(err_expr(*span)),
                    other => {
                        self.diag.report(
                            Diagnostic::error(
                                *span,
                                format!(
                                    "cannot index into type '{}'",
                                    format_type(&other, self.prog)
                                ),
                            )
                            .with_code(codes::E_INVALID_INDEX)
                            .with_hint(hint_for_fields(&other)),
                        )?;
                        Ok(err_expr(*span))
                    }
                }
            }
            Expr::MethodCall {
                base,
                method,
                args,
                span,
            } => self.method_expr(base, method, args, *span),
            Expr::Keys(inner, sp) => {
                let hi = self.check_expr(inner)?;
                match hi.ty.clone() {
                    PType::Map(k, _) => Ok(HirExpr {
                        kind: HirExprKind::Keys(Box::new(hi)),
                        ty: PType::Seq(k),
                        span: *sp,
                    }),
                    PType::Error => Ok(err_expr(*sp)),
                    other => {
                        self.diag.report(
                            Diagnostic::error(
                                *sp,
                                format!(
                                    "'keys' requires a map, found '{}'",
                                    format_type(&other, self.prog)
                                ),
                            )
                            .with_code(codes::E_TYPE_MISMATCH),
                        )?;
                        Ok(err_expr(*sp))
                    }
                }
            }
            Expr::Values(inner, sp) => {
                let hi = self.check_expr(inner)?;
                match hi.ty.clone() {
                    PType::Map(_, v) => Ok(HirExpr {
                        kind: HirExprKind::Values(Box::new(hi)),
                        ty: PType::Seq(v),
                        span: *sp,
                    }),
                    PType::Error => Ok(err_expr(*sp)),
                    other => {
                        self.diag.report(
                            Diagnostic::error(
                                *sp,
                                format!(
                                    "'values' requires a map, found '{}'",
                                    format_type(&other, self.prog)
                                ),
                            )
                            .with_code(codes::E_TYPE_MISMATCH),
                        )?;
                        Ok(err_expr(*sp))
                    }
                }
            }
            Expr::Sizeof(inner, sp) => {
                let hi = self.check_expr(inner)?;
                if !hi.ty.is_error() && !hi.ty.is_container() {
                    self.diag.report(
                        Diagnostic::error(
                            *sp,
                            format!(
                                "'sizeof' requires seq, set, or map, found '{}'",
                                format_type(&hi.ty, self.prog)
                            ),
                        )
                        .with_code(codes::E_TYPE_MISMATCH),
                    )?;
                    return Ok(err_expr(*sp));
                }
                Ok(HirExpr {
                    kind: HirExprKind::Sizeof(Box::new(hi)),
                    ty: PType::Int,
                    span: *sp,
                })
            }
            Expr::Default(texpr, sp) => {
                let ty = resolve_type_expr(texpr, self.prog, self.diag)?;
                Ok(HirExpr {
                    kind: HirExprKind::Default(ty.clone()),
                    ty,
                    span: *sp,
                })
            }
            Expr::New {
                interface,
                names,
                args,
                span,
            } => {
                // CtorArgErrors rule: ALWAYS visit args BEFORE interface lookup!
                let hargs = self.check_new_values(interface, names, args)?;
                if self.verif_mode {
                    self.diag.report(
                        Diagnostic::error(
                            *span,
                            "cannot create machines with 'new' in verification or pure expressions",
                        )
                        .with_code(codes::E_VERIF_TYPE),
                    )?;
                } else if self.owner_is_monitor() {
                    self.diag.report(
                        Diagnostic::error(
                            *span,
                            "cannot create machines with 'new' inside a spec/scenario monitor",
                        )
                        .with_code(codes::E_SPEC_PURITY),
                    )?;
                }
                let Some(&iid) = self
                    .prog
                    .interface_by_name
                    .get(&self.prog.full_name(interface))
                else {
                    self.diag.report(crate::with_did_you_mean(
                        Diagnostic::error(
                            interface.span,
                            format!("undefined interface or machine '{}'", interface.as_str()),
                        )
                        .with_code(codes::E_UNDEF_INTERFACE),
                        interface.as_str(),
                        self.prog.interface_by_name.keys().map(SmolStr::as_str),
                    ))?;
                    return Ok(err_expr(*span));
                };
                self.prog
                    .index
                    .record_ref(SymbolRef::Interface(iid), interface.span);
                let hargs = self.check_new_args(iid, names, hargs, *span)?;
                if !self.verif_mode {
                    self.prog.funs[self.fid.0 as usize].caps.can_create = true;
                    self.prog.funs[self.fid.0 as usize].creates.insert(iid);
                }
                let ty = match self.prog.interfaces[iid.0 as usize].implicit_machine {
                    Some(mid) => PType::NamedMachine(mid),
                    None => PType::Interface(iid),
                };
                Ok(HirExpr {
                    kind: HirExprKind::New {
                        interface: iid,
                        args: hargs,
                    },
                    ty,
                    span: *span,
                })
            }
            Expr::Call { name, args, span } => self.check_call_expr(name, args, *span),
            Expr::Unary { op, expr, span } => {
                if *op == UnaryOp::Neg
                    && let Expr::Int(2147483648, int_sp) = expr.as_ref()
                {
                    self.record_expr_type(*int_sp, &PType::Int);
                    return Ok(HirExpr {
                        kind: HirExprKind::Int(i32::MIN as i64),
                        ty: PType::Int,
                        span: *span,
                    });
                }
                let he = self.check_expr(expr)?;
                if he.ty.is_error() {
                    return Ok(err_expr(*span));
                }
                let ty = match op {
                    UnaryOp::Neg => {
                        if he.ty.is_numeric() {
                            he.ty.clone()
                        } else {
                            self.diag.report(
                                Diagnostic::error(
                                    *span,
                                    format!(
                                        "unary '-' requires int or float, found '{}'",
                                        format_type(&he.ty, self.prog)
                                    ),
                                )
                                .with_code(codes::E_TYPE_MISMATCH),
                            )?;
                            return Ok(err_expr(*span));
                        }
                    }
                    UnaryOp::Not => {
                        if !is_same_type(&he.ty, &PType::Bool, self.prog) {
                            self.diag.report(
                                Diagnostic::error(
                                    *span,
                                    format!(
                                        "unary '!' requires bool, found '{}'",
                                        format_type(&he.ty, self.prog)
                                    ),
                                )
                                .with_code(codes::E_TYPE_MISMATCH),
                            )?;
                            return Ok(err_expr(*span));
                        }
                        PType::Bool
                    }
                };
                Ok(HirExpr {
                    kind: HirExprKind::Unary {
                        op: *op,
                        expr: Box::new(he),
                    },
                    ty,
                    span: *span,
                })
            }
            Expr::Binary { op, lhs, rhs, span } => {
                let (hl, hr) = match op {
                    // '[] == log'
                    BinOp::Eq | BinOp::Ne if self.type_comes_from(rhs, lhs) => {
                        let hr = self.check_expr(rhs)?;
                        let wanted = self.compared_with(&hr.ty, lhs);
                        let hl = self.check_expr_with(lhs, Some(&wanted))?;
                        let hr = self.as_option(hr, Some(&hl.ty));
                        (hl, hr)
                    }
                    BinOp::In if self.type_comes_from(rhs, lhs) => {
                        let hr = self.check_expr(rhs)?;
                        let wanted = element_of(&hr.ty).map(PType::beside);
                        (self.check_expr_with(lhs, wanted.as_ref())?, hr)
                    }
                    BinOp::In if has_literal(rhs) => {
                        let hl = self.check_expr(lhs)?;
                        let elements = PType::Set(Box::new(hl.ty.clone()));
                        let is_enum = matches!(hl.ty, PType::Enum(_));
                        let hr = self.check_expr_with(rhs, is_enum.then_some(&elements))?;
                        (hl, hr)
                    }
                    BinOp::Eq | BinOp::Ne => {
                        let hl = self.check_expr(lhs)?;
                        let wanted = self.compared_with(&hl.ty, rhs);
                        let hr = self.check_expr_with(rhs, Some(&wanted))?;
                        (self.as_option(hl, Some(&hr.ty)), hr)
                    }
                    BinOp::In => {
                        let hl = self.check_expr(lhs)?;
                        let hr = self.check_expr(rhs)?;
                        (self.as_option(hl, element_of(&hr.ty)), hr)
                    }
                    BinOp::Add if matches!(expected, Some(PType::Seq(_))) => (
                        self.check_expr_with(lhs, expected)?,
                        self.check_expr_with(rhs, expected)?,
                    ),
                    // In `s + [1, none]`, `s` says what the other sequence holds.
                    BinOp::Add if self.type_comes_from(rhs, lhs) => {
                        let hr = self.check_expr(rhs)?;
                        let is_seq = matches!(hr.ty, PType::Seq(_));
                        (self.check_expr_with(lhs, is_seq.then_some(&hr.ty))?, hr)
                    }
                    BinOp::Add => {
                        let hl = self.check_expr(lhs)?;
                        let is_seq = matches!(hl.ty, PType::Seq(_));
                        let hr = self.check_expr_with(rhs, is_seq.then_some(&hl.ty))?;
                        (hl, hr)
                    }
                    _ => (self.check_expr(lhs)?, self.check_expr(rhs)?),
                };
                // NestedExprErrors combiner rule: if either operand is ErrorType, suppress cascade!
                if hl.ty.is_error() || hr.ty.is_error() {
                    return Ok(err_expr(*span));
                }
                if *op == BinOp::Add
                    && let Some(joined) = self.concat(&hl, &hr, *span)
                {
                    return Ok(joined);
                }
                let ty = match op {
                    BinOp::Add => {
                        if hl.ty == PType::Int && hr.ty == PType::Int {
                            PType::Int
                        } else if hl.ty == PType::Float && hr.ty == PType::Float {
                            PType::Float
                        } else if hl.ty == PType::String && hr.ty == PType::String {
                            PType::String
                        } else {
                            let text = format!(
                                "incompatible operand types '{}' and '{}' for '+'",
                                format_type(&hl.ty, self.prog),
                                format_type(&hr.ty, self.prog)
                            );
                            let help = match (&hl.ty, &hr.ty) {
                                (PType::Seq(t), x) if is_assignable_from(t, x, self.prog) => {
                                    Some("to add one element, write 's + [x]' or 's.append(x);'")
                                }
                                (PType::Set(_), PType::Set(_)) => {
                                    Some("for the elements of both, write 'a.union(b)'")
                                }
                                (PType::String, _) | (_, PType::String) => Some(TEXT),
                                _ => None,
                            };
                            let error =
                                Diagnostic::error(*span, text).with_code(codes::E_TYPE_MISMATCH);
                            self.diag.report(error.with_hint(help))?;
                            return Ok(err_expr(*span));
                        }
                    }
                    BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Mod => {
                        if hl.ty == PType::Int && hr.ty == PType::Int {
                            PType::Int
                        } else if hl.ty == PType::Float && hr.ty == PType::Float {
                            PType::Float
                        } else {
                            self.diag.report(
                                Diagnostic::error(
                                    *span,
                                    format!(
                                        "incompatible operand types '{}' and '{}' for arithmetic operator",
                                        format_type(&hl.ty, self.prog),
                                        format_type(&hr.ty, self.prog)
                                    ),
                                )
                                .with_code(codes::E_TYPE_MISMATCH),
                            )?;
                            return Ok(err_expr(*span));
                        }
                    }
                    BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                        if (hl.ty == PType::Int && hr.ty == PType::Int)
                            || (hl.ty == PType::Float && hr.ty == PType::Float)
                            || (hl.ty == PType::String && hr.ty == PType::String)
                        {
                            PType::Bool
                        } else {
                            let text = format!(
                                "incompatible operand types '{}' and '{}' for relational operator",
                                format_type(&hl.ty, self.prog),
                                format_type(&hr.ty, self.prog)
                            );
                            let error =
                                Diagnostic::error(*span, text).with_code(codes::E_TYPE_MISMATCH);
                            let is_place = is_index_of(&hl) || is_index_of(&hr);
                            self.diag.report(match is_place {
                                true => error.with_help(FOUND_HELP),
                                false => error,
                            })?;
                            return Ok(err_expr(*span));
                        }
                    }
                    BinOp::And | BinOp::Or | BinOp::Implies | BinOp::Iff => {
                        if hl.ty == PType::Bool && hr.ty == PType::Bool {
                            PType::Bool
                        } else {
                            self.diag.report(
                                Diagnostic::error(
                                    *span,
                                    format!(
                                        "logical operator requires bool operands, found '{}' and '{}'",
                                        format_type(&hl.ty, self.prog),
                                        format_type(&hr.ty, self.prog)
                                    ),
                                )
                                .with_code(codes::E_TYPE_MISMATCH),
                            )?;
                            return Ok(err_expr(*span));
                        }
                    }
                    BinOp::Eq | BinOp::Ne if no_place(&hl, &hr) || no_place(&hr, &hl) => {
                        let text = "'indexOf' never gives a number below 0";
                        let error = Diagnostic::error(*span, text)
                            .with_code(codes::E_TYPE_MISMATCH)
                            .with_help(FOUND_HELP);
                        self.diag.report(error)?;
                        return Ok(err_expr(*span));
                    }
                    BinOp::Eq | BinOp::Ne => {
                        if is_assignable_from(&hl.ty, &hr.ty, self.prog)
                            || is_assignable_from(&hr.ty, &hl.ty, self.prog)
                            || hl.ty.is_machine() && hr.ty.is_machine()
                        {
                            PType::Bool
                        } else {
                            self.diag.report(
                                Diagnostic::error(
                                    *span,
                                    format!(
                                        "incomparable types '{}' and '{}'",
                                        format_type(&hl.ty, self.prog),
                                        format_type(&hr.ty, self.prog)
                                    ),
                                )
                                .with_code(codes::E_TYPE_MISMATCH),
                            )?;
                            return Ok(err_expr(*span));
                        }
                    }
                    BinOp::In => {
                        let expected_elem = match &hr.ty {
                            PType::Seq(t) | PType::Set(t) => Some((**t).clone()),
                            PType::Map(k, _) => Some((**k).clone()),
                            _ => None,
                        };
                        match expected_elem {
                            Some(elem_ty) => {
                                if !is_assignable_from(&elem_ty, &hl.ty, self.prog)
                                    && !(elem_ty.is_machine() && hl.ty.is_machine())
                                {
                                    self.diag.report(
                                        Diagnostic::error(
                                            *span,
                                            format!(
                                                "incompatible element type '{}' for 'in' on '{}'",
                                                format_type(&hl.ty, self.prog),
                                                format_type(&hr.ty, self.prog)
                                            ),
                                        )
                                        .with_code(codes::E_TYPE_MISMATCH),
                                    )?;
                                    return Ok(err_expr(*span));
                                }
                                PType::Bool
                            }
                            None => {
                                self.diag.report(
                                    Diagnostic::error(
                                        *span,
                                        format!(
                                            "'in' requires seq, set, or map on right-hand side, found '{}'",
                                            format_type(&hr.ty, self.prog)
                                        ),
                                    )
                                    .with_code(codes::E_TYPE_MISMATCH),
                                )?;
                                return Ok(err_expr(*span));
                            }
                        }
                    }
                    BinOp::Precedes => {
                        if !self.verif_mode {
                            self.diag.report(
                                Diagnostic::error(
                                    *span,
                                    "'before' is only allowed in verification specifications",
                                )
                                .with_code(codes::E_VERIF_TYPE),
                            )?;
                            return Ok(err_expr(*span));
                        }
                        let lhs_ok = matches!(hl.ty, PType::Event | PType::EventInstance(_));
                        let rhs_ok = matches!(hr.ty, PType::Event | PType::EventInstance(_));
                        if !lhs_ok || !rhs_ok {
                            self.diag.report(
                                Diagnostic::error(
                                    *span,
                                    format!(
                                        "'before' compares two messages, found '{}' and '{}'",
                                        format_type(&hl.ty, self.prog),
                                        format_type(&hr.ty, self.prog)
                                    ),
                                )
                                .with_code(codes::E_VERIF_TYPE),
                            )?;
                            return Ok(err_expr(*span));
                        }
                        PType::Bool
                    }
                };
                Ok(HirExpr {
                    kind: HirExprKind::Binary {
                        op: *op,
                        lhs: Box::new(hl),
                        rhs: Box::new(hr),
                    },
                    ty,
                    span: *span,
                })
            }
            Expr::Cast {
                expr,
                kind,
                ty: texpr,
                span,
            } => {
                let he = self.check_expr(expr)?;
                let target = resolve_type_expr(texpr, self.prog, self.diag)?;
                if he.ty.is_error() || target.is_error() {
                    return Ok(err_expr(*span));
                }
                match kind {
                    CastKind::As => {
                        if !is_assignable_from(&target, &he.ty, self.prog)
                            && !is_assignable_from(&he.ty, &target, self.prog)
                        {
                            self.diag.report(
                                Diagnostic::error(
                                    *span,
                                    format!(
                                        "cannot cast '{}' as '{}'",
                                        format_type(&he.ty, self.prog),
                                        format_type(&target, self.prog)
                                    ),
                                )
                                .with_code(codes::E_INVALID_CAST),
                            )?;
                            return Ok(err_expr(*span));
                        }
                    }
                    CastKind::To => {
                        let valid_target = target.is_permission()
                            || matches!(target, PType::Int | PType::Float | PType::Enum(_));
                        if !valid_target {
                            self.diag.report(
                                Diagnostic::error(
                                    *span,
                                    format!(
                                        "illegal target type '{}' in 'to' coercion",
                                        format_type(&target, self.prog)
                                    ),
                                )
                                .with_code(codes::E_INVALID_CAST),
                            )?;
                            return Ok(err_expr(*span));
                        }
                        let ok = match (&he.ty, &target) {
                            (PType::Int, PType::Int | PType::Float | PType::Enum(_)) => true,
                            (PType::Float, PType::Float | PType::Int) => true,
                            (PType::Enum(a), PType::Enum(b)) if a == b => true,
                            (PType::Enum(_), PType::Int) => true,
                            (PType::Machine, t) if t.is_permission() => true,
                            (s, t) if s.is_permission() && t.is_permission() => {
                                let sp = allowed_permissions(s, self.prog);
                                let tp = allowed_permissions(t, self.prog);
                                match (sp, tp) {
                                    (Some(s_set), Some(t_set)) => t_set.is_subset(&s_set),
                                    _ => false,
                                }
                            }
                            (s, t) if is_same_type(s, t, self.prog) => true,
                            _ => false,
                        };
                        if !ok {
                            self.diag.report(
                                Diagnostic::error(
                                    *span,
                                    format!(
                                        "cannot coerce '{}' to '{}'",
                                        format_type(&he.ty, self.prog),
                                        format_type(&target, self.prog)
                                    ),
                                )
                                .with_code(codes::E_INVALID_CAST),
                            )?;
                            return Ok(err_expr(*span));
                        }
                    }
                }
                Ok(HirExpr {
                    kind: HirExprKind::Cast {
                        expr: Box::new(he),
                        kind: *kind,
                        target: target.clone(),
                    },
                    ty: target,
                    span: *span,
                })
            }
            Expr::Choose { arg, span } => {
                let elements = expected.map(|t| PType::Set(Box::new(t.clone())));
                if self.verif_mode {
                    self.diag.report(
                        Diagnostic::error(
                            *span,
                            "'choose' is not allowed in verification or pure expressions",
                        )
                        .with_code(codes::E_VERIF_TYPE),
                    )?;
                } else if self.owner_is_monitor() {
                    self.diag.report(
                        Diagnostic::error(
                            *span,
                            "'choose' is not allowed inside a spec/scenario monitor",
                        )
                        .with_code(codes::E_SPEC_PURITY),
                    )?;
                }
                if !self.verif_mode {
                    self.prog.funs[self.fid.0 as usize].caps.is_nondet = true;
                }
                match arg {
                    None => Ok(HirExpr {
                        kind: HirExprKind::Choose(None),
                        ty: PType::Bool,
                        span: *span,
                    }),
                    Some(sub) => {
                        let hs = self.check_expr_with(sub, elements.as_ref())?;
                        if hs.ty.is_error() {
                            return Ok(err_expr(*span));
                        }
                        let ty = match &hs.ty {
                            PType::Seq(t) | PType::Set(t) => (**t).clone(),
                            PType::Map(k, _) => (**k).clone(),
                            PType::Int => {
                                if let HirExprKind::Int(v) = hs.kind
                                    && v > 10000
                                {
                                    self.diag.report(
                                        Diagnostic::error(
                                            *span,
                                            format!(
                                                "choose({v}) exceeds the largest allowed argument, 10000"
                                            ),
                                        )
                                        .with_code(codes::E_INVALID_CHOOSE),
                                    )?;
                                    return Ok(err_expr(*span));
                                }
                                PType::Int
                            }
                            other => {
                                self.diag.report(
                                    Diagnostic::error(
                                        *span,
                                        format!(
                                            "'choose' argument must be int, seq, set, or map, found '{}'",
                                            format_type(other, self.prog)
                                        ),
                                    )
                                    .with_code(codes::E_INVALID_CHOOSE),
                                )?;
                                return Ok(err_expr(*span));
                            }
                        };
                        Ok(HirExpr {
                            kind: HirExprKind::Choose(Some(Box::new(hs))),
                            ty,
                            span: *span,
                        })
                    }
                }
            }
            // ---- Verification / PLean expressions ----
            Expr::Is { expr, kind, span } => {
                if !self.verif_mode {
                    self.diag.report(
                        Diagnostic::error(
                            *span,
                            "'is' expression is only allowed in verification specifications",
                        )
                        .with_code(codes::E_VERIF_TYPE),
                    )?;
                    let _ = self.check_expr(expr)?;
                    return Ok(err_expr(*span));
                }
                let he = self.check_expr(expr)?;
                if he.ty.is_error() {
                    return Ok(err_expr(*span));
                }
                let target = match &he.ty {
                    PType::Event | PType::EventInstance(_) => {
                        if let Some(&evid) = self.prog.event_by_name.get(&self.prog.full_name(kind))
                        {
                            self.prog
                                .index
                                .record_ref(SymbolRef::Event(evid), kind.span);
                            crate::hir::IsTarget::Event(evid)
                        } else {
                            self.diag.report(
                                Diagnostic::error(
                                    kind.span,
                                    format!("unknown event '{}' in 'is' expression", kind.as_str()),
                                )
                                .with_code(codes::E_VERIF_TYPE),
                            )?;
                            crate::hir::IsTarget::Unresolved(kind.name.clone())
                        }
                    }
                    PType::NamedMachine(mid) => {
                        let mid = *mid;
                        if let Some(&sid) = self.prog.machines[mid.0 as usize]
                            .state_by_name
                            .get(&kind.name)
                        {
                            self.prog
                                .index
                                .record_ref(SymbolRef::State(mid, sid), kind.span);
                            crate::hir::IsTarget::State(mid, sid)
                        } else if let Some(&m2) =
                            self.prog.machine_by_name.get(&self.prog.full_name(kind))
                        {
                            self.prog
                                .index
                                .record_ref(SymbolRef::Machine(m2), kind.span);
                            crate::hir::IsTarget::Machine(m2)
                        } else if let Some(&iid) =
                            self.prog.interface_by_name.get(&self.prog.full_name(kind))
                            && let Some(m2) = self.prog.interfaces[iid.0 as usize].implicit_machine
                        {
                            self.prog
                                .index
                                .record_ref(SymbolRef::Machine(m2), kind.span);
                            crate::hir::IsTarget::Machine(m2)
                        } else {
                            let machine = &self.prog.machines[mid.0 as usize];
                            let name = kind.as_str();
                            let error = Diagnostic::error(
                                kind.span,
                                format!(
                                    "unknown state or machine '{name}' for '{}' in 'is' expression",
                                    machine.name
                                ),
                            )
                            .with_code(codes::E_VERIF_TYPE);
                            let states = machine.states.iter().map(|s| s.name.as_str());
                            let state = name.rsplit_once('.').map_or(name, |(_, state)| state);
                            self.diag
                                .report(if machine.state_by_name.contains_key(state) {
                                    error.with_help(format!(
                                        "write `is {state}`: the variable is a '{}' already",
                                        machine.name
                                    ))
                                } else {
                                    crate::with_did_you_mean(error, state, states)
                                })?;
                            crate::hir::IsTarget::Unresolved(kind.name.clone())
                        }
                    }
                    PType::Machine | PType::Interface(_) => {
                        if let Some(&mid) =
                            self.prog.machine_by_name.get(&self.prog.full_name(kind))
                        {
                            self.prog
                                .index
                                .record_ref(SymbolRef::Machine(mid), kind.span);
                            crate::hir::IsTarget::Machine(mid)
                        } else if let Some(&iid) =
                            self.prog.interface_by_name.get(&self.prog.full_name(kind))
                            && let Some(mid) = self.prog.interfaces[iid.0 as usize].implicit_machine
                        {
                            self.prog
                                .index
                                .record_ref(SymbolRef::Machine(mid), kind.span);
                            crate::hir::IsTarget::Machine(mid)
                        } else {
                            let ty = format_type(&he.ty, self.prog);
                            let error = Diagnostic::error(
                                kind.span,
                                format!("a value of type '{ty}' cannot be '{}'", kind.as_str()),
                            )
                            .with_code(codes::E_VERIF_TYPE);
                            let name = kind.as_str();
                            let state = name.rsplit_once('.').map_or(name, |(_, state)| state);
                            let has_state = |m: &&crate::hir::HirMachine| {
                                m.state_by_name.contains_key(state)
                                    && (state == name || name == format!("{}.{state}", m.name))
                            };
                            let machines = self.prog.machines.iter().filter(|m| !m.is_monitor());
                            let names = machines.clone().map(|m| m.name.as_str());
                            self.diag
                                .report(match machines.clone().find(has_state) {
                                    Some(m) => error.with_help(format!(
                                        "{} is a state of '{1}'; a variable of type '{1}' can be asked for it",
                                        if state == name { "it" } else { state },
                                        m.name
                                    )),
                                    None => crate::with_did_you_mean(error, kind.as_str(), names),
                                })?;
                            crate::hir::IsTarget::Unresolved(kind.name.clone())
                        }
                    }
                    other => {
                        self.diag.report(
                            Diagnostic::error(
                                he.span,
                                format!(
                                    "'is' left operand must be an event or machine, found '{}'",
                                    format_type(other, self.prog)
                                ),
                            )
                            .with_code(codes::E_VERIF_TYPE),
                        )?;
                        crate::hir::IsTarget::Unresolved(kind.name.clone())
                    }
                };
                Ok(HirExpr {
                    kind: HirExprKind::Is {
                        expr: Box::new(he),
                        target,
                    },
                    ty: PType::Bool,
                    span: *span,
                })
            }
            Expr::Targets { expr, target, span } => {
                match self.message_and_machine(expr, "targets", target, *span)? {
                    Some([expr, target]) => Ok(HirExpr {
                        kind: HirExprKind::Targets { expr, target },
                        ty: PType::Bool,
                        span: *span,
                    }),
                    None => Ok(err_expr(*span)),
                }
            }
            Expr::SentBy { expr, sender, span } => {
                match self.message_and_machine(expr, "sentBy", sender, *span)? {
                    Some([expr, sender]) => Ok(HirExpr {
                        kind: HirExprKind::SentBy { expr, sender },
                        ty: PType::Bool,
                        span: *span,
                    }),
                    None => Ok(err_expr(*span)),
                }
            }
            Expr::Inflight(inner, sp) => {
                if !self.verif_mode {
                    self.diag.report(
                        Diagnostic::error(
                            *sp,
                            "'inflight' expression is only allowed in verification specifications",
                        )
                        .with_code(codes::E_VERIF_TYPE),
                    )?;
                    let _ = self.check_expr(inner)?;
                    return Ok(err_expr(*sp));
                }
                let hi = self.check_expr(inner)?;
                if !hi.ty.is_error() && !matches!(hi.ty, PType::Event | PType::EventInstance(_)) {
                    self.diag.report(
                        Diagnostic::error(
                            hi.span,
                            format!(
                                "'inflight' requires an event instance, found '{}'",
                                format_type(&hi.ty, self.prog)
                            ),
                        )
                        .with_code(codes::E_VERIF_TYPE),
                    )?;
                }
                Ok(HirExpr {
                    kind: HirExprKind::Inflight(Box::new(hi)),
                    ty: PType::Bool,
                    span: *sp,
                })
            }
            Expr::Sent(inner, sp) => {
                if !self.verif_mode {
                    self.diag.report(
                        Diagnostic::error(
                            *sp,
                            "'sent' expression is only allowed in verification specifications",
                        )
                        .with_code(codes::E_VERIF_TYPE),
                    )?;
                    let _ = self.check_expr(inner)?;
                    return Ok(err_expr(*sp));
                }
                let hi = self.check_expr(inner)?;
                if !hi.ty.is_error() && !matches!(hi.ty, PType::Event | PType::EventInstance(_)) {
                    self.diag.report(
                        Diagnostic::error(
                            hi.span,
                            format!(
                                "'sent' requires an event instance, found '{}'",
                                format_type(&hi.ty, self.prog)
                            ),
                        )
                        .with_code(codes::E_VERIF_TYPE),
                    )?;
                }
                Ok(HirExpr {
                    kind: HirExprKind::Sent(Box::new(hi)),
                    ty: PType::Bool,
                    span: *sp,
                })
            }
            Expr::Received(inner, sp) => {
                if !self.verif_mode {
                    if self.has_callable("received") {
                        let callee_id = Ident::new(SmolStr::new_static("received"), *sp);
                        return self.check_call_expr(
                            &callee_id,
                            std::slice::from_ref(inner.as_ref()),
                            *sp,
                        );
                    }
                    self.diag.report(
                        Diagnostic::error(
                            *sp,
                            "'received' expression is only allowed in verification specifications",
                        )
                        .with_code(codes::E_VERIF_TYPE),
                    )?;
                    let _ = self.check_expr(inner)?;
                    return Ok(err_expr(*sp));
                }
                let hi = self.check_expr(inner)?;
                if !hi.ty.is_error() && !matches!(hi.ty, PType::Event | PType::EventInstance(_)) {
                    self.diag.report(
                        Diagnostic::error(
                            hi.span,
                            format!(
                                "'received' requires an event instance, found '{}'",
                                format_type(&hi.ty, self.prog)
                            ),
                        )
                        .with_code(codes::E_VERIF_TYPE),
                    )?;
                }
                Ok(HirExpr {
                    kind: HirExprKind::Received(Box::new(hi)),
                    ty: PType::Bool,
                    span: *sp,
                })
            }
            Expr::Unsent(inner, sp) => {
                if !self.verif_mode {
                    if self.has_callable("unsent") {
                        let callee_id = Ident::new(SmolStr::new_static("unsent"), *sp);
                        return self.check_call_expr(
                            &callee_id,
                            std::slice::from_ref(inner.as_ref()),
                            *sp,
                        );
                    }
                    self.diag.report(
                        Diagnostic::error(
                            *sp,
                            "'unsent' expression is only allowed in verification specifications",
                        )
                        .with_code(codes::E_VERIF_TYPE),
                    )?;
                    let _ = self.check_expr(inner)?;
                    return Ok(err_expr(*sp));
                }
                let hi = self.check_expr(inner)?;
                if !hi.ty.is_error() && !matches!(hi.ty, PType::Event | PType::EventInstance(_)) {
                    self.diag.report(
                        Diagnostic::error(
                            hi.span,
                            format!(
                                "'unsent' requires an event instance, found '{}'",
                                format_type(&hi.ty, self.prog)
                            ),
                        )
                        .with_code(codes::E_VERIF_TYPE),
                    )?;
                }
                Ok(HirExpr {
                    kind: HirExprKind::Unsent(Box::new(hi)),
                    ty: PType::Bool,
                    span: *sp,
                })
            }
            Expr::StateOf(inner, sp) => {
                if !self.verif_mode {
                    if self.has_callable("stateOf") {
                        let callee_id = Ident::new(SmolStr::new_static("stateOf"), *sp);
                        return self.check_call_expr(
                            &callee_id,
                            std::slice::from_ref(inner.as_ref()),
                            *sp,
                        );
                    }
                    self.diag.report(
                        Diagnostic::error(
                            *sp,
                            "'stateOf' expression is only allowed in verification specifications",
                        )
                        .with_code(codes::E_VERIF_TYPE),
                    )?;
                    let _ = self.check_expr(inner)?;
                    return Ok(err_expr(*sp));
                }
                let hi = self.check_expr(inner)?;
                if !hi.ty.is_error() && !is_assignable_from(&PType::Machine, &hi.ty, self.prog) {
                    self.diag.report(
                        Diagnostic::error(
                            hi.span,
                            format!(
                                "'stateOf' requires a machine reference, found '{}'",
                                format_type(&hi.ty, self.prog)
                            ),
                        )
                        .with_code(codes::E_VERIF_TYPE),
                    )?;
                }
                Ok(HirExpr {
                    kind: HirExprKind::StateOf(Box::new(hi)),
                    ty: PType::Int,
                    span: *sp,
                })
            }
            Expr::NewSends { binder, body, span } => {
                if !self.verif_mode {
                    self.diag.report(
                        Diagnostic::error(
                            *span,
                            "'new_sends' expression is only allowed in verification specifications",
                        )
                        .with_code(codes::E_VERIF_TYPE),
                    )?;
                    return Ok(err_expr(*span));
                }
                check_constant_collision(binder, QUANTIFIED, self.prog, self.diag)?;
                let vid = alloc_var(
                    self.prog,
                    binder.name.clone(),
                    PType::Event,
                    false,
                    VarRole::QuantBinder,
                    None,
                    binder.span,
                );
                let mut frame = FxHashMap::default();
                frame.insert(binder.name.clone(), vid);
                self.quant_binders.push(frame);
                let hb = self.check_expr(body)?;
                self.quant_binders.pop();
                if !hb.ty.is_error() && !is_same_type(&hb.ty, &PType::Bool, self.prog) {
                    self.diag.report(
                        Diagnostic::error(
                            hb.span,
                            format!(
                                "'new_sends' body must be bool, found '{}'",
                                format_type(&hb.ty, self.prog)
                            ),
                        )
                        .with_code(codes::E_VERIF_TYPE),
                    )?;
                }
                Ok(HirExpr {
                    kind: HirExprKind::NewSends {
                        binder: vid,
                        body: Box::new(hb),
                    },
                    ty: PType::Bool,
                    span: *span,
                })
            }
            Expr::Quant {
                kind,
                diff,
                binders,
                body,
                span,
            } => self.check_quant(*kind, *diff, binders, body, *span),
            Expr::Build {
                is_seq,
                element,
                binder,
                cond,
                span,
            } => self.check_build(*is_seq, element, binder, cond.as_deref(), expected, *span),
            Expr::Error(sp) => Ok(err_expr(*sp)),
        }
    }

    /// The two sides of `e targets m` or `e sentBy m`.
    fn message_and_machine(
        &mut self,
        message: &Expr,
        word: &str,
        machine: &Expr,
        span: Span,
    ) -> Result<Option<[Box<HirExpr>; 2]>, StrictAbort> {
        let e = self.check_expr(message)?;
        let m = self.check_expr(machine)?;
        let mut wrong = |span: Span, text: String| {
            (self.diag).report(Diagnostic::error(span, text).with_code(codes::E_VERIF_TYPE))
        };
        if !self.verif_mode {
            let text = format!("'{word}' is only allowed in verification specifications");
            wrong(span, text)?;
            return Ok(None);
        }
        if !e.ty.is_error() && !matches!(e.ty, PType::Event | PType::EventInstance(_)) {
            let ty = format_type(&e.ty, self.prog);
            let text = format!("'{word}' needs a message on its left, found '{ty}'");
            wrong(e.span, text)?;
        }
        if !m.ty.is_error() && !is_assignable_from(&PType::Machine, &m.ty, self.prog) {
            let ty = format_type(&m.ty, self.prog);
            let text = format!("'{word}' needs a machine on its right, found '{ty}'");
            wrong(m.span, text)?;
        }
        Ok(Some([e, m].map(Box::new)))
    }

    fn has_callable(&self, name: &str) -> bool {
        self.prog.pure_by_name.contains_key(name)
            || self.owner.is_some_and(|mid| {
                self.prog.machines[mid.0 as usize]
                    .fun_by_name
                    .contains_key(name)
            })
            || self.prog.global_fun_by_name.contains_key(name)
    }

    fn over_uses_verif_syntax(&self, over: &ForOver) -> bool {
        match over {
            ForOver::Collection(e) => self.expr_uses_verif_syntax(e),
            ForOver::Range(lo, hi) => {
                self.expr_uses_verif_syntax(lo) || self.expr_uses_verif_syntax(hi)
            }
        }
    }

    fn expr_uses_verif_syntax(&self, expr: &Expr) -> bool {
        match expr {
            Expr::Is { .. }
            | Expr::Targets { .. }
            | Expr::SentBy { .. }
            | Expr::Inflight(_, _)
            | Expr::Sent(_, _)
            | Expr::NewSends { .. } => true,
            Expr::Quant { binders, body, .. } => {
                let typed = |b: &QuantBinder| match b {
                    QuantBinder::Typed(_) => true,
                    QuantBinder::In(b) => self.over_uses_verif_syntax(&b.over),
                };
                binders.iter().any(typed) || self.expr_uses_verif_syntax(body)
            }
            Expr::Build {
                element,
                binder,
                cond,
                ..
            } => {
                self.over_uses_verif_syntax(&binder.over)
                    || (cond.iter().chain([element])).any(|e| self.expr_uses_verif_syntax(e))
            }
            Expr::Received(inner, _) => {
                !self.has_callable("received") || self.expr_uses_verif_syntax(inner)
            }
            Expr::Unsent(inner, _) => {
                !self.has_callable("unsent") || self.expr_uses_verif_syntax(inner)
            }
            Expr::StateOf(inner, _) => {
                !self.has_callable("stateOf") || self.expr_uses_verif_syntax(inner)
            }
            Expr::Binary { op, lhs, rhs, .. } => {
                *op == BinOp::Precedes
                    || self.expr_uses_verif_syntax(lhs)
                    || self.expr_uses_verif_syntax(rhs)
            }
            Expr::Unary { expr: e, .. }
            | Expr::FieldAccess { base: e, .. }
            | Expr::TupleAccess { base: e, .. }
            | Expr::Keys(e, _)
            | Expr::Values(e, _)
            | Expr::Sizeof(e, _)
            | Expr::Cast { expr: e, .. } => self.expr_uses_verif_syntax(e),
            Expr::Index { base, index, .. } => {
                self.expr_uses_verif_syntax(base) || self.expr_uses_verif_syntax(index)
            }
            Expr::Tuple(es, _)
            | Expr::Seq(es, _)
            | Expr::Set(es, _)
            | Expr::Format { args: es, .. }
            | Expr::New { args: es, .. }
            | Expr::Call { args: es, .. } => es.iter().any(|e| self.expr_uses_verif_syntax(e)),
            Expr::NamedTuple(fs, _) => fs.iter().any(|(_, e)| self.expr_uses_verif_syntax(e)),
            Expr::With { base, fields, .. } => {
                self.expr_uses_verif_syntax(base)
                    || fields.iter().any(|(_, e)| self.expr_uses_verif_syntax(e))
            }
            Expr::If {
                cond, then, other, ..
            } => [cond, then, other]
                .into_iter()
                .any(|e| self.expr_uses_verif_syntax(e)),
            Expr::Map(pairs, _) => pairs
                .iter()
                .any(|(k, v)| self.expr_uses_verif_syntax(k) || self.expr_uses_verif_syntax(v)),
            Expr::MethodCall { base, args, .. } => {
                self.expr_uses_verif_syntax(base)
                    || args.iter().any(|e| self.expr_uses_verif_syntax(e))
            }
            Expr::Choose { arg: Some(e), .. } => self.expr_uses_verif_syntax(e),
            Expr::Ident(_)
            | Expr::Bool(_, _)
            | Expr::Int(_, _)
            | Expr::Float(_, _)
            | Expr::Null(_)
            | Expr::String(_, _)
            | Expr::This(_)
            | Expr::Halt(_)
            | Expr::Nondet(_)
            | Expr::FairNondet(_)
            | Expr::Default(_, _)
            | Expr::Choose { arg: None, .. }
            | Expr::Error(_) => false,
        }
    }

    fn check_call_expr(
        &mut self,
        name: &Ident,
        args: &[Expr],
        span: Span,
    ) -> Result<HirExpr, StrictAbort> {
        if let Some(value) = self.built_in_function(name, args, span)? {
            return Ok(value);
        }
        // FunCallArgErrors rule: ALWAYS visit args BEFORE lookup!
        let hargs = self.check_call_values(name, args)?;
        if let Some(&pid) = self.prog.pure_by_name.get(&self.prog.full_name(name)) {
            self.prog.index.record_ref(SymbolRef::Pure(pid), name.span);
            let params = self.prog.pures[pid.0 as usize].params.clone();
            let ret = self.prog.pures[pid.0 as usize].ret.clone();
            if params.len() != hargs.len() {
                self.diag.report(
                    Diagnostic::error(
                        span,
                        format!(
                            "incorrect argument count for pure function '{}': expected {}, found {}",
                            name.as_str(),
                            params.len(),
                            hargs.len()
                        ),
                    )
                    .with_code(codes::E_ARITY_MISMATCH),
                )?;
            } else {
                for (&pvid, arg) in params.iter().zip(hargs.iter()) {
                    let pty = self.prog.vars[pvid.0 as usize].ty.clone();
                    self.check_assignable(&pty, &arg.ty, arg.span)?;
                }
            }
            return Ok(HirExpr {
                kind: HirExprKind::PureCall {
                    pure: pid,
                    args: hargs,
                },
                ty: ret,
                span,
            });
        }
        let Some(callee) = self.lookup_fun(name) else {
            let fun_cands = self
                .prog
                .pure_by_name
                .keys()
                .chain(self.prog.global_fun_by_name.keys())
                .chain(
                    self.owner
                        .into_iter()
                        .flat_map(|mid| self.prog.machines[mid.0 as usize].fun_by_name.keys()),
                )
                .map(SmolStr::as_str);
            self.diag.report(self.undefined_function(name, fun_cands))?;
            return Ok(err_expr(span));
        };
        if self.verif_mode {
            self.diag.report(
                Diagnostic::error(
                    span,
                    format!(
                        "verification or pure expression cannot call non-pure function '{}'",
                        name.as_str()
                    ),
                )
                .with_code(codes::E_PURE_ERROR),
            )?;
            return Ok(err_expr(span));
        }
        self.record_callee(callee);
        self.check_call_args(callee, &hargs, span)?;
        let ret = self.prog.funs[callee.0 as usize].ret.clone();
        Ok(HirExpr {
            kind: HirExprKind::Call {
                fun: callee,
                args: hargs,
            },
            ty: ret,
            span,
        })
    }

    fn check_call_args(
        &mut self,
        callee: FunId,
        args: &[HirExpr],
        span: Span,
    ) -> Result<(), StrictAbort> {
        let params = self.prog.funs[callee.0 as usize].params.clone();
        if params.len() != args.len() {
            self.diag.report(
                Diagnostic::error(
                    span,
                    format!(
                        "incorrect argument count for '{}': expected {}, found {}",
                        self.prog.funs[callee.0 as usize].name,
                        params.len(),
                        args.len()
                    ),
                )
                .with_code(codes::E_ARITY_MISMATCH),
            )?;
            return Ok(());
        }
        for (&pvid, arg) in params.iter().zip(args.iter()) {
            let pty = self.prog.vars[pvid.0 as usize].ty.clone();
            self.check_assignable(&pty, &arg.ty, arg.span)?;
        }
        Ok(())
    }
}

pub(crate) fn undeclared_send(
    prog: &Program,
    mid: MachineId,
    eid: EventId,
    span: Span,
) -> Diagnostic {
    Diagnostic::error(
        span,
        format!(
            "machine '{}' sends event '{}' which is not in its sends list",
            prog.machines[mid.0 as usize].name, prog.events[eid.0 as usize].name
        ),
    )
    .with_code(codes::E_UNDECLARED_SEND)
}

/// What stands in the brackets of `c[k]`, and what `c` holds.
fn key_and_element(collection: &PType) -> (Option<&PType>, Option<&PType>) {
    match collection {
        PType::Seq(t) => (Some(&PType::Int), Some(t)),
        PType::Set(t) => (Some(t), Some(t)),
        PType::Map(k, v) => (Some(k), Some(v)),
        _ => (None, None),
    }
}

/// What `x in c` compares `x` with.
fn element_of(c: &PType) -> Option<&PType> {
    match c {
        PType::Seq(t) | PType::Set(t) | PType::Map(t, _) => Some(t),
        _ => None,
    }
}

pub(crate) fn assign_var(vid: VarId, ty: PType, rhs: HirExpr, name: Span, span: Span) -> HirStmt {
    HirStmt::Assign {
        lhs: HirLValue {
            kind: HirLValueKind::Var(vid),
            ty,
            span: name,
        },
        rhs,
        span,
    }
}

pub(crate) fn err_expr(span: Span) -> HirExpr {
    HirExpr {
        kind: HirExprKind::Error,
        ty: PType::Error,
        span,
    }
}

pub(crate) fn is_null_event_expr(e: &HirExpr) -> bool {
    matches!(
        e.kind,
        HirExprKind::Null | HirExprKind::EventRef(EVENT_NULL)
    )
}

fn surely_returns_slice(stmts: &[HirStmt], funs: &[HirFun]) -> bool {
    stmts.iter().any(|s| surely_returns(s, funs))
}

fn surely_returns(stmt: &HirStmt, funs: &[HirFun]) -> bool {
    match stmt {
        HirStmt::Block(stmts, _) => surely_returns_slice(stmts, funs),
        HirStmt::If {
            then_branch,
            else_branch: Some(eb),
            ..
        } => surely_returns(then_branch, funs) && surely_returns(eb, funs),
        HirStmt::Return { .. } => true,
        HirStmt::Assert { cond, .. } | HirStmt::Assume { cond, .. } => {
            matches!(cond.kind, HirExprKind::Bool(false))
        }
        HirStmt::Receive { cases, .. } => {
            !cases.is_empty()
                && cases
                    .iter()
                    .all(|c| surely_returns_slice(&funs[c.handler.0 as usize].body, funs))
        }
        _ => false,
    }
}

/// Exact port of P's `PrintStmtNumArgs` placeholder validator.
/// Returns `None` on malformed `{`/`}` syntax, or `Some(max_arg_index + 1)` (0 if no placeholders).
pub fn format_num_args(message: &str) -> Option<usize> {
    let bytes = message.as_bytes();
    let mut max = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'{' {
            i += 1;
            if i >= bytes.len() {
                return None;
            }
            if bytes[i] == b'{' {
                i += 1;
                continue;
            }
            let mut cur = 0usize;
            let mut saw_digit = false;
            while i < bytes.len() && bytes[i] != b'}' {
                if !bytes[i].is_ascii_digit() {
                    return None;
                }
                saw_digit = true;
                cur = cur
                    .checked_mul(10)?
                    .checked_add((bytes[i] - b'0') as usize)?;
                i += 1;
            }
            if !saw_digit || i >= bytes.len() {
                return None;
            }
            max = max.max(cur + 1);
            i += 1;
        } else if bytes[i] == b'}' {
            i += 1;
            if i >= bytes.len() || bytes[i] != b'}' {
                return None;
            }
            i += 1;
        } else {
            i += 1;
        }
    }
    Some(max)
}
