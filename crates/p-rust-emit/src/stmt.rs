//! Core P IR statement & function body lowering to `#![forbid(unsafe_code)]` Rust.

use std::collections::{BTreeMap, BTreeSet};

use p_ir::p_sema::hir::{
    EVENT_HALT, EVENT_NULL, HirExpr, HirExprKind, HirLValue, HirLValueKind, HirStmt, StateId, VarId,
};
use p_ir::p_sema::ty::PType;
use p_ir::{CoreProgram, IrFun, IrPure};

use crate::expr::{
    EmitCtx, EmitLog, coerce_expr_with_reg, emit_event_construction, emit_expr, emit_fun_call_expr,
    emit_new_machine, emit_payload_expr, expr_has_effects, expr_uses_ghost_or_verif,
};
use crate::types::{
    RustTypeRegistry, claim_unique, event_expr_is_ghost, lvalue_is_ghost, sanitize_ident,
};
use crate::writer::RustWriter;

/// Builds a collision-free local variable name map for a function's params, ret_var, and locals.
pub(crate) fn build_local_names(
    core: &CoreProgram,
    params: &[VarId],
    ret_var: Option<VarId>,
    locals: &[VarId],
) -> BTreeMap<VarId, String> {
    let mut used = BTreeSet::new();
    for reserved in ["self", "effects"] {
        used.insert(reserved.to_string());
    }
    let mut map = BTreeMap::new();
    let mut alloc = |vid: VarId| {
        if let Some(v) = core.vars.get(vid.0 as usize)
            && !v.is_ghost
        {
            let name = claim_unique(&mut used, &sanitize_ident(&v.name));
            map.insert(vid, name);
        }
    };
    for &p in params {
        alloc(p);
    }
    if let Some(rv) = ret_var {
        alloc(rv);
    }
    for &l in locals {
        alloc(l);
    }
    map
}

/// Emits a top-level executable `pure` function inside `types.rs`.
pub(crate) fn emit_pure_fun(
    w: &mut RustWriter,
    core: &CoreProgram,
    reg: &RustTypeRegistry,
    p: &IrPure,
    log: &mut EmitLog,
) {
    let fname = reg
        .pure_fun_names
        .get(&p.id)
        .cloned()
        .unwrap_or_else(|| format!("p_pure_{}", p.id.0));
    let local_names = build_local_names(core, &p.params, None, &[]);
    let param_list: Vec<String> = p
        .params
        .iter()
        .filter_map(|&vid| {
            let v = core.vars.get(vid.0 as usize)?;
            let pname = local_names.get(&vid)?;
            Some(format!("mut {pname}: {}", reg.format_ptype(&v.ty, false)))
        })
        .collect();
    let ret_ty_str = reg.format_ptype(&p.ret, false);

    w.block(
        &format!(
            "pub fn {fname}({}) -> std::result::Result<{ret_ty_str}, StepError>",
            param_list.join(", ")
        ),
        |w| {
            if let Some(body) = &p.body {
                let mut ctx = EmitCtx {
                    core,
                    reg,
                    qualify_types: false,
                    current_machine: None,
                    is_monitor: false,
                    has_effects: false,
                    flow_enum: None,
                    goto_enum: None,
                    field_names: BTreeMap::new(),
                    method_names: BTreeMap::new(),
                    local_names,
                    ret_var: None,
                    ret_ty: p.ret.clone(),
                    tmp_counter: 0,
                    log,
                };
                let expr_code = emit_expr(&mut ctx, body, Some(&p.ret));
                w.writeln(&format!("std::result::Result::Ok({expr_code})"));
            } else {
                log.unsupported(
                    p.span,
                    format_args!(
                        "'{}', a {}",
                        p.name,
                        match p.is_const {
                            true => "constant without a value",
                            false => "`pure` function without a body",
                        }
                    ),
                    HELP_BODY,
                );
                w.writeln(&format!(
                    "std::result::Result::Ok({})",
                    reg.default_expr(&p.ret, false)
                ));
            }
        },
    );
}

/// Emits a top-level global P function inside `types.rs`.
pub(crate) fn emit_global_fun(
    w: &mut RustWriter,
    core: &CoreProgram,
    reg: &RustTypeRegistry,
    f: &IrFun,
    log: &mut EmitLog,
) {
    let fname = reg
        .global_fun_names
        .get(&f.id)
        .cloned()
        .unwrap_or_else(|| format!("p_fn_{}", f.id.0));
    let local_names = build_local_names(core, &f.params, f.ret_var, &f.locals);
    let mut param_list: Vec<String> = f
        .params
        .iter()
        .filter_map(|&vid| {
            let v = core.vars.get(vid.0 as usize)?;
            if v.is_ghost {
                return None;
            }
            let pname = local_names.get(&vid)?;
            Some(format!("mut {pname}: {}", reg.format_ptype(&v.ty, false)))
        })
        .collect();
    param_list.push("effects: &mut Outbox<'_>".to_string());
    let ret_ty_str = reg.format_ptype(&f.ret, false);

    w.block(
        &format!(
            "pub fn {fname}({}) -> std::result::Result<{ret_ty_str}, StepError>",
            param_list.join(", ")
        ),
        |w| {
            if f.is_foreign {
                log.unsupported(
                    f.span,
                    format_args!("the foreign function '{}'", f.name),
                    HELP_BODY,
                );
                w.writeln(&format!(
                    "std::result::Result::Ok({})",
                    reg.default_expr(&f.ret, false)
                ));
                return;
            }
            let mut ctx = EmitCtx {
                core,
                reg,
                qualify_types: false,
                current_machine: None,
                is_monitor: false,
                has_effects: true,
                flow_enum: None,
                goto_enum: None,
                field_names: BTreeMap::new(),
                method_names: BTreeMap::new(),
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

pub(crate) const HELP_BODY: &str = "write its body in P, or export only the machines and specs that do not call it (`--machine <name>`, `--machines-only`)";

/// Emits the interior of a P function body (declaring `ret_var` and non-ghost `locals`,
/// lowering all statements, and emitting the fall-through return value).
pub(crate) fn emit_fun_body(w: &mut RustWriter, ctx: &mut EmitCtx<'_>, f: &IrFun) {
    // 1. Optional named return variable (`fun foo() -> (res: int)`).
    if let Some(rv) = f.ret_var
        && let Some(v) = ctx.core.vars.get(rv.0 as usize)
        && !v.is_ghost
        && let Some(rname) = ctx.local_names.get(&rv)
    {
        let ty = ctx.reg.format_ptype(&v.ty, ctx.qualify_types);
        let def = ctx.reg.default_expr(&v.ty, ctx.qualify_types);
        w.writeln(&format!("let mut {rname}: {ty} = {def};"));
    }

    // 2. Non-ghost local variables initialized to P defaults.
    for &lvid in &f.locals {
        if let Some(v) = ctx.core.vars.get(lvid.0 as usize)
            && !v.is_ghost
            && let Some(lname) = ctx.local_names.get(&lvid)
        {
            let ty = ctx.reg.format_ptype(&v.ty, ctx.qualify_types);
            let def = ctx.reg.default_expr(&v.ty, ctx.qualify_types);
            w.writeln(&format!("let mut {lname}: {ty} = {def};"));
        }
    }

    // 3. Body statements.
    for stmt in &f.body {
        emit_stmt(w, ctx, stmt);
    }

    // 4. Fall-through return value.
    let fallthrough = fallthrough_value_expr(ctx);
    if let Some(flow) = &ctx.flow_enum {
        w.writeln(&format!(
            "std::result::Result::Ok({flow}::Done({fallthrough}))"
        ));
    } else {
        w.writeln(&format!("std::result::Result::Ok({fallthrough})"));
    }
}

fn fallthrough_value_expr(ctx: &EmitCtx<'_>) -> String {
    if let Some(rv) = ctx.ret_var
        && let Some(rname) = ctx.local_names.get(&rv)
    {
        return rname.clone();
    }
    if matches!(ctx.ret_ty, PType::Null | PType::Error) {
        "()".to_string()
    } else {
        ctx.reg.default_expr(&ctx.ret_ty, ctx.qualify_types)
    }
}

pub(crate) fn emit_stmt(w: &mut RustWriter, ctx: &mut EmitCtx<'_>, stmt: &HirStmt) {
    let pfx = ctx.types_prefix();
    let err = ctx.step_err();
    match stmt {
        HirStmt::Block(ss, _) => {
            w.block("", |w| {
                for s in ss {
                    emit_stmt(w, ctx, s);
                }
            });
        }
        // Only tests define something, and the function itself is refused.
        HirStmt::Define(_) => {}
        HirStmt::Assert { cond, msg, .. } => {
            emit_check(
                w,
                ctx,
                cond,
                msg.as_ref(),
                "AssertionFailed",
                "assertion failed",
            );
        }
        HirStmt::Assume { cond, msg, span } => {
            if ctx.is_monitor {
                ctx.log.assume_in_spec(*span);
            }
            ctx.log.assumes.push(*span);
            emit_check(
                w,
                ctx,
                cond,
                msg.as_ref(),
                "AssumptionFailed",
                "assumption failed",
            );
        }
        HirStmt::Print { msg, .. } => {
            let m = emit_expr(ctx, msg, Some(&PType::String));
            if ctx.has_effects {
                let eff = ctx.next_tmp("eff");
                w.writeln(&format!(
                    "{{ let {eff} = {pfx}Effect::Print({m}); effects.push({eff}); }}"
                ));
            } else {
                w.writeln(&format!("let _ = {m};"));
            }
        }
        HirStmt::Return { value, .. } => {
            let val_expr = match value {
                Some(v) => emit_expr(ctx, v, Some(&ctx.ret_ty.clone())),
                None => fallthrough_value_expr(ctx),
            };
            if let Some(flow) = &ctx.flow_enum {
                w.writeln(&format!(
                    "return std::result::Result::Ok({flow}::Done({val_expr}));"
                ));
            } else {
                w.writeln(&format!("return std::result::Result::Ok({val_expr});"));
            }
        }
        HirStmt::Break(_) => {
            w.writeln("break;");
        }
        HirStmt::Continue(_) => {
            w.writeln("continue;");
        }
        HirStmt::Assign { lhs, rhs, .. } => {
            if lvalue_is_ghost(ctx.core, lhs) {
                return;
            }
            emit_lvalue_assign(w, ctx, lhs, rhs);
        }
        HirStmt::Insert {
            lhs, index, value, ..
        } => {
            if lvalue_is_ghost(ctx.core, lhs) {
                return;
            }
            emit_lvalue_insert(w, ctx, lhs, index, value);
        }
        HirStmt::Add { lhs, value, .. } => {
            if lvalue_is_ghost(ctx.core, lhs) {
                return;
            }
            emit_lvalue_add(w, ctx, lhs, value);
        }
        HirStmt::Remove { lhs, key, .. } => {
            if lvalue_is_ghost(ctx.core, lhs) {
                return;
            }
            emit_lvalue_remove(w, ctx, lhs, key);
        }
        HirStmt::While { cond, body, .. } => {
            let c = emit_expr(ctx, cond, Some(&PType::Bool));
            w.block(&format!("while {c}"), |w| {
                emit_stmt(w, ctx, body);
            });
        }
        HirStmt::Foreach {
            item,
            collection,
            body,
            ..
        } => {
            let Some(item_var) = ctx.core.vars.get(item.0 as usize) else {
                return;
            };
            if item_var.is_ghost {
                return;
            }
            let item_ty = item_var.ty.clone();
            let Some(item_place) = ctx.var_place(*item) else {
                return;
            };
            let coll_code = emit_expr(ctx, collection, None);
            let elem_ty = match &collection.ty {
                PType::Map(k, _) => Some(k.as_ref()),
                PType::Seq(t) | PType::Set(t) => Some(t.as_ref()),
                _ => None,
            };
            let iter_expr = match &collection.ty {
                PType::Map(_, _) => {
                    format!("({coll_code}).keys().cloned().collect::<std::vec::Vec<_>>()")
                }
                _ => format!("({coll_code}).into_iter().collect::<std::vec::Vec<_>>()"),
            };
            let item_tmp = ctx.next_tmp("item");
            let assigned_val = if let Some(et) = elem_ty {
                coerce_expr_with_reg(
                    ctx.reg,
                    ctx.qualify_types,
                    item_tmp.clone(),
                    et,
                    &item_ty,
                    &mut ctx.tmp_counter,
                )
            } else {
                item_tmp.clone()
            };
            w.block(&format!("for {item_tmp} in {iter_expr}"), |w| {
                w.writeln(&format!("{item_place} = {assigned_val};"));
                emit_stmt(w, ctx, body);
            });
        }
        HirStmt::If {
            cond,
            then_branch,
            else_branch,
            ..
        } => {
            let c = emit_expr(ctx, cond, Some(&PType::Bool));
            w.block(&format!("if {c}"), |w| {
                emit_stmt(w, ctx, then_branch);
            });
            if let Some(eb) = else_branch {
                w.block("else", |w| {
                    emit_stmt(w, ctx, eb);
                });
            }
        }
        HirStmt::Ctor {
            interface, args, ..
        } => {
            let new = emit_new_machine(ctx, *interface, args);
            let tmp = ctx.next_tmp("new");
            w.writeln(&format!("{{ let {tmp} = {new}; effects.create({tmp})?; }}"));
        }
        HirStmt::FunCall { fun, args, .. } => {
            let call = emit_fun_call_expr(ctx, *fun, args);
            w.writeln(&format!("let _ = {call};"));
        }
        HirStmt::Raise { event, args, .. } => {
            let ev = emit_event_construction(ctx, event, args);
            let ev_tmp = ctx.next_tmp("ev");
            w.block("", |w| {
                w.writeln(&format!("let {ev_tmp} = {ev};"));
                emit_event_check(w, ctx, event, &ev_tmp, "raise");
                if let Some(flow) = &ctx.flow_enum {
                    w.writeln(&format!(
                        "return std::result::Result::Ok({flow}::Raise({ev_tmp}));"
                    ));
                } else {
                    w.writeln(&format!(
                        "return std::result::Result::Err({err}::InvalidOperation(format!(\"cannot raise {{{ev_tmp}:?}} outside state handler\")));"
                    ));
                }
            });
        }
        HirStmt::Send {
            is_ghost,
            target,
            event,
            args,
            ..
        } => {
            if *is_ghost || event_expr_is_ghost(ctx.core, event) {
                return;
            }
            let t = emit_expr(ctx, target, Some(&PType::Machine));
            let ev = emit_event_construction(ctx, event, args);
            let t_tmp = ctx.next_tmp("target");
            let ev_tmp = ctx.next_tmp("ev");
            let eff_tmp = ctx.next_tmp("eff");
            w.block("", |w| {
                w.writeln(&format!("let {t_tmp} = {t};"));
                w.writeln(&format!("let {ev_tmp} = {ev};"));
                w.block(&format!("if {t_tmp} == {pfx}MachineId(0)"), |w| {
                    w.writeln(&format!(
                        "return std::result::Result::Err({err}::NullTarget);"
                    ));
                });
                emit_event_check(w, ctx, event, &ev_tmp, "send");
                if ctx.has_effects {
                    w.writeln(&format!(
                        "let {eff_tmp} = {pfx}Effect::Send {{ target: {t_tmp}, event: {ev_tmp} }};"
                    ));
                    w.writeln(&format!("effects.push({eff_tmp});"));
                }
            });
        }
        HirStmt::Announce {
            is_ghost,
            event,
            args,
            ..
        } => {
            if *is_ghost || event_expr_is_ghost(ctx.core, event) {
                return;
            }
            let ev = emit_event_construction(ctx, event, args);
            let ev_tmp = ctx.next_tmp("ev");
            let eff_tmp = ctx.next_tmp("eff");
            w.block("", |w| {
                w.writeln(&format!("let {ev_tmp} = {ev};"));
                emit_event_check(w, ctx, event, &ev_tmp, "announce");
                if ctx.has_effects {
                    w.writeln(&format!(
                        "let {eff_tmp} = {pfx}Effect::Announce {{ event: {ev_tmp} }};"
                    ));
                    w.writeln(&format!("effects.push({eff_tmp});"));
                }
            });
        }
        HirStmt::Goto { target, args, .. } => {
            emit_goto_stmt(w, ctx, *target, args);
        }
        HirStmt::Receive { span, .. } => {
            ctx.log.unsupported(
                *span,
                "`receive`, which waits inside a handler",
                HELP_RECEIVE,
            );
        }
        HirStmt::Empty(_) | HirStmt::Error(_) => {}
    }
}

const HELP_RECEIVE: &str = "wait in a state instead: go to a state that handles the event, and `defer` the others; or export only the machines that you need with `--machine <name>`";

/// Emits `assert` or `assume`. A check that reads ghost state or is for proofs only is left out,
/// as in the checker.
fn emit_check(
    w: &mut RustWriter,
    ctx: &mut EmitCtx<'_>,
    cond: &HirExpr,
    msg: Option<&HirExpr>,
    error_variant: &str,
    default_msg: &str,
) {
    if expr_uses_ghost_or_verif(ctx.core, cond) {
        return;
    }
    let err = ctx.step_err();
    let c = emit_expr(ctx, cond, Some(&PType::Bool));
    let m = match msg {
        Some(mexpr) if !expr_uses_ghost_or_verif(ctx.core, mexpr) => {
            emit_expr(ctx, mexpr, Some(&PType::String))
        }
        _ => format!("{default_msg:?}.to_string()"),
    };
    w.block(&format!("if !({c})"), |w| {
        w.writeln(&format!(
            "return std::result::Result::Err({err}::{error_variant}({m}));"
        ));
    });
}

/// Emits the check that an event held in a variable is not `null`, and for `announce` not `halt`.
fn emit_event_check(
    w: &mut RustWriter,
    ctx: &EmitCtx<'_>,
    event: &HirExpr,
    ev_tmp: &str,
    verb: &str,
) {
    let pfx = ctx.types_prefix();
    let err = ctx.step_err();
    let (may_be_null, may_be_halt) = match event.kind {
        HirExprKind::EventRef(eid) => (eid == EVENT_NULL, eid == EVENT_HALT),
        _ => (true, true),
    };
    let mut bad = Vec::new();
    if may_be_null {
        bad.push(("Null", "null"));
    }
    if may_be_halt && verb == "announce" {
        bad.push(("Halt", "halt"));
    }
    for (variant, name) in bad {
        w.block(&format!("if matches!({ev_tmp}, {pfx}Event::{variant})"), |w| {
            w.writeln(&format!(
                "return std::result::Result::Err({err}::InvalidOperation(\"cannot {verb} {name} event\".to_string()));"
            ));
        });
    }
}

fn emit_goto_stmt(w: &mut RustWriter, ctx: &mut EmitCtx<'_>, target: StateId, args: &[HirExpr]) {
    let err = ctx.step_err();
    let (Some(mid), Some(flow), Some(goto_enum)) = (
        ctx.current_machine,
        ctx.flow_enum.clone(),
        ctx.goto_enum.clone(),
    ) else {
        w.writeln(&format!(
            "return std::result::Result::Err({err}::InvalidOperation(\"goto outside state machine\".to_string()));"
        ));
        return;
    };
    let Some(state_name) = ctx.reg.state_names.get(&(mid, target)).cloned() else {
        return;
    };
    let entry_param_ty = state_entry_param_type(ctx.core, mid, target);
    if let Some(pty) = entry_param_ty {
        let payload = if args.is_empty() {
            ctx.reg.default_expr(&pty, ctx.qualify_types)
        } else if args.len() == 1 && !crate::expr::is_type_assignable(&pty, &args[0].ty) {
            let raw = emit_expr(ctx, &args[0], None);
            crate::expr::adapt_event_payload(
                ctx.reg,
                ctx.qualify_types,
                &raw,
                &args[0].ty,
                &pty,
                &mut ctx.tmp_counter,
            )
            .unwrap_or_else(|| emit_payload_expr(ctx, args, Some(&pty)))
        } else {
            emit_payload_expr(ctx, args, Some(&pty))
        };
        w.writeln(&format!(
            "return std::result::Result::Ok({flow}::Goto({goto_enum}::{state_name}({payload})));"
        ));
    } else {
        w.writeln(&format!(
            "return std::result::Result::Ok({flow}::Goto({goto_enum}::{state_name}));"
        ));
    }
}

/// Returns the non-ghost entry parameter `PType` of a machine's state, if any.
pub(crate) fn state_entry_param_type(
    core: &CoreProgram,
    mid: p_ir::p_sema::hir::MachineId,
    sid: StateId,
) -> Option<PType> {
    let m = core.machines.get(mid.0 as usize)?;
    let st = m.states.iter().find(|s| s.id == sid)?;
    let entry_fid = st.entry?;
    let entry_fn = core.funs.get(entry_fid.0 as usize)?;
    let &pvid = entry_fn.params.first()?;
    let pv = core.vars.get(pvid.0 as usize)?;
    if pv.is_ghost || matches!(pv.ty, PType::Null) {
        None
    } else {
        Some(pv.ty.clone())
    }
}

enum LvStep<'a> {
    Field(String),
    TupleIdx(usize),
    Index {
        base_ty: PType,
        idx_expr: &'a HirExpr,
    },
}

fn flatten_lvalue<'a>(
    ctx: &EmitCtx<'_>,
    lv: &'a HirLValue,
    out: &mut Vec<LvStep<'a>>,
) -> Option<VarId> {
    match &lv.kind {
        HirLValueKind::Var(vid) => Some(*vid),
        HirLValueKind::NamedField(base, field, index) => {
            let root = flatten_lvalue(ctx, base, out)?;
            let rname = ctx
                .reg
                .named_tuple_def(&base.ty)
                .and_then(|def| {
                    def.fields
                        .get(*index)
                        .or_else(|| def.fields.iter().find(|(orig, _, _)| orig == field))
                        .map(|(_, rn, _)| rn.clone())
                })
                .unwrap_or_else(|| sanitize_ident(field));
            out.push(LvStep::Field(rname));
            Some(root)
        }
        HirLValueKind::TupleIndex(base, idx) => {
            let root = flatten_lvalue(ctx, base, out)?;
            out.push(LvStep::TupleIdx(*idx));
            Some(root)
        }
        HirLValueKind::Index(base, idx) => {
            let root = flatten_lvalue(ctx, base, out)?;
            out.push(LvStep::Index {
                base_ty: base.ty.clone(),
                idx_expr: idx,
            });
            Some(root)
        }
        HirLValueKind::Error => None,
    }
}

/// Emits pre-evaluated index temps (`__p_tmp_lvi_*`) and returns the index temp name for each step.
fn emit_pre_eval_indices(
    w: &mut RustWriter,
    ctx: &mut EmitCtx<'_>,
    steps: &[LvStep<'_>],
) -> Vec<Option<String>> {
    let mut names = Vec::with_capacity(steps.len());
    for step in steps {
        match step {
            LvStep::Index { base_ty, idx_expr } => {
                let exp = match base_ty {
                    PType::Map(k, _) => Some(k.as_ref()),
                    PType::Seq(_) | PType::Set(_) => Some(&PType::Int),
                    _ => None,
                };
                let code = emit_expr(ctx, idx_expr, exp);
                let tmp = ctx.next_tmp("lvi");
                w.writeln(&format!("let {tmp} = {code};"));
                names.push(Some(tmp));
            }
            _ => names.push(None),
        }
    }
    names
}

fn emit_walk_lvalue_ref(
    w: &mut RustWriter,
    ctx: &mut EmitCtx<'_>,
    root_place: &str,
    steps: &[LvStep<'_>],
    idx_temps: &[Option<String>],
) -> String {
    let err = ctx.step_err();
    let lv_ref = ctx.next_tmp("lv_ref");
    w.writeln(&format!("let {lv_ref} = &mut {root_place};"));
    for (step, idx_tmp) in steps.iter().zip(idx_temps.iter()) {
        match step {
            LvStep::Field(fname) => {
                w.writeln(&format!("let {lv_ref} = &mut {lv_ref}.{fname};"));
            }
            LvStep::TupleIdx(idx) => {
                w.writeln(&format!("let {lv_ref} = &mut {lv_ref}.{idx};"));
            }
            LvStep::Index { base_ty, .. } => {
                let tmp = idx_tmp.as_deref().unwrap_or("0");
                match base_ty {
                    PType::Map(_, _) => {
                        w.writeln(&format!(
                            "let {lv_ref} = {lv_ref}.get_mut(&{tmp}).ok_or_else(|| {err}::InvalidOperation(format!(\"map key {{{tmp}:?}} not found\")))?;"
                        ));
                    }
                    _ => {
                        let u_tmp = ctx.next_tmp("lvu");
                        w.writeln(&format!(
                            "let {u_tmp} = usize::try_from({tmp}).map_err(|_| {err}::InvalidOperation(format!(\"negative or out-of-range index {{{tmp}}}\")))?;"
                        ));
                        w.writeln(&format!(
                            "let {lv_ref} = {lv_ref}.get_mut({u_tmp}).ok_or_else(|| {err}::InvalidOperation(format!(\"index {{{tmp}}} out of bounds\")))?;"
                        ));
                    }
                }
            }
        }
    }
    lv_ref
}

/// Writes `{val}` to the place that `steps` leads to in `root_place` as it is now.
fn emit_store(
    w: &mut RustWriter,
    ctx: &mut EmitCtx<'_>,
    root_place: &str,
    steps: &[LvStep<'_>],
    idx_temps: &[Option<String>],
    val: &str,
) {
    let err = ctx.step_err();
    let Some((last, parents)) = steps.split_last() else {
        w.writeln(&format!("{root_place} = {val};"));
        return;
    };
    let LvStep::Index { base_ty, .. } = last else {
        let lv_ref = emit_walk_lvalue_ref(w, ctx, root_place, steps, idx_temps);
        w.writeln(&format!("*{lv_ref} = {val};"));
        return;
    };
    let last_idx = idx_temps.last().and_then(|o| o.as_deref()).unwrap_or("0");
    let lv_ref = emit_walk_lvalue_ref(w, ctx, root_place, parents, &idx_temps[..parents.len()]);
    if matches!(base_ty, PType::Map(_, _)) {
        w.writeln(&format!("{lv_ref}.insert({last_idx}, {val});"));
        return;
    }
    let u_tmp = ctx.next_tmp("u");
    w.writeln(&format!(
        "let {u_tmp} = usize::try_from({last_idx}).map_err(|_| {err}::InvalidOperation(format!(\"sequence index {{{last_idx}}} out of bounds\")))?;"
    ));
    w.writeln(&format!(
        "if {u_tmp} >= {lv_ref}.len() {{ return std::result::Result::Err({err}::InvalidOperation(format!(\"sequence index {{{last_idx}}} out of bounds\"))); }}"
    ));
    w.writeln(&format!("{lv_ref}[{u_tmp}] = {val};"));
}

/// `a[i] = e`: evaluates `i`, then `e`, then writes.
fn emit_lvalue_assign(w: &mut RustWriter, ctx: &mut EmitCtx<'_>, lhs: &HirLValue, rhs: &HirExpr) {
    let mut steps = Vec::new();
    let Some(root_vid) = flatten_lvalue(ctx, lhs, &mut steps) else {
        return;
    };
    let Some(root_place) = ctx.var_place(root_vid) else {
        return;
    };
    if steps.is_empty() {
        let rhs_code = emit_expr(ctx, rhs, Some(&lhs.ty));
        w.writeln(&format!("{root_place} = {rhs_code};"));
        return;
    }

    w.block("", |w| {
        let idx_temps = emit_pre_eval_indices(w, ctx, &steps);
        let rhs_code = emit_expr(ctx, rhs, Some(&lhs.ty));
        let rhs_tmp = ctx.next_tmp("rhs");
        w.writeln(&format!("let {rhs_tmp} = {rhs_code};"));
        emit_store(w, ctx, &root_place, &steps, &idx_temps, &rhs_tmp);
    });
}

/// `x += e` and `x -= e`: reads the container, evaluates `operands` in order, then writes.
///
/// `mutate` gets the name of a `&mut` to the container and those of the operands. If an operand
/// has effects, it works on a copy of the container from before them.
fn emit_container_update(
    w: &mut RustWriter,
    ctx: &mut EmitCtx<'_>,
    lhs: &HirLValue,
    operands: &[(&HirExpr, Option<&PType>)],
    mutate: impl FnOnce(&mut RustWriter, &mut EmitCtx<'_>, &str, &[String]),
) {
    let mut steps = Vec::new();
    let Some(root_vid) = flatten_lvalue(ctx, lhs, &mut steps) else {
        return;
    };
    let Some(root_place) = ctx.var_place(root_vid) else {
        return;
    };
    w.block("", |w| {
        let idx_temps = emit_pre_eval_indices(w, ctx, &steps);
        let copy = operands.iter().any(|(e, _)| expr_has_effects(e)).then(|| {
            let lv_ref = emit_walk_lvalue_ref(w, ctx, &root_place, &steps, &idx_temps);
            let copy = ctx.next_tmp("copy");
            w.writeln(&format!("let mut {copy} = {lv_ref}.clone();"));
            copy
        });
        let mut names = Vec::with_capacity(operands.len());
        for (expr, ty) in operands {
            let code = emit_expr(ctx, expr, *ty);
            let tmp = ctx.next_tmp("arg");
            w.writeln(&format!("let {tmp} = {code};"));
            names.push(tmp);
        }
        match copy {
            Some(copy) => {
                let lv_ref = ctx.next_tmp("lv_ref");
                w.writeln(&format!("let {lv_ref} = &mut {copy};"));
                mutate(w, ctx, &lv_ref, &names);
                emit_store(w, ctx, &root_place, &steps, &idx_temps, &copy);
            }
            None => {
                let lv_ref = emit_walk_lvalue_ref(w, ctx, &root_place, &steps, &idx_temps);
                mutate(w, ctx, &lv_ref, &names);
            }
        }
    });
}

fn emit_lvalue_insert(
    w: &mut RustWriter,
    ctx: &mut EmitCtx<'_>,
    lhs: &HirLValue,
    index: &HirExpr,
    value: &HirExpr,
) {
    let (idx_ty, val_ty) = match &lhs.ty {
        PType::Map(k, v) => (Some(k.as_ref()), Some(v.as_ref())),
        PType::Seq(v) => (Some(&PType::Int), Some(v.as_ref())),
        _ => (None, None),
    };
    let is_map = matches!(lhs.ty, PType::Map(_, _));
    emit_container_update(
        w,
        ctx,
        lhs,
        &[(index, idx_ty), (value, val_ty)],
        |w, ctx, lv_ref, args| {
            let err = ctx.step_err();
            let (idx, val) = (&args[0], &args[1]);
            if is_map {
                w.writeln(&format!(
                    "if {lv_ref}.contains_key(&{idx}) {{ return std::result::Result::Err({err}::InvalidOperation(format!(\"duplicate key {{{idx}:?}} inserted into map\"))); }}"
                ));
                w.writeln(&format!("{lv_ref}.insert({idx}, {val});"));
                return;
            }
            let u_tmp = ctx.next_tmp("u");
            w.writeln(&format!(
                "let {u_tmp} = usize::try_from({idx}).map_err(|_| {err}::InvalidOperation(format!(\"seq insert index {{{idx}}} out of bounds\")))?;"
            ));
            w.writeln(&format!(
                "if {u_tmp} > {lv_ref}.len() {{ return std::result::Result::Err({err}::InvalidOperation(format!(\"seq insert index {{{idx}}} out of bounds\"))); }}"
            ));
            w.writeln(&format!("{lv_ref}.insert({u_tmp}, {val});"));
        },
    );
}

fn emit_lvalue_add(w: &mut RustWriter, ctx: &mut EmitCtx<'_>, lhs: &HirLValue, value: &HirExpr) {
    let val_ty = match &lhs.ty {
        PType::Set(t) | PType::Seq(t) => Some(t.as_ref()),
        _ => None,
    };
    let method = match &lhs.ty {
        PType::Set(_) => "insert",
        _ => "push",
    };
    emit_container_update(w, ctx, lhs, &[(value, val_ty)], |w, _, lv_ref, args| {
        w.writeln(&format!("{lv_ref}.{method}({});", args[0]));
    });
}

fn emit_lvalue_remove(w: &mut RustWriter, ctx: &mut EmitCtx<'_>, lhs: &HirLValue, key: &HirExpr) {
    let key_ty = match &lhs.ty {
        PType::Map(k, _) => Some(k.as_ref()),
        PType::Set(t) => Some(t.as_ref()),
        PType::Seq(_) => Some(&PType::Int),
        _ => None,
    };
    let is_seq = matches!(lhs.ty, PType::Seq(_));
    emit_container_update(w, ctx, lhs, &[(key, key_ty)], |w, ctx, lv_ref, args| {
        let err = ctx.step_err();
        let key = &args[0];
        if !is_seq {
            // Removing a key that is not there does nothing.
            w.writeln(&format!("{lv_ref}.remove(&{key});"));
            return;
        }
        let u_tmp = ctx.next_tmp("u");
        w.writeln(&format!(
            "let {u_tmp} = usize::try_from({key}).map_err(|_| {err}::InvalidOperation(format!(\"seq remove index {{{key}}} out of bounds\")))?;"
        ));
        w.writeln(&format!(
            "if {u_tmp} >= {lv_ref}.len() {{ return std::result::Result::Err({err}::InvalidOperation(format!(\"seq remove index {{{key}}} out of bounds\"))); }}"
        ));
        w.writeln(&format!("{lv_ref}.remove({u_tmp});"));
    });
}
