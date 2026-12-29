//! Core P IR statement & function body lowering to `#![forbid(unsafe_code)]` Rust.

use std::collections::{BTreeMap, BTreeSet};

use p_diag::Diagnostic;
use p_ir::p_sema::hir::{HirExpr, HirLValue, HirLValueKind, HirStmt, StateId, VarId};
use p_ir::p_sema::ty::PType;
use p_ir::{CoreProgram, IrFun, IrPure};

use crate::expr::{
    EmitCtx, emit_event_construction, emit_expr, emit_fun_call_expr, emit_payload_expr,
    fun_uses_flow,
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
    for reserved in [
        "self", "effects", "_event", "_payload", "_rhs", "_idx", "_val", "_key", "_item",
        "_lv_ref", "_target",
    ] {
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
    warnings: &mut Vec<Diagnostic>,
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
            "pub fn {fname}({}) -> Result<{ret_ty_str}, StepError>",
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
                    warnings,
                };
                let expr_code = emit_expr(&mut ctx, body, Some(&p.ret));
                w.writeln(&format!("Ok({expr_code})"));
            } else {
                warnings.push(Diagnostic::warning(
                    p.span,
                    format!(
                        "abstract pure function '{}' has no body; emitting deterministic default stub",
                        p.name
                    ),
                ));
                w.writeln(&format!("Ok({})", reg.default_expr(&p.ret, false)));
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
    warnings: &mut Vec<Diagnostic>,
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
    param_list.push("effects: &mut Vec<Effect>".to_string());
    let ret_ty_str = reg.format_ptype(&f.ret, false);

    w.block(
        &format!(
            "pub fn {fname}({}) -> Result<{ret_ty_str}, StepError>",
            param_list.join(", ")
        ),
        |w| {
            if f.is_foreign {
                warnings.push(Diagnostic::warning(
                    f.span,
                    format!(
                        "foreign global function '{}' emitted as default stub; implement via Rust foreign hook",
                        f.name
                    ),
                ));
                w.writeln(&format!("Ok({})", reg.default_expr(&f.ret, false)));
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
                warnings,
            };
            emit_fun_body(w, &mut ctx, f);
        },
    );
}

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
        w.writeln(&format!("Ok({flow}::Done({fallthrough}))"));
    } else {
        w.writeln(&format!("Ok({fallthrough})"));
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
        HirStmt::Assert { cond, msg, .. } => {
            let c = emit_expr(ctx, cond, Some(&PType::Bool));
            let m = match msg {
                Some(mexpr) => emit_expr(ctx, mexpr, Some(&PType::String)),
                None => "\"assertion failed\".to_string()".to_string(),
            };
            w.block(&format!("if !({c})"), |w| {
                w.writeln(&format!("return Err({err}::AssertionFailed({m}));"));
            });
        }
        HirStmt::Assume { .. } => {
            // Verification-only assume stripped from runtime Rust codegen.
        }
        HirStmt::Print { msg, .. } => {
            let m = emit_expr(ctx, msg, Some(&PType::String));
            if ctx.has_effects {
                w.writeln(&format!(
                    "{{ let _eff = {pfx}Effect::Print({m}); effects.push(_eff); }}"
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
                w.writeln(&format!("return Ok({flow}::Done({val_expr}));"));
            } else {
                w.writeln(&format!("return Ok({val_expr});"));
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
            if ctx
                .core
                .vars
                .get(item.0 as usize)
                .is_some_and(|v| v.is_ghost)
            {
                return;
            }
            let Some(item_place) = ctx.var_place(*item) else {
                return;
            };
            let coll_code = emit_expr(ctx, collection, None);
            let iter_expr = match &collection.ty {
                PType::Map(_, _) => format!("({coll_code}).keys().cloned().collect::<Vec<_>>()"),
                _ => format!("({coll_code}).into_iter().collect::<Vec<_>>()"),
            };
            w.block(&format!("for _item in {iter_expr}"), |w| {
                w.writeln(&format!("{item_place} = _item;"));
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
            let iface_name = ctx
                .core
                .interfaces
                .get(interface.0 as usize)
                .map(|i| i.name.as_str())
                .unwrap_or("Unknown");
            let payload_opt = if args.is_empty() {
                "None".to_string()
            } else {
                let p = emit_payload_expr(ctx, args, None);
                format!("Some(format!(\"{{:?}}\", {p}))")
            };
            if ctx.has_effects {
                w.writeln(&format!(
                    "{{ let _eff = {pfx}Effect::Create {{ machine_type: {iface_name:?}, payload: {payload_opt} }}; effects.push(_eff); }}"
                ));
            }
        }
        HirStmt::FunCall { fun, args, .. } => {
            let call = emit_fun_call_expr(ctx, *fun, args);
            // If callee returns `Flow`, `emit_fun_call_expr` already propagates Goto/Raise and evaluates to `_v`.
            let _ = fun_uses_flow;
            w.writeln(&format!("let _ = {call};"));
        }
        HirStmt::Raise { event, args, .. } => {
            let ev = emit_event_construction(ctx, event, args);
            if let Some(flow) = &ctx.flow_enum {
                w.writeln(&format!("return Ok({flow}::Raise({ev}));"));
            } else {
                w.writeln(&format!(
                    "return Err({err}::InvalidOperation(format!(\"cannot raise {{:?}} outside state handler\", {ev})));"
                ));
            }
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
            if ctx.has_effects {
                w.writeln(&format!(
                    "{{ let _eff = {pfx}Effect::Send {{ target: {t}, event: {ev} }}; effects.push(_eff); }}"
                ));
            }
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
            if ctx.has_effects {
                w.writeln(&format!(
                    "{{ let _eff = {pfx}Effect::Announce {{ event: {ev} }}; effects.push(_eff); }}"
                ));
            }
        }
        HirStmt::Goto { target, args, .. } => {
            emit_goto_stmt(w, ctx, *target, args);
        }
        HirStmt::Receive { span, .. } => {
            ctx.warnings.push(Diagnostic::warning(
                *span,
                "blocking `receive` statement is not supported in synchronous Sans-I/O step; lowered to runtime InvalidOperation",
            ));
            w.writeln(&format!(
                "return Err({err}::InvalidOperation(\"blocking receive is not supported in synchronous Sans-I/O step\".to_string()));"
            ));
        }
        HirStmt::Empty(_) | HirStmt::Error(_) => {}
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
            "return Err({err}::InvalidOperation(\"goto outside state machine\".to_string()));"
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
        } else {
            emit_payload_expr(ctx, args, Some(&pty))
        };
        w.writeln(&format!(
            "return Ok({flow}::Goto({goto_enum}::{state_name}({payload})));"
        ));
    } else {
        w.writeln(&format!(
            "return Ok({flow}::Goto({goto_enum}::{state_name}));"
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

/// Emits pre-evaluated index temps (`_lv_i0`, `_lv_i1`, ...) and returns the index temp name for each step.
fn emit_pre_eval_indices(
    w: &mut RustWriter,
    ctx: &mut EmitCtx<'_>,
    steps: &[LvStep<'_>],
) -> Vec<Option<String>> {
    let mut names = Vec::with_capacity(steps.len());
    let mut counter = 0usize;
    for step in steps {
        match step {
            LvStep::Index { idx_expr, .. } => {
                let code = emit_expr(ctx, idx_expr, None);
                let tmp = format!("_lv_i{counter}");
                counter += 1;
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
    ctx: &EmitCtx<'_>,
    root_place: &str,
    steps: &[LvStep<'_>],
    idx_temps: &[Option<String>],
) {
    let err = ctx.step_err();
    w.writeln(&format!("let _lv_ref = &mut {root_place};"));
    for (step, idx_tmp) in steps.iter().zip(idx_temps.iter()) {
        match step {
            LvStep::Field(fname) => {
                w.writeln(&format!("let _lv_ref = &mut _lv_ref.{fname};"));
            }
            LvStep::TupleIdx(idx) => {
                w.writeln(&format!("let _lv_ref = &mut _lv_ref.{idx};"));
            }
            LvStep::Index { base_ty, .. } => {
                let tmp = idx_tmp.as_deref().unwrap_or("0");
                match base_ty {
                    PType::Map(_, _) => {
                        w.writeln(&format!(
                            "let _lv_ref = _lv_ref.get_mut(&{tmp}).ok_or_else(|| {err}::InvalidOperation(format!(\"map key {{:?}} not found\", {tmp})))?;"
                        ));
                    }
                    _ => {
                        w.writeln(&format!(
                            "if {tmp} < 0 {{ return Err({err}::InvalidOperation(format!(\"negative index {{{tmp}}}\"))); }}"
                        ));
                        w.writeln(&format!(
                            "let _lv_ref = _lv_ref.get_mut({tmp} as usize).ok_or_else(|| {err}::InvalidOperation(format!(\"index {{{tmp}}} out of bounds\")))?;"
                        ));
                    }
                }
            }
        }
    }
}

fn emit_lvalue_assign(w: &mut RustWriter, ctx: &mut EmitCtx<'_>, lhs: &HirLValue, rhs: &HirExpr) {
    let err = ctx.step_err();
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
        let rhs_code = emit_expr(ctx, rhs, Some(&lhs.ty));
        w.writeln(&format!("let _rhs = {rhs_code};"));
        let idx_temps = emit_pre_eval_indices(w, ctx, &steps);

        if let Some(LvStep::Index { base_ty, .. }) = steps.last() {
            let last_idx = idx_temps.last().and_then(|o| o.as_deref()).unwrap_or("0");
            emit_walk_lvalue_ref(
                w,
                ctx,
                &root_place,
                &steps[..steps.len() - 1],
                &idx_temps[..idx_temps.len() - 1],
            );
            match base_ty {
                PType::Map(_, _) => {
                    w.writeln(&format!("_lv_ref.insert({last_idx}, _rhs);"));
                }
                _ => {
                    w.writeln(&format!(
                        "if {last_idx} < 0 || ({last_idx} as usize) >= _lv_ref.len() {{ return Err({err}::InvalidOperation(format!(\"sequence index {{{last_idx}}} out of bounds\"))); }}"
                    ));
                    w.writeln(&format!("_lv_ref[{last_idx} as usize] = _rhs;"));
                }
            }
        } else {
            emit_walk_lvalue_ref(w, ctx, &root_place, &steps, &idx_temps);
            w.writeln("*_lv_ref = _rhs;");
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
    let err = ctx.step_err();
    let mut steps = Vec::new();
    let Some(root_vid) = flatten_lvalue(ctx, lhs, &mut steps) else {
        return;
    };
    let Some(root_place) = ctx.var_place(root_vid) else {
        return;
    };
    let (idx_exp, val_exp) = match &lhs.ty {
        PType::Map(k, v) => (Some(k.as_ref()), Some(v.as_ref())),
        PType::Seq(v) => (Some(&PType::Int), Some(v.as_ref())),
        _ => (None, None),
    };

    w.block("", |w| {
        let idx_code = emit_expr(ctx, index, idx_exp);
        let val_code = emit_expr(ctx, value, val_exp);
        w.writeln(&format!("let _idx = {idx_code};"));
        w.writeln(&format!("let _val = {val_code};"));
        let idx_temps = emit_pre_eval_indices(w, ctx, &steps);
        emit_walk_lvalue_ref(w, ctx, &root_place, &steps, &idx_temps);
        match &lhs.ty {
            PType::Map(_, _) => {
                w.writeln(&format!(
                    "if _lv_ref.contains_key(&_idx) {{ return Err({err}::InvalidOperation(format!(\"duplicate key {{_idx:?}} inserted into map\"))); }}"
                ));
                w.writeln("_lv_ref.insert(_idx, _val);");
            }
            _ => {
                w.writeln(&format!(
                    "if _idx < 0 || (_idx as usize) > _lv_ref.len() {{ return Err({err}::InvalidOperation(format!(\"seq insert index {{_idx}} out of bounds\"))); }}"
                ));
                w.writeln("_lv_ref.insert(_idx as usize, _val);");
            }
        }
    });
}

fn emit_lvalue_add(w: &mut RustWriter, ctx: &mut EmitCtx<'_>, lhs: &HirLValue, value: &HirExpr) {
    let mut steps = Vec::new();
    let Some(root_vid) = flatten_lvalue(ctx, lhs, &mut steps) else {
        return;
    };
    let Some(root_place) = ctx.var_place(root_vid) else {
        return;
    };
    let val_exp = match &lhs.ty {
        PType::Set(t) | PType::Seq(t) => Some(t.as_ref()),
        _ => None,
    };

    w.block("", |w| {
        let val_code = emit_expr(ctx, value, val_exp);
        w.writeln(&format!("let _val = {val_code};"));
        let idx_temps = emit_pre_eval_indices(w, ctx, &steps);
        emit_walk_lvalue_ref(w, ctx, &root_place, &steps, &idx_temps);
        match &lhs.ty {
            PType::Set(_) => w.writeln("_lv_ref.insert(_val);"),
            _ => w.writeln("_lv_ref.push(_val);"),
        }
    });
}

fn emit_lvalue_remove(w: &mut RustWriter, ctx: &mut EmitCtx<'_>, lhs: &HirLValue, key: &HirExpr) {
    let err = ctx.step_err();
    let mut steps = Vec::new();
    let Some(root_vid) = flatten_lvalue(ctx, lhs, &mut steps) else {
        return;
    };
    let Some(root_place) = ctx.var_place(root_vid) else {
        return;
    };
    let key_exp = match &lhs.ty {
        PType::Map(k, _) => Some(k.as_ref()),
        PType::Set(t) => Some(t.as_ref()),
        PType::Seq(_) => Some(&PType::Int),
        _ => None,
    };

    w.block("", |w| {
        let key_code = emit_expr(ctx, key, key_exp);
        w.writeln(&format!("let _key = {key_code};"));
        let idx_temps = emit_pre_eval_indices(w, ctx, &steps);
        emit_walk_lvalue_ref(w, ctx, &root_place, &steps, &idx_temps);
        match &lhs.ty {
            PType::Map(_, _) => {
                w.writeln(&format!(
                    "if _lv_ref.remove(&_key).is_none() {{ return Err({err}::InvalidOperation(format!(\"key {{_key:?}} not found in map\"))); }}"
                ));
            }
            PType::Set(_) => {
                w.writeln("_lv_ref.remove(&_key);");
            }
            _ => {
                w.writeln(&format!(
                    "if _key < 0 || (_key as usize) >= _lv_ref.len() {{ return Err({err}::InvalidOperation(format!(\"seq remove index {{_key}} out of bounds\"))); }}"
                ));
                w.writeln("_lv_ref.remove(_key as usize);");
            }
        }
    });
}
