//! Parts of a P model whose Lean translation would mean something else.
//!
//! Lean accepts all of these, so without a check here `p verify` could prove a property that the
//! model does not have. Each is a V0101 error.

use std::collections::{BTreeMap, BTreeSet};

use p_diag::{Diagnostic, codes};
use p_ir::p_sema::hir::{
    FunRole, HirExpr, HirExprKind, HirLValue, HirLValueKind, HirLoopInvariant, HirStmt,
};
use p_ir::p_sema::ty::PType;
use p_ir::p_sema::{BinOp, QuantKind};
use p_ir::{CoreProgram, IrFun};
use p_span::Span;

use crate::types::sanitize_ident;

/// The Lean names a P name must not hide: everything the module declares at its top level.
pub(crate) fn global_names(core: &CoreProgram) -> BTreeMap<String, (&'static str, Span)> {
    let mut out = BTreeMap::new();
    let mut add = |name: &str, kind, span| {
        out.insert(sanitize_ident(name), (kind, span));
    };
    for x in &core.enums {
        add(&x.name, "enum", x.span);
    }
    for x in core.events.iter().filter(|e| !e.is_builtin) {
        add(&x.name, "event", x.span);
    }
    for x in &core.machines {
        add(&x.name, "machine", x.span);
    }
    for x in &core.pures {
        add(&x.name, "pure function", x.span);
    }
    for f in (core.global_funs.iter()).filter_map(|id| core.funs.get(id.0 as usize)) {
        if f.is_foreign {
            add(&f.name, "foreign function", f.span);
        }
    }
    out
}

pub(crate) fn check_model(core: &CoreProgram, diags: &mut Vec<Diagnostic>) {
    let mut c = Checker {
        diags,
        in_spec: false,
    };
    c.check_names(core);

    for v in &core.vars {
        if let Some(inner) = unordered_key(&v.ty) {
            c.report(
                v.span,
                format!(
                    "'{}' holds a set or map inside a set or as a map key ({inner}), which Lean \
                     would compare by the order in which it was filled",
                    v.name
                ),
            );
        }
    }
    for e in core.events.iter().filter(|e| !e.is_builtin) {
        if unordered_key(&e.payload).is_some() {
            c.report(
                e.span,
                format!(
                    "the payload of '{}' holds a set or map inside a set or as a map key",
                    e.name
                ),
            );
        }
    }

    for f in &core.funs {
        if f.owner.is_none() && f.role == FunRole::Method {
            // A global function is either foreign or reported where it is called.
            continue;
        }
        c.check_fun(f);
    }
    c.in_spec = true;
    let v = &core.verif;
    for body in (v.invariants.iter().map(|x| &x.body))
        .chain(v.axioms.iter().map(|x| &x.body))
        .chain(v.inits.iter().map(|x| &x.body))
        .chain(core.pures.iter().filter_map(|p| p.body.as_ref()))
    {
        c.expr(body);
    }

    for i in &core.interfaces {
        let bound: BTreeSet<_> = (core.plans.iter())
            .filter_map(|p| p.interface_def.get(&i.id))
            .collect();
        if i.implicit_machine.is_none() && bound.len() > 1 {
            c.report(
                i.span,
                format!(
                    "tests bind interface '{}' to different machines, and a proof covers only one",
                    i.name
                ),
            );
        }
    }
}

struct Checker<'a> {
    diags: &'a mut Vec<Diagnostic>,
    /// Inside an invariant, axiom, `init-condition`, loop invariant or pure function.
    in_spec: bool,
}

impl Checker<'_> {
    fn report(&mut self, span: Span, message: String) {
        self.diags
            .push(Diagnostic::error(span, message).with_code(codes::V_UNSUPPORTED_PLEAN));
    }

    /// Fields and parameters keep their names in Lean, because invariants and companion proofs
    /// use them. So they must not hide a top-level name. Locals are renamed instead.
    fn check_names(&mut self, core: &CoreProgram) {
        let globals = global_names(core);
        for m in &core.machines {
            let mut seen: BTreeMap<String, &str> = BTreeMap::new();
            for v in m
                .fields
                .iter()
                .filter_map(|id| core.vars.get(id.0 as usize))
            {
                let lean = sanitize_ident(&v.name);
                if let Some((kind, _)) = globals.get(&lean) {
                    self.report(
                        v.span,
                        format!("field '{}' has the same name as a {kind}", v.name),
                    );
                }
                if let Some(other) = seen.insert(lean, &v.name) {
                    self.report(
                        v.span,
                        format!(
                            "fields '{other}' and '{}' have the same name in Lean",
                            v.name
                        ),
                    );
                }
            }
        }
        for p in &core.pures {
            for v in p
                .params
                .iter()
                .filter_map(|id| core.vars.get(id.0 as usize))
            {
                if let Some((kind, _)) = globals.get(&sanitize_ident(&v.name)) {
                    self.report(
                        v.span,
                        format!("parameter '{}' has the same name as a {kind}", v.name),
                    );
                }
            }
        }
    }

    fn check_fun(&mut self, f: &IrFun) {
        for s in &f.body {
            self.stmt(s);
        }
    }

    /// A message is not part of the model, but computing it can fail.
    fn message(&mut self, msg: &HirExpr) {
        if let HirExprKind::Format { args, .. } = &msg.kind {
            for a in args {
                self.expr(a);
            }
        } else {
            self.expr(msg);
        }
    }

    fn stmt(&mut self, s: &HirStmt) {
        match s {
            HirStmt::Block(ss, _) => ss.iter().for_each(|s| self.stmt(s)),
            HirStmt::Assert { cond, .. } => self.expr(cond),
            HirStmt::Assume { cond, .. } => self.expr(cond),
            HirStmt::Print { msg, .. } => self.message(msg),
            HirStmt::Return { value, .. } => value.iter().for_each(|v| self.expr(v)),
            HirStmt::Assign { lhs, rhs, .. } => {
                self.lvalue(lhs);
                self.expr(rhs);
            }
            HirStmt::Insert {
                lhs, index, value, ..
            } => {
                self.lvalue(lhs);
                self.expr(index);
                self.expr(value);
            }
            HirStmt::Add { lhs, value, .. } => {
                self.lvalue(lhs);
                self.expr(value);
            }
            HirStmt::Remove { lhs, key, .. } => {
                self.lvalue(lhs);
                self.expr(key);
            }
            HirStmt::While {
                cond,
                invariants,
                body,
                ..
            } => {
                self.expr(cond);
                self.loop_invariants(invariants);
                self.stmt(body);
            }
            HirStmt::Foreach {
                collection,
                invariants,
                body,
                ..
            } => {
                match &collection.kind {
                    // Lean's order differs from P's, but a proof cannot use the order of a loop.
                    HirExprKind::Values(m) => self.expr(m),
                    _ => self.expr(collection),
                }
                self.loop_invariants(invariants);
                self.stmt(body);
            }
            HirStmt::If {
                cond,
                then_branch,
                else_branch,
                ..
            } => {
                self.expr(cond);
                self.stmt(then_branch);
                else_branch.iter().for_each(|e| self.stmt(e));
            }
            HirStmt::Ctor { args, .. }
            | HirStmt::FunCall { args, .. }
            | HirStmt::Goto { args, .. } => args.iter().for_each(|a| self.expr(a)),
            HirStmt::Raise { event, args, .. } | HirStmt::Announce { event, args, .. } => {
                self.expr(event);
                args.iter().for_each(|a| self.expr(a));
            }
            HirStmt::Send {
                target,
                event,
                args,
                ..
            } => {
                self.expr(target);
                self.expr(event);
                args.iter().for_each(|a| self.expr(a));
            }
            HirStmt::Break(_)
            | HirStmt::Continue(_)
            | HirStmt::Receive { .. }
            | HirStmt::Empty(_)
            | HirStmt::Error(_) => {}
        }
    }

    fn loop_invariants(&mut self, invariants: &[HirLoopInvariant]) {
        self.in_spec = true;
        invariants.iter().for_each(|i| self.expr(&i.body));
        self.in_spec = false;
    }

    fn lvalue(&mut self, lv: &HirLValue) {
        match &lv.kind {
            HirLValueKind::Var(_) | HirLValueKind::Error => {}
            HirLValueKind::NamedField(base, _, _) | HirLValueKind::TupleIndex(base, _) => {
                self.lvalue(base);
            }
            HirLValueKind::Index(base, i) => {
                self.lvalue(base);
                self.expr(i);
            }
        }
    }

    fn expr(&mut self, e: &HirExpr) {
        match &e.kind {
            HirExprKind::Binary { op, lhs, rhs } => match op {
                BinOp::Eq | BinOp::Ne => {
                    let inside = holds_container_inside(&lhs.ty) || holds_container_inside(&rhs.ty);
                    if inside && !is_empty_collection(lhs) && !is_empty_collection(rhs) {
                        self.report(
                            e.span,
                            "Lean would compare the sets or maps inside these values by the \
                             order in which they were filled"
                                .into(),
                        );
                    }
                }
                BinOp::In => {
                    if holds_container(&lhs.ty) {
                        self.report(
                            e.span,
                            "Lean would compare the elements, which hold a set or map, by the \
                             order in which they were filled"
                                .into(),
                        );
                    }
                    if let HirExprKind::Values(m) = &rhs.kind {
                        self.expr(lhs);
                        self.expr(m);
                        return;
                    }
                }
                _ => {}
            },
            HirExprKind::Sizeof(x) => {
                if let HirExprKind::Values(m) = &x.kind {
                    return self.expr(m);
                }
            }
            HirExprKind::Values(_) => self.report(
                e.span,
                "'values' as a sequence has another order in Lean; use it only with 'in', \
                 'sizeof' or 'foreach'"
                    .into(),
            ),
            HirExprKind::Format { args, .. } if !args.is_empty() => self.report(
                e.span,
                "Lean would ignore the arguments of this 'format', whose result the model uses"
                    .into(),
            ),
            HirExprKind::Call { .. } if self.in_spec => self.report(
                e.span,
                "a foreign function can return another value at each call, so a property cannot \
                 use it; declare a 'pure' function instead"
                    .into(),
            ),
            HirExprKind::Quant {
                kind: QuantKind::Exists,
                diff: true,
                ..
            } => self.report(
                e.span,
                "'exists new' has no PLean equivalent; it would be checked as 'forall new'".into(),
            ),
            _ => {}
        }
        for x in children(e) {
            self.expr(x);
        }
    }
}

pub(crate) fn children(e: &HirExpr) -> Vec<&HirExpr> {
    match &e.kind {
        HirExprKind::Unary { expr, .. }
        | HirExprKind::FieldAccess { base: expr, .. }
        | HirExprKind::MachineFieldAccess { base: expr, .. }
        | HirExprKind::EventPayloadAccess { base: expr, .. }
        | HirExprKind::TupleAccess { base: expr, .. }
        | HirExprKind::Keys(expr)
        | HirExprKind::Values(expr)
        | HirExprKind::Sizeof(expr)
        | HirExprKind::Cast { expr, .. }
        | HirExprKind::Choose(Some(expr))
        | HirExprKind::Inflight(expr)
        | HirExprKind::Unsent(expr)
        | HirExprKind::Sent(expr)
        | HirExprKind::Received(expr)
        | HirExprKind::StateOf(expr)
        | HirExprKind::Is { expr, .. }
        | HirExprKind::NewSends { body: expr, .. }
        | HirExprKind::Quant { body: expr, .. } => vec![expr],
        HirExprKind::Binary { lhs, rhs, .. }
        | HirExprKind::Index {
            base: lhs,
            index: rhs,
        }
        | HirExprKind::Targets {
            expr: lhs,
            target: rhs,
        } => vec![lhs, rhs],
        HirExprKind::Tuple(es)
        | HirExprKind::Format { args: es, .. }
        | HirExprKind::New { args: es, .. }
        | HirExprKind::Call { args: es, .. }
        | HirExprKind::PureCall { args: es, .. } => es.iter().collect(),
        HirExprKind::NamedTuple(fs) => fs.iter().map(|(_, x)| x).collect(),
        HirExprKind::Var(_)
        | HirExprKind::EnumElem(_, _)
        | HirExprKind::EventRef(_)
        | HirExprKind::Bool(_)
        | HirExprKind::Int(_)
        | HirExprKind::Float(_)
        | HirExprKind::Null
        | HirExprKind::String(_)
        | HirExprKind::This(_)
        | HirExprKind::SpecRef(_)
        | HirExprKind::Nondet
        | HirExprKind::FairNondet
        | HirExprKind::Choose(None)
        | HirExprKind::Default(_)
        | HirExprKind::Error => Vec::new(),
    }
}

/// Whether evaluating `e` can fail, so that dropping it would hide an error.
pub(crate) fn can_fail(e: &HirExpr) -> bool {
    matches!(
        e.kind,
        HirExprKind::Index { .. }
            | HirExprKind::Choose(_)
            | HirExprKind::New { .. }
            | HirExprKind::Call { .. }
            | HirExprKind::Binary {
                op: BinOp::Div | BinOp::Mod,
                ..
            }
    ) || children(e).into_iter().any(can_fail)
}

/// Comparing with an empty collection never looks at an element.
fn is_empty_collection(e: &HirExpr) -> bool {
    match &e.kind {
        HirExprKind::Default(ty) => {
            matches!(ty, PType::Set(_) | PType::Map(_, _) | PType::Seq(_))
        }
        HirExprKind::Cast { expr, .. } => is_empty_collection(expr),
        _ => false,
    }
}

/// Whether a value of this type is or holds a set or map.
fn holds_container(ty: &PType) -> bool {
    match ty {
        PType::Set(_) | PType::Map(_, _) => true,
        _ => holds_container_inside(ty),
    }
}

/// Whether a value of this type holds a set or map that Lean compares by its history. PLean
/// compares the outermost set or map by content, and nothing below it.
fn holds_container_inside(ty: &PType) -> bool {
    match ty {
        PType::Set(t) | PType::Seq(t) | PType::Option(t) => holds_container(t),
        PType::Map(k, v) => holds_container(k) || holds_container(v),
        PType::Tuple(ts) => ts.iter().any(holds_container),
        PType::NamedTuple(fs) => fs.iter().any(|(_, t)| holds_container(t)),
        _ => false,
    }
}

/// A set element or map key type that holds a set or map, anywhere in `ty`.
fn unordered_key(ty: &PType) -> Option<&'static str> {
    match ty {
        PType::Set(t) if holds_container(t) => Some("in a set"),
        PType::Map(k, _) if holds_container(k) => Some("as a key"),
        PType::Set(t) | PType::Seq(t) | PType::Option(t) => unordered_key(t),
        PType::Map(k, v) => unordered_key(k).or_else(|| unordered_key(v)),
        PType::Tuple(ts) => ts.iter().find_map(unordered_key),
        PType::NamedTuple(fs) => fs.iter().find_map(|(_, t)| unordered_key(t)),
        _ => None,
    }
}
