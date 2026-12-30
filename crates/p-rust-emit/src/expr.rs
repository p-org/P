//! Core P IR expression lowering to `#![forbid(unsafe_code)]` Rust expressions.

use std::collections::BTreeMap;

use p_diag::Diagnostic;
use p_ir::p_sema::hir::{
    EVENT_HALT, EventId, FunId, HirExpr, HirExprKind, MachineId, VarId, VarRole,
};
use p_ir::p_sema::ty::PType;
use p_ir::p_sema::{BinOp, UnaryOp};
use p_ir::{CoreProgram, IrFun};

use crate::types::{NormType, RustTypeRegistry, normalize_type};

/// Codegen context passed through expression & statement lowering.
pub(crate) struct EmitCtx<'a> {
    pub(crate) core: &'a CoreProgram,
    pub(crate) reg: &'a RustTypeRegistry,
    /// Prefix types/helpers with `crate::types::` (`true` in `machines.rs` / `monitors.rs`, `false` in `types.rs`).
    pub(crate) qualify_types: bool,
    /// Current machine ID (`None` for global/pure functions).
    pub(crate) current_machine: Option<MachineId>,
    /// True if emitting inside a `spec` / `scenario` monitor (no `effects: &mut Vec<Effect>` parameter).
    pub(crate) is_monitor: bool,
    /// True if an `effects: &mut Vec<Effect>` mutable borrow is in scope.
    pub(crate) has_effects: bool,
    /// Name of the machine's `<M>Flow` enum if the current function returns `Result<<M>Flow<T>, StepError>`.
    pub(crate) flow_enum: Option<String>,
    /// Name of the machine's `<M>Goto` enum (when inside a machine/monitor).
    pub(crate) goto_enum: Option<String>,
    /// Current machine field names (`VarId -> rust_field_name`).
    pub(crate) field_names: BTreeMap<VarId, String>,
    /// Current machine method names (`FunId -> rust_method_name`).
    pub(crate) method_names: BTreeMap<FunId, String>,
    /// Current function parameter & local names (`VarId -> rust_local_name`).
    pub(crate) local_names: BTreeMap<VarId, String>,
    /// Optional named return variable (`ret_var`) for bare `return;`.
    pub(crate) ret_var: Option<VarId>,
    /// Expected return type of current function.
    pub(crate) ret_ty: PType,
    /// Accumulated non-fatal codegen warnings (e.g., `choose`, `receive`, foreign functions).
    pub(crate) warnings: &'a mut Vec<Diagnostic>,
}

impl<'a> EmitCtx<'a> {
    pub(crate) fn types_prefix(&self) -> &'static str {
        if self.qualify_types {
            "crate::types::"
        } else {
            ""
        }
    }

    pub(crate) fn step_err(&self) -> &'static str {
        if self.qualify_types {
            "crate::types::StepError"
        } else {
            "StepError"
        }
    }

    pub(crate) fn var_place(&self, vid: VarId) -> Option<String> {
        if let Some(local) = self.local_names.get(&vid) {
            return Some(local.clone());
        }
        if let Some(field) = self.field_names.get(&vid) {
            return Some(format!("self.{field}"));
        }
        if let Some(gparam) = self.reg.global_param_names.get(&vid) {
            return Some(format!("{}{gparam}", self.types_prefix()));
        }
        None
    }
}

/// Returns `true` if a machine-local function can execute `goto` or `raise` and therefore
/// returns `Result<<M>Flow<T>, StepError>`.
pub(crate) fn fun_uses_flow(f: &IrFun) -> bool {
    f.owner.is_some() && (f.caps.can_change_state || f.caps.can_raise)
}

/// Returns `true` if an expression contains verification-only PLean constructs that cannot
/// be lowered to executable Rust runtime code.
pub(crate) fn expr_uses_verif_only(expr: &HirExpr) -> bool {
    match &expr.kind {
        HirExprKind::SpecRef(_)
        | HirExprKind::MachineFieldAccess { .. }
        | HirExprKind::EventPayloadAccess { .. }
        | HirExprKind::Is { .. }
        | HirExprKind::Targets { .. }
        | HirExprKind::Inflight(_)
        | HirExprKind::Unsent(_)
        | HirExprKind::Sent(_)
        | HirExprKind::Received(_)
        | HirExprKind::StateOf(_)
        | HirExprKind::NewSends { .. }
        | HirExprKind::Quant { .. } => true,
        HirExprKind::Unary { expr: e, .. }
        | HirExprKind::Cast { expr: e, .. }
        | HirExprKind::FieldAccess { base: e, .. }
        | HirExprKind::TupleAccess { base: e, .. }
        | HirExprKind::Keys(e)
        | HirExprKind::Values(e)
        | HirExprKind::Sizeof(e) => expr_uses_verif_only(e),
        HirExprKind::Binary { lhs, rhs, .. }
        | HirExprKind::Index {
            base: lhs,
            index: rhs,
        } => expr_uses_verif_only(lhs) || expr_uses_verif_only(rhs),
        HirExprKind::Tuple(es)
        | HirExprKind::Format { args: es, .. }
        | HirExprKind::New { args: es, .. }
        | HirExprKind::Call { args: es, .. }
        | HirExprKind::PureCall { args: es, .. } => es.iter().any(expr_uses_verif_only),
        HirExprKind::NamedTuple(fs) => fs.iter().any(|(_, e)| expr_uses_verif_only(e)),
        HirExprKind::Choose(Some(e)) => expr_uses_verif_only(e),
        _ => false,
    }
}

pub(crate) fn emit_expr(
    ctx: &mut EmitCtx<'_>,
    expr: &HirExpr,
    expected_ty: Option<&PType>,
) -> String {
    let raw = emit_expr_inner(ctx, expr, expected_ty);
    if let Some(exp_ty) = expected_ty {
        coerce_expr(ctx, raw, &expr.ty, exp_ty)
    } else {
        raw
    }
}

fn coerce_expr(ctx: &EmitCtx<'_>, code: String, src: &PType, dst: &PType) -> String {
    if matches!(dst, PType::Error) || matches!(src, PType::Error) {
        return code;
    }
    let sn = normalize_type(src);
    let dn = normalize_type(dst);
    if sn == dn {
        return code;
    }
    let pfx = ctx.types_prefix();
    match (&sn, &dn) {
        // `null` already handled in `HirExprKind::Null`, but handle general Unit -> Option/Machine/Any
        (NormType::Unit, NormType::Option(_)) => "None".to_string(),
        (NormType::Unit, NormType::MachineRef) => format!("{pfx}MachineId(0)"),
        (NormType::Unit, NormType::EventMsg) => format!("{pfx}Event::Halt"),
        (NormType::Unit, NormType::Any) => format!("{pfx}PAny::Null"),
        (_, NormType::Option(inner)) if &sn == inner.as_ref() => format!("Some({code})"),
        (NormType::Bool, NormType::Any) => format!("{pfx}PAny::Bool({code})"),
        (NormType::Int, NormType::Any) => format!("{pfx}PAny::Int({code})"),
        (NormType::Float, NormType::Any) => format!("{pfx}PAny::Float({code})"),
        (NormType::String, NormType::Any) => format!("{pfx}PAny::String({code})"),
        (NormType::MachineRef, NormType::Any) => format!("{pfx}PAny::Machine({code})"),
        (_, NormType::Any) => format!("{pfx}PAny::String(format!(\"{{:?}}\", {code}))"),
        (NormType::Any, NormType::Bool) => {
            format!("match {code} {{ {pfx}PAny::Bool(_v) => _v, _ => false }}")
        }
        (NormType::Any, NormType::Int) => {
            format!("match {code} {{ {pfx}PAny::Int(_v) => _v, _ => 0i64 }}")
        }
        (NormType::Any, NormType::Float) => {
            format!("match {code} {{ {pfx}PAny::Float(_v) => _v, _ => 0.0f64 }}")
        }
        (NormType::Any, NormType::String) => {
            format!("match {code} {{ {pfx}PAny::String(_v) => _v, _o => _o.to_string() }}")
        }
        (NormType::Any, NormType::MachineRef) => {
            format!("match {code} {{ {pfx}PAny::Machine(_v) => _v, _ => {pfx}MachineId(0) }}")
        }
        _ => code,
    }
}

fn emit_expr_inner(ctx: &mut EmitCtx<'_>, expr: &HirExpr, expected_ty: Option<&PType>) -> String {
    let pfx = ctx.types_prefix();
    let err = ctx.step_err();
    match &expr.kind {
        HirExprKind::Var(vid) => {
            let Some(v) = ctx.core.vars.get(vid.0 as usize) else {
                return ctx.reg.default_expr(&expr.ty, ctx.qualify_types);
            };
            if v.is_ghost {
                return ctx.reg.default_expr(&expr.ty, ctx.qualify_types);
            }
            if v.role == VarRole::GlobalParam
                && let Some(gp) = ctx.reg.global_param_names.get(vid)
            {
                return format!("{pfx}{gp}");
            }
            let Some(place) = ctx.var_place(*vid) else {
                return ctx.reg.default_expr(&expr.ty, ctx.qualify_types);
            };
            if ctx.reg.is_copy_ptype(&v.ty) {
                place
            } else {
                format!("{place}.clone()")
            }
        }
        HirExprKind::EnumElem(eid, elem_id) => {
            if let Some(en) = ctx.reg.enum_metas.get(eid.0 as usize)
                && let Some(var) = en.variants.get(elem_id.0 as usize)
            {
                return format!("{pfx}{}::{}", en.rust_name, var.rust_name);
            }
            "0i64".to_string()
        }
        HirExprKind::EventRef(eid) => {
            if *eid == EVENT_HALT {
                return format!("{pfx}Event::Halt");
            }
            if let Some(ev) = ctx.reg.event_meta(*eid) {
                if ev.is_unit {
                    return format!("{pfx}Event::{}", ev.variant_name);
                } else {
                    let def = ctx.reg.default_expr_norm(&ev.payload, ctx.qualify_types);
                    if ev.is_boxed {
                        return format!("{pfx}Event::{}(Box::new({def}))", ev.variant_name);
                    }
                    return format!("{pfx}Event::{}({def})", ev.variant_name);
                }
            }
            format!("{pfx}Event::Halt")
        }
        HirExprKind::Bool(b) => {
            if *b {
                "true".to_string()
            } else {
                "false".to_string()
            }
        }
        HirExprKind::Int(i) => {
            if *i == i64::MIN {
                "i64::MIN".to_string()
            } else {
                format!("{i}i64")
            }
        }
        HirExprKind::Float(f) => format_float_lit(*f),
        HirExprKind::Null => {
            let ty = match expected_ty {
                Some(t) if !matches!(t, PType::Null | PType::Error) => t,
                _ => &expr.ty,
            };
            match ty {
                PType::Option(_) => "None".to_string(),
                PType::Machine
                | PType::NamedMachine(_)
                | PType::Interface(_)
                | PType::EventSet(_) => format!("{pfx}MachineId(0)"),
                PType::Event | PType::EventInstance(_) => format!("{pfx}Event::Halt"),
                PType::Any | PType::Data => format!("{pfx}PAny::Null"),
                _ => ctx.reg.default_expr(ty, ctx.qualify_types),
            }
        }
        HirExprKind::String(s) => format!("{s:?}.to_string()"),
        HirExprKind::Format { template, args } => {
            let formatted_args: Vec<String> =
                args.iter().map(|a| emit_format_arg(ctx, a)).collect();
            format!(
                "{pfx}p_format({template:?}, &[{}])",
                formatted_args.join(", ")
            )
        }
        HirExprKind::This(_) => {
            if ctx.current_machine.is_some() && !ctx.is_monitor {
                "self.id".to_string()
            } else {
                format!("{pfx}MachineId(0)")
            }
        }
        HirExprKind::Nondet | HirExprKind::FairNondet => {
            ctx.warnings.push(Diagnostic::warning(
                expr.span,
                "non-deterministic `$` lowered to deterministic fallback (`false`) in Sans-I/O Rust codegen",
            ));
            "false".to_string()
        }
        HirExprKind::Tuple(es) => {
            let exp_elems = match expected_ty {
                Some(PType::Tuple(ts)) => Some(ts.as_slice()),
                _ => None,
            };
            if es.is_empty() {
                "()".to_string()
            } else if es.len() == 1 {
                let e0 = emit_expr(ctx, &es[0], exp_elems.and_then(|t| t.first()));
                format!("({e0},)")
            } else {
                let parts: Vec<String> = es
                    .iter()
                    .enumerate()
                    .map(|(i, e)| emit_expr(ctx, e, exp_elems.and_then(|t| t.get(i))))
                    .collect();
                format!("({})", parts.join(", "))
            }
        }
        HirExprKind::NamedTuple(fs) => {
            let ty_for_def = match (&expr.ty, expected_ty) {
                (PType::NamedTuple(_), _) => &expr.ty,
                (_, Some(t @ PType::NamedTuple(_))) => t,
                _ => &expr.ty,
            };
            let Some(def) = ctx.reg.named_tuple_def(ty_for_def).cloned() else {
                return "()".to_string();
            };
            let ptype_fields = match ty_for_def {
                PType::NamedTuple(pfs) => Some(pfs.as_slice()),
                _ => None,
            };
            let mut field_inits = Vec::with_capacity(fs.len());
            for (fname, fexpr) in fs {
                let rname = def
                    .fields
                    .iter()
                    .find(|(orig, _, _)| orig == fname)
                    .map(|(_, rn, _)| rn.clone())
                    .unwrap_or_else(|| crate::types::sanitize_ident(fname));
                let exp_fty = ptype_fields
                    .and_then(|pfs| pfs.iter().find(|(orig, _)| orig == fname).map(|(_, t)| t));
                let val = emit_expr(ctx, fexpr, exp_fty);
                field_inits.push(format!("{rname}: {val}"));
            }
            format!("{pfx}{} {{ {} }}", def.name, field_inits.join(", "))
        }
        HirExprKind::FieldAccess { base, field, index } => {
            let bcode = emit_expr(ctx, base, None);
            let rname = ctx
                .reg
                .named_tuple_def(&base.ty)
                .and_then(|def| {
                    def.fields
                        .get(*index)
                        .or_else(|| def.fields.iter().find(|(orig, _, _)| orig == field))
                        .map(|(_, rn, _)| rn.clone())
                })
                .unwrap_or_else(|| crate::types::sanitize_ident(field));
            format!("({bcode}).{rname}")
        }
        HirExprKind::TupleAccess { base, index } => {
            let bcode = emit_expr(ctx, base, None);
            format!("({bcode}).{index}")
        }
        HirExprKind::Index { base, index } => {
            let bcode = emit_expr(ctx, base, None);
            let icode = emit_expr(ctx, index, None);
            match &base.ty {
                PType::Map(_, _) => format!(
                    "{{ let _m = {bcode}; let _k = {icode}; _m.get(&_k).cloned().ok_or_else(|| {err}::InvalidOperation(format!(\"map key {{:?}} not found\", _k)))? }}"
                ),
                PType::Set(_) => format!(
                    "{{ let _s = {bcode}; let _i = {icode}; if _i < 0 {{ return Err({err}::InvalidOperation(format!(\"negative set index {{_i}}\"))); }} _s.iter().nth(_i as usize).cloned().ok_or_else(|| {err}::InvalidOperation(format!(\"set index {{_i}} out of bounds (len {{}})\", _s.len())))? }}"
                ),
                _ => format!(
                    "{{ let _s = {bcode}; let _i = {icode}; if _i < 0 {{ return Err({err}::InvalidOperation(format!(\"negative sequence index {{_i}}\"))); }} _s.get(_i as usize).cloned().ok_or_else(|| {err}::InvalidOperation(format!(\"sequence index {{_i}} out of bounds (len {{}})\", _s.len())))? }}"
                ),
            }
        }
        HirExprKind::Keys(inner) => {
            let code = emit_expr(ctx, inner, None);
            format!("({code}).keys().cloned().collect::<Vec<_>>()")
        }
        HirExprKind::Values(inner) => {
            let code = emit_expr(ctx, inner, None);
            format!("({code}).values().cloned().collect::<Vec<_>>()")
        }
        HirExprKind::Sizeof(inner) => {
            let code = emit_expr(ctx, inner, None);
            format!("(({code}).len() as i64)")
        }
        HirExprKind::Default(ty) => ctx.reg.default_expr(ty, ctx.qualify_types),
        HirExprKind::New { interface, args } => {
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
                format!(
                    "{{ let _eff = {pfx}Effect::Create {{ machine_type: {iface_name:?}, payload: {payload_opt} }}; effects.push(_eff); {pfx}MachineId(0) }}"
                )
            } else {
                format!("{pfx}MachineId(0)")
            }
        }
        HirExprKind::Call { fun, args } => emit_fun_call_expr(ctx, *fun, args),
        HirExprKind::PureCall { pure, args } => {
            let Some(pdef) = ctx.core.pures.get(pure.0 as usize) else {
                return ctx.reg.default_expr(&expr.ty, ctx.qualify_types);
            };
            if let Some(body) = &pdef.body
                && expr_uses_verif_only(body)
            {
                return ctx.reg.default_expr(&expr.ty, ctx.qualify_types);
            }
            let pname = ctx
                .reg
                .pure_fun_names
                .get(pure)
                .cloned()
                .unwrap_or_else(|| format!("p_pure_{}", pure.0));
            let arg_strs: Vec<String> = args
                .iter()
                .enumerate()
                .map(|(i, a)| {
                    let exp = pdef
                        .params
                        .get(i)
                        .and_then(|vid| ctx.core.vars.get(vid.0 as usize))
                        .map(|v| &v.ty);
                    emit_expr(ctx, a, exp)
                })
                .collect();
            format!("{pfx}{pname}({})?", arg_strs.join(", "))
        }
        HirExprKind::Unary { op, expr: inner } => {
            let e = emit_expr(ctx, inner, None);
            match op {
                UnaryOp::Neg => format!("-({e})"),
                UnaryOp::Not => format!("!({e})"),
            }
        }
        HirExprKind::Binary { op, lhs, rhs } => emit_binary(ctx, *op, lhs, rhs),
        HirExprKind::Cast {
            expr: inner,
            target,
            ..
        } => emit_cast(ctx, inner, target),
        HirExprKind::Choose(arg) => {
            ctx.warnings.push(Diagnostic::warning(
                expr.span,
                "non-deterministic `choose` lowered to deterministic fallback in Sans-I/O Rust codegen",
            ));
            match arg {
                None => "false".to_string(),
                Some(inner) => {
                    let icode = emit_expr(ctx, inner, None);
                    match &inner.ty {
                        PType::Int => format!(
                            "{{ let _n = {icode}; if _n <= 0 {{ return Err({err}::InvalidOperation(\"choose(n) requires n > 0\".to_string())); }} 0i64 }}"
                        ),
                        PType::Seq(_) => format!(
                            "{{ let _s = {icode}; _s.first().cloned().ok_or_else(|| {err}::InvalidOperation(\"choose(seq) on empty sequence\".to_string()))? }}"
                        ),
                        PType::Set(_) => format!(
                            "{{ let _s = {icode}; _s.iter().next().cloned().ok_or_else(|| {err}::InvalidOperation(\"choose(set) on empty set\".to_string()))? }}"
                        ),
                        PType::Map(_, _) => format!(
                            "{{ let _m = {icode}; _m.keys().next().cloned().ok_or_else(|| {err}::InvalidOperation(\"choose(map) on empty map\".to_string()))? }}"
                        ),
                        _ => ctx.reg.default_expr(&expr.ty, ctx.qualify_types),
                    }
                }
            }
        }
        // Verification-only expressions should never occur in non-ghost runtime code; degrade safely.
        HirExprKind::SpecRef(_)
        | HirExprKind::MachineFieldAccess { .. }
        | HirExprKind::EventPayloadAccess { .. }
        | HirExprKind::Is { .. }
        | HirExprKind::Targets { .. }
        | HirExprKind::Inflight(_)
        | HirExprKind::Unsent(_)
        | HirExprKind::Sent(_)
        | HirExprKind::Received(_)
        | HirExprKind::StateOf(_)
        | HirExprKind::NewSends { .. }
        | HirExprKind::Quant { .. }
        | HirExprKind::Error => ctx.reg.default_expr(&expr.ty, ctx.qualify_types),
    }
}

fn emit_format_arg(ctx: &mut EmitCtx<'_>, arg: &HirExpr) -> String {
    let code = emit_expr(ctx, arg, None);
    match &arg.ty {
        PType::String => code,
        PType::Bool
        | PType::Int
        | PType::Float
        | PType::Machine
        | PType::NamedMachine(_)
        | PType::Interface(_)
        | PType::EventSet(_)
        | PType::Enum(_)
        | PType::Foreign(_)
        | PType::Event
        | PType::EventInstance(_)
        | PType::Any
        | PType::Data => format!("({code}).to_string()"),
        _ => format!("format!(\"{{:?}}\", {code})"),
    }
}

fn emit_binary(ctx: &mut EmitCtx<'_>, op: BinOp, lhs: &HirExpr, rhs: &HirExpr) -> String {
    let err = ctx.step_err();
    let (lhs_exp, rhs_exp) = match op {
        BinOp::Eq | BinOp::Ne => {
            if matches!(lhs.kind, HirExprKind::Null) && !matches!(rhs.kind, HirExprKind::Null) {
                (Some(&rhs.ty), None)
            } else if matches!(rhs.kind, HirExprKind::Null)
                && !matches!(lhs.kind, HirExprKind::Null)
            {
                (None, Some(&lhs.ty))
            } else {
                (None, None)
            }
        }
        _ => (None, None),
    };
    let l = emit_expr(ctx, lhs, lhs_exp);
    let r = emit_expr(ctx, rhs, rhs_exp);
    match op {
        BinOp::Add => {
            if matches!(lhs.ty, PType::String) || matches!(rhs.ty, PType::String) {
                format!("format!(\"{{}}{{}}\", {l}, {r})")
            } else {
                format!("(({l}) + ({r}))")
            }
        }
        BinOp::Sub => format!("(({l}) - ({r}))"),
        BinOp::Mul => format!("(({l}) * ({r}))"),
        BinOp::Div => {
            if matches!(lhs.ty, PType::Int) {
                format!(
                    "{{ let _l = {l}; let _r = {r}; if _r == 0 {{ return Err({err}::InvalidOperation(\"division by zero\".to_string())); }} _l / _r }}"
                )
            } else {
                format!("(({l}) / ({r}))")
            }
        }
        BinOp::Mod => {
            if matches!(lhs.ty, PType::Int) {
                format!(
                    "{{ let _l = {l}; let _r = {r}; if _r == 0 {{ return Err({err}::InvalidOperation(\"modulo by zero\".to_string())); }} _l % _r }}"
                )
            } else {
                format!("(({l}) % ({r}))")
            }
        }
        BinOp::Lt | BinOp::Precedes => format!("(({l}) < ({r}))"),
        BinOp::Gt => format!("(({l}) > ({r}))"),
        BinOp::Le => format!("(({l}) <= ({r}))"),
        BinOp::Ge => format!("(({l}) >= ({r}))"),
        BinOp::Eq | BinOp::Iff => format!("(({l}) == ({r}))"),
        BinOp::Ne => format!("(({l}) != ({r}))"),
        BinOp::And => format!("(({l}) && ({r}))"),
        BinOp::Or => format!("(({l}) || ({r}))"),
        BinOp::Implies => format!("(!({l}) || ({r}))"),
        BinOp::In => match &rhs.ty {
            PType::Map(_, _) => format!("({r}).contains_key(&({l}))"),
            PType::Set(_) | PType::Seq(_) => format!("({r}).contains(&({l}))"),
            _ => "false".to_string(),
        },
    }
}

fn emit_cast(ctx: &mut EmitCtx<'_>, inner: &HirExpr, target: &PType) -> String {
    let err = ctx.step_err();
    let src_norm = normalize_type(&inner.ty);
    let dst_norm = normalize_type(target);
    let code = emit_expr(ctx, inner, None);
    if src_norm == dst_norm {
        return code;
    }
    match (&src_norm, &dst_norm) {
        (NormType::Int, NormType::Float) => format!("(({code}) as f64)"),
        (NormType::Float, NormType::Int) => format!("(({code}) as i64)"),
        (NormType::Enum(_), NormType::Int) => format!("({code}).as_i64()"),
        (NormType::Int, NormType::Enum(eid)) => {
            let ename = ctx
                .reg
                .enum_metas
                .get(eid.0 as usize)
                .map(|e| e.rust_name.as_str())
                .unwrap_or("i64");
            let pfx = ctx.types_prefix();
            format!(
                "{pfx}{ename}::from_i64({code}).ok_or_else(|| {err}::InvalidOperation(\"invalid enum cast\".to_string()))?"
            )
        }
        (NormType::Option(a), b) if a.as_ref() == b => format!(
            "({code}).ok_or_else(|| {err}::InvalidOperation(\"null option unwrap\".to_string()))?"
        ),
        (a, NormType::Option(b)) if a == b.as_ref() => format!("Some({code})"),
        _ => coerce_expr(ctx, code, &inner.ty, target),
    }
}

pub(crate) fn emit_fun_call_expr(ctx: &mut EmitCtx<'_>, fun: FunId, args: &[HirExpr]) -> String {
    let Some(callee) = ctx.core.funs.get(fun.0 as usize) else {
        return "()".to_string();
    };
    let arg_strs: Vec<String> = args
        .iter()
        .enumerate()
        .map(|(i, a)| {
            let exp = callee
                .params
                .get(i)
                .and_then(|vid| ctx.core.vars.get(vid.0 as usize))
                .map(|v| &v.ty);
            emit_expr(ctx, a, exp)
        })
        .collect();

    let arg_bindings: Vec<String> = arg_strs
        .iter()
        .enumerate()
        .map(|(i, s)| format!("let _arg{i} = {s};"))
        .collect();
    let arg_names: Vec<String> = (0..arg_strs.len()).map(|i| format!("_arg{i}")).collect();

    if callee.owner.is_some() {
        let mname = ctx
            .method_names
            .get(&fun)
            .cloned()
            .unwrap_or_else(|| format!("p_fn_{}", fun.0));
        let mut call_args = arg_names;
        if !ctx.is_monitor {
            call_args.push("effects".to_string());
        }
        let call = format!("self.{mname}({})?", call_args.join(", "));
        let body = if fun_uses_flow(callee) {
            if let Some(flow) = &ctx.flow_enum {
                format!(
                    "match {call} {{ {flow}::Done(_v) => _v, {flow}::Goto(_g) => return Ok({flow}::Goto(_g)), {flow}::Enter(_g) => return Ok({flow}::Enter(_g)), {flow}::Raise(_e) => return Ok({flow}::Raise(_e)) }}"
                )
            } else {
                let err = ctx.step_err();
                format!(
                    "match {call} {{ _v => return Err({err}::InvalidOperation(\"unexpected control flow\".to_string())) }}"
                )
            }
        } else {
            call
        };
        if arg_bindings.is_empty() {
            body
        } else {
            format!("{{ {} {body} }}", arg_bindings.join(" "))
        }
    } else {
        let pfx = ctx.types_prefix();
        let gname = ctx
            .reg
            .global_fun_names
            .get(&fun)
            .cloned()
            .unwrap_or_else(|| format!("p_fn_{}", fun.0));
        let mut call_args = arg_names;
        if ctx.has_effects {
            call_args.push("effects".to_string());
        } else {
            call_args.push("&mut Vec::new()".to_string());
        }
        let call = format!("{pfx}{gname}({})?", call_args.join(", "));
        if arg_bindings.is_empty() {
            call
        } else {
            format!("{{ {} {call} }}", arg_bindings.join(" "))
        }
    }
}

/// Packs 0, 1, or N payload expressions according to P's payload rules.
pub(crate) fn emit_payload_expr(
    ctx: &mut EmitCtx<'_>,
    args: &[HirExpr],
    expected_ty: Option<&PType>,
) -> String {
    match args.len() {
        0 => "()".to_string(),
        1 => emit_expr(ctx, &args[0], expected_ty),
        _ => {
            if let Some(exp @ PType::NamedTuple(fields)) = expected_ty
                && fields.len() == args.len()
                && let Some(def) = ctx.reg.named_tuple_def(exp).cloned()
            {
                let pfx = ctx.types_prefix();
                let mut inits = Vec::with_capacity(args.len());
                for ((_, rname, _), (arg, (_, fty))) in
                    def.fields.iter().zip(args.iter().zip(fields.iter()))
                {
                    let val = emit_expr(ctx, arg, Some(fty));
                    inits.push(format!("{rname}: {val}"));
                }
                return format!("{pfx}{} {{ {} }}", def.name, inits.join(", "));
            }
            let exp_elems = match expected_ty {
                Some(PType::Tuple(ts)) => Some(ts.as_slice()),
                _ => None,
            };
            let parts: Vec<String> = args
                .iter()
                .enumerate()
                .map(|(i, a)| emit_expr(ctx, a, exp_elems.and_then(|t| t.get(i))))
                .collect();
            format!("({})", parts.join(", "))
        }
    }
}

/// Constructs an `Event` value from an `event` expression and its payload `args`.
pub(crate) fn emit_event_construction(
    ctx: &mut EmitCtx<'_>,
    event_expr: &HirExpr,
    args: &[HirExpr],
) -> String {
    if let HirExprKind::EventRef(eid) = event_expr.kind {
        return emit_event_by_id(ctx, eid, args);
    }
    emit_expr(ctx, event_expr, Some(&PType::Event))
}

pub(crate) fn emit_event_by_id(ctx: &mut EmitCtx<'_>, eid: EventId, args: &[HirExpr]) -> String {
    let pfx = ctx.types_prefix();
    if eid == EVENT_HALT {
        return format!("{pfx}Event::Halt");
    }
    let Some(meta) = ctx.reg.event_meta(eid).cloned() else {
        return format!("{pfx}Event::Halt");
    };
    if meta.is_unit {
        format!("{pfx}Event::{}", meta.variant_name)
    } else if args.is_empty() {
        let def = ctx.reg.default_expr_norm(&meta.payload, ctx.qualify_types);
        if meta.is_boxed {
            format!("{pfx}Event::{}(Box::new({def}))", meta.variant_name)
        } else {
            format!("{pfx}Event::{}({def})", meta.variant_name)
        }
    } else {
        let payload = emit_payload_expr(ctx, args, Some(&meta.payload_ptype));
        if meta.is_boxed {
            format!("{pfx}Event::{}(Box::new({payload}))", meta.variant_name)
        } else {
            format!("{pfx}Event::{}({payload})", meta.variant_name)
        }
    }
}

fn format_float_lit(f: f64) -> String {
    if f.is_nan() {
        "f64::NAN".to_string()
    } else if f.is_infinite() {
        if f.is_sign_positive() {
            "f64::INFINITY".to_string()
        } else {
            "f64::NEG_INFINITY".to_string()
        }
    } else {
        let s = format!("{f:?}");
        if s.contains('.') || s.contains('e') || s.contains('E') {
            format!("{s}_f64")
        } else {
            format!("{s}.0_f64")
        }
    }
}
