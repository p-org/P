//! Expression lowering for both PLean specifications (`Prop` / value) and handler bodies
//! (`Bool` / `Prop` / value with monadic hoisting for `choose(n)` and `pnew`).

use std::collections::{BTreeMap, BTreeSet};

use p_ir::CoreProgram;
use p_ir::p_sema::hir::{HirExpr, HirExprKind, IsTarget};
use p_ir::p_sema::ty::PType;
use p_ir::p_sema::{
    BinOp, EventId, FunId, InterfaceId, MachineId, PureId, QuantKind, UnaryOp, VarId,
};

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
                }
                collect_spec_refs_expr(body, &mut spec_refs_used);
            }
        }
        // Propagate transitive state dependency across pure-to-pure calls.
        let mut changed = true;
        while changed {
            changed = false;
            for p in &core.pures {
                if state_dep_pures.contains(&p.id) {
                    continue;
                }
                if let Some(body) = &p.body
                    && expr_calls_any_pure(body, &state_dep_pures)
                {
                    state_dep_pures.insert(p.id);
                    if matches!(p.ret, PType::Bool) {
                        prop_pures.insert(p.id);
                    }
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

/// Resolves an `InterfaceId` to its implementing machine name for `pnew M`.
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

    fn try_inline_pure(&self, pure: PureId, args: &[HirExpr]) -> Option<HirExpr> {
        if !self.pures.inlined_pures.contains(&pure) || self.inline_stack.contains(&pure) {
            return None;
        }
        let p = self.core.pures.get(pure.0 as usize)?;
        let body = p.body.as_ref()?;
        let mut subst = BTreeMap::new();
        for (&param_vid, arg) in p.params.iter().zip(args.iter()) {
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
            _ => false,
        }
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
                BinOp::In => format!("({} ∈ {})", self.emit_ref(lhs), self.emit_val(rhs)),
                BinOp::Precedes => format!("({} ≺ {})", self.emit_val(lhs), self.emit_val(rhs)),
                _ => format!("({} = true)", self.emit_val(e)),
            },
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
                    return self.emit_diff_quant(binders, body);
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

    fn emit_diff_quant(&mut self, binders: &[VarId], body: &HirExpr) -> String {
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
            if let Some(ev_name) = ev_guard {
                acc = format!("new_sends {bname} => ({bname} is {ev_name} → {acc})");
            } else {
                acc = format!("new_sends {bname} => {acc}");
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
        match (self.is_wrapper_expr(lhs), self.is_wrapper_expr(rhs)) {
            (Some(m1), Some(m2)) if m1 == m2 => {
                format!("({} {op} {})", self.emit_val(lhs), self.emit_val(rhs))
            }
            (Some(_), _) | (_, Some(_)) => {
                format!("({} {op} {})", self.emit_ref(lhs), self.emit_ref(rhs))
            }
            (None, None) => format!("({} {op} {})", self.emit_val(lhs), self.emit_val(rhs)),
        }
    }

    /// Emits `e`, projecting `.ref` if `e` is a bare machine wrapper binder.
    pub(crate) fn emit_ref(&mut self, e: &HirExpr) -> String {
        if self.is_wrapper_expr(e).is_some() {
            format!("{}.ref", self.emit_val(e))
        } else {
            self.emit_val(e)
        }
    }

    /// Emits `e` as a Lean value term (non-Prop).
    pub(crate) fn emit_val(&mut self, e: &HirExpr) -> String {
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
            HirExprKind::Null => match &e.ty {
                PType::Option(_) => "none".to_string(),
                _ => "PLean.MachineRef.null".to_string(),
            },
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
                if es.is_empty() {
                    "()".to_string()
                } else if es.len() == 1 {
                    self.emit_val(&es[0])
                } else {
                    let parts: Vec<String> = es.iter().map(|x| self.emit_ref(x)).collect();
                    format!("({})", parts.join(", "))
                }
            }
            HirExprKind::NamedTuple(fs) => {
                let parts: Vec<String> = fs
                    .iter()
                    .map(|(n, v)| format!("{} := {}", sanitize_ident(n), self.emit_ref(v)))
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
                if field == "payload" {
                    if let PType::EventInstance(eid) = base.ty {
                        let ev_name = self
                            .core
                            .events
                            .get(eid.0 as usize)
                            .map(|ev| sanitize_ident(&ev.name))
                            .unwrap_or_else(|| format!("e_{}", eid.0));
                        return format!("({ev_name}_payload_of {})", self.emit_val(base));
                    }
                    return format!("{}.ev", self.emit_val(base));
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
                let b = self.emit_val(base);
                let idx = self.emit_ref(index);
                let dflt = self.types.default_expr(self.core, &e.ty);
                match &base.ty {
                    PType::Map(_, _) => format!("(({b}.get {idx}).getD {dflt})"),
                    PType::Seq(_) => format!("({b}.getD ({idx}).toNat {dflt})"),
                    _ => format!("({b}[{idx}])"),
                }
            }
            HirExprKind::Keys(inner) => format!("({}).keySet", self.emit_val(inner)),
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
                    let res = self.emit_val(&inlined);
                    self.inline_stack.pop();
                    return res;
                }
                let pname = self
                    .core
                    .pures
                    .get(pure.0 as usize)
                    .map(|p| sanitize_ident(&p.name))
                    .unwrap_or_else(|| format!("pure_{}", pure.0));
                let mut call_args = Vec::with_capacity(args.len() + 1);
                if self.pures.state_dep_pures.contains(pure) {
                    call_args.push(self.state_var().to_string());
                }
                for a in args {
                    call_args.push(self.emit_ref(a));
                }
                if call_args.is_empty() {
                    pname
                } else {
                    format!("({pname} {})", call_args.join(" "))
                }
            }
            HirExprKind::Call { fun, args } => {
                let fname = self
                    .core
                    .funs
                    .get(fun.0 as usize)
                    .map(|f| sanitize_ident(&f.name))
                    .unwrap_or_else(|| format!("fun_{}", fun.0));
                if args.is_empty() {
                    fname
                } else {
                    let arg_strs: Vec<String> = args.iter().map(|a| self.emit_ref(a)).collect();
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
                BinOp::Add => format!("({} + {})", self.emit_val(lhs), self.emit_val(rhs)),
                BinOp::Sub => format!("({} - {})", self.emit_val(lhs), self.emit_val(rhs)),
                BinOp::Mul => format!("({} * {})", self.emit_val(lhs), self.emit_val(rhs)),
                BinOp::Div | BinOp::Mod => {
                    truncating(*op, lhs, &self.emit_val(lhs), &self.emit_val(rhs))
                }
                _ => format!("(decide ({}))", self.emit_prop(e)),
            },
            HirExprKind::Cast { expr, target, .. } => {
                if matches!(target, PType::Option(_)) && !matches!(expr.ty, PType::Option(_)) {
                    format!("(some {})", self.emit_ref(expr))
                } else {
                    self.emit_ref(expr)
                }
            }
            _ => format!("(decide ({}))", self.emit_prop(e)),
        }
    }
}

/// Handler expression lowerer with monadic hoisting for `choose(n)`, `choose(c)`, `$`, and `pnew`.
pub(crate) struct HandlerExprCtx<'a> {
    core: &'a CoreProgram,
    types: &'a TypeRegistry,
    pures: &'a PureMeta,
    var_renames: &'a BTreeMap<VarId, String>,
    tmp_counter: &'a mut usize,
    /// Monadic `do`-elements hoisted immediately before the enclosing statement.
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

    fn fresh_tmp(&mut self, prefix: &str) -> String {
        let id = *self.tmp_counter;
        *self.tmp_counter += 1;
        format!("__{prefix}_{id}")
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

    /// Emits `e` as a `Bool` expression suitable for `if (...)` guards and boolean values.
    ///
    /// Uses `==` / `!=` for extensional container equality (`PSet` / `PMap`) and `decide (...)`
    /// for `Prop` comparisons (`>`, `<`, `=`, `∈`).
    pub(crate) fn emit_bool(&mut self, e: &HirExpr) -> String {
        match &e.kind {
            HirExprKind::Bool(b) => if *b { "true" } else { "false" }.to_string(),
            HirExprKind::Unary {
                op: UnaryOp::Not,
                expr,
            } => format!("!({})", self.emit_bool(expr)),
            HirExprKind::Binary { op, lhs, rhs } => match op {
                BinOp::And | BinOp::Or => self.emit_lazy(*op, lhs, rhs),
                BinOp::Eq => {
                    let l = self.emit_val(lhs);
                    let r = self.emit_val(rhs);
                    if is_extensional_container(&lhs.ty) || is_extensional_container(&rhs.ty) {
                        format!("({l} == {r})")
                    } else {
                        format!("decide ({l} = {r})")
                    }
                }
                BinOp::Ne => {
                    let l = self.emit_val(lhs);
                    let r = self.emit_val(rhs);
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
                BinOp::In => format!("decide ({} ∈ {})", self.emit_val(lhs), self.emit_val(rhs)),
                BinOp::Implies if hoists(rhs) => self.emit_lazy(*op, lhs, rhs),
                BinOp::Implies => {
                    format!("decide ({} → {})", self.emit_prop(lhs), self.emit_prop(rhs))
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

    /// Emits `lhs && rhs`, `lhs || rhs` or `lhs ==> rhs`. If `rhs` needs statements of its own,
    /// they run only when P would evaluate `rhs`.
    fn emit_lazy(&mut self, op: BinOp, lhs: &HirExpr, rhs: &HirExpr) -> String {
        let l = self.emit_bool(lhs);
        let before = std::mem::take(&mut self.hoisted);
        let r = self.emit_bool(rhs);
        let needed = std::mem::replace(&mut self.hoisted, before);
        if needed.is_empty() {
            return match op {
                BinOp::And => format!("({l} && {r})"),
                BinOp::Or => format!("({l} || {r})"),
                _ => format!("(!({l}) || {r})"),
            };
        }
        let tmp = self.fresh_tmp("lazy");
        let (cond, skipped) = match op {
            BinOp::And => (l, "false"),
            BinOp::Or => (format!("!({l})"), "true"),
            _ => (l, "true"),
        };
        self.hoisted
            .push(format!("let {tmp} : Bool ← if ({cond}) then do"));
        for line in needed {
            self.hoisted.push(format!("    {line}"));
        }
        self.hoisted.push(format!("    pure ({r})"));
        self.hoisted.push(format!("  else pure {skipped}"));
        tmp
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
                BinOp::And | BinOp::Or | BinOp::Implies if hoists(rhs) => {
                    format!("({} = true)", self.emit_lazy(*op, lhs, rhs))
                }
                BinOp::And => format!("({} ∧ {})", self.emit_prop(lhs), self.emit_prop(rhs)),
                BinOp::Or => format!("({} ∨ {})", self.emit_prop(lhs), self.emit_prop(rhs)),
                BinOp::Implies => format!("({} → {})", self.emit_prop(lhs), self.emit_prop(rhs)),
                BinOp::Iff => format!("({} ↔ {})", self.emit_prop(lhs), self.emit_prop(rhs)),
                BinOp::Eq => {
                    let l = self.emit_val(lhs);
                    let r = self.emit_val(rhs);
                    if is_extensional_container(&lhs.ty) || is_extensional_container(&rhs.ty) {
                        format!("(({l} == {r}) = true)")
                    } else {
                        format!("({l} = {r})")
                    }
                }
                BinOp::Ne => {
                    let l = self.emit_val(lhs);
                    let r = self.emit_val(rhs);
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
                BinOp::In => format!("({} ∈ {})", self.emit_val(lhs), self.emit_val(rhs)),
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
    /// (`choose(n)`, `choose(c)`, `$`, `new M(...)`) into `self.hoisted`.
    pub(crate) fn emit_val(&mut self, e: &HirExpr) -> String {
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
            HirExprKind::Null => match &e.ty {
                PType::Option(_) => "none".to_string(),
                _ => "PLean.MachineRef.null".to_string(),
            },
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
                // Semantic Fidelity Contract #1:
                // P `choose(n)` is `[0, n-1]` exclusive (`n <= 0` errors);
                // PLean `choose n` is `[0, n]` inclusive (`n < 0` errors).
                PType::Int => {
                    let n = self.emit_val(inner);
                    let tmp = self.fresh_tmp("choose");
                    if matches!(inner.kind, HirExprKind::Int(_)) {
                        self.hoisted.push(format!("assert ((({n}) : Int) > 0)"));
                        self.hoisted
                            .push(format!("let {tmp} ← choose ((({n}) : Int) - 1)"));
                    } else {
                        self.hoisted.push(format!("assert ({n} > 0)"));
                        self.hoisted.push(format!("let {tmp} ← choose ({n} - 1)"));
                    }
                    tmp
                }
                PType::Seq(_) => {
                    let seq = self.emit_val(inner);
                    let idx = self.fresh_tmp("choose_idx");
                    let tmp = self.fresh_tmp("choose");
                    self.hoisted
                        .push(format!("assert (Int.ofNat ({seq}).length > 0)"));
                    self.hoisted
                        .push(format!("let {idx} ← choose (Int.ofNat ({seq}).length - 1)"));
                    self.hoisted
                        .push(format!("let {tmp} ← PLean.cindex ({seq}) {idx}"));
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
                let m_name = resolve_interface_machine_name(self.core, *interface);
                let tmp = self.fresh_tmp("new");
                if args.is_empty() {
                    // `pnew` does not return the reference.
                    let module = &self.pures.module_name;
                    self.hoisted.push(format!(
                        "let {tmp} ← PLean.H.new (PLean.MachineState.fresh {m_name}.start_st {module}.G.none)"
                    ));
                } else {
                    let arg_str = self.emit_payload_arg(args);
                    self.hoisted
                        .push(format!("let {tmp} ← PLean.H.new (PLean.MachineState.fresh {m_name}.start_st ({m_name}.start_garg {arg_str}))"));
                }
                tmp
            }
            HirExprKind::Default(ty) => self.types.default_expr(self.core, ty),
            HirExprKind::Tuple(es) => {
                if es.is_empty() {
                    "()".to_string()
                } else if es.len() == 1 {
                    self.emit_val(&es[0])
                } else {
                    let parts: Vec<String> = es.iter().map(|x| self.emit_val(x)).collect();
                    format!("({})", parts.join(", "))
                }
            }
            HirExprKind::NamedTuple(fs) => {
                let parts: Vec<String> = fs
                    .iter()
                    .map(|(n, v)| format!("{} := {}", sanitize_ident(n), self.emit_val(v)))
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
                format!("{}[{}]", self.emit_val(base), self.emit_val(index))
            }
            HirExprKind::Keys(inner) => format!("({}).keySet", self.emit_val(inner)),
            HirExprKind::Values(inner) => format!("({}).values", self.emit_val(inner)),
            HirExprKind::Sizeof(inner) => match &inner.ty {
                PType::Seq(_) => format!("(Int.ofNat ({}).length)", self.emit_val(inner)),
                _ => format!("(Int.ofNat ({}).card)", self.emit_val(inner)),
            },
            HirExprKind::Call { fun, args } => self.emit_foreign_call(*fun, args),
            HirExprKind::PureCall { pure, args } => {
                let pname = self
                    .core
                    .pures
                    .get(pure.0 as usize)
                    .map(|p| sanitize_ident(&p.name))
                    .unwrap_or_else(|| format!("pure_{}", pure.0));
                if args.is_empty() {
                    pname
                } else {
                    let arg_strs: Vec<String> = args.iter().map(|a| self.emit_val(a)).collect();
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
                BinOp::Add => format!("({} + {})", self.emit_val(lhs), self.emit_val(rhs)),
                BinOp::Sub => format!("({} - {})", self.emit_val(lhs), self.emit_val(rhs)),
                BinOp::Mul => format!("({} * {})", self.emit_val(lhs), self.emit_val(rhs)),
                BinOp::Div | BinOp::Mod => {
                    let l = self.emit_val(lhs);
                    let r = self.emit_val(rhs);
                    if is_integer(lhs) && !matches!(int_literal(rhs), Some(n) if n != 0) {
                        self.hoisted.push(format!("assert (({r} : Int) ≠ 0)"));
                    }
                    truncating(*op, lhs, &l, &r)
                }
                _ => self.emit_bool(e),
            },
            HirExprKind::Cast { expr, target, .. } => {
                if matches!(target, PType::Option(_)) && !matches!(expr.ty, PType::Option(_)) {
                    format!("(some {})", self.emit_val(expr))
                } else {
                    self.emit_val(expr)
                }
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
        let arg_strs: Vec<String> = args.iter().map(|a| self.emit_val(a)).collect();
        let call = self.fresh_tmp("call");
        self.hoisted.push(format!("let {call} ← PLean.H.anyNumber"));
        let fname = sanitize_ident(&f.name);
        format!(
            "({})",
            [vec![fname], arg_strs, vec![call]].concat().join(" ")
        )
    }

    /// Formats a payload argument list for `send`, `announce`, `goto`, `raise`, `pnew`.
    pub(crate) fn emit_payload_arg(&mut self, args: &[HirExpr]) -> String {
        if args.len() == 1 {
            self.emit_val(&args[0])
        } else {
            let parts: Vec<String> = args.iter().map(|a| self.emit_val(a)).collect();
            format!("({})", parts.join(", "))
        }
    }

    /// Formats a `send` payload using PLean's `(f1 = v1, f2 = v2)` named-tuple sugar when the
    /// payload is a `HirExprKind::NamedTuple`.
    pub(crate) fn emit_send_payload(&mut self, args: &[HirExpr]) -> String {
        if args.len() == 1
            && let HirExprKind::NamedTuple(fs) = &args[0].kind
        {
            let parts: Vec<String> = fs
                .iter()
                .map(|(n, v)| format!("{} = {}", sanitize_ident(n), self.emit_val(v)))
                .collect();
            return format!("({})", parts.join(", "));
        }
        self.emit_payload_arg(args)
    }
}

/// A handler sees only its own machine, so it cannot check a condition on the whole system.
pub(crate) fn can_check_at_call(core: &CoreProgram, requires: &HirExpr) -> bool {
    !expr_uses_world_state(core, requires)
}

/// Whether a handler needs statements before `e` to evaluate it.
fn hoists(e: &HirExpr) -> bool {
    match &e.kind {
        HirExprKind::Nondet
        | HirExprKind::FairNondet
        | HirExprKind::Choose(_)
        | HirExprKind::Call { .. }
        | HirExprKind::New { .. } => true,
        HirExprKind::Binary {
            op: BinOp::Div | BinOp::Mod,
            lhs,
            rhs,
        } if is_integer(lhs) && !matches!(int_literal(rhs), Some(n) if n != 0) => true,
        _ => crate::checks::children(e).into_iter().any(hoists),
    }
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
