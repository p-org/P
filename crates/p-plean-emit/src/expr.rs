//! Expression lowering for both PLean specifications (`Prop` / value) and handler bodies
//! (`Bool` / `Prop` / value with monadic hoisting for `choose(n)`, `pnew`/`H.new`, div/mod checks,
//! short-circuiting `&&`/`||`, and checked casts).

use std::collections::{BTreeMap, BTreeSet};

use p_ir::p_sema::hir::{CollectionOp, HirExpr, HirExprKind, IsTarget};
use p_ir::p_sema::literals::keys_to_compare;
use p_ir::p_sema::ty::PType;
use p_ir::p_sema::{
    BinOp, EnumId, EventId, FunId, InterfaceId, MachineId, PureId, QuantKind, UnaryOp, VarId,
};
use p_ir::{CoreProgram, IrMachine};

use crate::checks::children;
use crate::specs::{Specs, compares_containers};
use crate::types::{TypeRegistry, is_extensional_container, sanitize_ident};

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
    /// Lean names that a binder or local must not hide.
    pub(crate) global_names: BTreeSet<String>,
    pub(crate) module_name: String,
    /// The specs that are part of the proof.
    pub(crate) specs: Specs,
}

impl PureMeta {
    pub(crate) fn analyze(core: &CoreProgram) -> Self {
        let mut state_dep_pures = BTreeSet::new();
        let mut prop_pures = BTreeSet::new();
        let mut spec_refs_used = BTreeSet::new();

        for p in &core.pures {
            if let Some(body) = &p.body {
                let uses_state = expr_uses_world_state(core, body);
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
            global_names: crate::checks::global_names(core).into_keys().collect(),
            module_name: String::new(),
            specs: Specs::default(),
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
        | HirExprKind::Unsent(_)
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
        | HirExprKind::Collection { args: es, .. }
        | HirExprKind::If(es)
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
        | HirExprKind::Unsent(expr)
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
        | HirExprKind::Collection { args: es, .. }
        | HirExprKind::If(es)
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
        | HirExprKind::Unsent(_)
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
        | HirExprKind::Collection { args: es, .. }
        | HirExprKind::If(es)
        | HirExprKind::New { args: es, .. }
        | HirExprKind::Call { args: es, .. }
        | HirExprKind::PureCall { args: es, .. } => es.iter().any(expr_uses_global_world_in_loop),
        HirExprKind::NamedTuple(fs) => fs.iter().any(|(_, x)| expr_uses_global_world_in_loop(x)),
        HirExprKind::Choose(Some(x)) => expr_uses_global_world_in_loop(x),
        _ => false,
    }
}

pub(crate) fn expr_uses_world_state(core: &CoreProgram, e: &HirExpr) -> bool {
    match &e.kind {
        HirExprKind::MachineFieldAccess { .. }
        | HirExprKind::Inflight(_)
        | HirExprKind::Unsent(_)
        | HirExprKind::Sent(_)
        | HirExprKind::Received(_)
        | HirExprKind::StateOf(_)
        | HirExprKind::SpecRef(_) => true,
        HirExprKind::Is { expr, target } => {
            matches!(target, IsTarget::Machine(_) | IsTarget::State(_, _))
                || expr_uses_world_state(core, expr)
        }
        HirExprKind::Unary { expr, .. }
        | HirExprKind::FieldAccess { base: expr, .. }
        | HirExprKind::EventPayloadAccess { base: expr, .. }
        | HirExprKind::TupleAccess { base: expr, .. }
        | HirExprKind::Keys(expr)
        | HirExprKind::Values(expr)
        | HirExprKind::Sizeof(expr)
        | HirExprKind::Cast { expr, .. } => expr_uses_world_state(core, expr),
        HirExprKind::Binary { lhs, rhs, .. }
        | HirExprKind::Index {
            base: lhs,
            index: rhs,
        }
        | HirExprKind::Targets {
            expr: lhs,
            target: rhs,
        } => expr_uses_world_state(core, lhs) || expr_uses_world_state(core, rhs),
        HirExprKind::Tuple(es)
        | HirExprKind::Format { args: es, .. }
        | HirExprKind::Collection { args: es, .. }
        | HirExprKind::If(es)
        | HirExprKind::New { args: es, .. }
        | HirExprKind::Call { args: es, .. }
        | HirExprKind::PureCall { args: es, .. } => {
            es.iter().any(|x| expr_uses_world_state(core, x))
        }
        HirExprKind::NamedTuple(fs) => fs.iter().any(|(_, x)| expr_uses_world_state(core, x)),
        HirExprKind::Choose(Some(x)) => expr_uses_world_state(core, x),
        // `forall (x: machine)` is about the machines that exist.
        HirExprKind::Quant { binders, body, .. } => {
            (binders.iter())
                .filter_map(|v| core.vars.get(v.0 as usize))
                .any(|v| matches!(v.ty, PType::Machine))
                || expr_uses_world_state(core, body)
        }
        HirExprKind::NewSends { body, .. } => expr_uses_world_state(core, body),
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
        | HirExprKind::Unsent(expr)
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
        | HirExprKind::Collection { args: es, .. }
        | HirExprKind::If(es)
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

/// The spec monitors whose state `e` reads, directly or through pure functions.
pub(crate) fn collect_spec_refs_transitive(
    core: &CoreProgram,
    e: &HirExpr,
    out: &mut BTreeSet<MachineId>,
) {
    collect_spec_refs_expr(e, out);
    let mut seen = BTreeSet::new();
    let mut work = BTreeSet::new();
    collect_pure_callees(e, &mut work);
    while let Some(pid) = work.pop_first() {
        if seen.insert(pid)
            && let Some(body) = core.pures.get(pid.0 as usize).and_then(|p| p.body.as_ref())
        {
            collect_spec_refs_expr(body, out);
            collect_pure_callees(body, &mut work);
        }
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
        | HirExprKind::Unsent(expr)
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
        | HirExprKind::Collection { args: es, .. }
        | HirExprKind::If(es)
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

/// The machine that `new` creates for this interface.
pub(crate) fn resolve_interface_machine(
    core: &CoreProgram,
    iid: InterfaceId,
) -> Option<&IrMachine> {
    let bound = || (core.plans.iter()).find_map(|p| p.interface_def.get(&iid).copied());
    let mid = (core.interfaces.get(iid.0 as usize)?.implicit_machine).or_else(bound)?;
    core.machines.get(mid.0 as usize)
}

/// Its name for `pnew M` / `H.new`.
pub(crate) fn resolve_interface_machine_name(core: &CoreProgram, iid: InterfaceId) -> String {
    match resolve_interface_machine(core, iid) {
        Some(m) => sanitize_ident(&m.name),
        None => (core.interfaces.get(iid.0 as usize))
            .map_or_else(|| "UnknownMachine".to_string(), |i| sanitize_ident(&i.name)),
    }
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

/// Whether a second copy of `e` costs nothing and reads the same value.
fn is_atomic(e: &HirExpr) -> bool {
    match &e.kind {
        HirExprKind::Var(_)
        | HirExprKind::Int(_)
        | HirExprKind::Bool(_)
        | HirExprKind::Null
        | HirExprKind::EnumElem(_, _)
        | HirExprKind::This(_) => true,
        HirExprKind::FieldAccess { base, .. } => is_atomic(base),
        _ => int_literal(e).is_some(),
    }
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

/// What a cast does in Lean.
pub(crate) enum Cast {
    /// Both types have the same values in Lean.
    None,
    IntToFloat,
    FloatToInt,
    EnumToInt(EnumId),
    /// Fails for a number that no element has.
    IntToEnum(EnumId),
}

/// `None` if Lean cannot express the cast or the check that comes with it.
pub(crate) fn cast_of(from: &PType, to: &PType) -> Option<Cast> {
    if matches!(from, PType::Any | PType::Data) || matches!(to, PType::Any | PType::Data) {
        return None;
    }
    match (from, to) {
        _ if from == to => Some(Cast::None),
        (PType::Int, PType::Float) => Some(Cast::IntToFloat),
        (PType::Float, PType::Int) => Some(Cast::FloatToInt),
        (PType::Enum(e), PType::Int) => Some(Cast::EnumToInt(*e)),
        (PType::Int, PType::Enum(e)) => Some(Cast::IntToEnum(*e)),
        (PType::Null, PType::Option(_)) => Some(Cast::None),
        (PType::Null, t) if is_machine_like_type(t) => Some(Cast::None),
        (t, PType::Machine) if is_machine_like_type(t) => Some(Cast::None),
        _ => None,
    }
}

/// `value` after the cast. A number that no element has must have been ruled out before.
fn emit_cast(core: &CoreProgram, cast: &Cast, value: String) -> String {
    match cast {
        Cast::None => value,
        Cast::IntToFloat => format!("(Float.ofInt ({value}))"),
        Cast::FloatToInt => format!("((Float.toInt64 ({value})).toInt)"),
        Cast::EnumToInt(e) => {
            // The solver does not look into a 'match'.
            let mut values = enum_values(core, *e).into_iter().rev();
            let last = values.next().map_or(0, |(_, n)| n);
            values.fold(format!("({last} : Int)"), |rest, (name, n)| {
                format!("(if ({value}) = {name} then ({n} : Int) else {rest})")
            })
        }
        Cast::IntToEnum(e) => {
            let mut values = enum_values(core, *e).into_iter().rev();
            let last = values
                .next()
                .map_or("default".to_string(), |(name, _)| name);
            values.fold(last, |rest, (name, n)| {
                format!("(if ({value}) = ({n} : Int) then {name} else {rest})")
            })
        }
    }
}

/// The option that holds `value`, which is `e`. One that holds `null` is empty.
fn some(e: &HirExpr, value: String) -> String {
    match e.kind {
        HirExprKind::This(_) | HirExprKind::New { .. } => format!("(some {value})"),
        _ if is_machine_like_type(&e.ty) => {
            format!("(if {value} = PLean.MachineRef.null then none else some {value})")
        }
        _ => format!("(some {value})"),
    }
}

/// `lookup` of a key in a map with values of type `ty`, as an option.
fn found(ty: &PType, lookup: String) -> String {
    match is_machine_like_type(ty) {
        true => format!("(if {lookup} = some PLean.MachineRef.null then none else {lookup})"),
        false => lookup,
    }
}

/// The condition for `Cast::IntToEnum`.
pub(crate) fn is_enum_value(core: &CoreProgram, e: EnumId, n: &str) -> String {
    let any: Vec<String> = (enum_values(core, e).iter())
        .map(|(_, v)| format!("({n}) = ({v} : Int)"))
        .collect();
    format!("({})", any.join(" ∨ "))
}

fn enum_values(core: &CoreProgram, e: EnumId) -> Vec<(String, i64)> {
    let Some(en) = core.enums.get(e.0 as usize) else {
        return Vec::new();
    };
    let ename = sanitize_ident(&en.name);
    (en.elements.iter())
        .map(|(n, v)| (format!("{ename}.{}", sanitize_ident(n)), *v))
        .collect()
}

/// The type of the other side, which says whether `null` is a machine or an empty option.
fn null_type<'t>(e: &HirExpr, other: &'t HirExpr) -> Option<&'t PType> {
    matches!(e.kind, HirExprKind::Null).then_some(&other.ty)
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
    /// In code that a spec runs, where sets and maps are compared by content.
    spec_code: bool,
    /// In an `init-condition`: every spec still has its first state.
    initial: bool,
}

impl<'a> SpecExprCtx<'a> {
    pub(crate) fn new(
        core: &'a CoreProgram,
        types: &'a TypeRegistry,
        pures: &'a PureMeta,
        state_binder: Option<&'static str>,
        in_loop_inv: bool,
    ) -> Self {
        let mut active_names = BTreeSet::new();
        if let Some(sb) = state_binder {
            active_names.insert(sb.to_string());
        }
        active_names.extend(pures.global_names.iter().cloned());
        Self {
            core,
            types,
            pures,
            state_binder,
            in_loop_inv,
            wrapper_binders: BTreeMap::new(),
            event_binders: BTreeMap::new(),
            var_renames: BTreeMap::new(),
            active_names,
            inline_stack: Vec::new(),
            spec_code: false,
            initial: false,
        }
    }

    /// The code of a spec, over its state `w` and the payload `p`.
    pub(crate) fn for_spec_code(mut self) -> Self {
        self.active_names.extend(["w".to_string(), "p".to_string()]);
        self.spec_code = true;
        self
    }

    pub(crate) fn for_initial_state(mut self) -> Self {
        self.initial = true;
        self
    }

    fn ghost(&self) -> Option<String> {
        (!self.initial).then(|| format!("{}.ghost", self.state_var()))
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
            HirExprKind::If(es) => HirExprKind::If(
                es.iter()
                    .map(|a| self.expand_inlined_pures_in_expr(a))
                    .collect(),
            ),
            HirExprKind::Collection { op, args } => HirExprKind::Collection {
                op: *op,
                args: args
                    .iter()
                    .map(|a| self.expand_inlined_pures_in_expr(a))
                    .collect(),
            },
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
            HirExprKind::Unsent(inner) => {
                HirExprKind::Unsent(Box::new(self.expand_inlined_pures_in_expr(inner)))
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

    /// For an axiom, which PLean rejects if a bound name is one of `state_names`.
    pub(crate) fn for_axiom(
        core: &'a CoreProgram,
        types: &'a TypeRegistry,
        pures: &'a PureMeta,
    ) -> Self {
        let mut sc = Self::new(core, types, pures, None, false);
        sc.active_names.extend(state_names(core));
        sc
    }

    pub(crate) fn with_var_renames(mut self, renames: BTreeMap<VarId, String>) -> Self {
        for name in renames.values() {
            self.active_names.insert(name.clone());
        }
        self.var_renames = renames;
        self
    }

    pub(crate) fn var_name(&self, vid: VarId) -> String {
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
            | HirExprKind::Unsent(_)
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
            HirExprKind::If(es) => es[1..].iter().any(|e| self.is_inherently_prop(e)),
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
                HirExprKind::If(es) => {
                    let (cond, then) = (self.emit_prop(&es[0]), self.emit_bool_val(&es[1]));
                    return format!(
                        "(if {cond} then {then} else {})",
                        self.emit_bool_val(&es[2])
                    );
                }
                _ => {}
            }
        }
        format!("decide ({})", self.emit_prop_open(e))
    }

    /// Emits `e` as a Lean `Prop` term that can stand inside a larger one.
    ///
    /// A Lean binder reaches as far to the right as it can: without parentheses, `(exists x :: A)
    /// ==> B` becomes `∃ x, (A → B)`, which is a much weaker claim.
    pub(crate) fn emit_prop(&mut self, e: &HirExpr) -> String {
        let prop = self.emit_prop_open(e);
        if ["∀", "∃", "new_sends"].iter().any(|b| prop.starts_with(b)) {
            format!("({prop})")
        } else {
            prop
        }
    }

    /// Emits `e` as a Lean `Prop` term for a place where nothing follows it.
    pub(crate) fn emit_prop_open(&mut self, e: &HirExpr) -> String {
        match &e.kind {
            HirExprKind::Collection {
                op: CollectionOp::IsSubset,
                args,
            } if !self.spec_code => {
                let a = self.emit_val(&args[0]);
                let b = self.emit_ref_expected(&args[1], Some(&args[0].ty));
                is_subset(&a, &b, false)
            }
            HirExprKind::Bool(true) => "True".to_string(),
            HirExprKind::Bool(false) => "False".to_string(),
            HirExprKind::Unary {
                op: UnaryOp::Not,
                expr,
            } => {
                if !self.is_inherently_prop(expr) && matches!(expr.ty, PType::Bool) {
                    format!("({} = false)", self.emit_val(expr))
                } else {
                    format!("¬ ({})", self.emit_prop_open(expr))
                }
            }
            HirExprKind::Binary { op, lhs, rhs } => match op {
                BinOp::And => self.join(lhs, "∧", rhs),
                BinOp::Or => self.join(lhs, "∨", rhs),
                BinOp::Implies => self.join(lhs, "→", rhs),
                BinOp::Iff => self.join(lhs, "↔", rhs),
                BinOp::Eq => self.emit_spec_eq(lhs, rhs, false),
                BinOp::Ne => self.emit_spec_eq(lhs, rhs, true),
                BinOp::Lt => format!("({} < {})", self.emit_val(lhs), self.emit_val(rhs)),
                BinOp::Le => format!("({} ≤ {})", self.emit_val(lhs), self.emit_val(rhs)),
                BinOp::Gt => format!("({} > {})", self.emit_val(lhs), self.emit_val(rhs)),
                BinOp::Ge => format!("({} ≥ {})", self.emit_val(lhs), self.emit_val(rhs)),
                BinOp::In => {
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
            HirExprKind::If(es) => {
                let [cond, then, other] = [&es[0], &es[1], &es[2]].map(|e| self.emit_prop(e));
                format!("(({cond} → {then}) ∧ (¬ ({cond}) → {other}))")
            }
            HirExprKind::Inflight(inner) => {
                format!("(inflight {} {})", self.emit_val(inner), self.state_var())
            }
            HirExprKind::Unsent(inner) if self.pures.specs.has_state() => {
                format!("(unsent {} {})", self.emit_val(inner), self.state_var())
            }
            // Without specs nothing is released later than sent.
            HirExprKind::Unsent(_) => "False".to_string(),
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
                    if let Some(spec) = self.pures.specs.lowered.get(mid) {
                        return spec.is_in_state(self.ghost().as_deref(), *sid);
                    }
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
                let body_str = self.emit_prop_open(body);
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
                let mut exist = Vec::new();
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
                                if !self.in_loop_inv && !says_sent(*kind, body, vid) {
                                    exist.push(self.occurred(&bname, body, vid));
                                }
                                self.types.format_quant_binder_type(self.core, &ty)
                            }
                            _ => {
                                // A quantifier over events ranges over the messages sent so far.
                                if matches!(ty, PType::Event)
                                    && !self.in_loop_inv
                                    && !says_sent(*kind, body, vid)
                                {
                                    exist.push(self.occurred(&bname, body, vid));
                                }
                                // PLean adds this condition for a machine kind, not for a bare
                                // reference, which could be to a machine never created.
                                if matches!(ty, PType::Machine) && !self.in_loop_inv {
                                    exist.push(format!(
                                        "stateOf {bname} {} ≠ none",
                                        self.state_var()
                                    ));
                                }
                                self.types.format_quant_binder_type(self.core, &ty)
                            }
                        }
                    };
                    binder_strs.push(format!("({bname} : {ty_str})"));
                }

                let body_str = self.emit_prop_open(body);

                self.active_names = saved_active;
                self.var_renames = saved_renames;
                self.wrapper_binders = saved_wrappers;
                self.event_binders = saved_events;

                let (q, connective) = match kind {
                    QuantKind::Forall => ("∀", "→"),
                    QuantKind::Exists => ("∃", "∧"),
                };
                let guard: String = (exist.iter())
                    .map(|g| format!("{g} {connective} "))
                    .collect();
                if guard.is_empty() {
                    format!("{q} {}, {body_str}", binder_strs.join(" "))
                } else {
                    format!("{q} {}, {guard}({body_str})", binder_strs.join(" "))
                }
            }
            HirExprKind::PureCall { pure, args } => {
                if let Some(inlined) = self.try_inline_pure(*pure, args) {
                    self.inline_stack.push(*pure);
                    let res = self.emit_prop_open(&inlined);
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

    /// `(lhs op rhs)`. The closing parenthesis ends a binder on the right.
    fn join(&mut self, lhs: &HirExpr, op: &str, rhs: &HirExpr) -> String {
        format!(
            "({} {op} {})",
            self.emit_prop(lhs),
            self.emit_prop_open(rhs)
        )
    }

    /// What a quantifier over events ranges over: the messages sent so far. If the property asks
    /// whether `e` is `unsent`, also the announcements that wait, which are never `sent`.
    fn occurred(&self, name: &str, body: &HirExpr, e: VarId) -> String {
        let s = self.state_var();
        if self.pures.specs.has_state() && asks_unsent(self.core, body, e, &mut Vec::new()) {
            format!("(sent {name} {s} ∨ unsent {name} {s})")
        } else {
            format!("sent {name} {s}")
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

        let mut acc = self.emit_prop_open(body);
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

    fn emit_spec_eq(&mut self, lhs: &HirExpr, rhs: &HirExpr, negated: bool) -> String {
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

        if self.spec_code {
            // The code only runs if the key is there, and then the two forms mean the same. Which
            // one the solver can use depends on the invariants.
            for (lookup, other) in [(rhs, lhs), (lhs, rhs)] {
                if let HirExprKind::Index { base, index } = &lookup.kind
                    && matches!(base.ty, PType::Map(..))
                    && !compares_containers(lhs, rhs)
                {
                    let (m, k) = (self.emit_val(base), self.emit_ref(index));
                    let (value, looked_up) = (self.emit_val(other), self.emit_val(lookup));
                    return if negated {
                        format!("({looked_up} ≠ {value} ∨ {m}.get {k} ≠ some ({value}))")
                    } else {
                        format!("({looked_up} = {value} ∨ {m}.get {k} = some ({value}))")
                    };
                }
            }
        }
        if self.spec_code && compares_containers(lhs, rhs) {
            let eq = format!("{} == {}", self.emit_val(lhs), self.emit_val(rhs));
            return format!("(({eq}) = {})", !negated);
        }

        // Wrapper `<M>` vs `PLean.MachineRef` normalization:
        // If both sides are bare wrapper binders of the SAME machine, keep `n1 = n2`;
        // if only one side is a wrapper binder (or different machines), project `.ref`.
        let op = if negated { "≠" } else { "=" };
        let (l_exp, r_exp) = (null_type(lhs, rhs), null_type(rhs, lhs));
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

    fn emit_collection(&mut self, op: CollectionOp, args: &[HirExpr], ty: &PType) -> String {
        if let Some((field, field_ty)) = changed_field(op, ty) {
            let record = self.emit_ref_expected(&args[0], Some(ty));
            let value = self.emit_ref_expected(&args[1], Some(field_ty));
            return format!("{{ {record} with {field} := {value} }}");
        }
        if op == CollectionOp::Literal {
            let parts = (args.iter().zip(part_types(ty).iter().cycle()))
                .map(|(e, ty)| self.emit_ref_expected(e, Some(ty)))
                .collect();
            return literal(self.core, self.types, ty, parts);
        }
        if let (CollectionOp::Some, PType::Option(t)) = (op, ty) {
            let value = self.emit_ref_expected(&args[0], Some(t));
            return some(&args[0], value);
        }
        let all = self.emit_val(&args[0]);
        let key_ty = match &args[0].ty {
            PType::Map(t, _) | PType::Set(t) | PType::Seq(t) => Some(t.as_ref()),
            _ => None,
        };
        match (op, &args[0].ty) {
            (CollectionOp::Find, PType::Map(_, v)) => {
                let key = self.emit_ref_expected(&args[1], key_ty);
                found(v, format!("(({all}).get {key})"))
            }
            (CollectionOp::ValueOr, _) => {
                let other = self.emit_ref_expected(&args[1], Some(ty));
                format!("(({all}).getD {other})")
            }
            (CollectionOp::Value, _) => {
                let default = self.types.default_expr(self.core, ty);
                format!("(({all}).getD {default})")
            }
            (CollectionOp::Get, PType::Map(_, v)) => {
                let key = self.emit_ref_expected(&args[1], key_ty);
                let other = self.emit_ref_expected(&args[2], Some(v));
                format!("(if {key} ∈ ({all}) then (({all}).get {key}).getD {other} else {other})")
            }
            (CollectionOp::KeySet, _) => format!("({all}).keySet"),
            _ => {
                let mut names = vec![all];
                for (e, ty) in args.iter().zip(built_in_params(op, args, ty)).skip(1) {
                    names.push(self.emit_ref_expected(e, Some(ty)));
                }
                built_in(op, &names, &args[0].ty)
            }
        }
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
            HirExprKind::Format { template, .. } => format!("{template:?}"),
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
                if let HirExprKind::SpecRef(mid) = base.kind
                    && let Some(spec) = self.pures.specs.lowered.get(&mid)
                {
                    return format!("({})", spec.field(self.ghost().as_deref(), &field_name));
                }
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
                let exp_key = match &base.ty {
                    PType::Map(k, _) => Some(k.as_ref()),
                    _ => None,
                };
                let b = self.emit_val(base);
                let idx = self.emit_ref_expected(index, exp_key);
                let dflt = self.types.default_expr(self.core, &e.ty);
                match &base.ty {
                    PType::Map(_, _) => format!("(({b}.get {idx}).getD {dflt})"),
                    PType::Seq(_)
                        if self.spec_code || int_literal(index).is_some_and(|n| n >= 0) =>
                    {
                        format!("(({b}).getD ({idx} : Int).toNat {dflt})")
                    }
                    // `toNat` turns a negative index into the first one.
                    PType::Seq(_) => format!(
                        "(if (0 : Int) ≤ ({idx}) then ({b}).getD ({idx}).toNat {dflt} else {dflt})"
                    ),
                    _ => format!("({b}[{idx}])"),
                }
            }
            HirExprKind::Keys(inner) => format!("({}).keySet.support", self.emit_val(inner)),
            HirExprKind::Values(inner) => format!("({}).values", self.emit_val(inner)),
            HirExprKind::If(es) => {
                let cond = self.emit_prop(&es[0]);
                let ty = self.types.format_ptype(self.core, &e.ty, false);
                let [then, other] =
                    [&es[1], &es[2]].map(|x| self.emit_ref_expected(x, Some(&e.ty)));
                format!("(if {cond} then {then} else {other} : {ty})")
            }
            HirExprKind::Collection { op, args } => self.emit_collection(*op, args, &e.ty),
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
                BinOp::Div | BinOp::Mod => {
                    truncating(*op, lhs, &self.emit_val(lhs), &self.emit_val(rhs))
                }
                // PLean compares sets and maps by content only with `==`.
                BinOp::Eq | BinOp::Ne if compares_containers(lhs, rhs) => {
                    let sym = if *op == BinOp::Eq { "==" } else { "!=" };
                    format!("({} {sym} {})", self.emit_val(lhs), self.emit_val(rhs))
                }
                _ => format!("(decide ({}))", self.emit_prop(e)),
            },
            HirExprKind::Cast { expr, target, .. } => {
                let value = self.emit_ref_expected(expr, Some(target));
                match cast_of(&expr.ty, target) {
                    Some(cast) => emit_cast(self.core, &cast, value),
                    None => value,
                }
            }
            _ => format!("(decide ({}))", self.emit_prop(e)),
        }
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
        HirExprKind::If(es) => es.iter().any(expr_contains_extensional_eq),
        _ => false,
    }
}

/// The types that an operation of the library asks for, one for each argument.
fn built_in_params<'t>(op: CollectionOp, args: &'t [HirExpr], ty: &'t PType) -> [&'t PType; 3] {
    let first = &args[0].ty;
    match (op, first) {
        (CollectionOp::Slice, _) => [first, &PType::Int, &PType::Int],
        (CollectionOp::IndexOf, PType::Seq(t)) => [first, t, t],
        (CollectionOp::Concat | CollectionOp::Min | CollectionOp::Max, _) => [ty; 3],
        _ => [first; 3],
    }
}

/// An operation of the library, whose arguments are the terms `args`. `first` is the type of the
/// first one.
fn built_in(op: CollectionOp, args: &[String], first: &PType) -> String {
    let all = match first {
        PType::Set(_) => format!("({}).support", args[0]),
        _ => format!("({})", args[0]),
    };
    let smaller = |a: &str, b: &str| format!("(if ({b}) < ({a}) then ({b}) else ({a}))");
    match (op, args) {
        (CollectionOp::Concat, [s, t]) => format!("(({s}) ++ ({t}))"),
        (CollectionOp::Slice, [s, from, to]) => {
            format!("((({s}).drop (({from}) : Int).toNat).take ((({to}) - ({from})) : Int).toNat)")
        }
        (CollectionOp::IndexOf, [s, x]) => format!("((({s}).idxOf? ({x})).map Int.ofNat)"),
        (CollectionOp::Sum, [_]) => format!("({all}.sum)"),
        (CollectionOp::Least, [_]) => format!("(({all}.min?).getD 0)"),
        (CollectionOp::Greatest, [_]) => format!("(({all}.max?).getD 0)"),
        (CollectionOp::Union, [a, b]) => format!("(PSet.union ({a}) ({b}))"),
        (CollectionOp::Intersect, [a, b]) => format!("(PSet.inter ({a}) ({b}))"),
        (CollectionOp::Difference, [a, b]) => format!("(PSet.sdiff ({a}) ({b}))"),
        (CollectionOp::IsSubset, [a, b]) => format!("(decide {})", is_subset(a, b, true)),
        (CollectionOp::Min, [a, b]) => smaller(a, b),
        (CollectionOp::Max, [a, b]) => format!("(if ({a}) < ({b}) then ({b}) else ({a}))"),
        (CollectionOp::Abs, [x]) => format!("(if ({x}) < 0 then (- ({x})) else ({x}))"),
        // `checks.rs` rejects the others, as evaluating their parts can change something.
        _ => "default".to_string(),
    }
}

/// When an operation of the library does not fail, if it can.
pub(crate) fn built_in_works(op: CollectionOp, args: &[String], first: &PType) -> Option<String> {
    match (op, args) {
        (CollectionOp::Slice, [s, from, to]) => Some(format!(
            "((0 : Int) ≤ ({from}) ∧ ({from}) ≤ ({to}) ∧ ({to}) ≤ Int.ofNat ({s}).length)"
        )),
        (CollectionOp::Least | CollectionOp::Greatest, [c]) => Some(match first {
            // In the form of 'c.size() > 0', which is how a model looks before it asks.
            PType::Set(_) => format!("(Int.ofNat ({c}).card > 0)"),
            _ => format!("(Int.ofNat ({c}).length > 0)"),
        }),
        _ => None,
    }
}

/// `decidable` is for code, where Lean has to be able to compute the answer.
fn is_subset(a: &str, b: &str, decidable: bool) -> String {
    let x = "elem__of_subset";
    match decidable {
        true => format!("(∀ {x} ∈ ({a}).support, {x} ∈ ({b}))"),
        false => format!("(∀ {x}, {x} ∈ ({a}) → {x} ∈ ({b}))"),
    }
}

/// The name and the type of the field that `with` gives a new value.
fn changed_field(op: CollectionOp, record: &PType) -> Option<(String, &PType)> {
    match (op, record) {
        (CollectionOp::With(place), PType::NamedTuple(fields)) => {
            let (name, ty) = &fields[place];
            Some((sanitize_ident(name), ty))
        }
        _ => None,
    }
}

/// The types of the parts of a collection literal: of its elements, or of its keys and values.
fn part_types(collection: &PType) -> Vec<&PType> {
    match collection {
        PType::Seq(t) | PType::Set(t) => vec![t],
        PType::Map(k, v) => vec![k, v],
        _ => Vec::new(),
    }
}

/// A collection literal. `checks.rs` or an `assert` makes sure that the keys of a map differ.
fn literal(core: &CoreProgram, types: &TypeRegistry, ty: &PType, parts: Vec<String>) -> String {
    let lean = types.format_ptype(core, ty, false);
    match ty {
        PType::Map(..) => {
            let empty = format!("(PMap.empty : {lean})");
            (parts.as_chunks::<2>().0.iter()).fold(empty, |map, [k, v]| {
                format!("(PLean.PMap.put {map} ({k}) ({v}))")
            })
        }
        // Not `PSet.ofList`: automatic proofs do not look inside it.
        PType::Set(_) => {
            let empty = format!("(PSet.empty : {lean})");
            parts
                .iter()
                .fold(empty, |set, x| format!("(PLean.PSet.add {set} ({x}))"))
        }
        _ => format!("([{}] : {lean})", parts.join(", ")),
    }
}

/// Handler expression lowerer. What needs statements of its own (`choose`, `$`, `new`, foreign
/// calls, checks for division and casts) is hoisted before the enclosing statement.
pub(crate) struct HandlerExprCtx<'a> {
    pub(crate) core: &'a CoreProgram,
    types: &'a TypeRegistry,
    pures: &'a PureMeta,
    var_renames: &'a BTreeMap<VarId, String>,
    tmp_counter: &'a mut usize,
    /// Lines to write before the enclosing statement.
    pub(crate) hoisted: Vec<String>,
}

impl<'a> HandlerExprCtx<'a> {
    pub(crate) fn new(
        core: &'a CoreProgram,
        types: &'a TypeRegistry,
        pures: &'a PureMeta,
        var_renames: &'a BTreeMap<VarId, String>,
        tmp_counter: &'a mut usize,
    ) -> Self {
        Self {
            core,
            types,
            pures,
            var_renames,
            tmp_counter,
            hoisted: Vec::new(),
        }
    }

    pub(crate) fn fresh_tmp(&mut self, prefix: &str) -> String {
        let id = *self.tmp_counter;
        *self.tmp_counter += 1;
        format!("__{prefix}_{id}")
    }

    /// Names the value of `e` if it is used more than once, so that it is computed once.
    pub(crate) fn bind_if_complex(
        &mut self,
        e: &HirExpr,
        rendered: String,
        prefix: &str,
        ty_annot: Option<&str>,
    ) -> String {
        if is_atomic(e) {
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

    pub(crate) fn var_name(&self, vid: VarId) -> String {
        if let Some(n) = self.var_renames.get(&vid) {
            return n.clone();
        }
        self.core
            .vars
            .get(vid.0 as usize)
            .map(|v| sanitize_ident(&v.name))
            .unwrap_or_else(|| format!("v_{}", vid.0))
    }

    /// Emits `e` as a `Bool` expression suitable for `if (...)` guards and boolean values.
    ///
    /// Uses `==` / `!=` for sets and maps, and `decide (...)` for `Prop` comparisons.
    pub(crate) fn emit_bool(&mut self, e: &HirExpr) -> String {
        match &e.kind {
            HirExprKind::Bool(b) => if *b { "true" } else { "false" }.to_string(),
            HirExprKind::Unary {
                op: UnaryOp::Not,
                expr,
            } => format!("!({})", self.emit_bool(expr)),
            HirExprKind::Binary { op, lhs, rhs } => match op {
                BinOp::And | BinOp::Or => self.emit_lazy(*op, lhs, rhs, false),
                BinOp::Implies => format!("decide {}", self.emit_lazy(*op, lhs, rhs, true)),
                BinOp::Eq | BinOp::Ne => {
                    let eq = self.emit_eq(*op, lhs, rhs);
                    if compares_containers(lhs, rhs) {
                        eq
                    } else {
                        format!("decide {eq}")
                    }
                }
                BinOp::Lt => format!("decide ({} < {})", self.emit_val(lhs), self.emit_val(rhs)),
                BinOp::Le => format!("decide ({} ≤ {})", self.emit_val(lhs), self.emit_val(rhs)),
                BinOp::Gt => format!("decide ({} > {})", self.emit_val(lhs), self.emit_val(rhs)),
                BinOp::Ge => format!("decide ({} ≥ {})", self.emit_val(lhs), self.emit_val(rhs)),
                BinOp::In => format!("decide {}", self.emit_in(lhs, rhs)),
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
            | HirExprKind::Unsent(_)
            | HirExprKind::Sent(_)
            | HirExprKind::Received(_) => {
                let mut sc = SpecExprCtx::new(self.core, self.types, self.pures, Some("s"), true)
                    .with_var_renames(self.var_renames.clone());
                format!("decide ({})", sc.emit_prop(e))
            }
            _ => self.emit_val(e),
        }
    }

    /// Emits `lhs && rhs`, `lhs || rhs` or `lhs ==> rhs`, as a `Prop` or a `Bool`. If `rhs` needs
    /// statements of its own, they run only when P would evaluate `rhs`.
    fn emit_lazy(&mut self, op: BinOp, lhs: &HirExpr, rhs: &HirExpr, prop: bool) -> String {
        let l = self.emit_truth(lhs, prop);
        let before = std::mem::take(&mut self.hoisted);
        let r = self.emit_truth(rhs, prop);
        let needed = std::mem::replace(&mut self.hoisted, before);
        if needed.is_empty() {
            return match (op, prop) {
                (BinOp::And, true) => format!("({l} ∧ {r})"),
                (BinOp::And, false) => format!("({l} && {r})"),
                (BinOp::Or, true) => format!("({l} ∨ {r})"),
                (BinOp::Or, false) => format!("({l} || {r})"),
                _ => format!("({l} → {r})"),
            };
        }
        let tmp = self.fresh_tmp("lazy");
        let (runs, skipped) = match op {
            BinOp::And => (l, "false"),
            BinOp::Or if prop => (format!("¬ ({l})"), "true"),
            BinOp::Or => (format!("!({l})"), "true"),
            _ => (l, "true"),
        };
        self.hoisted
            .push(format!("let {tmp} : Bool ← if ({runs}) then do"));
        for line in needed {
            self.hoisted.push(format!("    {line}"));
        }
        let r = if prop { format!("decide ({r})") } else { r };
        self.hoisted.push(format!("    pure ({r})"));
        self.hoisted.push(format!("  else pure {skipped}"));
        if prop { format!("({tmp} = true)") } else { tmp }
    }

    fn emit_truth(&mut self, e: &HirExpr, prop: bool) -> String {
        if prop {
            self.emit_prop(e)
        } else {
            self.emit_bool(e)
        }
    }

    /// `lhs == rhs` or `lhs != rhs`: a `Bool` for sets and maps, which PLean compares by content
    /// only with `==`, and a `Prop` for everything else.
    fn emit_eq(&mut self, op: BinOp, lhs: &HirExpr, rhs: &HirExpr) -> String {
        let l = self.emit_val_expected(lhs, null_type(lhs, rhs));
        let r = self.emit_val_expected(rhs, null_type(rhs, lhs));
        let sym = match (op, compares_containers(lhs, rhs)) {
            (BinOp::Eq, true) => "==",
            (BinOp::Eq, false) => "=",
            (_, true) => "!=",
            (_, false) => "≠",
        };
        format!("({l} {sym} {r})")
    }

    fn emit_in(&mut self, lhs: &HirExpr, rhs: &HirExpr) -> String {
        let l = self.emit_val_expected(lhs, expected_in_elem_type(&rhs.ty));
        let r = match &rhs.kind {
            HirExprKind::Keys(inner) => format!("({}).keySet", self.emit_val(inner)),
            _ => self.emit_val(rhs),
        };
        format!("({l} ∈ {r})")
    }

    /// Emits `e` as a decidable `Prop` expression for `assert (...)` and `while (...)`.
    ///
    /// Never uses `=` on `PSet`/`PMap` (uses `(a == b) = true` instead, respecting `ExtEq.lean`).
    pub(crate) fn emit_prop(&mut self, e: &HirExpr) -> String {
        match &e.kind {
            HirExprKind::Bool(true) => "True".to_string(),
            HirExprKind::Bool(false) => "False".to_string(),
            HirExprKind::Unary {
                op: UnaryOp::Not,
                expr,
            } => format!("¬ ({})", self.emit_prop(expr)),
            HirExprKind::Binary { op, lhs, rhs } => match op {
                BinOp::And | BinOp::Or | BinOp::Implies => self.emit_lazy(*op, lhs, rhs, true),
                BinOp::Iff => format!("({} ↔ {})", self.emit_prop(lhs), self.emit_prop(rhs)),
                BinOp::Eq | BinOp::Ne => {
                    let eq = self.emit_eq(*op, lhs, rhs);
                    if compares_containers(lhs, rhs) {
                        format!("({eq} = true)")
                    } else {
                        eq
                    }
                }
                BinOp::Lt => format!("({} < {})", self.emit_val(lhs), self.emit_val(rhs)),
                BinOp::Le => format!("({} ≤ {})", self.emit_val(lhs), self.emit_val(rhs)),
                BinOp::Gt => format!("({} > {})", self.emit_val(lhs), self.emit_val(rhs)),
                BinOp::Ge => format!("({} ≥ {})", self.emit_val(lhs), self.emit_val(rhs)),
                BinOp::In => self.emit_in(lhs, rhs),
                _ => format!("({} = true)", self.emit_val(e)),
            },
            HirExprKind::PureCall { pure, .. } if self.pures.prop_pures.contains(pure) => {
                self.emit_val(e)
            }
            HirExprKind::Quant { .. }
            | HirExprKind::Is { .. }
            | HirExprKind::Targets { .. }
            | HirExprKind::Inflight(_)
            | HirExprKind::Unsent(_)
            | HirExprKind::Sent(_)
            | HirExprKind::Received(_) => {
                let mut sc = SpecExprCtx::new(self.core, self.types, self.pures, Some("s"), true)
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

    /// `if (c) a else b`. The statements that only one of the values needs run only for that one.
    fn emit_if(&mut self, parts: &[HirExpr], ty: &PType) -> String {
        let cond = self.emit_prop(&parts[0]);
        let before = std::mem::take(&mut self.hoisted);
        let mut value = |e: &HirExpr| {
            let value = match ty {
                PType::Bool => self.emit_bool(e),
                _ => self.emit_val_expected(e, Some(ty)),
            };
            (std::mem::take(&mut self.hoisted), value)
        };
        let (then, other) = (value(&parts[1]), value(&parts[2]));
        self.hoisted = before;
        let ty = self.types.format_ptype(self.core, ty, false);
        if then.0.is_empty() && other.0.is_empty() {
            return format!("(if {cond} then {} else {} : {ty})", then.1, other.1);
        }
        let tmp = self.fresh_tmp("if");
        self.hoisted
            .push(format!("let {tmp} : {ty} ← if {cond} then do"));
        for (end, (needed, value)) in [("  else do", then), ("", other)] {
            self.hoisted
                .extend(needed.into_iter().map(|line| format!("    {line}")));
            self.hoisted.push(format!("    pure ({value})"));
            if !end.is_empty() {
                self.hoisted.push(end.to_string());
            }
        }
        tmp
    }

    fn emit_collection(&mut self, op: CollectionOp, args: &[HirExpr], ty: &PType) -> String {
        if let Some((field, field_ty)) = changed_field(op, ty) {
            let record = self.emit_val_expected(&args[0], Some(ty));
            let value = self.emit_val_expected(&args[1], Some(field_ty));
            return format!("{{ {record} with {field} := {value} }}");
        }
        if op == CollectionOp::Literal {
            let types = part_types(ty);
            let mut parts = Vec::with_capacity(args.len());
            for (e, ty) in args.iter().zip(types.iter().cycle()) {
                parts.push(self.emit_val_expected(e, Some(ty)));
            }
            if matches!(ty, PType::Map(..)) {
                for (i, j) in keys_to_compare(args) {
                    let line = format!("assert (({}) ≠ ({}))", parts[i], parts[j]);
                    self.hoisted.push(line);
                }
            }
            return literal(self.core, self.types, ty, parts);
        }
        if let (CollectionOp::Some, PType::Option(t)) = (op, ty) {
            let value = self.emit_val_expected(&args[0], Some(t));
            return some(&args[0], value);
        }
        let all = self.emit_val(&args[0]);
        let key_ty = match &args[0].ty {
            PType::Map(t, _) | PType::Set(t) | PType::Seq(t) => Some(t.as_ref()),
            _ => None,
        };
        match (op, &args[0].ty) {
            (CollectionOp::Find, PType::Map(_, v)) => {
                let key = self.emit_val_expected(&args[1], key_ty);
                found(v, format!("(({all}).get {key})"))
            }
            (CollectionOp::ValueOr, _) => {
                let other = self.emit_val_expected(&args[1], Some(ty));
                format!("(({all}).getD {other})")
            }
            (CollectionOp::Value, _) => {
                self.hoisted.push(format!("assert (({all}) ≠ none)"));
                let default = self.types.default_expr(self.core, ty);
                format!("(({all}).getD {default})")
            }
            (CollectionOp::Get, PType::Map(_, v)) => {
                let key = self.emit_val_expected(&args[1], key_ty);
                let other = self.emit_val_expected(&args[2], Some(v));
                format!("(if {key} ∈ ({all}) then (({all}).get {key}).getD {other} else {other})")
            }
            (CollectionOp::KeySet, _) => format!("({all}).keySet"),
            _ => {
                // Some of the values are written down twice.
                let mut names = vec![self.bind_if_complex(&args[0], all, "arg", None)];
                for (e, ty) in args.iter().zip(built_in_params(op, args, ty)).skip(1) {
                    let value = self.emit_val_expected(e, Some(ty));
                    names.push(self.bind_if_complex(e, value, "arg", None));
                }
                if let Some(condition) = built_in_works(op, &names, &args[0].ty) {
                    self.hoisted.push(format!("assert {condition}"));
                }
                built_in(op, &names, &args[0].ty)
            }
        }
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
            HirExprKind::Format { template, .. } => format!("{template:?}"),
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
                // `choose(n)` is one of 0 .. n in both languages, and both fail for a negative number.
                PType::Int => {
                    let n = self.emit_val(inner);
                    let n_ref = self.bind_if_complex(inner, n, "choose_n", Some("Int"));
                    let tmp = self.fresh_tmp("choose");
                    self.hoisted
                        .push(format!("let {tmp} ← choose (({n_ref}) : Int)"));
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
                // `checks` refuses this inside a loop, where PLean only expects `pnew`.
                let m_name = resolve_interface_machine_name(self.core, *interface);
                let tmp = self.fresh_tmp("new");
                if let Some(machine) = self.emit_machine_with_fields(*interface, args, false) {
                    self.hoisted
                        .push(format!("let {tmp} ← PLean.H.new ({machine})"));
                } else if args.is_empty() {
                    // `pnew` does not return the reference.
                    let module = &self.pures.module_name;
                    self.hoisted.push(format!(
                        "let {tmp} ← PLean.H.new (PLean.MachineState.fresh {m_name}.start_st {module}.G.none)"
                    ));
                } else {
                    let payload_ty = resolve_interface_payload_type(self.core, *interface);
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
                let exp_key = match &base.ty {
                    PType::Map(k, _) => Some(k.as_ref()),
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
            HirExprKind::If(parts) => self.emit_if(parts, &e.ty),
            HirExprKind::Collection { op, args } => self.emit_collection(*op, args, &e.ty),
            HirExprKind::Sizeof(inner) => match &inner.ty {
                PType::Seq(_) => format!("(Int.ofNat ({}).length)", self.emit_val(inner)),
                _ => format!("(Int.ofNat ({}).card)", self.emit_val(inner)),
            },
            HirExprKind::Call { fun, args } => self.emit_foreign_call(*fun, args),
            HirExprKind::PureCall { pure, args } => {
                let p_info = self.core.pures.get(pure.0 as usize);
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
                BinOp::Div | BinOp::Mod if is_integer(lhs) => {
                    let l = self.emit_val(lhs);
                    let l = self.bind_if_complex(lhs, l, "lhs", Some("Int"));
                    let r = self.emit_val(rhs);
                    let r = self.bind_if_complex(rhs, r, "rhs", Some("Int"));
                    if !matches!(int_literal(rhs), Some(n) if n != 0) {
                        self.hoisted.push(format!("assert (({r} : Int) ≠ 0)"));
                    }
                    truncating(*op, lhs, &l, &r)
                }
                BinOp::Div | BinOp::Mod => {
                    truncating(*op, lhs, &self.emit_val(lhs), &self.emit_val(rhs))
                }
                _ => self.emit_bool(e),
            },
            HirExprKind::Cast { expr, target, .. } => {
                let mut value = self.emit_val_expected(expr, Some(target));
                let Some(cast) = cast_of(&expr.ty, target) else {
                    return value;
                };
                if let Cast::EnumToInt(_) = cast {
                    value = self.bind_if_complex(expr, value, "enum", None);
                }
                if let Cast::IntToEnum(e) = cast {
                    value = self.bind_if_complex(expr, value, "enum", Some("Int"));
                    let valid = is_enum_value(self.core, e, &value);
                    self.hoisted.push(format!("assert {valid}"));
                }
                emit_cast(self.core, &cast, value)
            }
            HirExprKind::StateOf(inner) => format!("(stateOf {} s)", self.emit_val(inner)),
            HirExprKind::Quant { .. }
            | HirExprKind::Is { .. }
            | HirExprKind::Targets { .. }
            | HirExprKind::Inflight(_)
            | HirExprKind::Unsent(_)
            | HirExprKind::Sent(_)
            | HirExprKind::Received(_)
            | HirExprKind::NewSends { .. } => self.emit_bool(e),
            HirExprKind::Error => "default".to_string(),
        }
    }

    /// A call of a foreign function can return anything its type allows, each time.
    pub(crate) fn emit_foreign_call(&mut self, fun: FunId, args: &[HirExpr]) -> String {
        let Some(f) = self.core.funs.get(fun.0 as usize) else {
            return format!("fun_{}", fun.0);
        };
        let params: BTreeMap<VarId, HirExpr> =
            f.params.iter().copied().zip(args.iter().cloned()).collect();
        for r in f
            .requires
            .iter()
            .filter(|r| can_check_at_call(self.core, r))
        {
            let cond = self.emit_prop(&subst_hir_expr(r, &params));
            self.hoisted.push(format!("assert ({cond})"));
        }
        let arg_strs: Vec<String> = (args.iter().enumerate())
            .map(|(i, a)| {
                let ty = (f.params.get(i))
                    .and_then(|v| self.core.vars.get(v.0 as usize))
                    .map(|v| &v.ty);
                self.emit_val_expected(a, ty)
            })
            .collect();
        let call = self.fresh_tmp("call");
        self.hoisted.push(format!("let {call} ← PLean.H.anyNumber"));
        let fname = sanitize_ident(&f.name);
        format!(
            "({})",
            [vec![fname], arg_strs, vec![call]].concat().join(" ")
        )
    }

    /// The state of a new machine with parameters or with fields that need a value, or `None` if it
    /// has neither. `pnew` can only pass an argument to the entry code, and starts every field with
    /// the default of its type. The solvers cannot look into that if it is a tuple. But PLean's
    /// loops know `pnew` only, so there it has to do.
    pub(crate) fn emit_machine_with_fields(
        &mut self,
        interface: InterfaceId,
        args: &[HirExpr],
        in_loop: bool,
    ) -> Option<String> {
        let machine = resolve_interface_machine(self.core, interface)?;
        let (params, others) = machine.fields.split_at(machine.param_count);
        let inits: Vec<(&VarId, String)> = (others.iter())
            .filter_map(|id| {
                let var = &self.core.vars[id.0 as usize];
                let mut constant = SpecExprCtx::new(self.core, self.types, self.pures, None, false);
                match (&var.init, &var.ty) {
                    (Some(init), _) => Some((id, constant.emit_val(init))),
                    (None, ty @ (PType::Tuple(_) | PType::NamedTuple(_))) if !in_loop => {
                        Some((id, self.types.default_expr(self.core, ty)))
                    }
                    _ => None,
                }
            })
            .collect();
        if params.is_empty() && inits.is_empty() {
            return None;
        }
        let name = sanitize_ident(&machine.name);
        let module = &self.pures.module_name;
        let mut entry_arg = format!("{module}.G.none");
        let values: Vec<String> = match args {
            _ if params.is_empty() => {
                if !args.is_empty() {
                    let ty = resolve_interface_payload_type(self.core, interface);
                    let arg = self.emit_payload_arg_expected(args, ty.as_ref());
                    entry_arg = format!("({name}.start_garg ({arg}))");
                }
                Vec::new()
            }
            [
                HirExpr {
                    kind: HirExprKind::NamedTuple(fields),
                    ..
                },
            ] => (fields.iter().zip(params))
                .map(|((_, value), v)| {
                    let ty = self.core.vars[v.0 as usize].ty.clone();
                    self.emit_val_expected(value, Some(&ty))
                })
                .collect(),
            _ => {
                let all = self.emit_payload_arg_expected(args, Some(&machine.payload));
                let tmp = self.fresh_tmp("args");
                self.hoisted.push(format!("let {tmp} := {all}"));
                let name = |v: &VarId| sanitize_ident(&self.core.vars[v.0 as usize].name);
                params
                    .iter()
                    .map(|v| format!("{tmp}.{}", name(v)))
                    .collect()
            }
        };
        let fields: Vec<String> = (params.iter().zip(values).chain(inits))
            .map(|(v, value)| {
                let field = sanitize_ident(&self.core.vars[v.0 as usize].name);
                format!("{name}_{field} := {value}")
            })
            .collect();
        let types = ["S", "E", "F", "G", "W"].map(|t| format!("{module}.{t}"));
        Some(format!(
            "{{ (PLean.MachineState.fresh {name}.start_st {entry_arg} : PLean.MachineState {}) \
             with fields := {{ (default : {module}.F) with {} }} }}",
            types.join(" "),
            fields.join(", ")
        ))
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

/// The names that stand for the state of the system in PLean: `s` and the machines' variables.
pub(crate) fn state_names(core: &CoreProgram) -> impl Iterator<Item = String> {
    (core.machines.iter().flat_map(|m| &m.fields))
        .filter_map(|v| core.vars.get(v.0 as usize))
        .map(|v| sanitize_ident(&v.name))
        .chain(["s".to_string()])
}

/// A handler sees only its own machine, so it cannot check a condition on the whole system.
pub(crate) fn can_check_at_call(core: &CoreProgram, requires: &HirExpr) -> bool {
    !expr_uses_world_state(core, requires)
}

fn is_integer(e: &HirExpr) -> bool {
    !matches!(e.ty, PType::Float)
}

fn int_literal(e: &HirExpr) -> Option<i64> {
    match &e.kind {
        HirExprKind::Int(n) => Some(*n),
        HirExprKind::Unary {
            op: UnaryOp::Neg,
            expr,
        } => int_literal(expr)?.checked_neg(),
        _ => None,
    }
}

/// P's `/` and `%` round towards zero. Lean's leave a remainder that is never negative, which is
/// the same for a dividend that is not negative.
fn truncating(op: BinOp, lhs: &HirExpr, l: &str, r: &str) -> String {
    let sym = if op == BinOp::Div { "/" } else { "%" };
    if !is_integer(lhs) || int_literal(lhs).is_some_and(|n| n >= 0) {
        return format!("({l} {sym} {r})");
    }
    format!("(if {l} ≥ 0 then {l} {sym} {r} else -((-{l}) {sym} {r}))")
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

/// Whether `x` asks if event `e` is `unsent`, itself or through a `pure` function.
fn asks_unsent(core: &CoreProgram, x: &HirExpr, e: VarId, seen: &mut Vec<PureId>) -> bool {
    let is_e = |a: &HirExpr| matches!(a.kind, HirExprKind::Var(v) if v == e);
    let here = match &x.kind {
        HirExprKind::Unsent(m) => is_e(m),
        HirExprKind::PureCall { pure, args } if !seen.contains(pure) => {
            seen.push(*pure);
            core.pures.get(pure.0 as usize).is_some_and(|p| {
                p.body.as_ref().is_some_and(|b| {
                    (args.iter().zip(&p.params))
                        .any(|(a, param)| is_e(a) && asks_unsent(core, b, *param, seen))
                })
            })
        }
        _ => false,
    };
    here || (children(x).into_iter()).any(|c| asks_unsent(core, c, e, seen))
}

/// Whether the body of a quantifier over event `e` already says that `e` was sent: `sent e && ..
/// ==> ..` under `forall`, `sent e && ..` under `exists`.
fn says_sent(kind: QuantKind, body: &HirExpr, e: VarId) -> bool {
    fn conjunct(x: &HirExpr, e: VarId) -> bool {
        match &x.kind {
            HirExprKind::Binary {
                op: BinOp::And,
                lhs,
                rhs,
            } => conjunct(lhs, e) || conjunct(rhs, e),
            HirExprKind::Sent(m)
            | HirExprKind::Inflight(m)
            | HirExprKind::Received(m)
            | HirExprKind::Unsent(m) => matches!(m.kind, HirExprKind::Var(v) if v == e),
            _ => false,
        }
    }
    match (kind, &body.kind) {
        (
            QuantKind::Forall,
            HirExprKind::Binary {
                op: BinOp::Implies,
                lhs,
                ..
            },
        ) => conjunct(lhs, e),
        (QuantKind::Forall, _) => false,
        (QuantKind::Exists, _) => conjunct(body, e),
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
        HirExprKind::If(es) => HirExprKind::If(es.iter().map(|a| subst_hir_expr(a, map)).collect()),
        HirExprKind::Collection { op, args } => HirExprKind::Collection {
            op: *op,
            args: args.iter().map(|a| subst_hir_expr(a, map)).collect(),
        },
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
        HirExprKind::Unsent(inner) => HirExprKind::Unsent(Box::new(subst_hir_expr(inner, map))),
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
