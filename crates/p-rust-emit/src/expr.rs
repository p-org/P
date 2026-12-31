//! Core P IR expression lowering to `#![forbid(unsafe_code)]` Rust expressions.

use std::collections::{BTreeMap, BTreeSet};

use p_diag::{Diagnostic, codes};
use p_ir::p_sema::hir::{
    CollectionOp, EVENT_HALT, EVENT_NULL, EventId, FunId, HirExpr, HirExprKind, HirQuery,
    InterfaceId, MachineId, PureId, QueryOp, QueryOver, VarId, VarRole,
};
use p_ir::p_sema::literals::keys_to_compare;
use p_ir::p_sema::ty::PType;
use p_ir::p_sema::{BinOp, CastKind, UnaryOp};
use p_ir::{CoreProgram, IrFun, IrVar};
use p_span::Span;

use crate::types::{NormType, RustTypeRegistry, normalize_type};

/// What the emission of machines, monitors and functions finds out on the way.
#[derive(Default)]
pub(crate) struct EmitLog {
    /// Constructs that generated Rust cannot run. Any of them makes the export fail.
    pub(crate) errors: Vec<Diagnostic>,
    /// Global functions and pure functions that the emitted code calls.
    pub(crate) called_funs: BTreeSet<FunId>,
    pub(crate) called_pures: BTreeSet<PureId>,
    /// The ones of `called_funs` that a spec or scenario calls itself.
    pub(crate) called_by_specs: BTreeSet<FunId>,
    /// Where the code emitted since this was last emptied has an `assume`.
    pub(crate) assumes: Vec<Span>,
}

impl EmitLog {
    /// A monitor watches a system that runs. It cannot discard the run, and if it stopped with an
    /// error, that would look like a violation.
    pub(crate) fn assume_in_spec(&mut self, span: Span) {
        self.unsupported(
            span,
            "`assume` in a spec",
            "state the assumption in a machine of the model, or export without specs with `--machines-only`",
        );
    }

    pub(crate) fn unsupported(&mut self, span: Span, what: impl std::fmt::Display, help: &str) {
        self.errors.push(
            Diagnostic::error(span, format!("generated Rust cannot run {what}"))
                .with_code(codes::R_UNSUPPORTED_RUST)
                .with_help(help),
        );
    }
}

/// Help for constructs that a machine cannot use if it is to become a Rust state machine.
pub(crate) const HELP_OTHER_MACHINE: &str = "let another machine do this and send the result, or export only the machines that you need with `--machine <name>`";

/// Codegen context passed through expression & statement lowering.
pub(crate) struct EmitCtx<'a> {
    pub(crate) core: &'a CoreProgram,
    pub(crate) reg: &'a RustTypeRegistry,
    /// Prefix types/helpers with `crate::types::` (`true` in `machines.rs` / `monitors.rs`, `false` in `types.rs`).
    pub(crate) qualify_types: bool,
    /// Current machine ID (`None` for global/pure functions).
    pub(crate) current_machine: Option<MachineId>,
    /// True if emitting inside a `spec` / `scenario` monitor (no `effects: &mut Outbox` parameter).
    pub(crate) is_monitor: bool,
    /// True if an `effects: &mut Outbox` mutable borrow is in scope.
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
    /// Monotonic counter for hygienic `__p_tmp_*` codegen temporaries.
    pub(crate) tmp_counter: usize,
    pub(crate) log: &'a mut EmitLog,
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

    pub(crate) fn next_tmp(&mut self, tag: &str) -> String {
        alloc_tmp(&mut self.tmp_counter, tag)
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

/// The value that a field starts with, in the constructor of its machine or monitor.
pub(crate) fn field_start_value(
    core: &CoreProgram,
    reg: &RustTypeRegistry,
    field: &IrVar,
    log: &mut EmitLog,
) -> String {
    let Some(init) = &field.init else {
        return reg.default_expr(&field.ty, true);
    };
    let mut ctx = EmitCtx {
        core,
        reg,
        qualify_types: true,
        current_machine: None,
        is_monitor: false,
        has_effects: false,
        flow_enum: None,
        goto_enum: None,
        field_names: BTreeMap::new(),
        method_names: BTreeMap::new(),
        local_names: BTreeMap::new(),
        ret_var: None,
        ret_ty: PType::Null,
        tmp_counter: 0,
        log,
    };
    emit_expr(&mut ctx, init, Some(&field.ty))
}

pub(crate) fn alloc_tmp(counter: &mut usize, tag: &str) -> String {
    let id = *counter;
    *counter += 1;
    format!("__p_tmp_{tag}_{id}")
}

/// Returns `true` if a machine-local function can execute `goto` or `raise` and therefore
/// returns `Result<<M>Flow<T>, StepError>`.
pub(crate) fn fun_uses_flow(f: &IrFun) -> bool {
    f.owner.is_some() && (f.caps.can_change_state || f.caps.can_raise)
}

/// Returns `true` if an expression references any ghost variable, ghost event, verification-only
/// PLean construct, or verification-only `pure` function (directly or transitively).
pub(crate) fn expr_uses_ghost_or_verif(core: &CoreProgram, expr: &HirExpr) -> bool {
    let mut visited = BTreeSet::new();
    expr_uses_ghost_or_verif_inner(core, expr, &mut visited)
}

fn expr_uses_ghost_or_verif_inner(
    core: &CoreProgram,
    expr: &HirExpr,
    visited_pures: &mut BTreeSet<PureId>,
) -> bool {
    let here = match &expr.kind {
        HirExprKind::SpecRef(_)
        | HirExprKind::MachineFieldAccess { .. }
        | HirExprKind::EventPayloadAccess { .. }
        | HirExprKind::Is { .. }
        | HirExprKind::Targets { .. }
        | HirExprKind::SentBy { .. }
        | HirExprKind::Inflight(_)
        | HirExprKind::Unsent(_)
        | HirExprKind::Sent(_)
        | HirExprKind::Received(_)
        | HirExprKind::StateOf(_)
        | HirExprKind::NewSends { .. }
        | HirExprKind::Quant { .. }
        | HirExprKind::Binary {
            op: BinOp::Precedes,
            ..
        } => true,
        HirExprKind::Var(vid) => core.vars.get(vid.0 as usize).is_some_and(|v| v.is_ghost),
        HirExprKind::EventRef(eid) => core.events.get(eid.0 as usize).is_some_and(|e| e.is_ghost),
        HirExprKind::PureCall { pure, .. } => {
            let body = (core.pures.get(pure.0 as usize)).and_then(|p| p.body.as_ref());
            body.is_some_and(|body| {
                visited_pures.insert(*pure) && {
                    let res = expr_uses_ghost_or_verif_inner(core, body, visited_pures);
                    visited_pures.remove(pure);
                    res
                }
            })
        }
        _ => false,
    };
    here || (expr.children().into_iter())
        .any(|e| expr_uses_ghost_or_verif_inner(core, e, visited_pures))
}

/// Returns `true` if evaluating `expr` can do more than give a value or an error: it calls a
/// function or creates a machine.
pub(crate) fn expr_has_effects(expr: &HirExpr) -> bool {
    matches!(
        expr.kind,
        HirExprKind::Call { .. } | HirExprKind::New { .. }
    ) || expr.children().into_iter().any(expr_has_effects)
}

/// Returns `true` if `src` is structurally assignable to `dst` under P's subtyping rules.
pub(crate) fn is_type_assignable(dst: &PType, src: &PType) -> bool {
    if matches!(dst, PType::Error) || matches!(src, PType::Error) {
        return true;
    }
    if matches!(dst, PType::Any | PType::Data) {
        return true;
    }
    if normalize_type(dst) == normalize_type(src) {
        return true;
    }
    match (dst, src) {
        (
            PType::Option(_)
            | PType::Machine
            | PType::NamedMachine(_)
            | PType::Interface(_)
            | PType::EventSet(_)
            | PType::Event
            | PType::EventInstance(_)
            | PType::Foreign(_),
            PType::Null,
        ) => true,
        (PType::Option(d), PType::Option(s)) => is_type_assignable(d, s),
        (PType::Option(d), s) => is_type_assignable(d, s),
        (PType::Seq(d), PType::Seq(s)) => is_type_assignable(d, s),
        (PType::Set(d), PType::Set(s)) => is_type_assignable(d, s),
        (PType::Map(dk, dv), PType::Map(sk, sv)) => {
            is_type_assignable(dk, sk) && is_type_assignable(dv, sv)
        }
        (PType::Tuple(ds), PType::Tuple(ss)) => {
            ds.len() == ss.len()
                && ds
                    .iter()
                    .zip(ss.iter())
                    .all(|(d, s)| is_type_assignable(d, s))
        }
        (PType::NamedTuple(ds), PType::NamedTuple(ss)) => {
            ds.len() == ss.len()
                && ds
                    .iter()
                    .zip(ss.iter())
                    .all(|((dn, dt), (sn, st))| dn == sn && is_type_assignable(dt, st))
        }
        _ => false,
    }
}

/// Adapts an event payload expression of type `ev_payload_ptype` to a handler / transition / entry
/// parameter of type `target_param_ptype`, supporting subtyping coercions and P 1-tuple unpacking.
pub(crate) fn adapt_event_payload(
    reg: &RustTypeRegistry,
    qualify: bool,
    payload_expr: &str,
    ev_payload_ptype: &PType,
    target_param_ptype: &PType,
    tmp_counter: &mut usize,
) -> Option<String> {
    if is_type_assignable(target_param_ptype, ev_payload_ptype) {
        return Some(coerce_expr_with_reg(
            reg,
            qualify,
            payload_expr.to_string(),
            ev_payload_ptype,
            target_param_ptype,
            tmp_counter,
        ));
    }
    // 1-tuple unpacking: `(T,)` event payload passed to `T` handler parameter.
    if let PType::Tuple(elems) = ev_payload_ptype
        && elems.len() == 1
        && is_type_assignable(target_param_ptype, &elems[0])
    {
        return Some(coerce_expr_with_reg(
            reg,
            qualify,
            format!("({payload_expr}).0"),
            &elems[0],
            target_param_ptype,
            tmp_counter,
        ));
    }
    // 1-tuple packing: `T` event payload passed to `(T,)` handler parameter.
    if let PType::Tuple(elems) = target_param_ptype
        && elems.len() == 1
        && is_type_assignable(&elems[0], ev_payload_ptype)
    {
        let inner = coerce_expr_with_reg(
            reg,
            qualify,
            payload_expr.to_string(),
            ev_payload_ptype,
            &elems[0],
            tmp_counter,
        );
        return Some(format!("({inner},)"));
    }
    None
}

fn ptype_contains_data(ty: &PType) -> bool {
    match ty {
        PType::Data => true,
        PType::Option(a) | PType::Seq(a) | PType::Set(a) => ptype_contains_data(a),
        PType::Map(k, v) => ptype_contains_data(k) || ptype_contains_data(v),
        PType::Tuple(ts) => ts.iter().any(ptype_contains_data),
        PType::NamedTuple(fs) => fs.iter().any(|(_, t)| ptype_contains_data(t)),
        _ => false,
    }
}

fn ptype_is_definitely_data(ty: &PType) -> bool {
    match ty {
        PType::Null | PType::Bool | PType::Int | PType::Float | PType::String | PType::Enum(_) => {
            true
        }
        PType::Event | PType::EventInstance(_) => true,
        PType::Data => true,
        PType::Option(a) | PType::Seq(a) | PType::Set(a) => ptype_is_definitely_data(a),
        PType::Map(k, v) => ptype_is_definitely_data(k) && ptype_is_definitely_data(v),
        PType::Tuple(ts) => ts.iter().all(ptype_is_definitely_data),
        PType::NamedTuple(fs) => fs.iter().all(|(_, t)| ptype_is_definitely_data(t)),
        PType::Any
        | PType::Machine
        | PType::NamedMachine(_)
        | PType::Interface(_)
        | PType::EventSet(_)
        | PType::Foreign(_)
        | PType::Error => false,
    }
}

pub(crate) fn emit_expr(
    ctx: &mut EmitCtx<'_>,
    expr: &HirExpr,
    expected_ty: Option<&PType>,
) -> String {
    let raw = emit_expr_inner(ctx, expr, expected_ty);
    if let Some(exp_ty) = expected_ty {
        coerce_expr_with_reg(
            ctx.reg,
            ctx.qualify_types,
            raw,
            &expr.ty,
            exp_ty,
            &mut ctx.tmp_counter,
        )
    } else {
        raw
    }
}

/// Boxes a typed Rust expression of normalized type `norm` into `PAny`.
pub(crate) fn emit_box_norm_to_any(
    reg: &RustTypeRegistry,
    qualify: bool,
    code: String,
    norm: &NormType,
    tmp_counter: &mut usize,
) -> String {
    let pfx = if qualify { "crate::types::" } else { "" };
    match norm {
        NormType::Any => code,
        NormType::Unit => {
            if code == "()" {
                format!("{pfx}PAny::Null")
            } else {
                format!("{{ let _ = {code}; {pfx}PAny::Null }}")
            }
        }
        NormType::Bool => format!("{pfx}PAny::Bool({code})"),
        NormType::Int => format!("{pfx}PAny::Int({code})"),
        NormType::Float => format!("{pfx}PAny::Float({code})"),
        NormType::String => format!("{pfx}PAny::String({code})"),
        NormType::MachineRef => format!("{pfx}PAny::from_machine({code})"),
        NormType::EventMsg => format!("{pfx}PAny::from_event({code})"),
        NormType::Enum(eid) => {
            let name = reg
                .enum_metas
                .get(eid.0 as usize)
                .map(|e| e.rust_name.as_str())
                .unwrap_or("");
            format!("{pfx}PAny::Enum({pfx}PEnum::{name}({code}))")
        }
        NormType::Foreign(fid) => {
            let orig = reg
                .foreign_orig_names
                .get(*fid as usize)
                .map(|s| s.as_str())
                .unwrap_or("");
            format!("{pfx}PAny::Foreign({orig:?}, ({code}).0)")
        }
        NormType::Option(inner) => {
            let v = alloc_tmp(tmp_counter, "opt");
            let boxed = emit_box_norm_to_any(reg, qualify, v.clone(), inner, tmp_counter);
            format!(
                "match {code} {{ std::option::Option::None => {pfx}PAny::Null, std::option::Option::Some({v}) => {boxed} }}"
            )
        }
        NormType::Seq(inner) => {
            let out = alloc_tmp(tmp_counter, "seq");
            let item = alloc_tmp(tmp_counter, "el");
            let boxed = emit_box_norm_to_any(reg, qualify, item.clone(), inner, tmp_counter);
            format!(
                "{{ let mut {out} = std::vec::Vec::new(); for {item} in {code} {{ {out}.push({boxed}); }} {pfx}PAny::Seq({out}) }}"
            )
        }
        NormType::Set(inner) => {
            let out = alloc_tmp(tmp_counter, "set");
            let item = alloc_tmp(tmp_counter, "el");
            let boxed = emit_box_norm_to_any(reg, qualify, item.clone(), inner, tmp_counter);
            format!(
                "{{ let mut {out} = std::collections::BTreeSet::new(); for {item} in {code} {{ {out}.insert({boxed}); }} {pfx}PAny::Set({out}) }}"
            )
        }
        NormType::Map(k, v) => {
            let out = alloc_tmp(tmp_counter, "map");
            let ki = alloc_tmp(tmp_counter, "mk");
            let vi = alloc_tmp(tmp_counter, "mv");
            let bk = emit_box_norm_to_any(reg, qualify, ki.clone(), k, tmp_counter);
            let bv = emit_box_norm_to_any(reg, qualify, vi.clone(), v, tmp_counter);
            format!(
                "{{ let mut {out} = std::collections::BTreeMap::new(); for ({ki}, {vi}) in {code} {{ {out}.insert({bk}, {bv}); }} {pfx}PAny::Map({out}) }}"
            )
        }
        NormType::Tuple(ts) => {
            if ts.is_empty() {
                return format!("{{ let _ = {code}; {pfx}PAny::Null }}");
            }
            let tup = alloc_tmp(tmp_counter, "tup");
            let mut elems = Vec::with_capacity(ts.len());
            for (i, t) in ts.iter().enumerate() {
                let b = emit_box_norm_to_any(reg, qualify, format!("{tup}.{i}"), t, tmp_counter);
                elems.push(b);
            }
            format!(
                "{{ let {tup} = {code}; {pfx}PAny::Tuple(vec![{}]) }}",
                elems.join(", ")
            )
        }
        NormType::NamedTuple(fs) => {
            let Some(def) = reg.named_tuple_def_norm(fs) else {
                return format!("{{ let _ = {code}; {pfx}PAny::Null }}");
            };
            let rec = alloc_tmp(tmp_counter, "rec");
            let mut names = Vec::with_capacity(def.fields.len());
            let mut values = Vec::with_capacity(def.fields.len());
            for (orig, rname, fty) in &def.fields {
                let field = format!("{rec}.{rname}");
                names.push(format!("{:?}", orig.as_str()));
                values.push(emit_box_norm_to_any(reg, qualify, field, fty, tmp_counter));
            }
            format!(
                "{{ let {rec} = {code}; {pfx}PAny::NamedTuple(&[{}], vec![{}]) }}",
                names.join(", "),
                values.join(", ")
            )
        }
    }
}

/// Checked downcast from `PAny` to `target_ty`, returning `Err(StepError::InvalidOperation(...))`
/// on any dynamic type mismatch (and rejecting machine/foreign values for `PType::Data`).
pub(crate) fn emit_checked_from_any(
    reg: &RustTypeRegistry,
    qualify: bool,
    code: String,
    target_ty: &PType,
    tmp_counter: &mut usize,
) -> String {
    let pfx = if qualify { "crate::types::" } else { "" };
    let err = if qualify {
        "crate::types::StepError"
    } else {
        "StepError"
    };
    match target_ty {
        PType::Error | PType::Any => code,
        PType::Data => {
            let v = alloc_tmp(tmp_counter, "data");
            format!(
                "{{ let {v} = {code}; if {v}.contains_machine() {{ return std::result::Result::Err({err}::InvalidOperation(\"invalid 'as' cast: value contains machine or foreign handle\".to_string())); }} {v} }}"
            )
        }
        PType::Null => {
            format!(
                "match {code} {{ {pfx}PAny::Null => (), _ => return std::result::Result::Err({err}::InvalidOperation(\"invalid 'as' cast to null\".to_string())) }}"
            )
        }
        PType::Bool => {
            let v = alloc_tmp(tmp_counter, "b");
            format!(
                "match {code} {{ {pfx}PAny::Bool({v}) => {v}, _ => return std::result::Result::Err({err}::InvalidOperation(\"invalid 'as' cast to bool\".to_string())) }}"
            )
        }
        PType::Int => {
            let v = alloc_tmp(tmp_counter, "i");
            format!(
                "match {code} {{ {pfx}PAny::Int({v}) => {v}, _ => return std::result::Result::Err({err}::InvalidOperation(\"invalid 'as' cast to int\".to_string())) }}"
            )
        }
        PType::Float => {
            let v = alloc_tmp(tmp_counter, "f");
            format!(
                "match {code} {{ {pfx}PAny::Float({v}) => {v}, _ => return std::result::Result::Err({err}::InvalidOperation(\"invalid 'as' cast to float\".to_string())) }}"
            )
        }
        PType::String => {
            let v = alloc_tmp(tmp_counter, "s");
            format!(
                "match {code} {{ {pfx}PAny::String({v}) => {v}, _ => return std::result::Result::Err({err}::InvalidOperation(\"invalid 'as' cast to string\".to_string())) }}"
            )
        }
        PType::Machine | PType::NamedMachine(_) | PType::Interface(_) | PType::EventSet(_) => {
            let v = alloc_tmp(tmp_counter, "m");
            format!(
                "match {code} {{ {pfx}PAny::Machine({v}) => {v}, {pfx}PAny::Null => {pfx}MachineId(0), _ => return std::result::Result::Err({err}::InvalidOperation(\"invalid 'as' cast to machine\".to_string())) }}"
            )
        }
        PType::Event => {
            let v = alloc_tmp(tmp_counter, "ev");
            format!(
                "match {code} {{ {pfx}PAny::Event({v}) => *{v}, {pfx}PAny::Null => {pfx}Event::Null, _ => return std::result::Result::Err({err}::InvalidOperation(\"invalid 'as' cast to event\".to_string())) }}"
            )
        }
        PType::EventInstance(eid) => {
            let v = alloc_tmp(tmp_counter, "ev");
            if *eid == EVENT_NULL {
                return format!(
                    "match {code} {{ {pfx}PAny::Null => {pfx}Event::Null, {pfx}PAny::Event({v}) if matches!(*{v}, {pfx}Event::Null) => *{v}, _ => return std::result::Result::Err({err}::InvalidOperation(\"invalid 'as' cast to null event\".to_string())) }}"
                );
            }
            let pat = if *eid == EVENT_HALT {
                format!("{pfx}Event::Halt")
            } else if let Some(meta) = reg.event_meta(*eid) {
                if meta.is_unit {
                    format!("{pfx}Event::{}", meta.variant_name)
                } else {
                    format!("{pfx}Event::{}(_)", meta.variant_name)
                }
            } else {
                format!("{pfx}Event::Null")
            };
            format!(
                "match {code} {{ {pfx}PAny::Null => {pfx}Event::Null, {pfx}PAny::Event({v}) if matches!(*{v}, {pfx}Event::Null | {pat}) => *{v}, _ => return std::result::Result::Err({err}::InvalidOperation(\"invalid 'as' cast to event instance\".to_string())) }}"
            )
        }
        PType::Enum(eid) => {
            let Some(en) = reg.enum_metas.get(eid.0 as usize) else {
                return format!(
                    "return std::result::Result::Err({err}::InvalidOperation(\"unknown enum type in 'as' cast\".to_string()))"
                );
            };
            let v = alloc_tmp(tmp_counter, "en");
            let orig = en.orig_name.as_str();
            let rname = &en.rust_name;
            format!(
                "match {code} {{ {pfx}PAny::Enum({pfx}PEnum::{rname}({v})) => {v}, _ => return std::result::Result::Err({err}::InvalidOperation(\"invalid 'as' cast to enum {orig}\".to_string())) }}"
            )
        }
        PType::Foreign(fid) => {
            let orig = reg
                .foreign_orig_names
                .get(fid.0 as usize)
                .map(|s| s.as_str())
                .unwrap_or("");
            let rname = reg
                .foreign_names
                .get(fid.0 as usize)
                .map(String::as_str)
                .unwrap_or("String");
            let fn_var = alloc_tmp(tmp_counter, "fn");
            let s_var = alloc_tmp(tmp_counter, "fs");
            format!(
                "match {code} {{ {pfx}PAny::Null => <{pfx}{rname} as std::default::Default>::default(), {pfx}PAny::Foreign({fn_var}, {s_var}) if {fn_var} == {orig:?} => {pfx}{rname}({s_var}), _ => return std::result::Result::Err({err}::InvalidOperation(\"invalid 'as' cast to foreign type {orig}\".to_string())) }}"
            )
        }
        PType::Option(inner) => {
            let v = alloc_tmp(tmp_counter, "opt");
            let conv = emit_checked_from_any(reg, qualify, v.clone(), inner, tmp_counter);
            format!(
                "match {code} {{ {pfx}PAny::Null => std::option::Option::None, {v} => std::option::Option::Some({conv}) }}"
            )
        }
        PType::Seq(elem) => {
            let xs = alloc_tmp(tmp_counter, "xs");
            let out = alloc_tmp(tmp_counter, "seq");
            let item = alloc_tmp(tmp_counter, "el");
            let conv = emit_checked_from_any(reg, qualify, item.clone(), elem, tmp_counter);
            format!(
                "match {code} {{ {pfx}PAny::Seq({xs}) => {{ let mut {out} = std::vec::Vec::with_capacity({xs}.len()); for {item} in {xs} {{ {out}.push({conv}); }} {out} }}, _ => return std::result::Result::Err({err}::InvalidOperation(\"invalid 'as' cast to seq\".to_string())) }}"
            )
        }
        PType::Set(elem) => {
            let xs = alloc_tmp(tmp_counter, "xs");
            let out = alloc_tmp(tmp_counter, "set");
            let item = alloc_tmp(tmp_counter, "el");
            let conv = emit_checked_from_any(reg, qualify, item.clone(), elem, tmp_counter);
            format!(
                "match {code} {{ {pfx}PAny::Set({xs}) => {{ let mut {out} = std::collections::BTreeSet::new(); for {item} in {xs} {{ {out}.insert({conv}); }} {out} }}, _ => return std::result::Result::Err({err}::InvalidOperation(\"invalid 'as' cast to set\".to_string())) }}"
            )
        }
        PType::Map(k, v) => {
            let m = alloc_tmp(tmp_counter, "mp");
            let out = alloc_tmp(tmp_counter, "map");
            let ki = alloc_tmp(tmp_counter, "mk");
            let vi = alloc_tmp(tmp_counter, "mv");
            let ck = emit_checked_from_any(reg, qualify, ki.clone(), k, tmp_counter);
            let cv = emit_checked_from_any(reg, qualify, vi.clone(), v, tmp_counter);
            format!(
                "match {code} {{ {pfx}PAny::Map({m}) => {{ let mut {out} = std::collections::BTreeMap::new(); for ({ki}, {vi}) in {m} {{ {out}.insert({ck}, {cv}); }} {out} }}, _ => return std::result::Result::Err({err}::InvalidOperation(\"invalid 'as' cast to map\".to_string())) }}"
            )
        }
        PType::Tuple(ts) => {
            if ts.is_empty() {
                let xs = alloc_tmp(tmp_counter, "xs");
                return format!(
                    "match {code} {{ {pfx}PAny::Null => (), {pfx}PAny::Tuple({xs}) if {xs}.is_empty() => (), _ => return std::result::Result::Err({err}::InvalidOperation(\"invalid 'as' cast to ()\".to_string())) }}"
                );
            }
            let xs = alloc_tmp(tmp_counter, "xs");
            let it = alloc_tmp(tmp_counter, "it");
            let mut stmts = Vec::with_capacity(ts.len() + 1);
            stmts.push(format!("let mut {it} = {xs}.into_iter();"));
            let mut vars = Vec::with_capacity(ts.len());
            for t in ts {
                let ev = alloc_tmp(tmp_counter, "te");
                let raw = format!("{it}.next().unwrap()");
                let conv = emit_checked_from_any(reg, qualify, raw, t, tmp_counter);
                stmts.push(format!("let {ev} = {conv};"));
                vars.push(ev);
            }
            let tup_expr = if vars.len() == 1 {
                format!("({},)", vars[0])
            } else {
                format!("({})", vars.join(", "))
            };
            format!(
                "match {code} {{ {pfx}PAny::Tuple({xs}) if {xs}.len() == {} => {{ {} {tup_expr} }}, _ => return std::result::Result::Err({err}::InvalidOperation(\"invalid 'as' cast to tuple\".to_string())) }}",
                ts.len(),
                stmts.join(" ")
            )
        }
        PType::NamedTuple(fs) => {
            let Some(def) = reg.named_tuple_def(target_ty) else {
                return format!(
                    "match {code} {{ {pfx}PAny::Null => (), _ => return std::result::Result::Err({err}::InvalidOperation(\"invalid 'as' cast to named tuple\".to_string())) }}"
                );
            };
            let xs = alloc_tmp(tmp_counter, "fs");
            let it = alloc_tmp(tmp_counter, "fit");
            let mut names = Vec::with_capacity(fs.len());
            let mut stmts = Vec::with_capacity(fs.len());
            let mut inits = Vec::with_capacity(fs.len());
            for ((orig, fty), (_, rname, _)) in fs.iter().zip(def.fields.iter()) {
                let val = alloc_tmp(tmp_counter, "fval");
                let next = format!("{it}.next().unwrap()");
                let conv = emit_checked_from_any(reg, qualify, next, fty, tmp_counter);
                names.push(format!("{:?}", orig.as_str()));
                stmts.push(format!("let {val} = {conv};"));
                inits.push(format!("{rname}: {val}"));
            }
            let named_arm = format!(
                "{pfx}PAny::NamedTuple(&[{}], {xs}) => {{ let mut {it} = {xs}.into_iter(); {} {pfx}{} {{ {} }} }}",
                names.join(", "),
                stmts.join(" "),
                def.name,
                inits.join(", ")
            );
            format!(
                "match {code} {{ {named_arm}, _ => return std::result::Result::Err({err}::InvalidOperation(\"invalid 'as' cast to named tuple\".to_string())) }}"
            )
        }
    }
}

/// Coerces an emitted expression of type `src` to expected type `dst` (handling `PAny`, `PType::Data`,
/// `Option`, `Null`, and covariant `Seq`/`Set`/`Map`/`Tuple`/`NamedTuple` subtyping).
pub(crate) fn coerce_expr_with_reg(
    reg: &RustTypeRegistry,
    qualify: bool,
    code: String,
    src: &PType,
    dst: &PType,
    tmp_counter: &mut usize,
) -> String {
    if matches!(dst, PType::Error) || matches!(src, PType::Error) {
        return code;
    }
    let pfx = if qualify { "crate::types::" } else { "" };
    let err = if qualify {
        "crate::types::StepError"
    } else {
        "StepError"
    };

    if matches!(dst, PType::Any) {
        return emit_box_norm_to_any(reg, qualify, code, &normalize_type(src), tmp_counter);
    }
    if matches!(dst, PType::Data) {
        let boxed = emit_box_norm_to_any(reg, qualify, code, &normalize_type(src), tmp_counter);
        if ptype_is_definitely_data(src) {
            return boxed;
        }
        let v = alloc_tmp(tmp_counter, "data");
        return format!(
            "{{ let {v} = {boxed}; if {v}.contains_machine() {{ return std::result::Result::Err({err}::InvalidOperation(\"value containing machine or foreign handle cannot be assigned to 'data'\".to_string())); }} {v} }}"
        );
    }

    let sn = normalize_type(src);
    let dn = normalize_type(dst);
    if sn == dn && !ptype_contains_data(dst) {
        return code;
    }

    if matches!(src, PType::Any | PType::Data) {
        return emit_checked_from_any(reg, qualify, code, dst, tmp_counter);
    }

    match (src, dst) {
        (PType::Null, PType::Option(_)) => {
            if code == "()" || code == "std::option::Option::None" {
                "std::option::Option::None".to_string()
            } else {
                format!("{{ let _ = {code}; std::option::Option::None }}")
            }
        }
        (
            PType::Null,
            PType::Machine | PType::NamedMachine(_) | PType::Interface(_) | PType::EventSet(_),
        ) => {
            if code == "()" || code == format!("{pfx}MachineId(0)") {
                format!("{pfx}MachineId(0)")
            } else {
                format!("{{ let _ = {code}; {pfx}MachineId(0) }}")
            }
        }
        (PType::Null, PType::Event | PType::EventInstance(_)) => {
            if code == "()" || code == format!("{pfx}Event::Null") {
                format!("{pfx}Event::Null")
            } else {
                format!("{{ let _ = {code}; {pfx}Event::Null }}")
            }
        }
        (PType::Null, PType::Foreign(fid)) => {
            let rname = reg
                .foreign_names
                .get(fid.0 as usize)
                .map(String::as_str)
                .unwrap_or("String");
            format!("<{pfx}{rname} as std::default::Default>::default()")
        }
        (PType::Option(s), PType::Option(d)) => {
            let v = alloc_tmp(tmp_counter, "opt");
            let inner = coerce_expr_with_reg(reg, qualify, v.clone(), s, d, tmp_counter);
            format!(
                "match {code} {{ std::option::Option::None => std::option::Option::None, std::option::Option::Some({v}) => std::option::Option::Some({inner}) }}"
            )
        }
        (_, PType::Option(d)) => {
            let inner = coerce_expr_with_reg(reg, qualify, code, src, d, tmp_counter);
            format!("std::option::Option::Some({inner})")
        }
        (PType::Seq(s), PType::Seq(d)) => {
            let out = alloc_tmp(tmp_counter, "seq");
            let item = alloc_tmp(tmp_counter, "el");
            let inner = coerce_expr_with_reg(reg, qualify, item.clone(), s, d, tmp_counter);
            format!(
                "{{ let mut {out} = std::vec::Vec::new(); for {item} in {code} {{ {out}.push({inner}); }} {out} }}"
            )
        }
        (PType::Set(s), PType::Set(d)) => {
            let out = alloc_tmp(tmp_counter, "set");
            let item = alloc_tmp(tmp_counter, "el");
            let inner = coerce_expr_with_reg(reg, qualify, item.clone(), s, d, tmp_counter);
            format!(
                "{{ let mut {out} = std::collections::BTreeSet::new(); for {item} in {code} {{ {out}.insert({inner}); }} {out} }}"
            )
        }
        (PType::Map(sk, sv), PType::Map(dk, dv)) => {
            let out = alloc_tmp(tmp_counter, "map");
            let ki = alloc_tmp(tmp_counter, "mk");
            let vi = alloc_tmp(tmp_counter, "mv");
            let ck = coerce_expr_with_reg(reg, qualify, ki.clone(), sk, dk, tmp_counter);
            let cv = coerce_expr_with_reg(reg, qualify, vi.clone(), sv, dv, tmp_counter);
            format!(
                "{{ let mut {out} = std::collections::BTreeMap::new(); for ({ki}, {vi}) in {code} {{ {out}.insert({ck}, {cv}); }} {out} }}"
            )
        }
        (PType::Tuple(ss), PType::Tuple(ds)) if ss.len() == ds.len() => {
            let tup = alloc_tmp(tmp_counter, "tup");
            let mut parts = Vec::with_capacity(ss.len());
            for (i, (s, d)) in ss.iter().zip(ds.iter()).enumerate() {
                parts.push(coerce_expr_with_reg(
                    reg,
                    qualify,
                    format!("{tup}.{i}"),
                    s,
                    d,
                    tmp_counter,
                ));
            }
            if parts.len() == 1 {
                format!("{{ let {tup} = {code}; ({},) }}", parts[0])
            } else {
                format!("{{ let {tup} = {code}; ({}) }}", parts.join(", "))
            }
        }
        (PType::NamedTuple(ss), PType::NamedTuple(ds)) if ss.len() == ds.len() => {
            let (Some(sdef), Some(ddef)) = (reg.named_tuple_def(src), reg.named_tuple_def(dst))
            else {
                return code;
            };
            let rec = alloc_tmp(tmp_counter, "rec");
            let mut inits = Vec::with_capacity(ds.len());
            for (((_, s_rname, _), (_, sty)), ((_, d_rname, _), (_, dty))) in sdef
                .fields
                .iter()
                .zip(ss.iter())
                .zip(ddef.fields.iter().zip(ds.iter()))
            {
                let val = coerce_expr_with_reg(
                    reg,
                    qualify,
                    format!("{rec}.{s_rname}"),
                    sty,
                    dty,
                    tmp_counter,
                );
                inits.push(format!("{d_rname}: {val}"));
            }
            format!(
                "{{ let {rec} = {code}; {pfx}{} {{ {} }} }}",
                ddef.name,
                inits.join(", ")
            )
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
            if *eid == EVENT_NULL {
                return format!("{pfx}Event::Null");
            }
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
            format!("{pfx}Event::Null")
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
        HirExprKind::Float(f) => format!("{pfx}PFloat::new({})", format_float_lit(*f)),
        HirExprKind::Null => {
            let ty = match expected_ty {
                Some(t) if !matches!(t, PType::Null | PType::Error) => t,
                _ => &expr.ty,
            };
            match ty {
                PType::Option(_) => "std::option::Option::None".to_string(),
                PType::Machine
                | PType::NamedMachine(_)
                | PType::Interface(_)
                | PType::EventSet(_) => format!("{pfx}MachineId(0)"),
                PType::Event | PType::EventInstance(_) => format!("{pfx}Event::Null"),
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
            ctx.log
                .unsupported(expr.span, "the choice `$`", HELP_OTHER_MACHINE);
            "false".to_string()
        }
        HirExprKind::Tuple(es) => {
            // The parts keep their own types. The caller coerces the whole tuple.
            let parts: Vec<String> = es.iter().map(|e| emit_expr(ctx, e, None)).collect();
            if let [part] = parts.as_slice() {
                format!("({part},)")
            } else {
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
            match &base.ty {
                PType::Map(k, _) => {
                    let icode = emit_expr(ctx, index, Some(k.as_ref()));
                    let m = ctx.next_tmp("m");
                    let kv = ctx.next_tmp("k");
                    format!(
                        "{{ let {m} = {bcode}; let {kv} = {icode}; {m}.get(&{kv}).cloned().ok_or_else(|| {err}::InvalidOperation(format!(\"map key {{{kv}:?}} not found\")))? }}"
                    )
                }
                PType::Set(_) => {
                    let icode = emit_expr(ctx, index, Some(&PType::Int));
                    let s = ctx.next_tmp("s");
                    let iv = ctx.next_tmp("i");
                    let uv = ctx.next_tmp("u");
                    format!(
                        "{{ let {s} = {bcode}; let {iv} = {icode}; let {uv} = usize::try_from({iv}).map_err(|_| {err}::InvalidOperation(format!(\"negative or out-of-range set index {{{iv}}}\")))?; {s}.iter().nth({uv}).cloned().ok_or_else(|| {err}::InvalidOperation(format!(\"set index {{{iv}}} out of bounds (len {{}})\", {s}.len())))? }}"
                    )
                }
                _ => {
                    let icode = emit_expr(ctx, index, Some(&PType::Int));
                    let s = ctx.next_tmp("s");
                    let iv = ctx.next_tmp("i");
                    let uv = ctx.next_tmp("u");
                    format!(
                        "{{ let {s} = {bcode}; let {iv} = {icode}; let {uv} = usize::try_from({iv}).map_err(|_| {err}::InvalidOperation(format!(\"negative or out-of-range sequence index {{{iv}}}\")))?; {s}.get({uv}).cloned().ok_or_else(|| {err}::InvalidOperation(format!(\"sequence index {{{iv}}} out of bounds (len {{}})\", {s}.len())))? }}"
                    )
                }
            }
        }
        HirExprKind::Keys(inner) => {
            let code = emit_expr(ctx, inner, None);
            format!("({code}).keys().cloned().collect::<std::vec::Vec<_>>()")
        }
        HirExprKind::Values(inner) => {
            let code = emit_expr(ctx, inner, None);
            format!("({code}).values().cloned().collect::<std::vec::Vec<_>>()")
        }
        HirExprKind::Sizeof(inner) => {
            let code = emit_expr(ctx, inner, None);
            format!("(({code}).len() as i64)")
        }
        HirExprKind::Collection { op, args } => emit_collection(ctx, *op, args, &expr.ty),
        HirExprKind::Query(q) => emit_query(ctx, q, &expr.ty),
        HirExprKind::If(parts) => {
            let cond = emit_expr(ctx, &parts[0], None);
            let then = emit_expr(ctx, &parts[1], Some(&expr.ty));
            let other = emit_expr(ctx, &parts[2], Some(&expr.ty));
            format!("(if {cond} {{ {then} }} else {{ {other} }})")
        }
        HirExprKind::Default(ty) => ctx.reg.default_expr(ty, ctx.qualify_types),
        HirExprKind::New { interface, args } => {
            let new = emit_new_machine(ctx, *interface, args);
            let tmp = ctx.next_tmp("new");
            format!("{{ let {tmp} = {new}; effects.create({tmp})? }}")
        }
        HirExprKind::Call { fun, args } => emit_fun_call_expr(ctx, *fun, args),
        HirExprKind::PureCall { pure, args } => {
            let Some(pdef) = ctx.core.pures.get(pure.0 as usize) else {
                return ctx.reg.default_expr(&expr.ty, ctx.qualify_types);
            };
            if let Some(body) = &pdef.body
                && expr_uses_ghost_or_verif(ctx.core, body)
            {
                ctx.log.unsupported(
                    expr.span,
                    format_args!("'{}', which is for proofs only", pdef.name),
                    HELP_PROOF_ONLY,
                );
                return ctx.reg.default_expr(&expr.ty, ctx.qualify_types);
            }
            ctx.log.called_pures.insert(*pure);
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
                UnaryOp::Neg => {
                    if matches!(inner.ty, PType::Int) {
                        format!("({e}).wrapping_neg()")
                    } else {
                        format!("-({e})")
                    }
                }
                UnaryOp::Not => format!("!({e})"),
            }
        }
        HirExprKind::Binary { op, lhs, rhs } => emit_binary(ctx, *op, lhs, rhs),
        HirExprKind::Cast {
            expr: inner,
            target,
            kind,
        } => emit_cast(ctx, inner, target, *kind),
        HirExprKind::Choose(_) => {
            ctx.log
                .unsupported(expr.span, "the choice `choose`", HELP_OTHER_MACHINE);
            ctx.reg.default_expr(&expr.ty, ctx.qualify_types)
        }
        HirExprKind::SpecRef(_)
        | HirExprKind::MachineFieldAccess { .. }
        | HirExprKind::EventPayloadAccess { .. }
        | HirExprKind::Is { .. }
        | HirExprKind::Targets { .. }
        | HirExprKind::SentBy { .. }
        | HirExprKind::Inflight(_)
        | HirExprKind::Unsent(_)
        | HirExprKind::Sent(_)
        | HirExprKind::Received(_)
        | HirExprKind::StateOf(_)
        | HirExprKind::NewSends { .. }
        | HirExprKind::Quant { .. }
        | HirExprKind::Error => {
            ctx.log
                .unsupported(expr.span, "an expression for proofs only", HELP_PROOF_ONLY);
            ctx.reg.default_expr(&expr.ty, ctx.qualify_types)
        }
    }
}

const HELP_PROOF_ONLY: &str = "use it in a `ghost` declaration, an `assert` or an `assume`";

/// A `format` argument as a string, written the way the checker writes it.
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
        _ => {
            let boxed = emit_box_norm_to_any(
                ctx.reg,
                ctx.qualify_types,
                code,
                &normalize_type(&arg.ty),
                &mut ctx.tmp_counter,
            );
            format!("({boxed}).to_string()")
        }
    }
}

/// `new I(args)` as a value of the generated `NewMachine` enum.
pub(crate) fn emit_new_machine(
    ctx: &mut EmitCtx<'_>,
    interface: InterfaceId,
    args: &[HirExpr],
) -> String {
    let pfx = ctx.types_prefix();
    let meta = &ctx.reg.new_machines[interface.0 as usize];
    if meta.is_unit() {
        return format!("{pfx}NewMachine::{}", meta.variant_name);
    }
    let payload = if args.is_empty() {
        ctx.reg.default_expr(&meta.payload_ptype, ctx.qualify_types)
    } else {
        emit_payload_expr(ctx, args, Some(&meta.payload_ptype))
    };
    format!("{pfx}NewMachine::{}({payload})", meta.variant_name)
}

fn emit_collection(
    ctx: &mut EmitCtx<'_>,
    op: CollectionOp,
    args: &[HirExpr],
    ty: &PType,
) -> String {
    match op {
        CollectionOp::Literal => return emit_literal(ctx, args, ty),
        CollectionOp::With(place) => return emit_with(ctx, args, place, ty),
        _ => {}
    }
    let err = ctx.step_err();
    let key_ty = match args.first().map(|a| &a.ty) {
        Some(PType::Map(t, _) | PType::Set(t) | PType::Seq(t)) => Some((**t).clone()),
        _ => None,
    };
    let is_map = matches!(args.first().map(|a| &a.ty), Some(PType::Map(..)));
    let inside = match ty {
        PType::Option(t) => Some(&**t),
        _ => None,
    };
    let not_null = inside.map_or("", |t| without_null(ctx, t));
    let mut lets = String::new();
    let mut names = Vec::with_capacity(args.len());
    for (i, arg) in args.iter().enumerate() {
        let expected = match (op, i) {
            (CollectionOp::Some, _) => inside,
            (CollectionOp::Concat | CollectionOp::Min | CollectionOp::Max, _) => Some(ty),
            (_, 0) => None,
            (CollectionOp::Union | CollectionOp::Intersect | CollectionOp::Difference, _) => {
                Some(ty)
            }
            (CollectionOp::IsSubset, _) => Some(&args[0].ty),
            (CollectionOp::Slice, _) => None,
            (CollectionOp::ValueOr, _) => Some(ty),
            (_, 1) => key_ty.as_ref(),
            _ => Some(ty),
        };
        let code = emit_expr(ctx, arg, expected);
        let name = ctx.next_tmp("c");
        lets.push_str(&format!("let {name} = {code}; "));
        names.push(name);
    }
    let value = match (op, names.as_slice()) {
        (CollectionOp::Get, [m, k, d]) => format!("{m}.get(&{k}).cloned().unwrap_or({d})"),
        (CollectionOp::Find, [m, k]) => format!("{m}.get(&{k}).cloned(){not_null}"),
        (CollectionOp::Some, [v]) => format!("std::option::Option::Some({v}){not_null}"),
        (CollectionOp::ValueOr, [x, d]) => format!("{x}.unwrap_or({d})"),
        (CollectionOp::Value, [x]) => format!(
            "{x}.ok_or_else(|| {err}::InvalidOperation(\"the option is empty\".to_string()))?"
        ),
        (CollectionOp::Contains, [m, k]) if is_map => format!("{m}.contains_key(&{k})"),
        (CollectionOp::Contains, [c, x]) => format!("{c}.contains(&{x})"),
        (CollectionOp::Last, [s]) => format!(
            "{s}.last().cloned().ok_or_else(|| {err}::InvalidOperation(\"the sequence is empty\".to_string()))?"
        ),
        (CollectionOp::KeySet, [m]) => {
            format!("{m}.keys().cloned().collect::<std::collections::BTreeSet<_>>()")
        }
        (_, names) => emit_built_in(ctx, op, names, args),
    };
    format!("{{ {lets}{value} }}")
}

/// An operation of the library. `names` are variables that hold the values of `args`.
fn emit_built_in(
    ctx: &EmitCtx<'_>,
    op: CollectionOp,
    names: &[String],
    args: &[HirExpr],
) -> String {
    let err = ctx.step_err();
    let pfx = if ctx.qualify_types {
        "crate::types::"
    } else {
        ""
    };
    let fail =
        |text: &str| format!("return std::result::Result::Err({err}::InvalidOperation({text}))");
    let set = "collect::<std::collections::BTreeSet<_>>()";
    let element = match &args[0].ty {
        PType::Seq(t) | PType::Set(t) => t,
        other => other,
    };
    let is_float = *element == PType::Float;
    let before = |a: &str, b: &str, sign: &str| match (is_float, sign) {
        (true, "<") => format!("{a}.ieee_lt({b})"),
        (true, _) => format!("{a}.ieee_gt({b})"),
        (false, _) => format!("{a} {sign} {b}"),
    };
    match (op, names) {
        (CollectionOp::Concat, [s, t]) => {
            format!("{{ let mut all = {s}; all.extend({t}); all }}")
        }
        (CollectionOp::Slice, [s, from, to]) => {
            let error = fail(&format!(
                "format!(\"slice({{}}, {{}}) of a sequence with {{}} elements\", {from}, {to}, \
                 {s}.len())"
            ));
            format!(
                "if 0 <= {from} && {from} <= {to} && {to} <= {s}.len() as i64 {{ \
                 {s}[{from} as usize..{to} as usize].to_vec() }} else {{ {error} }}"
            )
        }
        (CollectionOp::IndexOf, [s, x]) => {
            format!("{s}.iter().position(|y| *y == {x}).map(|at| at as i64)")
        }
        (CollectionOp::Sum, [c]) if is_float => {
            format!("{c}.iter().fold({pfx}PFloat(0.0_f64), |sum, x| sum + *x)")
        }
        (CollectionOp::Sum, [c]) => {
            format!("{c}.iter().fold(0_i64, |sum, x| sum.wrapping_add(*x))")
        }
        (CollectionOp::Least | CollectionOp::Greatest, [c]) => {
            let what = match &args[0].ty {
                PType::Set(_) => "set",
                _ => "sequence",
            };
            let error = fail(&format!("\"the {what} is empty\".to_string()"));
            let sign = if op == CollectionOp::Least { "<" } else { ">" };
            let better = match is_float {
                true => before("x", "*best", sign),
                false => before("x", "best", sign),
            };
            format!(
                "let mut all = {c}.iter(); let Some(mut best) = all.next() else {{ {error}; }}; \
                 for x in all {{ if {better} {{ best = x; }} }} best.clone()"
            )
        }
        (CollectionOp::Union, [a, b]) => format!("{a}.union(&{b}).cloned().{set}"),
        (CollectionOp::Intersect, [a, b]) => format!("{a}.intersection(&{b}).cloned().{set}"),
        (CollectionOp::Difference, [a, b]) => format!("{a}.difference(&{b}).cloned().{set}"),
        (CollectionOp::IsSubset, [a, b]) => format!("{a}.is_subset(&{b})"),
        (CollectionOp::Min, [a, b]) => {
            format!("if {} {{ {b} }} else {{ {a} }}", before(b, a, "<"))
        }
        (CollectionOp::Max, [a, b]) => {
            format!("if {} {{ {b} }} else {{ {a} }}", before(b, a, ">"))
        }
        (CollectionOp::Abs, [x]) if is_float => format!("{pfx}PFloat::new({x}.0.abs())"),
        (CollectionOp::Abs, [x]) => format!("{x}.wrapping_abs()"),
        _ => unreachable!("semantic analysis checks the number of arguments"),
    }
}

/// What to add to an option with a `ty` in it, as one that holds `null` is empty.
fn without_null(ctx: &EmitCtx<'_>, ty: &PType) -> &'static str {
    match (normalize_type(ty), ctx.qualify_types) {
        (NormType::MachineRef, true) => ".filter(|m| *m != crate::types::MachineId(0))",
        (NormType::MachineRef, false) => ".filter(|m| *m != MachineId(0))",
        (NormType::EventMsg, true) => ".filter(|e| *e != crate::types::Event::Null)",
        (NormType::EventMsg, false) => ".filter(|e| *e != Event::Null)",
        _ => "",
    }
}

/// `args` holds the record and the new value of the field at `place`.
fn emit_with(ctx: &mut EmitCtx<'_>, args: &[HirExpr], place: usize, ty: &PType) -> String {
    let field_ty = match ty {
        PType::NamedTuple(fields) => fields.get(place).map(|(_, t)| t),
        _ => None,
    };
    let name = (ctx.reg.named_tuple_def(ty))
        .and_then(|def| def.fields.get(place))
        .map(|(_, name, _)| name.clone())
        .unwrap_or_default();
    let (record, value) = (ctx.next_tmp("r"), ctx.next_tmp("c"));
    let base = emit_expr(ctx, &args[0], Some(ty));
    let new = emit_expr(ctx, &args[1], field_ty);
    format!(
        "{{ let mut {record} = {base}; let {value} = {new}; {record}.{name} = {value}; {record} }}"
    )
}

/// A loop over all elements, which goes on when the result is known: an error for one of them must
/// not depend on the order.
fn emit_query(ctx: &mut EmitCtx<'_>, q: &HirQuery, ty: &PType) -> String {
    let (item, result) = (ctx.next_tmp("x"), ctx.next_tmp("q"));
    let (lets, round) = match &q.over {
        QueryOver::Range(low, high) => {
            let (from, to) = (ctx.next_tmp("from"), ctx.next_tmp("to"));
            let low = emit_expr(ctx, low, Some(&PType::Int));
            let high = emit_expr(ctx, high, Some(&PType::Int));
            (
                format!("let {from}: i64 = {low}; let {to}: i64 = {high};"),
                format!("{item} in {from}..{to}"),
            )
        }
        QueryOver::Collection(all) => {
            let source = ctx.next_tmp("all");
            let code = emit_expr(ctx, all, None);
            let round = match (&all.ty, q.value) {
                (PType::Map(..), None) => format!("{item} in {source}.into_keys()"),
                (_, None) => format!("{item} in {source}"),
                (_, Some(value)) => {
                    let name = ctx.next_tmp("v");
                    ctx.local_names.insert(value, name.clone());
                    format!("({item}, {name}) in {source}")
                }
            };
            (format!("let {source} = {code};"), round)
        }
    };
    ctx.local_names.insert(q.item, item);
    let body = match (q.op, ty) {
        (QueryOp::Build, PType::Seq(t) | PType::Set(t)) => emit_expr(ctx, &q.body, Some(t)),
        _ => emit_expr(ctx, &q.body, Some(&PType::Bool)),
    };
    let (start, step) = match (q.op, ty) {
        (QueryOp::All, _) => {
            let step = format!("if !({body}) {{ {result} = false; }}");
            ("true".to_string(), step)
        }
        (QueryOp::Any, _) => {
            let step = format!("if {body} {{ {result} = true; }}");
            ("false".to_string(), step)
        }
        (QueryOp::Build, _) => {
            let add = match ty {
                PType::Seq(_) => "push",
                _ => "insert",
            };
            (
                ctx.reg.default_expr(ty, ctx.qualify_types),
                format!("{result}.{add}({body});"),
            )
        }
    };
    let step = match &q.cond {
        Some(cond) => {
            let cond = emit_expr(ctx, cond, Some(&PType::Bool));
            format!("if {cond} {{ {step} }}")
        }
        None => step,
    };
    let ty = ctx.reg.format_ptype(ty, ctx.qualify_types);
    format!("{{ {lets} let mut {result}: {ty} = {start}; for {round} {{ {step} }} {result} }}")
}

fn emit_literal(ctx: &mut EmitCtx<'_>, args: &[HirExpr], ty: &PType) -> String {
    let mut all = |types: &[&PType]| -> Vec<String> {
        (args.iter().zip(types.iter().cycle()))
            .map(|(e, ty)| emit_expr(ctx, e, Some(ty)))
            .collect()
    };
    match ty {
        PType::Map(k, v) => {
            let parts = all(&[k, v]);
            let pairs: Vec<String> = (parts.as_chunks::<2>().0.iter())
                .map(|[k, v]| format!("({k}, {v})"))
                .collect();
            let map = format!("std::collections::BTreeMap::from([{}])", pairs.join(", "));
            if keys_to_compare(args).is_empty() {
                return map;
            }
            let err = ctx.step_err();
            let m = ctx.next_tmp("m");
            format!(
                "{{ let {m} = {map}; if {m}.len() < {} {{ return std::result::Result::Err({err}::InvalidOperation(\"duplicate key in a map\".to_string())); }} {m} }}",
                pairs.len()
            )
        }
        PType::Set(t) => format!(
            "std::collections::BTreeSet::from([{}])",
            all(&[t]).join(", ")
        ),
        PType::Seq(t) => format!("std::vec![{}]", all(&[t]).join(", ")),
        _ => unreachable!("a literal is a seq, a set or a map"),
    }
}

fn emit_binary(ctx: &mut EmitCtx<'_>, op: BinOp, lhs: &HirExpr, rhs: &HirExpr) -> String {
    let err = ctx.step_err();
    if matches!(op, BinOp::In) {
        let elem_ty = match &rhs.ty {
            PType::Map(k, _) => Some(k.as_ref()),
            PType::Set(t) | PType::Seq(t) => Some(t.as_ref()),
            _ => None,
        };
        if let Some(et) = elem_ty {
            if is_type_assignable(et, &lhs.ty) {
                let l = emit_expr(ctx, lhs, Some(et));
                let r = emit_expr(ctx, rhs, None);
                let lv = ctx.next_tmp("in_l");
                let method = match &rhs.ty {
                    PType::Map(_, _) => "contains_key",
                    _ => "contains",
                };
                return format!("{{ let {lv} = {l}; ({r}).{method}(&{lv}) }}");
            }
            // Dynamic lookup (e.g., `any` needle in concrete `set[int]` / `map[int, V]`):
            // compare in `PAny` domain so type mismatch returns `false` without throwing.
            let l = emit_expr(ctx, lhs, Some(&PType::Any));
            let r = emit_expr(ctx, rhs, None);
            let lv = ctx.next_tmp("in_l");
            let rv = ctx.next_tmp("in_r");
            let el = ctx.next_tmp("in_el");
            let found = ctx.next_tmp("in_found");
            let el_boxed = emit_box_norm_to_any(
                ctx.reg,
                ctx.qualify_types,
                el.clone(),
                &normalize_type(et),
                &mut ctx.tmp_counter,
            );
            return match &rhs.ty {
                PType::Map(_, _) => format!(
                    "{{ let {lv} = {l}; let {rv} = {r}; let mut {found} = false; for {el} in {rv}.into_keys() {{ if {el_boxed} == {lv} {{ {found} = true; break; }} }} {found} }}"
                ),
                PType::Set(_) | PType::Seq(_) => format!(
                    "{{ let {lv} = {l}; let {rv} = {r}; let mut {found} = false; for {el} in {rv} {{ if {el_boxed} == {lv} {{ {found} = true; break; }} }} {found} }}"
                ),
                _ => "false".to_string(),
            };
        }
        return "false".to_string();
    }

    let (lhs_exp, rhs_exp) = match op {
        BinOp::Eq | BinOp::Ne => {
            if matches!(lhs.kind, HirExprKind::Null) && !matches!(rhs.kind, HirExprKind::Null) {
                (Some(&rhs.ty), None)
            } else if matches!(rhs.kind, HirExprKind::Null)
                && !matches!(lhs.kind, HirExprKind::Null)
            {
                (None, Some(&lhs.ty))
            } else if normalize_type(&lhs.ty) == normalize_type(&rhs.ty) {
                (None, None)
            } else if is_type_assignable(&lhs.ty, &rhs.ty) {
                (None, Some(&lhs.ty))
            } else if is_type_assignable(&rhs.ty, &lhs.ty) {
                (Some(&rhs.ty), None)
            } else {
                (Some(&PType::Any), Some(&PType::Any))
            }
        }
        _ => (None, None),
    };
    let mut l = emit_expr(ctx, lhs, lhs_exp);
    let r = emit_expr(ctx, rhs, rhs_exp);
    if expr_has_effects(rhs) && l.starts_with("self.") {
        // A comparison borrows its left side. Copy the field, as the right side may change it.
        l = format!("{{ {l} }}");
    }
    let is_int = matches!(lhs.ty, PType::Int);
    let is_float = matches!(lhs.ty, PType::Float) || matches!(rhs.ty, PType::Float);
    match op {
        BinOp::Add => {
            if matches!(lhs.ty, PType::String) || matches!(rhs.ty, PType::String) {
                format!("format!(\"{{}}{{}}\", {l}, {r})")
            } else if is_int {
                format!("({l}).wrapping_add({r})")
            } else {
                format!("(({l}) + ({r}))")
            }
        }
        BinOp::Sub => {
            if is_int {
                format!("({l}).wrapping_sub({r})")
            } else {
                format!("(({l}) - ({r}))")
            }
        }
        BinOp::Mul => {
            if is_int {
                format!("({l}).wrapping_mul({r})")
            } else {
                format!("(({l}) * ({r}))")
            }
        }
        BinOp::Div => {
            if is_int {
                let lv = ctx.next_tmp("l");
                let rv = ctx.next_tmp("r");
                format!(
                    "{{ let {lv} = {l}; let {rv} = {r}; if {rv} == 0 {{ return std::result::Result::Err({err}::InvalidOperation(\"division by zero\".to_string())); }} {lv}.wrapping_div({rv}) }}"
                )
            } else {
                format!("(({l}) / ({r}))")
            }
        }
        BinOp::Mod => {
            if is_int {
                let lv = ctx.next_tmp("l");
                let rv = ctx.next_tmp("r");
                format!(
                    "{{ let {lv} = {l}; let {rv} = {r}; if {rv} == 0 {{ return std::result::Result::Err({err}::InvalidOperation(\"modulo by zero\".to_string())); }} {lv}.wrapping_rem({rv}) }}"
                )
            } else {
                format!("(({l}) % ({r}))")
            }
        }
        BinOp::Lt => {
            if is_float {
                format!("({l}).ieee_lt({r})")
            } else {
                format!("(({l}) < ({r}))")
            }
        }
        BinOp::Gt => {
            if is_float {
                format!("({l}).ieee_gt({r})")
            } else {
                format!("(({l}) > ({r}))")
            }
        }
        BinOp::Le => {
            if is_float {
                format!("({l}).ieee_le({r})")
            } else {
                format!("(({l}) <= ({r}))")
            }
        }
        BinOp::Ge => {
            if is_float {
                format!("({l}).ieee_ge({r})")
            } else {
                format!("(({l}) >= ({r}))")
            }
        }
        BinOp::Eq | BinOp::Iff => format!("(({l}) == ({r}))"),
        BinOp::Ne => format!("(({l}) != ({r}))"),
        BinOp::And => format!("(({l}) && ({r}))"),
        BinOp::Or => format!("(({l}) || ({r}))"),
        BinOp::Implies => format!("(!({l}) || ({r}))"),
        BinOp::Precedes => {
            ctx.log.unsupported(
                lhs.span.merge(rhs.span),
                "an expression for proofs only",
                HELP_PROOF_ONLY,
            );
            "false".to_string()
        }
        BinOp::In => unreachable!(),
    }
}

fn emit_cast(ctx: &mut EmitCtx<'_>, inner: &HirExpr, target: &PType, kind: CastKind) -> String {
    let code = emit_expr(ctx, inner, None);
    emit_cast_value(
        ctx.reg,
        ctx.qualify_types,
        code,
        &inner.ty,
        target,
        kind,
        &mut ctx.tmp_counter,
    )
}

fn emit_cast_value(
    reg: &RustTypeRegistry,
    qualify: bool,
    code: String,
    src: &PType,
    dst: &PType,
    kind: CastKind,
    tmp_counter: &mut usize,
) -> String {
    let pfx = if qualify { "crate::types::" } else { "" };
    let err = if qualify {
        "crate::types::StepError"
    } else {
        "StepError"
    };
    let src_norm = normalize_type(src);
    let dst_norm = normalize_type(dst);

    match kind {
        CastKind::To => {
            if src_norm == dst_norm && !ptype_contains_data(dst) {
                return code;
            }
            match (&src_norm, &dst_norm) {
                (NormType::Int, NormType::Float) => format!("{pfx}PFloat::new(({code}) as f64)"),
                (NormType::Float, NormType::Int) => format!("(({code}).0 as i64)"),
                (NormType::Enum(_), NormType::Int) => format!("({code}).as_i64()"),
                (NormType::Int, NormType::Enum(eid)) => {
                    let ename = reg
                        .enum_metas
                        .get(eid.0 as usize)
                        .map(|e| e.rust_name.as_str())
                        .unwrap_or("i64");
                    format!(
                        "{pfx}{ename}::from_i64({code}).ok_or_else(|| {err}::InvalidOperation(\"invalid enum cast\".to_string()))?"
                    )
                }
                (NormType::Option(a), b) if a.as_ref() == b => format!(
                    "({code}).ok_or_else(|| {err}::InvalidOperation(\"null option unwrap\".to_string()))?"
                ),
                (a, NormType::Option(b)) if a == b.as_ref() => {
                    format!("std::option::Option::Some({code})")
                }
                _ => coerce_expr_with_reg(reg, qualify, code, src, dst, tmp_counter),
            }
        }
        CastKind::As => {
            if matches!(dst, PType::Error) || matches!(src, PType::Error) {
                return code;
            }
            if matches!(dst, PType::Any) {
                return emit_box_norm_to_any(reg, qualify, code, &src_norm, tmp_counter);
            }
            if matches!(dst, PType::Data) {
                let boxed = emit_box_norm_to_any(reg, qualify, code, &src_norm, tmp_counter);
                if ptype_is_definitely_data(src) {
                    return boxed;
                }
                let v = alloc_tmp(tmp_counter, "data");
                return format!(
                    "{{ let {v} = {boxed}; if {v}.contains_machine() {{ return std::result::Result::Err({err}::InvalidOperation(\"invalid 'as' cast: value contains machine or foreign handle\".to_string())); }} {v} }}"
                );
            }
            if matches!(src, PType::Any | PType::Data) {
                return emit_checked_from_any(reg, qualify, code, dst, tmp_counter);
            }
            if let PType::EventInstance(eid) = dst
                && matches!(src, PType::Event | PType::EventInstance(_))
                && src != dst
            {
                let ev = alloc_tmp(tmp_counter, "ev");
                let pat = if *eid == EVENT_NULL {
                    format!("{pfx}Event::Null")
                } else if *eid == EVENT_HALT {
                    format!("{pfx}Event::Halt")
                } else if let Some(meta) = reg.event_meta(*eid) {
                    if meta.is_unit {
                        format!("{pfx}Event::{}", meta.variant_name)
                    } else {
                        format!("{pfx}Event::{}(_)", meta.variant_name)
                    }
                } else {
                    format!("{pfx}Event::Null")
                };
                return format!(
                    "{{ let {ev} = {code}; if matches!({ev}, {pfx}Event::Null | {pat}) {{ {ev} }} else {{ return std::result::Result::Err({err}::InvalidOperation(\"invalid 'as' cast to event instance\".to_string())); }} }}"
                );
            }
            if src_norm == dst_norm && !ptype_contains_data(dst) {
                return code;
            }
            match (src, dst) {
                (PType::Option(s), PType::Option(d)) => {
                    let v = alloc_tmp(tmp_counter, "opt");
                    let inner =
                        emit_cast_value(reg, qualify, v.clone(), s, d, CastKind::As, tmp_counter);
                    format!(
                        "match {code} {{ std::option::Option::None => std::option::Option::None, std::option::Option::Some({v}) => std::option::Option::Some({inner}) }}"
                    )
                }
                (PType::Option(s), d) => {
                    let v = alloc_tmp(tmp_counter, "opt");
                    let inner =
                        emit_cast_value(reg, qualify, v.clone(), s, d, CastKind::As, tmp_counter);
                    format!(
                        "match {code} {{ std::option::Option::Some({v}) => {inner}, std::option::Option::None => return std::result::Result::Err({err}::InvalidOperation(\"invalid 'as' cast: null option\".to_string())) }}"
                    )
                }
                (PType::Null, PType::Option(_)) => "std::option::Option::None".to_string(),
                (s, PType::Option(d)) => {
                    let inner =
                        emit_cast_value(reg, qualify, code, s, d, CastKind::As, tmp_counter);
                    format!("std::option::Option::Some({inner})")
                }
                (PType::Seq(s), PType::Seq(d)) => {
                    let out = alloc_tmp(tmp_counter, "seq");
                    let item = alloc_tmp(tmp_counter, "el");
                    let inner = emit_cast_value(
                        reg,
                        qualify,
                        item.clone(),
                        s,
                        d,
                        CastKind::As,
                        tmp_counter,
                    );
                    format!(
                        "{{ let mut {out} = std::vec::Vec::new(); for {item} in {code} {{ {out}.push({inner}); }} {out} }}"
                    )
                }
                (PType::Set(s), PType::Set(d)) => {
                    let out = alloc_tmp(tmp_counter, "set");
                    let item = alloc_tmp(tmp_counter, "el");
                    let inner = emit_cast_value(
                        reg,
                        qualify,
                        item.clone(),
                        s,
                        d,
                        CastKind::As,
                        tmp_counter,
                    );
                    format!(
                        "{{ let mut {out} = std::collections::BTreeSet::new(); for {item} in {code} {{ {out}.insert({inner}); }} {out} }}"
                    )
                }
                (PType::Map(sk, sv), PType::Map(dk, dv)) => {
                    let out = alloc_tmp(tmp_counter, "map");
                    let ki = alloc_tmp(tmp_counter, "mk");
                    let vi = alloc_tmp(tmp_counter, "mv");
                    let ck = emit_cast_value(
                        reg,
                        qualify,
                        ki.clone(),
                        sk,
                        dk,
                        CastKind::As,
                        tmp_counter,
                    );
                    let cv = emit_cast_value(
                        reg,
                        qualify,
                        vi.clone(),
                        sv,
                        dv,
                        CastKind::As,
                        tmp_counter,
                    );
                    format!(
                        "{{ let mut {out} = std::collections::BTreeMap::new(); for ({ki}, {vi}) in {code} {{ {out}.insert({ck}, {cv}); }} {out} }}"
                    )
                }
                (PType::Tuple(ss), PType::Tuple(ds)) if ss.len() == ds.len() => {
                    let tup = alloc_tmp(tmp_counter, "tup");
                    let mut parts = Vec::with_capacity(ss.len());
                    for (i, (s, d)) in ss.iter().zip(ds.iter()).enumerate() {
                        parts.push(emit_cast_value(
                            reg,
                            qualify,
                            format!("{tup}.{i}"),
                            s,
                            d,
                            CastKind::As,
                            tmp_counter,
                        ));
                    }
                    if parts.len() == 1 {
                        format!("{{ let {tup} = {code}; ({},) }}", parts[0])
                    } else {
                        format!("{{ let {tup} = {code}; ({}) }}", parts.join(", "))
                    }
                }
                (PType::NamedTuple(ss), PType::NamedTuple(ds)) if ss.len() == ds.len() => {
                    let (Some(sdef), Some(ddef)) =
                        (reg.named_tuple_def(src), reg.named_tuple_def(dst))
                    else {
                        return code;
                    };
                    let rec = alloc_tmp(tmp_counter, "rec");
                    let mut inits = Vec::with_capacity(ds.len());
                    for (((_, s_rname, _), (_, sty)), ((_, d_rname, _), (_, dty))) in sdef
                        .fields
                        .iter()
                        .zip(ss.iter())
                        .zip(ddef.fields.iter().zip(ds.iter()))
                    {
                        let val = emit_cast_value(
                            reg,
                            qualify,
                            format!("{rec}.{s_rname}"),
                            sty,
                            dty,
                            CastKind::As,
                            tmp_counter,
                        );
                        inits.push(format!("{d_rname}: {val}"));
                    }
                    format!(
                        "{{ let {rec} = {code}; {pfx}{} {{ {} }} }}",
                        ddef.name,
                        inits.join(", ")
                    )
                }
                _ => {
                    // Fallback: box to `PAny` and perform a checked downcast.
                    let boxed = emit_box_norm_to_any(reg, qualify, code, &src_norm, tmp_counter);
                    emit_checked_from_any(reg, qualify, boxed, dst, tmp_counter)
                }
            }
        }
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

    let mut arg_names = Vec::with_capacity(arg_strs.len());
    let mut arg_bindings = Vec::with_capacity(arg_strs.len());
    for s in arg_strs {
        let aname = ctx.next_tmp("arg");
        arg_bindings.push(format!("let {aname} = {s};"));
        arg_names.push(aname);
    }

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
            if let Some(flow) = ctx.flow_enum.clone() {
                let vv = ctx.next_tmp("v");
                let gv = ctx.next_tmp("g");
                let ev = ctx.next_tmp("e");
                format!(
                    "match {call} {{ {flow}::Done({vv}) => {vv}, {flow}::Goto({gv}) => return std::result::Result::Ok({flow}::Goto({gv})), {flow}::Enter({gv}) => return std::result::Result::Ok({flow}::Enter({gv})), {flow}::Raise({ev}) => return std::result::Result::Ok({flow}::Raise({ev})), {flow}::Dispatch({ev}) => return std::result::Result::Ok({flow}::Dispatch({ev})) }}"
                )
            } else {
                let err = ctx.step_err();
                format!(
                    "match {call} {{ _ => return std::result::Result::Err({err}::InvalidOperation(\"unexpected control flow\".to_string())) }}"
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
        ctx.log.called_funs.insert(fun);
        if ctx.is_monitor {
            ctx.log.called_by_specs.insert(fun);
        }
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
            call_args.push(format!("&mut {pfx}Outbox::new()"));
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
    let ev_code = emit_expr(ctx, event_expr, Some(&PType::Event));
    if args.is_empty() {
        let pfx = ctx.types_prefix();
        return format!("({ev_code}).with_payload({pfx}PAny::Null)?");
    }
    let pany_code = if args.len() == 1 {
        let raw = emit_expr(ctx, &args[0], None);
        emit_box_norm_to_any(
            ctx.reg,
            ctx.qualify_types,
            raw,
            &normalize_type(&args[0].ty),
            &mut ctx.tmp_counter,
        )
    } else {
        let raw = emit_payload_expr(ctx, args, None);
        let tup_norm = NormType::Tuple(args.iter().map(|a| normalize_type(&a.ty)).collect());
        emit_box_norm_to_any(
            ctx.reg,
            ctx.qualify_types,
            raw,
            &tup_norm,
            &mut ctx.tmp_counter,
        )
    };
    format!("({ev_code}).with_payload({pany_code})?")
}

pub(crate) fn emit_event_by_id(ctx: &mut EmitCtx<'_>, eid: EventId, args: &[HirExpr]) -> String {
    let pfx = ctx.types_prefix();
    if eid == EVENT_NULL {
        return format!("{pfx}Event::Null");
    }
    if eid == EVENT_HALT {
        return format!("{pfx}Event::Halt");
    }
    let Some(meta) = ctx.reg.event_meta(eid).cloned() else {
        return format!("{pfx}Event::Null");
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
