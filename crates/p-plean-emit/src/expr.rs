//! Expression lowering for both PLean specifications (`Prop` / value) and handler bodies
//! (`Bool` / `Prop` / value with monadic hoisting for `choose(n)`, `pnew`/`H.new`, div/mod checks,
//! short-circuiting `&&`/`||`, and checked casts).

use std::collections::{BTreeMap, BTreeSet};

use p_diag::{Diagnostic, codes};
use p_ir::CoreProgram;
use p_ir::p_sema::hir::{HirExpr, HirExprKind, IsTarget};
use p_ir::p_sema::ty::PType;
use p_ir::p_sema::{
    BinOp, CastKind, EventId, InterfaceId, MachineId, PureId, QuantKind, UnaryOp, VarId,
};
use p_span::Span;

use crate::types::{
    TypeRegistry, contains_extensional_container, has_nested_extensional_container,
    is_extensional_container, sanitize_ident,
};

/// Shared analysis metadata about pure functions & spec singleton references.
pub(crate) struct PureMeta {
    /// Defined pure functions whose body depends on world state `s : GW`.
    pub(crate) state_dep_pures: BTreeSet<PureId>,
    /// Non-recursive world-reading pure functions with a body, inlined at call sites so PLean's
    /// `wpgen`/frame-inference/`crush` see direct machine field projections instead of opaque `GW` defs.
    pub(crate) inlined_pures: BTreeSet<PureId>,
    /// Defined pure functions returning `bool` lowered to Lean `Prop`.
    pub(crate) prop_pures: BTreeSet<PureId>,
    /// Spec monitors referenced via `HirExprKind::SpecRef(mid)` in specifications.
    pub(crate) spec_refs_used: BTreeSet<MachineId>,
}

impl PureMeta {
    pub(crate) fn analyze(core: &CoreProgram) -> Self {
        let mut state_dep_pures = BTreeSet::new();
        let mut prop_pures = BTreeSet::new();
        let mut spec_refs_used = BTreeSet::new();

        for p in &core.pures {
            if let Some(body) = &p.body {
                let uses_state = expr_uses_world_state(body);
                if uses_state {
                    state_dep_pures.insert(p.id);
                    if matches!(p.ret, PType::Bool) {
                        prop_pures.insert(p.id);
                    }
                } else if matches!(p.ret, PType::Bool) && expr_has_prop_subexpr(body, &prop_pures) {
                    prop_pures.insert(p.id);
                }
                collect_spec_refs_expr(body, &mut spec_refs_used);
            }
        }
        // Propagate transitive state dependency and Prop-ness across pure-to-pure calls.
        let mut changed = true;
        while changed {
            changed = false;
            for p in &core.pures {
                let Some(body) = &p.body else {
                    continue;
                };
                if !state_dep_pures.contains(&p.id) && expr_calls_any_pure(body, &state_dep_pures) {
                    state_dep_pures.insert(p.id);
                    if matches!(p.ret, PType::Bool) {
                        prop_pures.insert(p.id);
                    }
                    changed = true;
                }
                if !prop_pures.contains(&p.id)
                    && matches!(p.ret, PType::Bool)
                    && expr_has_prop_subexpr(body, &prop_pures)
                {
                    prop_pures.insert(p.id);
                    changed = true;
                }
            }
        }

        // Non-recursive state-dependent pure functions with bodies are inlined at call sites.
        let mut inlined_pures = BTreeSet::new();
        for &pid in &state_dep_pures {
            if core
                .pures
                .get(pid.0 as usize)
                .is_some_and(|p| p.body.is_some())
                && !pure_is_recursive(core, pid)
            {
                inlined_pures.insert(pid);
            }
        }

        for ax in &core.verif.axioms {
            collect_spec_refs_expr(&ax.body, &mut spec_refs_used);
        }
        for ic in &core.verif.inits {
            collect_spec_refs_expr(&ic.body, &mut spec_refs_used);
        }
        for inv in &core.verif.invariants {
            collect_spec_refs_expr(&inv.body, &mut spec_refs_used);
        }

        Self {
            state_dep_pures,
            inlined_pures,
            prop_pures,
            spec_refs_used,
        }
    }
}

/// Returns `true` if `e` contains a quantifier, specification-only predicate (`inflight`/`sent`/
/// `received`/`targets`/`is`/`new_sends`/`≺`), or call to a `Prop`-returning pure function, so
/// that any `bool`-returning `pure` wrapping it must be lowered as Lean `Prop` rather than `Bool`.
fn expr_has_prop_subexpr(e: &HirExpr, prop_pures: &BTreeSet<PureId>) -> bool {
    match &e.kind {
        HirExprKind::Quant { .. }
        | HirExprKind::NewSends { .. }
        | HirExprKind::Inflight(_)
        | HirExprKind::Sent(_)
        | HirExprKind::Received(_)
        | HirExprKind::Targets { .. }
        | HirExprKind::Is { .. } => true,
        HirExprKind::Binary {
            op: BinOp::Precedes,
            ..
        } => true,
        HirExprKind::PureCall { pure, args } => {
            prop_pures.contains(pure) || args.iter().any(|a| expr_has_prop_subexpr(a, prop_pures))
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
        | HirExprKind::StateOf(expr) => expr_has_prop_subexpr(expr, prop_pures),
        HirExprKind::Binary { lhs, rhs, .. }
        | HirExprKind::Index {
            base: lhs,
            index: rhs,
        } => expr_has_prop_subexpr(lhs, prop_pures) || expr_has_prop_subexpr(rhs, prop_pures),
        HirExprKind::Tuple(es)
        | HirExprKind::Format { args: es, .. }
        | HirExprKind::New { args: es, .. }
        | HirExprKind::Call { args: es, .. } => {
            es.iter().any(|a| expr_has_prop_subexpr(a, prop_pures))
        }
        HirExprKind::NamedTuple(fs) => fs.iter().any(|(_, a)| expr_has_prop_subexpr(a, prop_pures)),
        HirExprKind::Choose(Some(x)) => expr_has_prop_subexpr(x, prop_pures),
        _ => false,
    }
}

fn pure_is_recursive(core: &CoreProgram, start: PureId) -> bool {
    let mut visited = BTreeSet::new();
    let mut stack = vec![start];
    while let Some(cur) = stack.pop() {
        if let Some(p) = core.pures.get(cur.0 as usize)
            && let Some(body) = &p.body
        {
            let mut callees = BTreeSet::new();
            collect_pure_callees(body, &mut callees);
            for callee in callees {
                if callee == start {
                    return true;
                }
                if visited.insert(callee) {
                    stack.push(callee);
                }
            }
        }
    }
    false
}

fn collect_pure_callees(e: &HirExpr, out: &mut BTreeSet<PureId>) {
    match &e.kind {
        HirExprKind::PureCall { pure, args } => {
            out.insert(*pure);
            for a in args {
                collect_pure_callees(a, out);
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
        | HirExprKind::Is { expr, .. } => collect_pure_callees(expr, out),
        HirExprKind::Binary { lhs, rhs, .. }
        | HirExprKind::Index {
            base: lhs,
            index: rhs,
        }
        | HirExprKind::Targets {
            expr: lhs,
            target: rhs,
        } => {
            collect_pure_callees(lhs, out);
            collect_pure_callees(rhs, out);
        }
        HirExprKind::Tuple(es)
        | HirExprKind::Format { args: es, .. }
        | HirExprKind::New { args: es, .. }
        | HirExprKind::Call { args: es, .. } => {
            for a in es {
                collect_pure_callees(a, out);
            }
        }
        HirExprKind::NamedTuple(fs) => {
            for (_, x) in fs {
                collect_pure_callees(x, out);
            }
        }
        HirExprKind::Choose(Some(x)) => collect_pure_callees(x, out),
        HirExprKind::NewSends { body, .. } | HirExprKind::Quant { body, .. } => {
            collect_pure_callees(body, out);
        }
        _ => {}
    }
}

pub(crate) fn expr_uses_global_world_in_loop(e: &HirExpr) -> bool {
    match &e.kind {
        HirExprKind::MachineFieldAccess { .. }
        | HirExprKind::Inflight(_)
        | HirExprKind::Sent(_)
        | HirExprKind::Received(_)
        | HirExprKind::StateOf(_)
        | HirExprKind::SpecRef(_) => true,
        HirExprKind::Quant {
            diff: false,
            binders,
            body,
            ..
        } => {
            // Non-`new` quantifiers over event or machine kinds require global state `s`
            // (not in scope inside a PLean handler loop invariant).
            !binders.is_empty() && expr_uses_global_world_in_loop(body)
        }
        HirExprKind::Quant {
            diff: true, body, ..
        }
        | HirExprKind::NewSends { body, .. } => expr_uses_global_world_in_loop(body),
        HirExprKind::Is { expr, target } => {
            matches!(target, IsTarget::Machine(_) | IsTarget::State(_, _))
                || expr_uses_global_world_in_loop(expr)
        }
        HirExprKind::Unary { expr, .. }
        | HirExprKind::FieldAccess { base: expr, .. }
        | HirExprKind::EventPayloadAccess { base: expr, .. }
        | HirExprKind::TupleAccess { base: expr, .. }
        | HirExprKind::Keys(expr)
        | HirExprKind::Values(expr)
        | HirExprKind::Sizeof(expr)
        | HirExprKind::Cast { expr, .. } => expr_uses_global_world_in_loop(expr),
        HirExprKind::Binary { lhs, rhs, .. }
        | HirExprKind::Index {
            base: lhs,
            index: rhs,
        }
        | HirExprKind::Targets {
            expr: lhs,
            target: rhs,
        } => expr_uses_global_world_in_loop(lhs) || expr_uses_global_world_in_loop(rhs),
        HirExprKind::Tuple(es)
        | HirExprKind::Format { args: es, .. }
        | HirExprKind::New { args: es, .. }
        | HirExprKind::Call { args: es, .. }
        | HirExprKind::PureCall { args: es, .. } => es.iter().any(expr_uses_global_world_in_loop),
        HirExprKind::NamedTuple(fs) => fs.iter().any(|(_, x)| expr_uses_global_world_in_loop(x)),
        HirExprKind::Choose(Some(x)) => expr_uses_global_world_in_loop(x),
        _ => false,
    }
}

fn expr_uses_world_state(e: &HirExpr) -> bool {
    match &e.kind {
        HirExprKind::MachineFieldAccess { .. }
        | HirExprKind::Inflight(_)
        | HirExprKind::Sent(_)
        | HirExprKind::Received(_)
        | HirExprKind::StateOf(_)
        | HirExprKind::SpecRef(_) => true,
        HirExprKind::Is { expr, target } => {
            matches!(target, IsTarget::Machine(_) | IsTarget::State(_, _))
                || expr_uses_world_state(expr)
        }
        HirExprKind::Unary { expr, .. }
        | HirExprKind::FieldAccess { base: expr, .. }
        | HirExprKind::EventPayloadAccess { base: expr, .. }
        | HirExprKind::TupleAccess { base: expr, .. }
        | HirExprKind::Keys(expr)
        | HirExprKind::Values(expr)
        | HirExprKind::Sizeof(expr)
        | HirExprKind::Cast { expr, .. } => expr_uses_world_state(expr),
        HirExprKind::Binary { lhs, rhs, .. }
        | HirExprKind::Index {
            base: lhs,
            index: rhs,
        }
        | HirExprKind::Targets {
            expr: lhs,
            target: rhs,
        } => expr_uses_world_state(lhs) || expr_uses_world_state(rhs),
        HirExprKind::Tuple(es)
        | HirExprKind::Format { args: es, .. }
        | HirExprKind::New { args: es, .. }
        | HirExprKind::Call { args: es, .. }
        | HirExprKind::PureCall { args: es, .. } => es.iter().any(expr_uses_world_state),
        HirExprKind::NamedTuple(fs) => fs.iter().any(|(_, x)| expr_uses_world_state(x)),
        HirExprKind::Choose(Some(x)) => expr_uses_world_state(x),
        HirExprKind::NewSends { body, .. } | HirExprKind::Quant { body, .. } => {
            expr_uses_world_state(body)
        }
        _ => false,
    }
}

fn expr_calls_any_pure(e: &HirExpr, pures: &BTreeSet<PureId>) -> bool {
    match &e.kind {
        HirExprKind::PureCall { pure, args } => {
            pures.contains(pure) || args.iter().any(|a| expr_calls_any_pure(a, pures))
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
        | HirExprKind::Is { expr, .. } => expr_calls_any_pure(expr, pures),
        HirExprKind::Binary { lhs, rhs, .. }
        | HirExprKind::Index {
            base: lhs,
            index: rhs,
        }
        | HirExprKind::Targets {
            expr: lhs,
            target: rhs,
        } => expr_calls_any_pure(lhs, pures) || expr_calls_any_pure(rhs, pures),
        HirExprKind::Tuple(es)
        | HirExprKind::Format { args: es, .. }
        | HirExprKind::New { args: es, .. }
        | HirExprKind::Call { args: es, .. } => es.iter().any(|a| expr_calls_any_pure(a, pures)),
        HirExprKind::NamedTuple(fs) => fs.iter().any(|(_, x)| expr_calls_any_pure(x, pures)),
        HirExprKind::Choose(Some(x)) => expr_calls_any_pure(x, pures),
        HirExprKind::NewSends { body, .. } | HirExprKind::Quant { body, .. } => {
            expr_calls_any_pure(body, pures)
        }
        _ => false,
    }
}

fn collect_spec_refs_expr(e: &HirExpr, out: &mut BTreeSet<MachineId>) {
    match &e.kind {
        HirExprKind::SpecRef(mid) => {
            out.insert(*mid);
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
        | HirExprKind::Is { expr, .. } => collect_spec_refs_expr(expr, out),
        HirExprKind::Binary { lhs, rhs, .. }
        | HirExprKind::Index {
            base: lhs,
            index: rhs,
        }
        | HirExprKind::Targets {
            expr: lhs,
            target: rhs,
        } => {
            collect_spec_refs_expr(lhs, out);
            collect_spec_refs_expr(rhs, out);
        }
        HirExprKind::Tuple(es)
        | HirExprKind::Format { args: es, .. }
        | HirExprKind::New { args: es, .. }
        | HirExprKind::Call { args: es, .. }
        | HirExprKind::PureCall { args: es, .. } => {
            for x in es {
                collect_spec_refs_expr(x, out);
            }
        }
        HirExprKind::NamedTuple(fs) => {
            for (_, x) in fs {
                collect_spec_refs_expr(x, out);
            }
        }
        HirExprKind::Choose(Some(x)) => collect_spec_refs_expr(x, out),
        HirExprKind::NewSends { body, .. } | HirExprKind::Quant { body, .. } => {
            collect_spec_refs_expr(body, out);
        }
        _ => {}
    }
}

/// Resolves an `InterfaceId` to its implementing machine name for `pnew M` / `H.new`.
pub(crate) fn resolve_interface_machine_name(core: &CoreProgram, iid: InterfaceId) -> String {
    if let Some(iface) = core.interfaces.get(iid.0 as usize) {
        if let Some(mid) = iface.implicit_machine
            && let Some(m) = core.machines.get(mid.0 as usize)
        {
            return sanitize_ident(&m.name);
        }
        for plan in &core.plans {
            if let Some(&mid) = plan.interface_def.get(&iid)
                && let Some(m) = core.machines.get(mid.0 as usize)
            {
                return sanitize_ident(&m.name);
            }
        }
        return sanitize_ident(&iface.name);
    }
    "UnknownMachine".to_string()
}

/// Resolves the payload `PType` expected by an `InterfaceId` constructor (`new I(arg)`).
pub(crate) fn resolve_interface_payload_type(
    core: &CoreProgram,
    iid: InterfaceId,
) -> Option<PType> {
    let iface = core.interfaces.get(iid.0 as usize)?;
    if !matches!(iface.payload, PType::Null) {
        return Some(iface.payload.clone());
    }
    let mid = iface.implicit_machine.or_else(|| {
        core.plans
            .iter()
            .find_map(|p| p.interface_def.get(&iid).copied())
    })?;
    let m = core.machines.get(mid.0 as usize)?;
    let start_st = m.states.iter().find(|s| s.is_start)?;
    let entry_id = start_st.entry?;
    let entry_fn = core.funs.get(entry_id.0 as usize)?;
    let &pvid = entry_fn.params.first()?;
    core.vars.get(pvid.0 as usize).map(|v| v.ty.clone())
}

/// Returns `true` if comparing `lhs` and `rhs` with `==`/`!=` would compare a nested `PSet`/`PMap`
/// structurally (by update history) rather than extensionally (`C5`).
///
/// Exception: comparing a top-level `PMap<K, V>` or `PSet<T>` directly against its empty default
/// (`default(map[...])` / `default(set[...])`) is sound because `PMap.Equiv m PMap.empty` checks
/// `∀ k, m.get k = none` without ever comparing inner values!
fn is_unsound_composite_eq(lhs: &HirExpr, rhs: &HirExpr) -> bool {
    let is_empty_default = |e: &HirExpr| {
        matches!(
            e.kind,
            HirExprKind::Default(PType::Set(_) | PType::Map(_, _))
        )
    };
    if (is_extensional_container(&lhs.ty) && is_empty_default(rhs))
        || (is_extensional_container(&rhs.ty) && is_empty_default(lhs))
    {
        return false;
    }
    has_nested_extensional_container(&lhs.ty) || has_nested_extensional_container(&rhs.ty)
}

fn push_unsupported(diags: &mut Vec<Diagnostic>, span: Span, msg: impl Into<String>) {
    diags.push(Diagnostic::error(span, msg).with_code(codes::V_UNSUPPORTED_PLEAN));
}

fn is_atomic_handler_expr(e: &HirExpr) -> bool {
    matches!(
        e.kind,
        HirExprKind::Var(_)
            | HirExprKind::Int(_)
            | HirExprKind::Bool(_)
            | HirExprKind::Null
            | HirExprKind::EnumElem(_, _)
            | HirExprKind::This(_)
    )
}

/// Returns `true` if `ev` has a `NamedTuple` payload containing a field literally named `field`.
fn event_has_named_payload_field(core: &CoreProgram, eid: EventId, field: &str) -> bool {
    if let Some(ev) = core.events.get(eid.0 as usize)
        && let PType::NamedTuple(fields) = &ev.payload
    {
        return fields.iter().any(|(fname, _)| fname.as_str() == field);
    }
    false
}

fn is_machine_like_type(ty: &PType) -> bool {
    matches!(
        ty,
        PType::Machine | PType::NamedMachine(_) | PType::Interface(_) | PType::EventSet(_)
    )
}

/// Returns `true` if casting `src_ty` -> `target` with `kind` is a sound widening / identity cast
/// that needs no runtime check in PLean.
fn is_safe_widening_cast(src_ty: &PType, target: &PType) -> bool {
    if src_ty == target {
        return true;
    }
    // Machine / Interface / EventSet upcast to generic `machine` is always sound.
    if matches!(target, PType::Machine) && is_machine_like_type(src_ty) {
        return true;
    }
    // `null` to any machine/interface/option type is valid.
    if matches!(src_ty, PType::Null)
        && (is_machine_like_type(target) || matches!(target, PType::Option(_)))
    {
        return true;
    }
    false
}

fn emit_enum_to_int(core: &CoreProgram, eid: p_ir::p_sema::EnumId, val_str: &str) -> String {
    let Some(en) = core.enums.get(eid.0 as usize) else {
        return "(0 : Int)".to_string();
    };
    let ename = sanitize_ident(&en.name);
    let arms: Vec<String> = en
        .elements
        .iter()
        .map(|(n, v)| format!("| {ename}.{} => ({v} : Int)", sanitize_ident(n)))
        .collect();
    format!("(match ({val_str}) with {})", arms.join(" "))
}

fn emit_int_to_enum_pure(core: &CoreProgram, eid: p_ir::p_sema::EnumId, int_str: &str) -> String {
    let Some(en) = core.enums.get(eid.0 as usize) else {
        return "default".to_string();
    };
    let ename = sanitize_ident(&en.name);
    let default_name = en
        .elements
        .iter()
        .min_by_key(|(_, v)| *v)
        .map(|(n, _)| format!("{ename}.{}", sanitize_ident(n)))
        .unwrap_or_else(|| format!("(default : {ename})"));
    let mut acc = default_name;
    for (n, v) in en.elements.iter().rev() {
        let ctor = format!("{ename}.{}", sanitize_ident(n));
        acc = format!("(if ({int_str}) = ({v} : Int) then {ctor} else {acc})");
    }
    acc
}

fn expected_in_elem_type(rhs_ty: &PType) -> Option<&PType> {
    match rhs_ty {
        PType::Set(inner) | PType::Seq(inner) => Some(inner.as_ref()),
        PType::Map(k, _) => Some(k.as_ref()),
        _ => None,
    }
}

/// Specification expression lowerer (`invariant`, `init-holds`, `paxiom`, `pure`, loop invariants).
pub(crate) struct SpecExprCtx<'a> {
    core: &'a CoreProgram,
    types: &'a TypeRegistry,
    pures: &'a PureMeta,
    diags: &'a mut Vec<Diagnostic>,
    /// Global state binder name (`Some("s")` inside `invariant` / `init-holds` / state-dep `pure`;
    /// `None` inside stateless `paxiom` / stateless `pure`).
    state_binder: Option<&'static str>,
    /// True inside `foreach`/`while` loop invariants (where PLean does not run field-projection sugar).
    in_loop_inv: bool,
    /// Quantifier binders typed as `<Machine>` wrapper structs.
    wrapper_binders: BTreeMap<VarId, MachineId>,
    /// Quantifier binders typed as `<Event>` kinds (retyped by PLean to `Msg E`).
    event_binders: BTreeMap<VarId, EventId>,
    /// Alpha-renamings for binders (prevents shadowing `system s` or outer binders).
    var_renames: BTreeMap<VarId, String>,
    /// Currently active binder names in scope.
    active_names: BTreeSet<String>,
    /// Active stack of inlined `PureId`s (guards against cycles).
    inline_stack: Vec<PureId>,
}

impl<'a> SpecExprCtx<'a> {
    pub(crate) fn new(
        core: &'a CoreProgram,
        types: &'a TypeRegistry,
        pures: &'a PureMeta,
        diags: &'a mut Vec<Diagnostic>,
        state_binder: Option<&'static str>,
        in_loop_inv: bool,
    ) -> Self {
        let mut active_names = BTreeSet::new();
        if let Some(sb) = state_binder {
            active_names.insert(sb.to_string());
        }
        Self {
            core,
            types,
            pures,
            diags,
            state_binder,
            in_loop_inv,
            wrapper_binders: BTreeMap::new(),
            event_binders: BTreeMap::new(),
            var_renames: BTreeMap::new(),
            active_names,
            inline_stack: Vec::new(),
        }
    }

    /// Recursively expands all inlined pure calls inside `e` before substituting into an outer
    /// callee body, so nested calls like `f(f(x))` expand the inner `f(x)` BEFORE `f` is pushed
    /// onto `inline_stack` (`H9`).
    fn expand_inlined_pures_in_expr(&mut self, e: &HirExpr) -> HirExpr {
        let kind = match &e.kind {
            HirExprKind::PureCall { pure, args } => {
                let expanded_args: Vec<HirExpr> = args
                    .iter()
                    .map(|a| self.expand_inlined_pures_in_expr(a))
                    .collect();
                if self.pures.inlined_pures.contains(pure)
                    && !self.inline_stack.contains(pure)
                    && let Some(p) = self.core.pures.get(pure.0 as usize)
                    && let Some(body) = &p.body
                {
                    let mut subst = BTreeMap::new();
                    for (&param_vid, arg) in p.params.iter().zip(expanded_args.iter()) {
                        subst.insert(param_vid, arg.clone());
                    }
                    let substituted = subst_hir_expr(body, &subst);
                    self.inline_stack.push(*pure);
                    let res = self.expand_inlined_pures_in_expr(&substituted);
                    self.inline_stack.pop();
                    return res;
                }
                HirExprKind::PureCall {
                    pure: *pure,
                    args: expanded_args,
                }
            }
            HirExprKind::Unary { op, expr } => HirExprKind::Unary {
                op: *op,
                expr: Box::new(self.expand_inlined_pures_in_expr(expr)),
            },
            HirExprKind::Binary { op, lhs, rhs } => HirExprKind::Binary {
                op: *op,
                lhs: Box::new(self.expand_inlined_pures_in_expr(lhs)),
                rhs: Box::new(self.expand_inlined_pures_in_expr(rhs)),
            },
            HirExprKind::FieldAccess { base, field, index } => HirExprKind::FieldAccess {
                base: Box::new(self.expand_inlined_pures_in_expr(base)),
                field: field.clone(),
                index: *index,
            },
            HirExprKind::MachineFieldAccess { base, machine, var } => {
                HirExprKind::MachineFieldAccess {
                    base: Box::new(self.expand_inlined_pures_in_expr(base)),
                    machine: *machine,
                    var: *var,
                }
            }
            HirExprKind::EventPayloadAccess { base, field } => HirExprKind::EventPayloadAccess {
                base: Box::new(self.expand_inlined_pures_in_expr(base)),
                field: field.clone(),
            },
            HirExprKind::TupleAccess { base, index } => HirExprKind::TupleAccess {
                base: Box::new(self.expand_inlined_pures_in_expr(base)),
                index: *index,
            },
            HirExprKind::Index { base, index } => HirExprKind::Index {
                base: Box::new(self.expand_inlined_pures_in_expr(base)),
                index: Box::new(self.expand_inlined_pures_in_expr(index)),
            },
            HirExprKind::Keys(inner) => {
                HirExprKind::Keys(Box::new(self.expand_inlined_pures_in_expr(inner)))
            }
            HirExprKind::Values(inner) => {
                HirExprKind::Values(Box::new(self.expand_inlined_pures_in_expr(inner)))
            }
            HirExprKind::Sizeof(inner) => {
                HirExprKind::Sizeof(Box::new(self.expand_inlined_pures_in_expr(inner)))
            }
            HirExprKind::Cast { expr, kind, target } => HirExprKind::Cast {
                expr: Box::new(self.expand_inlined_pures_in_expr(expr)),
                kind: *kind,
                target: target.clone(),
            },
            HirExprKind::Tuple(es) => HirExprKind::Tuple(
                es.iter()
                    .map(|a| self.expand_inlined_pures_in_expr(a))
                    .collect(),
            ),
            HirExprKind::NamedTuple(fs) => HirExprKind::NamedTuple(
                fs.iter()
                    .map(|(n, a)| (n.clone(), self.expand_inlined_pures_in_expr(a)))
                    .collect(),
            ),
            HirExprKind::Format { template, args } => HirExprKind::Format {
                template: template.clone(),
                args: args
                    .iter()
                    .map(|a| self.expand_inlined_pures_in_expr(a))
                    .collect(),
            },
            HirExprKind::New { interface, args } => HirExprKind::New {
                interface: *interface,
                args: args
                    .iter()
                    .map(|a| self.expand_inlined_pures_in_expr(a))
                    .collect(),
            },
            HirExprKind::Call { fun, args } => HirExprKind::Call {
                fun: *fun,
                args: args
                    .iter()
                    .map(|a| self.expand_inlined_pures_in_expr(a))
                    .collect(),
            },
            HirExprKind::Choose(inner) => HirExprKind::Choose(
                inner
                    .as_ref()
                    .map(|a| Box::new(self.expand_inlined_pures_in_expr(a))),
            ),
            HirExprKind::Is { expr, target } => HirExprKind::Is {
                expr: Box::new(self.expand_inlined_pures_in_expr(expr)),
                target: target.clone(),
            },
            HirExprKind::Targets { expr, target } => HirExprKind::Targets {
                expr: Box::new(self.expand_inlined_pures_in_expr(expr)),
                target: Box::new(self.expand_inlined_pures_in_expr(target)),
            },
            HirExprKind::Inflight(inner) => {
                HirExprKind::Inflight(Box::new(self.expand_inlined_pures_in_expr(inner)))
            }
            HirExprKind::Sent(inner) => {
                HirExprKind::Sent(Box::new(self.expand_inlined_pures_in_expr(inner)))
            }
            HirExprKind::Received(inner) => {
                HirExprKind::Received(Box::new(self.expand_inlined_pures_in_expr(inner)))
            }
            HirExprKind::StateOf(inner) => {
                HirExprKind::StateOf(Box::new(self.expand_inlined_pures_in_expr(inner)))
            }
            HirExprKind::NewSends { binder, body } => HirExprKind::NewSends {
                binder: *binder,
                body: Box::new(self.expand_inlined_pures_in_expr(body)),
            },
            HirExprKind::Quant {
                kind,
                diff,
                binders,
                body,
            } => HirExprKind::Quant {
                kind: *kind,
                diff: *diff,
                binders: binders.clone(),
                body: Box::new(self.expand_inlined_pures_in_expr(body)),
            },
            other => other.clone(),
        };
        HirExpr {
            kind,
            ty: e.ty.clone(),
            span: e.span,
        }
    }

    fn try_inline_pure(&mut self, pure: PureId, args: &[HirExpr]) -> Option<HirExpr> {
        if !self.pures.inlined_pures.contains(&pure) || self.inline_stack.contains(&pure) {
            return None;
        }
        // Inline any inlined pure calls inside `args` BEFORE pushing `pure` onto `inline_stack`.
        let expanded_args: Vec<HirExpr> = args
            .iter()
            .map(|a| self.expand_inlined_pures_in_expr(a))
            .collect();
        let p = self.core.pures.get(pure.0 as usize)?;
        let body = p.body.as_ref()?;
        let mut subst = BTreeMap::new();
        for (&param_vid, arg) in p.params.iter().zip(expanded_args.iter()) {
            subst.insert(param_vid, arg.clone());
        }
        Some(subst_hir_expr(body, &subst))
    }

    pub(crate) fn with_var_renames(mut self, renames: BTreeMap<VarId, String>) -> Self {
        for name in renames.values() {
            self.active_names.insert(name.clone());
        }
        self.var_renames = renames;
        self
    }

    fn var_name(&self, vid: VarId) -> String {
        if let Some(n) = self.var_renames.get(&vid) {
            return n.clone();
        }
        self.core
            .vars
            .get(vid.0 as usize)
            .map(|v| sanitize_ident(&v.name))
            .unwrap_or_else(|| format!("v_{}", vid.0))
    }

    fn alloc_binder_name(&mut self, vid: VarId) -> String {
        let base = self
            .core
            .vars
            .get(vid.0 as usize)
            .map(|v| sanitize_ident(&v.name))
            .unwrap_or_else(|| format!("v_{}", vid.0));
        let chosen = if !self.active_names.contains(&base) {
            base
        } else {
            let mut candidate = format!("{base}_");
            let mut n = 1usize;
            while self.active_names.contains(&candidate) {
                candidate = format!("{base}_{n}");
                n += 1;
            }
            candidate
        };
        self.active_names.insert(chosen.clone());
        self.var_renames.insert(vid, chosen.clone());
        chosen
    }

    fn state_var(&self) -> &'static str {
        self.state_binder.unwrap_or("s")
    }

    fn is_wrapper_expr(&self, e: &HirExpr) -> Option<MachineId> {
        if let HirExprKind::Var(vid) = e.kind {
            self.wrapper_binders.get(&vid).copied()
        } else {
            None
        }
    }

    fn is_inherently_prop(&self, e: &HirExpr) -> bool {
        match &e.kind {
            HirExprKind::Inflight(_)
            | HirExprKind::Sent(_)
            | HirExprKind::Received(_)
            | HirExprKind::Targets { .. }
            | HirExprKind::Is { .. }
            | HirExprKind::Quant { .. }
            | HirExprKind::NewSends { .. } => true,
            HirExprKind::PureCall { pure, .. } => self.pures.prop_pures.contains(pure),
            HirExprKind::Binary { op, .. } => matches!(
                op,
                BinOp::Eq
                    | BinOp::Ne
                    | BinOp::Lt
                    | BinOp::Le
                    | BinOp::Gt
                    | BinOp::Ge
                    | BinOp::In
                    | BinOp::Precedes
                    | BinOp::And
                    | BinOp::Or
                    | BinOp::Implies
                    | BinOp::Iff
            ),
            HirExprKind::Unary {
                op: UnaryOp::Not,
                expr,
            } => self.is_inherently_prop(expr),
            _ => false,
        }
    }

    /// Emits a `Bool`-typed pure function body cleanly inside `pv_ext%`, avoiding `decide (a = b)`
    /// on `PSet`/`PMap` (which `PLean`'s `ExtEq.lean` rejects) (`H9`).
    pub(crate) fn emit_bool_val(&mut self, e: &HirExpr) -> String {
        if expr_contains_extensional_eq(e) {
            match &e.kind {
                HirExprKind::Bool(b) => return if *b { "true" } else { "false" }.to_string(),
                HirExprKind::Unary {
                    op: UnaryOp::Not,
                    expr,
                } => return format!("(!({}))", self.emit_bool_val(expr)),
                HirExprKind::Binary {
                    op: BinOp::And,
                    lhs,
                    rhs,
                } => {
                    return format!(
                        "({} && {})",
                        self.emit_bool_val(lhs),
                        self.emit_bool_val(rhs)
                    );
                }
                HirExprKind::Binary {
                    op: BinOp::Or,
                    lhs,
                    rhs,
                } => {
                    return format!(
                        "({} || {})",
                        self.emit_bool_val(lhs),
                        self.emit_bool_val(rhs)
                    );
                }
                HirExprKind::Binary {
                    op: BinOp::Eq | BinOp::Ne,
                    ..
                } => return self.emit_val(e),
                _ => {}
            }
        }
        format!("decide ({})", self.emit_prop(e))
    }

    /// Emits `e` as a Lean `Prop` term.
    pub(crate) fn emit_prop(&mut self, e: &HirExpr) -> String {
        match &e.kind {
            HirExprKind::Bool(true) => "True".to_string(),
            HirExprKind::Bool(false) => "False".to_string(),
            HirExprKind::Unary {
                op: UnaryOp::Not,
                expr,
            } => {
                if !self.is_inherently_prop(expr) && matches!(expr.ty, PType::Bool) {
                    format!("({} = false)", self.emit_val(expr))
                } else {
                    format!("¬ ({})", self.emit_prop(expr))
                }
            }
            HirExprKind::Binary { op, lhs, rhs } => match op {
                BinOp::And => format!("({} ∧ {})", self.emit_prop(lhs), self.emit_prop(rhs)),
                BinOp::Or => format!("({} ∨ {})", self.emit_prop(lhs), self.emit_prop(rhs)),
                BinOp::Implies => format!("({} → {})", self.emit_prop(lhs), self.emit_prop(rhs)),
                BinOp::Iff => format!("({} ↔ {})", self.emit_prop(lhs), self.emit_prop(rhs)),
                BinOp::Eq => self.emit_spec_eq(lhs, rhs, false, e.span),
                BinOp::Ne => self.emit_spec_eq(lhs, rhs, true, e.span),
                BinOp::Lt => format!("({} < {})", self.emit_val(lhs), self.emit_val(rhs)),
                BinOp::Le => format!("({} ≤ {})", self.emit_val(lhs), self.emit_val(rhs)),
                BinOp::Gt => format!("({} > {})", self.emit_val(lhs), self.emit_val(rhs)),
                BinOp::Ge => format!("({} ≥ {})", self.emit_val(lhs), self.emit_val(rhs)),
                BinOp::In => {
                    if contains_extensional_container(&lhs.ty) {
                        push_unsupported(
                            self.diags,
                            e.span,
                            "container membership (`in`) on elements containing `set`/`map` is unsound in PLean (structural update-history equality)",
                        );
                    }
                    let exp_elem = expected_in_elem_type(&rhs.ty);
                    let l = self.emit_ref_expected(lhs, exp_elem);
                    let r = match &rhs.kind {
                        HirExprKind::Keys(inner) => {
                            format!("({}).keySet", self.emit_val(inner))
                        }
                        _ => self.emit_val(rhs),
                    };
                    format!("({l} ∈ {r})")
                }
                BinOp::Precedes => format!("({} ≺ {})", self.emit_val(lhs), self.emit_val(rhs)),
                _ => format!("({} = true)", self.emit_val(e)),
            },
            HirExprKind::Inflight(inner) => {
                format!("(inflight {} {})", self.emit_val(inner), self.state_var())
            }
            HirExprKind::Sent(inner) => {
                format!("(sent {} {})", self.emit_val(inner), self.state_var())
            }
            HirExprKind::Received(inner) => {
                format!("(received {} {})", self.emit_val(inner), self.state_var())
            }
            HirExprKind::Targets { expr, target } => {
                format!(
                    "({} targets {})",
                    self.emit_val(expr),
                    self.emit_ref(target)
                )
            }
            HirExprKind::Is { expr, target } => match target {
                IsTarget::Event(eid) => {
                    let ev_name = self
                        .core
                        .events
                        .get(eid.0 as usize)
                        .map(|ev| sanitize_ident(&ev.name))
                        .unwrap_or_else(|| format!("e_{}", eid.0));
                    format!("({} is {ev_name})", self.emit_val(expr))
                }
                IsTarget::Machine(mid) => {
                    let m_name = self
                        .core
                        .machines
                        .get(mid.0 as usize)
                        .map(|m| sanitize_ident(&m.name))
                        .unwrap_or_else(|| format!("M_{}", mid.0));
                    format!("(is_{m_name} {} {})", self.emit_ref(expr), self.state_var())
                }
                IsTarget::State(mid, sid) => {
                    let m_name = self
                        .core
                        .machines
                        .get(mid.0 as usize)
                        .map(|m| sanitize_ident(&m.name))
                        .unwrap_or_else(|| format!("M_{}", mid.0));
                    let s_name = self
                        .core
                        .machines
                        .get(mid.0 as usize)
                        .and_then(|m| m.states.get(sid.0 as usize))
                        .map(|st| sanitize_ident(&st.name))
                        .unwrap_or_else(|| format!("S_{}", sid.0));
                    format!(
                        "(stateOf {} {} = some {m_name}.{s_name}_st)",
                        self.emit_ref(expr),
                        self.state_var()
                    )
                }
                IsTarget::Unresolved(name) => {
                    format!("({} is {})", self.emit_val(expr), sanitize_ident(name))
                }
            },
            HirExprKind::NewSends { binder, body } => {
                let saved_active = self.active_names.clone();
                let saved_renames = self.var_renames.clone();
                let bname = self.alloc_binder_name(*binder);
                let body_str = self.emit_prop(body);
                self.active_names = saved_active;
                self.var_renames = saved_renames;
                format!("new_sends {bname} => {body_str}")
            }
            HirExprKind::Quant {
                kind,
                diff,
                binders,
                body,
            } => {
                if *diff {
                    return self.emit_diff_quant(*kind, binders, body);
                }
                let saved_active = self.active_names.clone();
                let saved_renames = self.var_renames.clone();
                let saved_wrappers = self.wrapper_binders.clone();
                let saved_events = self.event_binders.clone();

                let mut binder_strs = Vec::with_capacity(binders.len());
                for &vid in binders {
                    let bname = self.alloc_binder_name(vid);
                    let ty = self
                        .core
                        .vars
                        .get(vid.0 as usize)
                        .map(|v| v.ty.clone())
                        .unwrap_or(PType::Int);
                    // Inside stateless `paxiom`, never bind machine wrapper kinds (PLean rejects
                    // machine kinds in `paxiom`); quantify over `PLean.MachineRef` instead.
                    let ty_str = if self.state_binder.is_none() {
                        self.types.format_ptype(self.core, &ty, false)
                    } else {
                        match ty {
                            PType::NamedMachine(mid) => {
                                self.wrapper_binders.insert(vid, mid);
                                self.types.format_quant_binder_type(self.core, &ty)
                            }
                            PType::EventInstance(eid) => {
                                self.event_binders.insert(vid, eid);
                                self.types.format_quant_binder_type(self.core, &ty)
                            }
                            _ => self.types.format_quant_binder_type(self.core, &ty),
                        }
                    };
                    binder_strs.push(format!("({bname} : {ty_str})"));
                }

                let body_str = self.emit_prop(body);

                self.active_names = saved_active;
                self.var_renames = saved_renames;
                self.wrapper_binders = saved_wrappers;
                self.event_binders = saved_events;

                let q = match kind {
                    QuantKind::Forall => "∀",
                    QuantKind::Exists => "∃",
                };
                format!("{q} {}, {body_str}", binder_strs.join(" "))
            }
            HirExprKind::PureCall { pure, args } => {
                if let Some(inlined) = self.try_inline_pure(*pure, args) {
                    self.inline_stack.push(*pure);
                    let res = self.emit_prop(&inlined);
                    self.inline_stack.pop();
                    res
                } else if self.pures.prop_pures.contains(pure) {
                    self.emit_val(e)
                } else {
                    format!("({} = true)", self.emit_val(e))
                }
            }
            _ => format!("({} = true)", self.emit_val(e)),
        }
    }

    fn emit_diff_quant(&mut self, kind: QuantKind, binders: &[VarId], body: &HirExpr) -> String {
        let saved_active = self.active_names.clone();
        let saved_renames = self.var_renames.clone();
        let saved_events = self.event_binders.clone();

        let mut layers: Vec<(String, Option<String>)> = Vec::with_capacity(binders.len());
        for &vid in binders {
            let bname = self.alloc_binder_name(vid);
            let ty = self
                .core
                .vars
                .get(vid.0 as usize)
                .map(|v| v.ty.clone())
                .unwrap_or(PType::Event);
            let ev_guard = if let PType::EventInstance(eid) = ty {
                self.event_binders.insert(vid, eid);
                self.core
                    .events
                    .get(eid.0 as usize)
                    .map(|ev| sanitize_ident(&ev.name))
            } else {
                None
            };
            layers.push((bname, ev_guard));
        }

        let mut acc = self.emit_prop(body);
        for (bname, ev_guard) in layers.into_iter().rev() {
            match kind {
                QuantKind::Forall => {
                    if let Some(ev_name) = ev_guard {
                        acc = format!("new_sends {bname} => ({bname} is {ev_name} → {acc})");
                    } else {
                        acc = format!("new_sends {bname} => {acc}");
                    }
                }
                QuantKind::Exists => {
                    // `∃ new b, P(b)` ≡ `¬ (∀ new b, ¬ P(b))`, reusing `new_sends` (`PLean.sentSince`)
                    // so `sentSince_self` / `sentSince_push` simplify it automatically (`M4`).
                    if let Some(ev_name) = ev_guard {
                        acc =
                            format!("(¬ (new_sends {bname} => ¬ ({bname} is {ev_name} ∧ {acc})))");
                    } else {
                        acc = format!("(¬ (new_sends {bname} => ¬ ({acc})))");
                    }
                }
            }
        }

        self.active_names = saved_active;
        self.var_renames = saved_renames;
        self.event_binders = saved_events;
        acc
    }

    fn emit_spec_eq(&mut self, lhs: &HirExpr, rhs: &HirExpr, negated: bool, span: Span) -> String {
        if is_unsound_composite_eq(lhs, rhs) {
            push_unsupported(
                self.diags,
                span,
                "equality (`==`/`!=`) on composite types containing `set`/`map` is unsound in PLean (structural update-history equality)",
            );
        }

        // Proposition equivalence (`a == b` where either side is a Prop expression).
        if self.is_inherently_prop(lhs) || self.is_inherently_prop(rhs) {
            let l = self.emit_prop(lhs);
            let r = self.emit_prop(rhs);
            return if negated {
                format!("¬ ({l} ↔ {r})")
            } else {
                format!("({l} ↔ {r})")
            };
        }

        // Wrapper `<M>` vs `PLean.MachineRef` normalization:
        // If both sides are bare wrapper binders of the SAME machine, keep `n1 = n2`;
        // if only one side is a wrapper binder (or different machines), project `.ref`.
        let op = if negated { "≠" } else { "=" };
        let l_exp = if matches!(lhs.kind, HirExprKind::Null) {
            Some(&rhs.ty)
        } else {
            None
        };
        let r_exp = if matches!(rhs.kind, HirExprKind::Null) {
            Some(&lhs.ty)
        } else {
            None
        };
        match (self.is_wrapper_expr(lhs), self.is_wrapper_expr(rhs)) {
            (Some(m1), Some(m2)) if m1 == m2 => {
                format!(
                    "({} {op} {})",
                    self.emit_val_expected(lhs, l_exp),
                    self.emit_val_expected(rhs, r_exp)
                )
            }
            (Some(_), _) | (_, Some(_)) => {
                format!(
                    "({} {op} {})",
                    self.emit_ref_expected(lhs, l_exp),
                    self.emit_ref_expected(rhs, r_exp)
                )
            }
            (None, None) => format!(
                "({} {op} {})",
                self.emit_val_expected(lhs, l_exp),
                self.emit_val_expected(rhs, r_exp)
            ),
        }
    }

    /// Emits `e`, projecting `.ref` if `e` is a bare machine wrapper binder.
    pub(crate) fn emit_ref(&mut self, e: &HirExpr) -> String {
        self.emit_ref_expected(e, None)
    }

    fn emit_ref_expected(&mut self, e: &HirExpr, expected: Option<&PType>) -> String {
        if self.is_wrapper_expr(e).is_some() {
            format!("{}.ref", self.emit_val_expected(e, expected))
        } else {
            self.emit_val_expected(e, expected)
        }
    }

    /// Emits `e` as a Lean value term (non-Prop).
    pub(crate) fn emit_val(&mut self, e: &HirExpr) -> String {
        self.emit_val_expected(e, None)
    }

    pub(crate) fn emit_val_expected(&mut self, e: &HirExpr, expected: Option<&PType>) -> String {
        match &e.kind {
            HirExprKind::Var(vid) => self.var_name(*vid),
            HirExprKind::EnumElem(eid, elem_id) => {
                if let Some(en) = self.core.enums.get(eid.0 as usize)
                    && let Some((elem_name, _)) = en.elements.get(elem_id.0 as usize)
                {
                    return format!("{}.{}", sanitize_ident(&en.name), sanitize_ident(elem_name));
                }
                format!("enum_{}_{}", eid.0, elem_id.0)
            }
            HirExprKind::EventRef(eid) => self
                .core
                .events
                .get(eid.0 as usize)
                .map(|ev| sanitize_ident(&ev.name))
                .unwrap_or_else(|| format!("e_{}", eid.0)),
            HirExprKind::Bool(b) => if *b { "true" } else { "false" }.to_string(),
            HirExprKind::Int(n) => {
                if *n < 0 {
                    format!("({n})")
                } else {
                    n.to_string()
                }
            }
            HirExprKind::Float(f) => format!("{f:?}"),
            HirExprKind::Null => {
                if matches!(expected, Some(PType::Option(_))) || matches!(e.ty, PType::Option(_)) {
                    "none".to_string()
                } else {
                    "PLean.MachineRef.null".to_string()
                }
            }
            HirExprKind::String(s) => format!("{s:?}"),
            HirExprKind::Format { template, args } => {
                if !args.is_empty() {
                    push_unsupported(
                        self.diags,
                        e.span,
                        "`format(...)` with arguments in a value expression is not supported by PLean deductive verification",
                    );
                }
                format!("{template:?}")
            }
            HirExprKind::This(_) => "this.ref".to_string(),
            HirExprKind::SpecRef(mid) => {
                let m_name = self
                    .core
                    .machines
                    .get(mid.0 as usize)
                    .map(|m| sanitize_ident(&m.name))
                    .unwrap_or_else(|| format!("Spec_{}", mid.0));
                format!("{m_name}_ref")
            }
            HirExprKind::Default(ty) => self.types.default_expr(self.core, ty),
            HirExprKind::Tuple(es) => {
                let exp_elems = match expected.or(Some(&e.ty)) {
                    Some(PType::Tuple(ts)) => Some(ts.as_slice()),
                    _ => None,
                };
                if es.is_empty() {
                    "()".to_string()
                } else if es.len() == 1 {
                    self.emit_val_expected(&es[0], exp_elems.and_then(|ts| ts.first()))
                } else {
                    let parts: Vec<String> = es
                        .iter()
                        .enumerate()
                        .map(|(i, x)| self.emit_ref_expected(x, exp_elems.and_then(|ts| ts.get(i))))
                        .collect();
                    format!("({})", parts.join(", "))
                }
            }
            HirExprKind::NamedTuple(fs) => {
                let exp_fields = match expected.or(Some(&e.ty)) {
                    Some(PType::NamedTuple(flds)) => Some(flds.as_slice()),
                    _ => None,
                };
                let parts: Vec<String> = fs
                    .iter()
                    .map(|(n, v)| {
                        let f_exp = exp_fields
                            .and_then(|flds| flds.iter().find(|(fnm, _)| fnm == n))
                            .map(|(_, fty)| fty);
                        format!(
                            "{} := {}",
                            sanitize_ident(n),
                            self.emit_ref_expected(v, f_exp)
                        )
                    })
                    .collect();
                if let Some(ty_name) = self.types.named_tuple_name(self.core, &e.ty) {
                    format!("({{ {} }} : {ty_name})", parts.join(", "))
                } else {
                    format!("{{ {} }}", parts.join(", "))
                }
            }
            HirExprKind::FieldAccess { base, field, .. } => {
                format!("{}.{}", self.emit_val(base), sanitize_ident(field))
            }
            HirExprKind::MachineFieldAccess { base, machine, var } => {
                let field_name = self
                    .core
                    .vars
                    .get(var.0 as usize)
                    .map(|v| sanitize_ident(&v.name))
                    .unwrap_or_else(|| format!("f_{}", var.0));
                if !self.in_loop_inv
                    && self.state_binder.is_some()
                    && self.is_wrapper_expr(base) == Some(*machine)
                {
                    // Direct PLean field-projection sugar `n.field`.
                    format!("{}.{field_name}", self.emit_val(base))
                } else {
                    let m_name = self
                        .core
                        .machines
                        .get(machine.0 as usize)
                        .map(|m| sanitize_ident(&m.name))
                        .unwrap_or_else(|| format!("M_{}", machine.0));
                    format!(
                        "(({}.machines {}).fields.{m_name}_{field_name})",
                        self.state_var(),
                        self.emit_ref(base)
                    )
                }
            }
            HirExprKind::EventPayloadAccess { base, field } => {
                let field_clean = sanitize_ident(field);
                // Only treat `field == "payload"` as whole-payload extraction when the event's
                // payload is NOT a named tuple containing an actual field named `"payload"` (`M1`).
                if field == "payload" {
                    if let PType::EventInstance(eid) = base.ty {
                        if !event_has_named_payload_field(self.core, eid, "payload") {
                            let ev_name = self
                                .core
                                .events
                                .get(eid.0 as usize)
                                .map(|ev| sanitize_ident(&ev.name))
                                .unwrap_or_else(|| format!("e_{}", eid.0));
                            return format!("({ev_name}_payload_of {})", self.emit_val(base));
                        }
                    } else {
                        return format!("{}.ev", self.emit_val(base));
                    }
                }
                if !self.in_loop_inv
                    && let HirExprKind::Var(vid) = base.kind
                    && self.event_binders.contains_key(&vid)
                {
                    return format!("{}.{field_clean}", self.emit_val(base));
                }
                if let PType::EventInstance(eid) = base.ty {
                    let ev_name = self
                        .core
                        .events
                        .get(eid.0 as usize)
                        .map(|ev| sanitize_ident(&ev.name))
                        .unwrap_or_else(|| format!("e_{}", eid.0));
                    return format!(
                        "({ev_name}_payload_of {}).{field_clean}",
                        self.emit_val(base)
                    );
                }
                format!("{}.{field_clean}", self.emit_val(base))
            }
            HirExprKind::TupleAccess { base, index } => {
                let b = self.emit_val(base);
                let len = match &base.ty {
                    PType::Tuple(ts) => ts.len(),
                    _ => 2,
                };
                format_tuple_projection(&b, *index, len)
            }
            HirExprKind::Index { base, index } => {
                if matches!(base.ty, PType::Set(_)) {
                    push_unsupported(
                        self.diags,
                        e.span,
                        "indexing a `set` by integer position (`s[i]`) is not supported by PLean deductive verification",
                    );
                }
                let exp_key = match &base.ty {
                    PType::Map(k, _) => {
                        if contains_extensional_container(k) {
                            push_unsupported(
                                self.diags,
                                e.span,
                                "map key lookup with a key type containing `set`/`map` is unsound in PLean (structural update-history equality)",
                            );
                        }
                        Some(k.as_ref())
                    }
                    _ => None,
                };
                let b = self.emit_val(base);
                let idx = self.emit_ref_expected(index, exp_key);
                let dflt = self.types.default_expr(self.core, &e.ty);
                match &base.ty {
                    PType::Map(_, _) => format!("(({b}.get {idx}).getD {dflt})"),
                    PType::Seq(_) => format!(
                        "(if (0 : Int) ≤ ({idx}) then ({b}).getD ({idx}).toNat {dflt} else {dflt})"
                    ),
                    _ => format!("({b}[{idx}])"),
                }
            }
            HirExprKind::Keys(inner) => format!("({}).keySet.support", self.emit_val(inner)),
            HirExprKind::Values(inner) => format!("({}).values", self.emit_val(inner)),
            HirExprKind::Sizeof(inner) => match &inner.ty {
                PType::Seq(_) => format!("(Int.ofNat ({}).length)", self.emit_val(inner)),
                _ => format!("(Int.ofNat ({}).card)", self.emit_val(inner)),
            },
            HirExprKind::StateOf(inner) => {
                format!("(stateOf {} {})", self.emit_ref(inner), self.state_var())
            }
            HirExprKind::PureCall { pure, args } => {
                if let Some(inlined) = self.try_inline_pure(*pure, args) {
                    self.inline_stack.push(*pure);
                    let res = self.emit_val_expected(&inlined, expected);
                    self.inline_stack.pop();
                    return res;
                }
                let p_info = self.core.pures.get(pure.0 as usize);
                let pname = p_info
                    .map(|p| sanitize_ident(&p.name))
                    .unwrap_or_else(|| format!("pure_{}", pure.0));
                let mut call_args = Vec::with_capacity(args.len() + 1);
                if self.pures.state_dep_pures.contains(pure) {
                    call_args.push(self.state_var().to_string());
                }
                for (i, a) in args.iter().enumerate() {
                    let exp_p = p_info
                        .and_then(|p| p.params.get(i))
                        .and_then(|vid| self.core.vars.get(vid.0 as usize))
                        .map(|v| &v.ty);
                    call_args.push(self.emit_ref_expected(a, exp_p));
                }
                if call_args.is_empty() {
                    pname
                } else {
                    format!("({pname} {})", call_args.join(" "))
                }
            }
            HirExprKind::Call { fun, args } => {
                let f_info = self.core.funs.get(fun.0 as usize);
                let fname = f_info
                    .map(|f| sanitize_ident(&f.name))
                    .unwrap_or_else(|| format!("fun_{}", fun.0));
                if args.is_empty() {
                    fname
                } else {
                    let arg_strs: Vec<String> = args
                        .iter()
                        .enumerate()
                        .map(|(i, a)| {
                            let exp_p = f_info
                                .and_then(|f| f.params.get(i))
                                .and_then(|vid| self.core.vars.get(vid.0 as usize))
                                .map(|v| &v.ty);
                            self.emit_ref_expected(a, exp_p)
                        })
                        .collect();
                    format!("({fname} {})", arg_strs.join(" "))
                }
            }
            HirExprKind::Unary {
                op: UnaryOp::Neg,
                expr,
            } => format!("(- {})", self.emit_val(expr)),
            HirExprKind::Unary {
                op: UnaryOp::Not,
                expr,
            } => format!("(!{})", self.emit_val(expr)),
            HirExprKind::Binary { op, lhs, rhs } => match op {
                BinOp::Add => {
                    if matches!(lhs.ty, PType::String)
                        || matches!(rhs.ty, PType::String)
                        || matches!(e.ty, PType::String)
                    {
                        format!("({} ++ {})", self.emit_val(lhs), self.emit_val(rhs))
                    } else {
                        format!("({} + {})", self.emit_val(lhs), self.emit_val(rhs))
                    }
                }
                BinOp::Sub => format!("({} - {})", self.emit_val(lhs), self.emit_val(rhs)),
                BinOp::Mul => format!("({} * {})", self.emit_val(lhs), self.emit_val(rhs)),
                BinOp::Div => {
                    if matches!(lhs.ty, PType::Int) || matches!(e.ty, PType::Int) {
                        format!(
                            "(Int.tdiv ({}) ({}))",
                            self.emit_val(lhs),
                            self.emit_val(rhs)
                        )
                    } else {
                        format!("({} / {})", self.emit_val(lhs), self.emit_val(rhs))
                    }
                }
                BinOp::Mod => {
                    if matches!(lhs.ty, PType::Float)
                        || matches!(rhs.ty, PType::Float)
                        || matches!(e.ty, PType::Float)
                    {
                        push_unsupported(
                            self.diags,
                            e.span,
                            "floating-point modulo (`%`) is not supported by PLean deductive verification",
                        );
                        format!("({} % {})", self.emit_val(lhs), self.emit_val(rhs))
                    } else if matches!(lhs.ty, PType::Int) || matches!(e.ty, PType::Int) {
                        format!(
                            "(Int.tmod ({}) ({}))",
                            self.emit_val(lhs),
                            self.emit_val(rhs)
                        )
                    } else {
                        format!("({} % {})", self.emit_val(lhs), self.emit_val(rhs))
                    }
                }
                BinOp::Eq | BinOp::Ne
                    if is_extensional_container(&lhs.ty) || is_extensional_container(&rhs.ty) =>
                {
                    if is_unsound_composite_eq(lhs, rhs) {
                        push_unsupported(
                            self.diags,
                            e.span,
                            "equality (`==`/`!=`) on composite types containing `set`/`map` is unsound in PLean (structural update-history equality)",
                        );
                    }
                    let op_str = if matches!(op, BinOp::Eq) { "==" } else { "!=" };
                    format!("({} {op_str} {})", self.emit_val(lhs), self.emit_val(rhs))
                }
                _ => format!("(decide ({}))", self.emit_prop(e)),
            },
            HirExprKind::Cast { expr, kind, target } => {
                self.emit_spec_cast(expr, *kind, target, e.span)
            }
            _ => format!("(decide ({}))", self.emit_prop(e)),
        }
    }

    fn emit_spec_cast(
        &mut self,
        expr: &HirExpr,
        kind: CastKind,
        target: &PType,
        span: Span,
    ) -> String {
        if matches!(expr.ty, PType::Any | PType::Data) || matches!(target, PType::Any | PType::Data)
        {
            push_unsupported(
                self.diags,
                span,
                "casts involving `any` or `data` are not supported by PLean deductive verification",
            );
            return self.emit_ref(expr);
        }
        if matches!(target, PType::Option(_)) && !matches!(expr.ty, PType::Option(_)) {
            if matches!(expr.kind, HirExprKind::Null) {
                return "none".to_string();
            }
            return format!("(some {})", self.emit_ref(expr));
        }
        if let PType::Option(inner) = &expr.ty
            && inner.as_ref() == target
        {
            return format!("(({}).get!)", self.emit_val(expr));
        }
        if matches!(expr.ty, PType::Int) && matches!(target, PType::Float) {
            return format!("(Float.ofInt ({}))", self.emit_val(expr));
        }
        if matches!(expr.ty, PType::Float) && matches!(target, PType::Int) {
            return format!("((Float.toInt64 ({})).toInt)", self.emit_val(expr));
        }
        if let PType::Enum(eid) = expr.ty
            && matches!(target, PType::Int)
        {
            let v = self.emit_val(expr);
            return emit_enum_to_int(self.core, eid, &v);
        }
        if matches!(expr.ty, PType::Int)
            && let PType::Enum(eid) = target
        {
            let v = self.emit_val(expr);
            return emit_int_to_enum_pure(self.core, *eid, &v);
        }
        if is_safe_widening_cast(&expr.ty, target) {
            return self.emit_ref_expected(expr, Some(target));
        }
        if matches!(kind, CastKind::As) || expr.ty != *target {
            push_unsupported(
                self.diags,
                span,
                format!(
                    "unchecked narrowing cast (`{:?}` {} `{:?}`) is not supported by PLean deductive verification",
                    expr.ty,
                    if matches!(kind, CastKind::As) {
                        "as"
                    } else {
                        "to"
                    },
                    target
                ),
            );
        }
        self.emit_ref(expr)
    }
}

/// Returns `true` if `e` contains an `==` or `!=` comparison on a `PSet` or `PMap`.
fn expr_contains_extensional_eq(e: &HirExpr) -> bool {
    match &e.kind {
        HirExprKind::Binary {
            op: BinOp::Eq | BinOp::Ne,
            lhs,
            rhs,
        } => {
            is_extensional_container(&lhs.ty)
                || is_extensional_container(&rhs.ty)
                || expr_contains_extensional_eq(lhs)
                || expr_contains_extensional_eq(rhs)
        }
        HirExprKind::Binary { lhs, rhs, .. } => {
            expr_contains_extensional_eq(lhs) || expr_contains_extensional_eq(rhs)
        }
        HirExprKind::Unary { expr, .. } => expr_contains_extensional_eq(expr),
        _ => false,
    }
}

/// Handler expression lowerer with monadic hoisting for `choose(n)`, `choose(c)`, `$`, `new`,
/// div/mod zero checks, option unwraps, enum coercions, and short-circuiting `&&`/`||`.
pub(crate) struct HandlerExprCtx<'a> {
    core: &'a CoreProgram,
    types: &'a TypeRegistry,
    pures: &'a PureMeta,
    var_renames: &'a BTreeMap<VarId, String>,
    tmp_counter: &'a mut usize,
    pub(crate) diags: &'a mut Vec<Diagnostic>,
    loop_depth: usize,
    /// Monadic `do`-elements hoisted immediately before the enclosing statement.
    /// Individual entries may contain embedded `\n` for nested `if (...) then do` blocks.
    pub(crate) hoisted: Vec<String>,
}

impl<'a> HandlerExprCtx<'a> {
    pub(crate) fn new(
        core: &'a CoreProgram,
        types: &'a TypeRegistry,
        pures: &'a PureMeta,
        var_renames: &'a BTreeMap<VarId, String>,
        tmp_counter: &'a mut usize,
        diags: &'a mut Vec<Diagnostic>,
        loop_depth: usize,
    ) -> Self {
        Self {
            core,
            types,
            pures,
            var_renames,
            tmp_counter,
            diags,
            loop_depth,
            hoisted: Vec::new(),
        }
    }

    pub(crate) fn fresh_tmp(&mut self, prefix: &str) -> String {
        let id = *self.tmp_counter;
        *self.tmp_counter += 1;
        format!("__{prefix}_{id}")
    }

    /// Evaluates a non-atomic expression once into a `let` temporary so hoisted checks and
    /// subsequent uses never duplicate side effects or fallible index reads (`C1`, `C4`, `H1`).
    pub(crate) fn bind_if_complex(
        &mut self,
        e: &HirExpr,
        rendered: String,
        prefix: &str,
        ty_annot: Option<&str>,
    ) -> String {
        if is_atomic_handler_expr(e) {
            return rendered;
        }
        let tmp = self.fresh_tmp(prefix);
        if let Some(ty) = ty_annot {
            self.hoisted
                .push(format!("let {tmp} : {ty} := ({rendered})"));
        } else {
            self.hoisted.push(format!("let {tmp} := ({rendered})"));
        }
        tmp
    }

    fn var_name(&self, vid: VarId) -> String {
        if let Some(n) = self.var_renames.get(&vid) {
            return n.clone();
        }
        self.core
            .vars
            .get(vid.0 as usize)
            .map(|v| sanitize_ident(&v.name))
            .unwrap_or_else(|| format!("v_{}", vid.0))
    }

    /// Formats a short-circuiting `if` block into `self.hoisted` when the RHS of `&&`/`||`/`==>`
    /// produced hoisted monadic statements (`C9`).
    fn emit_short_circuit_block(
        &mut self,
        init_bool_expr: String,
        branch_on_true: bool,
        rhs_hoisted: Vec<String>,
        rhs_bool_expr: String,
    ) -> String {
        let tmp = self.fresh_tmp("sc");
        let mut block = String::new();
        block.push_str(&format!("let mut {tmp} : Bool := {init_bool_expr}\n"));
        if branch_on_true {
            block.push_str(&format!("if ({tmp}) then do\n"));
        } else {
            block.push_str(&format!("if !({tmp}) then do\n"));
        }
        for item in rhs_hoisted {
            for line in item.lines() {
                block.push_str("  ");
                block.push_str(line);
                block.push('\n');
            }
        }
        block.push_str(&format!("  {tmp} := {rhs_bool_expr}"));
        self.hoisted.push(block);
        tmp
    }

    /// Emits `e` as a `Bool` expression suitable for `if (...)` guards and boolean values.
    ///
    /// Uses `==` / `!=` for extensional container equality (`PSet` / `PMap`), `decide (...)`
    /// for `Prop` comparisons (`>`, `<`, `=`, `∈`), and short-circuiting `if` blocks whenever
    /// the RHS of `&&`/`||` hoists monadic effects (`C9`).
    pub(crate) fn emit_bool(&mut self, e: &HirExpr) -> String {
        match &e.kind {
            HirExprKind::Bool(b) => if *b { "true" } else { "false" }.to_string(),
            HirExprKind::Unary {
                op: UnaryOp::Not,
                expr,
            } => format!("!({})", self.emit_bool(expr)),
            HirExprKind::Binary { op, lhs, rhs } => match op {
                BinOp::And => {
                    let l = self.emit_bool(lhs);
                    let saved = self.hoisted.len();
                    let r = self.emit_bool(rhs);
                    if self.hoisted.len() == saved {
                        format!("({l} && {r})")
                    } else {
                        let rhs_hoisted: Vec<String> = self.hoisted.drain(saved..).collect();
                        self.emit_short_circuit_block(format!("({l})"), true, rhs_hoisted, r)
                    }
                }
                BinOp::Or => {
                    let l = self.emit_bool(lhs);
                    let saved = self.hoisted.len();
                    let r = self.emit_bool(rhs);
                    if self.hoisted.len() == saved {
                        format!("({l} || {r})")
                    } else {
                        let rhs_hoisted: Vec<String> = self.hoisted.drain(saved..).collect();
                        self.emit_short_circuit_block(format!("({l})"), false, rhs_hoisted, r)
                    }
                }
                BinOp::Eq => {
                    if is_unsound_composite_eq(lhs, rhs) {
                        push_unsupported(
                            self.diags,
                            e.span,
                            "equality (`==`/`!=`) on composite types containing `set`/`map` is unsound in PLean (structural update-history equality)",
                        );
                    }
                    let l_exp = if matches!(lhs.kind, HirExprKind::Null) {
                        Some(&rhs.ty)
                    } else {
                        None
                    };
                    let r_exp = if matches!(rhs.kind, HirExprKind::Null) {
                        Some(&lhs.ty)
                    } else {
                        None
                    };
                    let l = self.emit_val_expected(lhs, l_exp);
                    let r = self.emit_val_expected(rhs, r_exp);
                    if is_extensional_container(&lhs.ty) || is_extensional_container(&rhs.ty) {
                        format!("({l} == {r})")
                    } else {
                        format!("decide ({l} = {r})")
                    }
                }
                BinOp::Ne => {
                    if is_unsound_composite_eq(lhs, rhs) {
                        push_unsupported(
                            self.diags,
                            e.span,
                            "equality (`==`/`!=`) on composite types containing `set`/`map` is unsound in PLean (structural update-history equality)",
                        );
                    }
                    let l_exp = if matches!(lhs.kind, HirExprKind::Null) {
                        Some(&rhs.ty)
                    } else {
                        None
                    };
                    let r_exp = if matches!(rhs.kind, HirExprKind::Null) {
                        Some(&lhs.ty)
                    } else {
                        None
                    };
                    let l = self.emit_val_expected(lhs, l_exp);
                    let r = self.emit_val_expected(rhs, r_exp);
                    if is_extensional_container(&lhs.ty) || is_extensional_container(&rhs.ty) {
                        format!("({l} != {r})")
                    } else {
                        format!("decide ({l} ≠ {r})")
                    }
                }
                BinOp::Lt => format!("decide ({} < {})", self.emit_val(lhs), self.emit_val(rhs)),
                BinOp::Le => format!("decide ({} ≤ {})", self.emit_val(lhs), self.emit_val(rhs)),
                BinOp::Gt => format!("decide ({} > {})", self.emit_val(lhs), self.emit_val(rhs)),
                BinOp::Ge => format!("decide ({} ≥ {})", self.emit_val(lhs), self.emit_val(rhs)),
                BinOp::In => {
                    if contains_extensional_container(&lhs.ty) {
                        push_unsupported(
                            self.diags,
                            e.span,
                            "container membership (`in`) on elements containing `set`/`map` is unsound in PLean (structural update-history equality)",
                        );
                    }
                    let exp_elem = expected_in_elem_type(&rhs.ty);
                    let l = self.emit_val_expected(lhs, exp_elem);
                    let r = match &rhs.kind {
                        HirExprKind::Keys(inner) => {
                            format!("({}).keySet", self.emit_val(inner))
                        }
                        _ => self.emit_val(rhs),
                    };
                    format!("decide ({l} ∈ {r})")
                }
                BinOp::Implies => {
                    let l = self.emit_prop(lhs);
                    let saved = self.hoisted.len();
                    let r = self.emit_prop(rhs);
                    if self.hoisted.len() == saved {
                        format!("decide ({l} → {r})")
                    } else {
                        let rhs_hoisted: Vec<String> = self.hoisted.drain(saved..).collect();
                        self.emit_short_circuit_block(
                            format!("!(decide ({l}))"),
                            false,
                            rhs_hoisted,
                            format!("decide ({r})"),
                        )
                    }
                }
                BinOp::Iff => {
                    format!("decide ({} ↔ {})", self.emit_prop(lhs), self.emit_prop(rhs))
                }
                _ => self.emit_val(e),
            },
            HirExprKind::PureCall { pure, .. } if self.pures.prop_pures.contains(pure) => {
                format!("decide ({})", self.emit_val(e))
            }
            HirExprKind::Quant { .. }
            | HirExprKind::Is { .. }
            | HirExprKind::Targets { .. }
            | HirExprKind::Inflight(_)
            | HirExprKind::Sent(_)
            | HirExprKind::Received(_) => {
                let mut sc = SpecExprCtx::new(
                    self.core,
                    self.types,
                    self.pures,
                    self.diags,
                    Some("s"),
                    true,
                )
                .with_var_renames(self.var_renames.clone());
                format!("decide ({})", sc.emit_prop(e))
            }
            _ => self.emit_val(e),
        }
    }

    /// Emits `e` as a decidable `Prop` expression for `assert (...)` and `while (...)`.
    ///
    /// Never uses `=` on `PSet`/`PMap` (uses `(a == b) = true` instead, respecting `ExtEq.lean`).
    /// Short-circuits `&&`, `||`, and `==>` whenever their RHS hoists monadic effects (`C9`).
    pub(crate) fn emit_prop(&mut self, e: &HirExpr) -> String {
        match &e.kind {
            HirExprKind::Bool(true) => "True".to_string(),
            HirExprKind::Bool(false) => "False".to_string(),
            HirExprKind::Unary {
                op: UnaryOp::Not,
                expr,
            } => format!("¬ ({})", self.emit_prop(expr)),
            HirExprKind::Binary { op, lhs, rhs } => match op {
                BinOp::And => {
                    let l = self.emit_prop(lhs);
                    let saved = self.hoisted.len();
                    let r = self.emit_prop(rhs);
                    if self.hoisted.len() == saved {
                        format!("({l} ∧ {r})")
                    } else {
                        let rhs_hoisted: Vec<String> = self.hoisted.drain(saved..).collect();
                        let tmp = self.emit_short_circuit_block(
                            format!("decide ({l})"),
                            true,
                            rhs_hoisted,
                            format!("decide ({r})"),
                        );
                        format!("({tmp} = true)")
                    }
                }
                BinOp::Or => {
                    let l = self.emit_prop(lhs);
                    let saved = self.hoisted.len();
                    let r = self.emit_prop(rhs);
                    if self.hoisted.len() == saved {
                        format!("({l} ∨ {r})")
                    } else {
                        let rhs_hoisted: Vec<String> = self.hoisted.drain(saved..).collect();
                        let tmp = self.emit_short_circuit_block(
                            format!("decide ({l})"),
                            false,
                            rhs_hoisted,
                            format!("decide ({r})"),
                        );
                        format!("({tmp} = true)")
                    }
                }
                BinOp::Implies => {
                    let l = self.emit_prop(lhs);
                    let saved = self.hoisted.len();
                    let r = self.emit_prop(rhs);
                    if self.hoisted.len() == saved {
                        format!("({l} → {r})")
                    } else {
                        let rhs_hoisted: Vec<String> = self.hoisted.drain(saved..).collect();
                        let tmp = self.emit_short_circuit_block(
                            format!("!(decide ({l}))"),
                            false,
                            rhs_hoisted,
                            format!("decide ({r})"),
                        );
                        format!("({tmp} = true)")
                    }
                }
                BinOp::Iff => format!("({} ↔ {})", self.emit_prop(lhs), self.emit_prop(rhs)),
                BinOp::Eq => {
                    if is_unsound_composite_eq(lhs, rhs) {
                        push_unsupported(
                            self.diags,
                            e.span,
                            "equality (`==`/`!=`) on composite types containing `set`/`map` is unsound in PLean (structural update-history equality)",
                        );
                    }
                    let l_exp = if matches!(lhs.kind, HirExprKind::Null) {
                        Some(&rhs.ty)
                    } else {
                        None
                    };
                    let r_exp = if matches!(rhs.kind, HirExprKind::Null) {
                        Some(&lhs.ty)
                    } else {
                        None
                    };
                    let l = self.emit_val_expected(lhs, l_exp);
                    let r = self.emit_val_expected(rhs, r_exp);
                    if is_extensional_container(&lhs.ty) || is_extensional_container(&rhs.ty) {
                        format!("(({l} == {r}) = true)")
                    } else {
                        format!("({l} = {r})")
                    }
                }
                BinOp::Ne => {
                    if is_unsound_composite_eq(lhs, rhs) {
                        push_unsupported(
                            self.diags,
                            e.span,
                            "equality (`==`/`!=`) on composite types containing `set`/`map` is unsound in PLean (structural update-history equality)",
                        );
                    }
                    let l_exp = if matches!(lhs.kind, HirExprKind::Null) {
                        Some(&rhs.ty)
                    } else {
                        None
                    };
                    let r_exp = if matches!(rhs.kind, HirExprKind::Null) {
                        Some(&lhs.ty)
                    } else {
                        None
                    };
                    let l = self.emit_val_expected(lhs, l_exp);
                    let r = self.emit_val_expected(rhs, r_exp);
                    if is_extensional_container(&lhs.ty) || is_extensional_container(&rhs.ty) {
                        format!("(({l} != {r}) = true)")
                    } else {
                        format!("({l} ≠ {r})")
                    }
                }
                BinOp::Lt => format!("({} < {})", self.emit_val(lhs), self.emit_val(rhs)),
                BinOp::Le => format!("({} ≤ {})", self.emit_val(lhs), self.emit_val(rhs)),
                BinOp::Gt => format!("({} > {})", self.emit_val(lhs), self.emit_val(rhs)),
                BinOp::Ge => format!("({} ≥ {})", self.emit_val(lhs), self.emit_val(rhs)),
                BinOp::In => {
                    if contains_extensional_container(&lhs.ty) {
                        push_unsupported(
                            self.diags,
                            e.span,
                            "container membership (`in`) on elements containing `set`/`map` is unsound in PLean (structural update-history equality)",
                        );
                    }
                    let exp_elem = expected_in_elem_type(&rhs.ty);
                    let l = self.emit_val_expected(lhs, exp_elem);
                    let r = match &rhs.kind {
                        HirExprKind::Keys(inner) => {
                            format!("({}).keySet", self.emit_val(inner))
                        }
                        _ => self.emit_val(rhs),
                    };
                    format!("({l} ∈ {r})")
                }
                _ => format!("({} = true)", self.emit_val(e)),
            },
            HirExprKind::PureCall { pure, .. } if self.pures.prop_pures.contains(pure) => {
                self.emit_val(e)
            }
            HirExprKind::Quant { .. }
            | HirExprKind::Is { .. }
            | HirExprKind::Targets { .. }
            | HirExprKind::Inflight(_)
            | HirExprKind::Sent(_)
            | HirExprKind::Received(_) => {
                let mut sc = SpecExprCtx::new(
                    self.core,
                    self.types,
                    self.pures,
                    self.diags,
                    Some("s"),
                    true,
                )
                .with_var_renames(self.var_renames.clone());
                sc.emit_prop(e)
            }
            _ => format!("({} = true)", self.emit_val(e)),
        }
    }

    /// Emits `e` as a pure Lean value term inside a handler body, hoisting monadic operations
    /// (`choose(n)`, `choose(c)`, `$`, `new M(...)`, div/mod guards, casts) into `self.hoisted`.
    pub(crate) fn emit_val(&mut self, e: &HirExpr) -> String {
        self.emit_val_expected(e, None)
    }

    pub(crate) fn emit_val_expected(&mut self, e: &HirExpr, expected: Option<&PType>) -> String {
        match &e.kind {
            HirExprKind::Var(vid) => self.var_name(*vid),
            HirExprKind::EnumElem(eid, elem_id) => {
                if let Some(en) = self.core.enums.get(eid.0 as usize)
                    && let Some((elem_name, _)) = en.elements.get(elem_id.0 as usize)
                {
                    return format!("{}.{}", sanitize_ident(&en.name), sanitize_ident(elem_name));
                }
                format!("enum_{}_{}", eid.0, elem_id.0)
            }
            HirExprKind::EventRef(eid) => self
                .core
                .events
                .get(eid.0 as usize)
                .map(|ev| sanitize_ident(&ev.name))
                .unwrap_or_else(|| format!("e_{}", eid.0)),
            HirExprKind::Bool(b) => if *b { "true" } else { "false" }.to_string(),
            HirExprKind::Int(n) => {
                if *n < 0 {
                    format!("({n})")
                } else {
                    n.to_string()
                }
            }
            HirExprKind::Float(f) => format!("{f:?}"),
            HirExprKind::Null => {
                if matches!(expected, Some(PType::Option(_))) || matches!(e.ty, PType::Option(_)) {
                    "none".to_string()
                } else {
                    "PLean.MachineRef.null".to_string()
                }
            }
            HirExprKind::String(s) => format!("{s:?}"),
            HirExprKind::Format { template, args } => {
                if !args.is_empty() {
                    push_unsupported(
                        self.diags,
                        e.span,
                        "`format(...)` with arguments in a value expression is not supported by PLean deductive verification",
                    );
                }
                format!("{template:?}")
            }
            HirExprKind::This(_) => "this.ref".to_string(),
            HirExprKind::SpecRef(mid) => {
                let m_name = self
                    .core
                    .machines
                    .get(mid.0 as usize)
                    .map(|m| sanitize_ident(&m.name))
                    .unwrap_or_else(|| format!("Spec_{}", mid.0));
                format!("{m_name}_ref")
            }
            HirExprKind::Nondet | HirExprKind::FairNondet | HirExprKind::Choose(None) => {
                let tmp = self.fresh_tmp("nondet");
                self.hoisted.push(format!("let {tmp} ← PLean.H.flip"));
                tmp
            }
            HirExprKind::Choose(Some(inner)) => match &inner.ty {
                // Semantic Fidelity Contract #1 + `H1` (`choose(0)` parity):
                // In P (`p-vm`), `choose(0) == 0`, `choose(n > 0) ∈ [0, n-1]`, and `choose(n < 0)`
                // errors. In PLean, `chooseInt m` returns `[0, m]` for `m >= 0` and throws
                // `.badChoose` for `m < 0`. Mapping `n` to `if n = 0 then 0 else n - 1` matches
                // all three regimes (`n == 0`, `n > 0`, `n < 0`) identically!
                PType::Int => {
                    let n = self.emit_val(inner);
                    let n_ref = self.bind_if_complex(inner, n, "choose_n", Some("Int"));
                    let tmp = self.fresh_tmp("choose");
                    if matches!(inner.kind, HirExprKind::Int(_)) {
                        self.hoisted.push(format!(
                            "let {tmp} ← choose (if (({n_ref}) : Int) = (0 : Int) then (0 : Int) else (({n_ref}) : Int) - (1 : Int))"
                        ));
                    } else {
                        self.hoisted.push(format!(
                            "let {tmp} ← choose (if ({n_ref}) = (0 : Int) then (0 : Int) else ({n_ref}) - (1 : Int))"
                        ));
                    }
                    tmp
                }
                PType::Seq(_) => {
                    let seq = self.emit_val(inner);
                    let seq_ref = self.bind_if_complex(inner, seq, "choose_seq", None);
                    let idx = self.fresh_tmp("choose_idx");
                    let tmp = self.fresh_tmp("choose");
                    self.hoisted
                        .push(format!("assert (Int.ofNat ({seq_ref}).length > 0)"));
                    self.hoisted.push(format!(
                        "let {idx} ← choose (Int.ofNat ({seq_ref}).length - 1)"
                    ));
                    self.hoisted
                        .push(format!("let {tmp} ← PLean.cindex ({seq_ref}) {idx}"));
                    tmp
                }
                _ => {
                    let c = self.emit_val(inner);
                    let tmp = self.fresh_tmp("choose");
                    self.hoisted.push(format!("let {tmp} ← choose ({c})"));
                    tmp
                }
            },
            HirExprKind::New { interface, args } => {
                // `H2`: PLean's `Loop.lean` frame analysis only tracks `pnew` statements for
                // `spawnFixed`; `PLean.H.new` inside a loop body would trigger an unprovable frame.
                if self.loop_depth > 0 {
                    push_unsupported(
                        self.diags,
                        e.span,
                        "value-returning `new` expression inside a loop body is not supported by PLean deductive verification",
                    );
                }
                let m_name = resolve_interface_machine_name(self.core, *interface);
                let payload_ty = resolve_interface_payload_type(self.core, *interface);
                let tmp = self.fresh_tmp("new");
                if args.is_empty() {
                    self.hoisted.push(format!(
                        "let {tmp} ← PLean.H.new (PLean.MachineState.fresh {m_name}.start_st G.none)"
                    ));
                } else {
                    let arg_str = self.emit_payload_arg_expected(args, payload_ty.as_ref());
                    self.hoisted.push(format!(
                        "let {tmp} ← PLean.H.new (PLean.MachineState.fresh {m_name}.start_st ({m_name}.start_garg ({arg_str})))"
                    ));
                }
                tmp
            }
            HirExprKind::Default(ty) => self.types.default_expr(self.core, ty),
            HirExprKind::Tuple(es) => {
                let exp_elems = match expected.or(Some(&e.ty)) {
                    Some(PType::Tuple(ts)) => Some(ts.as_slice()),
                    _ => None,
                };
                if es.is_empty() {
                    "()".to_string()
                } else if es.len() == 1 {
                    self.emit_val_expected(&es[0], exp_elems.and_then(|ts| ts.first()))
                } else {
                    let parts: Vec<String> = es
                        .iter()
                        .enumerate()
                        .map(|(i, x)| self.emit_val_expected(x, exp_elems.and_then(|ts| ts.get(i))))
                        .collect();
                    format!("({})", parts.join(", "))
                }
            }
            HirExprKind::NamedTuple(fs) => {
                let exp_fields = match expected.or(Some(&e.ty)) {
                    Some(PType::NamedTuple(flds)) => Some(flds.as_slice()),
                    _ => None,
                };
                let parts: Vec<String> = fs
                    .iter()
                    .map(|(n, v)| {
                        let f_exp = exp_fields
                            .and_then(|flds| flds.iter().find(|(fnm, _)| fnm == n))
                            .map(|(_, fty)| fty);
                        format!(
                            "{} := {}",
                            sanitize_ident(n),
                            self.emit_val_expected(v, f_exp)
                        )
                    })
                    .collect();
                if let Some(ty_name) = self.types.named_tuple_name(self.core, &e.ty) {
                    format!("({{ {} }} : {ty_name})", parts.join(", "))
                } else {
                    format!("{{ {} }}", parts.join(", "))
                }
            }
            HirExprKind::FieldAccess { base, field, .. }
            | HirExprKind::EventPayloadAccess { base, field } => {
                format!("{}.{}", self.emit_val(base), sanitize_ident(field))
            }
            HirExprKind::MachineFieldAccess { base, var, .. } => {
                let fname = self
                    .core
                    .vars
                    .get(var.0 as usize)
                    .map(|v| sanitize_ident(&v.name))
                    .unwrap_or_else(|| format!("f_{}", var.0));
                format!("{}.{fname}", self.emit_val(base))
            }
            HirExprKind::TupleAccess { base, index } => {
                let b = self.emit_val(base);
                let len = match &base.ty {
                    PType::Tuple(ts) => ts.len(),
                    _ => 2,
                };
                format_tuple_projection(&b, *index, len)
            }
            // PLean's `#gen_module` (`rewriteIndexReads`) rewrites `c[i]` to `(← PLean.cindex c i)`.
            HirExprKind::Index { base, index } => {
                if matches!(base.ty, PType::Set(_)) {
                    push_unsupported(
                        self.diags,
                        e.span,
                        "indexing a `set` by integer position (`s[i]`) is not supported by PLean deductive verification",
                    );
                }
                let exp_key = match &base.ty {
                    PType::Map(k, _) => {
                        if contains_extensional_container(k) {
                            push_unsupported(
                                self.diags,
                                e.span,
                                "map key lookup with a key type containing `set`/`map` is unsound in PLean (structural update-history equality)",
                            );
                        }
                        Some(k.as_ref())
                    }
                    _ => None,
                };
                let b = self.emit_val(base);
                let i = self.emit_val_expected(index, exp_key);
                if matches!(
                    base.kind,
                    HirExprKind::Var(_)
                        | HirExprKind::FieldAccess { .. }
                        | HirExprKind::EventPayloadAccess { .. }
                        | HirExprKind::MachineFieldAccess { .. }
                ) {
                    format!("{b}[{i}]")
                } else {
                    format!("({b})[{i}]")
                }
            }
            HirExprKind::Keys(inner) => format!("({}).keySet.support", self.emit_val(inner)),
            HirExprKind::Values(inner) => format!("({}).values", self.emit_val(inner)),
            HirExprKind::Sizeof(inner) => match &inner.ty {
                PType::Seq(_) => format!("(Int.ofNat ({}).length)", self.emit_val(inner)),
                _ => format!("(Int.ofNat ({}).card)", self.emit_val(inner)),
            },
            HirExprKind::Call { fun, args } => {
                let f_info = self.core.funs.get(fun.0 as usize);
                let fname = f_info
                    .map(|f| sanitize_ident(&f.name))
                    .unwrap_or_else(|| format!("fun_{}", fun.0));
                if args.is_empty() {
                    fname
                } else {
                    let arg_strs: Vec<String> = args
                        .iter()
                        .enumerate()
                        .map(|(i, a)| {
                            let exp_p = f_info
                                .and_then(|f| f.params.get(i))
                                .and_then(|vid| self.core.vars.get(vid.0 as usize))
                                .map(|v| &v.ty);
                            self.emit_val_expected(a, exp_p)
                        })
                        .collect();
                    format!("({fname} {})", arg_strs.join(" "))
                }
            }
            HirExprKind::PureCall { pure, args } => {
                let p_info = self.core.pures.get(pure.0 as usize);
                if self.pures.state_dep_pures.contains(pure) {
                    let raw_name = p_info.map(|p| p.name.as_str()).unwrap_or("<unknown>");
                    push_unsupported(
                        self.diags,
                        e.span,
                        format!(
                            "call to state-dependent pure function '{raw_name}' inside a handler is not supported by PLean deductive verification"
                        ),
                    );
                }
                let pname = p_info
                    .map(|p| sanitize_ident(&p.name))
                    .unwrap_or_else(|| format!("pure_{}", pure.0));
                if args.is_empty() {
                    pname
                } else {
                    let arg_strs: Vec<String> = args
                        .iter()
                        .enumerate()
                        .map(|(i, a)| {
                            let exp_p = p_info
                                .and_then(|p| p.params.get(i))
                                .and_then(|vid| self.core.vars.get(vid.0 as usize))
                                .map(|v| &v.ty);
                            self.emit_val_expected(a, exp_p)
                        })
                        .collect();
                    format!("({pname} {})", arg_strs.join(" "))
                }
            }
            HirExprKind::Unary {
                op: UnaryOp::Neg,
                expr,
            } => format!("(- {})", self.emit_val(expr)),
            HirExprKind::Unary {
                op: UnaryOp::Not, ..
            } => self.emit_bool(e),
            HirExprKind::Binary { op, lhs, rhs } => match op {
                BinOp::Add => {
                    if matches!(lhs.ty, PType::String)
                        || matches!(rhs.ty, PType::String)
                        || matches!(e.ty, PType::String)
                    {
                        format!("({} ++ {})", self.emit_val(lhs), self.emit_val(rhs))
                    } else {
                        format!("({} + {})", self.emit_val(lhs), self.emit_val(rhs))
                    }
                }
                BinOp::Sub => format!("({} - {})", self.emit_val(lhs), self.emit_val(rhs)),
                BinOp::Mul => format!("({} * {})", self.emit_val(lhs), self.emit_val(rhs)),
                BinOp::Div => {
                    if matches!(lhs.ty, PType::Int) || matches!(e.ty, PType::Int) {
                        let l = self.emit_val(lhs);
                        let r = self.emit_val(rhs);
                        let r_ref = self.bind_if_complex(rhs, r, "div_rhs", Some("Int"));
                        self.hoisted.push(format!("assert (({r_ref}) ≠ (0 : Int))"));
                        format!("(Int.tdiv ({l}) ({r_ref}))")
                    } else {
                        format!("({} / {})", self.emit_val(lhs), self.emit_val(rhs))
                    }
                }
                BinOp::Mod => {
                    if matches!(lhs.ty, PType::Float)
                        || matches!(rhs.ty, PType::Float)
                        || matches!(e.ty, PType::Float)
                    {
                        push_unsupported(
                            self.diags,
                            e.span,
                            "floating-point modulo (`%`) is not supported by PLean deductive verification",
                        );
                        format!("({} % {})", self.emit_val(lhs), self.emit_val(rhs))
                    } else if matches!(lhs.ty, PType::Int) || matches!(e.ty, PType::Int) {
                        let l = self.emit_val(lhs);
                        let r = self.emit_val(rhs);
                        let r_ref = self.bind_if_complex(rhs, r, "mod_rhs", Some("Int"));
                        self.hoisted.push(format!("assert (({r_ref}) ≠ (0 : Int))"));
                        format!("(Int.tmod ({l}) ({r_ref}))")
                    } else {
                        format!("({} % {})", self.emit_val(lhs), self.emit_val(rhs))
                    }
                }
                _ => self.emit_bool(e),
            },
            HirExprKind::Cast { expr, kind, target } => {
                self.emit_handler_cast(expr, *kind, target, e.span)
            }
            HirExprKind::StateOf(inner) => format!("(stateOf {} s)", self.emit_val(inner)),
            HirExprKind::Quant { .. }
            | HirExprKind::Is { .. }
            | HirExprKind::Targets { .. }
            | HirExprKind::Inflight(_)
            | HirExprKind::Sent(_)
            | HirExprKind::Received(_)
            | HirExprKind::NewSends { .. } => self.emit_bool(e),
            HirExprKind::Error => "default".to_string(),
        }
    }

    fn emit_handler_cast(
        &mut self,
        expr: &HirExpr,
        kind: CastKind,
        target: &PType,
        span: Span,
    ) -> String {
        if matches!(expr.ty, PType::Any | PType::Data) || matches!(target, PType::Any | PType::Data)
        {
            push_unsupported(
                self.diags,
                span,
                "casts involving `any` or `data` are not supported by PLean deductive verification",
            );
            return self.emit_val(expr);
        }
        if matches!(target, PType::Option(_)) && !matches!(expr.ty, PType::Option(_)) {
            if matches!(expr.kind, HirExprKind::Null) {
                return "none".to_string();
            }
            return format!("(some {})", self.emit_val(expr));
        }
        if let PType::Option(inner) = &expr.ty
            && inner.as_ref() == target
        {
            let v = self.emit_val(expr);
            let opt_ref = self.bind_if_complex(expr, v, "opt", None);
            self.hoisted
                .push(format!("assert (({opt_ref}).isSome = true)"));
            return format!("(({opt_ref}).get!)");
        }
        if matches!(expr.ty, PType::Int) && matches!(target, PType::Float) {
            return format!("(Float.ofInt ({}))", self.emit_val(expr));
        }
        if matches!(expr.ty, PType::Float) && matches!(target, PType::Int) {
            return format!("((Float.toInt64 ({})).toInt)", self.emit_val(expr));
        }
        if let PType::Enum(eid) = expr.ty
            && matches!(target, PType::Int)
        {
            let v = self.emit_val(expr);
            return emit_enum_to_int(self.core, eid, &v);
        }
        if matches!(expr.ty, PType::Int)
            && let PType::Enum(eid) = target
        {
            let v = self.emit_val(expr);
            let i_ref = self.bind_if_complex(expr, v, "enum_i", Some("Int"));
            if let Some(en) = self.core.enums.get(eid.0 as usize)
                && !en.elements.is_empty()
            {
                let valid_checks: Vec<String> = en
                    .elements
                    .iter()
                    .map(|(_, val)| format!("(({i_ref}) = ({val} : Int))"))
                    .collect();
                self.hoisted
                    .push(format!("assert ({})", valid_checks.join(" ∨ ")));
            }
            return emit_int_to_enum_pure(self.core, *eid, &i_ref);
        }
        if is_safe_widening_cast(&expr.ty, target) {
            return self.emit_val_expected(expr, Some(target));
        }
        if matches!(kind, CastKind::As) || expr.ty != *target {
            push_unsupported(
                self.diags,
                span,
                format!(
                    "unchecked narrowing cast (`{:?}` {} `{:?}`) is not supported by PLean deductive verification",
                    expr.ty,
                    if matches!(kind, CastKind::As) {
                        "as"
                    } else {
                        "to"
                    },
                    target
                ),
            );
        }
        self.emit_val(expr)
    }

    /// Formats a payload argument list for `send`, `announce`, `goto`, `raise`, `pnew`, `H.new`.
    pub(crate) fn emit_payload_arg_expected(
        &mut self,
        args: &[HirExpr],
        expected: Option<&PType>,
    ) -> String {
        if args.len() == 1 {
            self.emit_val_expected(&args[0], expected)
        } else {
            let exp_elems = match expected {
                Some(PType::Tuple(ts)) => Some(ts.as_slice()),
                _ => None,
            };
            let parts: Vec<String> = args
                .iter()
                .enumerate()
                .map(|(i, a)| self.emit_val_expected(a, exp_elems.and_then(|ts| ts.get(i))))
                .collect();
            format!("({})", parts.join(", "))
        }
    }

    /// Formats a `send` payload using PLean's `(f1 = v1, f2 = v2)` named-tuple sugar when the
    /// payload is a `HirExprKind::NamedTuple`.
    pub(crate) fn emit_send_payload(
        &mut self,
        args: &[HirExpr],
        expected: Option<&PType>,
    ) -> String {
        if args.len() == 1
            && let HirExprKind::NamedTuple(fs) = &args[0].kind
        {
            let exp_fields = match expected.or(Some(&args[0].ty)) {
                Some(PType::NamedTuple(flds)) => Some(flds.as_slice()),
                _ => None,
            };
            let parts: Vec<String> = fs
                .iter()
                .map(|(n, v)| {
                    let f_exp = exp_fields
                        .and_then(|flds| flds.iter().find(|(fnm, _)| fnm == n))
                        .map(|(_, fty)| fty);
                    format!(
                        "{} = {}",
                        sanitize_ident(n),
                        self.emit_val_expected(v, f_exp)
                    )
                })
                .collect();
            return format!("({})", parts.join(", "));
        }
        self.emit_payload_arg_expected(args, expected)
    }
}

fn format_tuple_projection(base: &str, index: usize, len: usize) -> String {
    if len <= 1 {
        return base.to_string();
    }
    if index == 0 {
        return format!("({base}).1");
    }
    let twos = ".2".repeat(index);
    if index + 1 >= len {
        format!("({base}){twos}")
    } else {
        format!("({base}){twos}.1")
    }
}

/// Substitutes formal parameter `VarId`s with actual argument `HirExpr`s (capture-avoiding for
/// shadowed quantifier and `new_sends` binders).
fn subst_hir_expr(expr: &HirExpr, map: &BTreeMap<VarId, HirExpr>) -> HirExpr {
    let kind = match &expr.kind {
        HirExprKind::Var(vid) => {
            if let Some(rep) = map.get(vid) {
                return rep.clone();
            }
            HirExprKind::Var(*vid)
        }
        HirExprKind::Unary { op, expr: inner } => HirExprKind::Unary {
            op: *op,
            expr: Box::new(subst_hir_expr(inner, map)),
        },
        HirExprKind::Binary { op, lhs, rhs } => HirExprKind::Binary {
            op: *op,
            lhs: Box::new(subst_hir_expr(lhs, map)),
            rhs: Box::new(subst_hir_expr(rhs, map)),
        },
        HirExprKind::FieldAccess { base, field, index } => HirExprKind::FieldAccess {
            base: Box::new(subst_hir_expr(base, map)),
            field: field.clone(),
            index: *index,
        },
        HirExprKind::MachineFieldAccess { base, machine, var } => HirExprKind::MachineFieldAccess {
            base: Box::new(subst_hir_expr(base, map)),
            machine: *machine,
            var: *var,
        },
        HirExprKind::EventPayloadAccess { base, field } => HirExprKind::EventPayloadAccess {
            base: Box::new(subst_hir_expr(base, map)),
            field: field.clone(),
        },
        HirExprKind::TupleAccess { base, index } => HirExprKind::TupleAccess {
            base: Box::new(subst_hir_expr(base, map)),
            index: *index,
        },
        HirExprKind::Index { base, index } => HirExprKind::Index {
            base: Box::new(subst_hir_expr(base, map)),
            index: Box::new(subst_hir_expr(index, map)),
        },
        HirExprKind::Keys(inner) => HirExprKind::Keys(Box::new(subst_hir_expr(inner, map))),
        HirExprKind::Values(inner) => HirExprKind::Values(Box::new(subst_hir_expr(inner, map))),
        HirExprKind::Sizeof(inner) => HirExprKind::Sizeof(Box::new(subst_hir_expr(inner, map))),
        HirExprKind::Cast {
            expr: inner,
            kind,
            target,
        } => HirExprKind::Cast {
            expr: Box::new(subst_hir_expr(inner, map)),
            kind: *kind,
            target: target.clone(),
        },
        HirExprKind::Tuple(es) => {
            HirExprKind::Tuple(es.iter().map(|a| subst_hir_expr(a, map)).collect())
        }
        HirExprKind::NamedTuple(fs) => HirExprKind::NamedTuple(
            fs.iter()
                .map(|(n, a)| (n.clone(), subst_hir_expr(a, map)))
                .collect(),
        ),
        HirExprKind::Format { template, args } => HirExprKind::Format {
            template: template.clone(),
            args: args.iter().map(|a| subst_hir_expr(a, map)).collect(),
        },
        HirExprKind::New { interface, args } => HirExprKind::New {
            interface: *interface,
            args: args.iter().map(|a| subst_hir_expr(a, map)).collect(),
        },
        HirExprKind::Call { fun, args } => HirExprKind::Call {
            fun: *fun,
            args: args.iter().map(|a| subst_hir_expr(a, map)).collect(),
        },
        HirExprKind::PureCall { pure, args } => HirExprKind::PureCall {
            pure: *pure,
            args: args.iter().map(|a| subst_hir_expr(a, map)).collect(),
        },
        HirExprKind::Choose(inner) => {
            HirExprKind::Choose(inner.as_ref().map(|a| Box::new(subst_hir_expr(a, map))))
        }
        HirExprKind::Is {
            expr: inner,
            target,
        } => HirExprKind::Is {
            expr: Box::new(subst_hir_expr(inner, map)),
            target: target.clone(),
        },
        HirExprKind::Targets {
            expr: inner,
            target,
        } => HirExprKind::Targets {
            expr: Box::new(subst_hir_expr(inner, map)),
            target: Box::new(subst_hir_expr(target, map)),
        },
        HirExprKind::Inflight(inner) => HirExprKind::Inflight(Box::new(subst_hir_expr(inner, map))),
        HirExprKind::Sent(inner) => HirExprKind::Sent(Box::new(subst_hir_expr(inner, map))),
        HirExprKind::Received(inner) => HirExprKind::Received(Box::new(subst_hir_expr(inner, map))),
        HirExprKind::StateOf(inner) => HirExprKind::StateOf(Box::new(subst_hir_expr(inner, map))),
        HirExprKind::NewSends { binder, body } => {
            let mut inner_map = map.clone();
            inner_map.remove(binder);
            HirExprKind::NewSends {
                binder: *binder,
                body: Box::new(subst_hir_expr(body, &inner_map)),
            }
        }
        HirExprKind::Quant {
            kind,
            diff,
            binders,
            body,
        } => {
            let mut inner_map = map.clone();
            for b in binders {
                inner_map.remove(b);
            }
            HirExprKind::Quant {
                kind: *kind,
                diff: *diff,
                binders: binders.clone(),
                body: Box::new(subst_hir_expr(body, &inner_map)),
            }
        }
        other => other.clone(),
    };
    HirExpr {
        kind,
        ty: expr.ty.clone(),
        span: expr.span,
    }
}
