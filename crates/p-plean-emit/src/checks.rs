//! Parts of a P model whose Lean translation would mean something else.
//!
//! Lean accepts all of these, so without a check here `p verify` could prove a property that the
//! model does not have. Each is a V0101 error.

use std::collections::{BTreeMap, BTreeSet};

use p_diag::{Diagnostic, codes};
use p_ir::p_sema::hir::{
    CollectionOp, FunRole, HirExpr, HirExprKind, HirLValue, HirLValueKind, HirLoopInvariant,
    HirQuery, HirStateAction, HirStmt, QueryOp, VarRole,
};
use p_ir::p_sema::literals::keys_to_compare;
use p_ir::p_sema::ty::PType;
use p_ir::p_sema::{BinOp, EVENT_HALT, EVENT_NULL, EventId, MachineId, MachineKind, PureId, VarId};
use p_ir::{CoreProgram, IrFun};
use p_span::Span;

use crate::expr::{
    Cast, PureMeta, cast_of, collect_pure_callees, int_literal, is_integer, pure_is_recursive,
    resolve_interface_machine,
};
use crate::stmt::uses_plean_spec;
use crate::types::sanitize_ident;
use crate::verif::{fields_with_init_condition, has_usable_ensures};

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
    for x in (core.vars.iter()).filter(|v| v.role == VarRole::GlobalParam) {
        add(&x.name, "param", x.span);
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
        in_pure: false,
        in_loop: false,
        core,
        reads_state: PureMeta::analyze(core).state_dep_pures,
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

    let funs = || core.funs.iter().filter(|f| !f.role.is_test_code());
    for (name, ty, span) in (funs().map(|f| (&f.name, &f.ret, f.span)))
        .chain(core.pures.iter().map(|p| (&p.name, &p.ret, p.span)))
    {
        if unordered_key(ty).is_some() {
            c.report(
                span,
                format!("the result of '{name}' holds a set or map inside a set or as a map key"),
            );
        }
    }

    let typed = (core.vars.iter().map(|v| (&v.ty, v.span)))
        .chain(core.events.iter().map(|e| (&e.payload, e.span)))
        .chain(funs().map(|f| (&f.ret, f.span)))
        .chain(core.pures.iter().map(|p| (&p.ret, p.span)));
    for (_, span) in typed.filter(|(ty, _)| holds_any(ty)) {
        c.report(
            span,
            "PLean has no type for a value of any type ('any', 'data')".into(),
        );
    }

    // PLean knows no value of a foreign type and cannot decide whether two are equal, so only
    // the parameters of functions and the variables of quantifiers can have one.
    let held = (core.vars.iter())
        .filter(|v| !matches!(v.role, VarRole::Param | VarRole::QuantBinder))
        .map(|v| (&v.ty, v.span))
        .chain(core.events.iter().map(|e| (&e.payload, e.span)))
        .chain(funs().map(|f| (&f.ret, f.span)))
        .chain(core.pures.iter().map(|p| (&p.ret, p.span)));
    for (_, span) in held.filter(|(ty, _)| holds_foreign(ty)) {
        c.report(
            span,
            "PLean cannot keep or compute a value of a foreign type".into(),
        );
    }

    c.check_field_values(core);

    for m in (core.machines.iter()).filter(|m| m.kind == MachineKind::Machine) {
        for (event, action) in m.states.iter().flat_map(|st| &st.handlers) {
            let span = match action {
                HirStateAction::Ignore(span)
                | HirStateAction::Defer(span)
                | HirStateAction::Do { span, .. }
                | HirStateAction::Goto { span, .. } => *span,
            };
            c.taken_event(*event, span);
        }
    }

    for f in funs() {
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
        .chain(
            (core.funs.iter())
                .filter(|f| has_usable_ensures(core, f))
                .flat_map(|f| f.requires.iter().chain(&f.ensures)),
        )
    {
        c.expr(body);
    }
    c.in_pure = true;
    for body in core.pures.iter().filter_map(|p| p.body.as_ref()) {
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

/// In the proof a spec sees what all machines send. With `check S in M` it sees less, so what is
/// proved about `S` may be false in that test.
pub(crate) fn warn_about_narrower_specs(core: &CoreProgram, diags: &mut Vec<Diagnostic>) {
    let mut narrower: BTreeMap<(MachineId, &str), Vec<String>> = BTreeMap::new();
    for plan in &core.plans {
        let test = format!("'{}'", plan.base_test.as_ref().unwrap_or(&plan.name));
        for used in &plan.monitors {
            let Some(module) = &used.within else { continue };
            let tests = narrower.entry((used.machine, module)).or_default();
            if !tests.contains(&test) {
                tests.push(test.clone());
            }
        }
    }
    if narrower.is_empty() {
        return;
    }
    for invariant in &core.verif.invariants {
        let mut read = BTreeSet::new();
        specs_read(core, &invariant.body, &mut BTreeSet::new(), &mut read);
        for ((spec, module), tests) in narrower.iter().filter(|((spec, _), _)| read.contains(spec))
        {
            let spec = &core.machines[spec.0 as usize].name;
            let message = format!(
                "the proof of invariant '{}' says nothing about `check {spec} in {module}` in {} \
                 {}: there '{spec}' sees only what '{module}' sends, and in the proof what all \
                 machines send",
                invariant.name,
                if tests.len() == 1 { "test" } else { "tests" },
                tests.join(", "),
            );
            diags.push(
                Diagnostic::warning(invariant.span, message)
                    .with_code(codes::V_NARROWER_SPEC)
                    .with_help("`p check --invariants` evaluates it there"),
            );
        }
    }
}

/// The specs whose state or variables `e` reads. Their parameters do not depend on any message.
fn specs_read(
    core: &CoreProgram,
    e: &HirExpr,
    seen: &mut BTreeSet<PureId>,
    found: &mut BTreeSet<MachineId>,
) {
    match &e.kind {
        HirExprKind::SpecRef(spec) => {
            found.insert(*spec);
        }
        HirExprKind::MachineFieldAccess { base, var, .. } => {
            if let HirExprKind::SpecRef(spec) = base.kind {
                let spec = &core.machines[spec.0 as usize];
                if spec.fields[..spec.param_count].contains(var) {
                    return;
                }
            }
        }
        HirExprKind::PureCall { pure, .. } if seen.insert(*pure) => {
            if let Some(body) = &core.pures[pure.0 as usize].body {
                specs_read(core, body, seen, found);
            }
        }
        _ => {}
    }
    for part in children(e) {
        specs_read(core, part, seen, found);
    }
}

struct Checker<'a> {
    diags: &'a mut Vec<Diagnostic>,
    /// Inside an invariant, axiom, `init-condition`, loop invariant or pure function.
    in_spec: bool,
    /// In a `pure` function. What can fail there is checked where the function is called.
    in_pure: bool,
    in_loop: bool,
    core: &'a CoreProgram,
    /// The pure functions that read the state of machines or messages.
    reads_state: BTreeSet<PureId>,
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
        // `common.Timer` of the project `common` and an own `common_Timer`.
        let v = &core.verif;
        let named = (v.invariants.iter().map(|i| (&i.name, i.span)))
            .chain(v.groups.iter().map(|g| (&g.name, g.span)))
            .chain((v.axioms.iter()).filter_map(|a| Some((a.name.as_ref()?, a.span))))
            .chain(core.enums.iter().map(|e| (&e.name, e.span)))
            .chain(core.events.iter().map(|e| (&e.name, e.span)))
            .chain(core.machines.iter().map(|m| (&m.name, m.span)))
            .chain(core.pures.iter().map(|p| (&p.name, p.span)))
            .chain(core.funs.iter().map(|f| (&f.name, f.span)));
        let mut seen: BTreeMap<String, &str> = BTreeMap::new();
        for (name, span) in named {
            let other = seen.insert(sanitize_ident(name), name);
            if let Some(other) = other.filter(|&other| other != name) {
                let text = format!("'{name}' and '{other}' have the same name in Lean");
                self.report(span, text);
            }
        }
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

    fn check_field_values(&mut self, core: &CoreProgram) {
        let given = fields_with_init_condition(core);
        for m in &core.machines {
            let own_spec = uses_plean_spec(m);
            for v in (m.fields.iter()).filter_map(|id| core.vars.get(id.0 as usize)) {
                let Some(init) = &v.init else { continue };
                if given.contains(&v.id) {
                    // Together they could be false, and then every proof would succeed.
                    self.report(
                        init.span,
                        format!(
                            "field '{}' has a value here and an 'init-condition'; remove one",
                            v.name
                        ),
                    );
                } else if own_spec {
                    self.report(
                        init.span,
                        format!(
                            "PLean starts '{}' with its default in a spec with hot or cold \
                             states; set it in the entry of the start state instead",
                            v.name
                        ),
                    );
                }
            }
        }
    }

    fn taken_event(&mut self, event: EventId, span: Span) {
        let text = match event {
            EVENT_NULL => "PLean has no step for a machine without a message, as in `on idle`",
            EVENT_HALT => "PLean cannot model what a machine does with 'halt'",
            _ => return,
        };
        self.report(span, text.into());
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
            HirStmt::Assert { cond, .. } | HirStmt::Assume { cond, .. } => self.expr(cond),
            HirStmt::Print { msg, .. } => self.message(msg),
            // The values that it takes are variables.
            HirStmt::Define(_) => {}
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
                self.loop_invariants(invariants);
                let outer = std::mem::replace(&mut self.in_loop, true);
                self.expr(cond);
                self.stmt(body);
                self.in_loop = outer;
            }
            HirStmt::Foreach {
                collection,
                invariants,
                body,
                ..
            } => {
                // Lean's order differs from P's, but a proof cannot use the order of a loop.
                self.expr(any_order(collection));
                self.loop_invariants(invariants);
                let outer = std::mem::replace(&mut self.in_loop, true);
                self.stmt(body);
                self.in_loop = outer;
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
            HirStmt::Ctor {
                interface,
                args,
                span,
            } => {
                let machine = resolve_interface_machine(self.core, *interface);
                let has_value = |v: &VarId| self.core.vars[v.0 as usize].init.is_some();
                let what = match machine {
                    Some(m) if m.param_count > 0 => "parameters",
                    Some(m) if m.fields.iter().any(has_value) => "a value for a field",
                    _ => "",
                };
                if self.in_loop && !what.is_empty() {
                    let text =
                        format!("PLean cannot follow a machine with {what} created inside a loop");
                    self.report(*span, text);
                }
                args.iter().for_each(|a| self.expr(a));
            }
            HirStmt::FunCall { args, .. } | HirStmt::Goto { args, .. } => {
                args.iter().for_each(|a| self.expr(a))
            }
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
            // The code of the cases is in `core.funs`.
            HirStmt::Receive { cases, .. } => {
                for c in cases {
                    c.events.iter().for_each(|e| self.taken_event(*e, c.span));
                }
            }
            HirStmt::Break(_) | HirStmt::Continue(_) | HirStmt::Empty(_) | HirStmt::Error(_) => {}
        }
    }

    fn loop_invariants(&mut self, invariants: &[HirLoopInvariant]) {
        invariants.iter().for_each(|i| self.property(&i.body));
    }

    fn property(&mut self, e: &HirExpr) {
        let outer = std::mem::replace(&mut self.in_spec, true);
        self.expr(e);
        self.in_spec = outer;
    }

    fn lvalue(&mut self, lv: &HirLValue) {
        match &lv.kind {
            HirLValueKind::Var(_) | HirLValueKind::Error => {}
            HirLValueKind::NamedField(base, _, _) => self.lvalue(base),
            HirLValueKind::TupleIndex(base, _) => {
                self.report(
                    lv.span,
                    "PLean cannot assign to one element of a tuple; assign the whole tuple".into(),
                );
                self.lvalue(base);
            }
            HirLValueKind::Index(base, i) => {
                self.lvalue(base);
                self.expr(i);
            }
        }
    }

    fn query(&mut self, q: &HirQuery, ty: &PType) {
        for over in q.over.parts() {
            // Only a new sequence has an order that means something.
            let ordered = matches!(ty, PType::Seq(_));
            self.expr(if ordered { over } else { any_order(over) });
        }
        q.cond.iter().for_each(|c| self.expr(c));
        self.expr(&q.body);
    }

    fn expr(&mut self, e: &HirExpr) {
        let is_new = match &e.kind {
            HirExprKind::Collection { op, .. } => *op == CollectionOp::Literal,
            HirExprKind::Query(q) => q.op == QueryOp::Build,
            _ => false,
        };
        if is_new && let Some(inner) = unordered_key(&e.ty) {
            self.report(
                e.span,
                format!(
                    "this holds a set or map {inner}, which Lean would compare by the order in \
                     which it was filled"
                ),
            );
        }
        match &e.kind {
            HirExprKind::Binary { op, lhs, rhs } => match op {
                BinOp::Eq | BinOp::Ne => {
                    if let (HirExprKind::StateOf(a), HirExprKind::StateOf(b)) =
                        (&lhs.kind, &rhs.kind)
                    {
                        self.expr(a);
                        return self.expr(b);
                    }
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
                    self.expr(lhs);
                    return self.expr(any_order(rhs));
                }
                BinOp::Mod if lhs.ty == PType::Float => {
                    self.report(e.span, "Lean has no '%' for 'float'".into());
                }
                _ => {}
            },
            HirExprKind::Sizeof(x) | HirExprKind::Choose(Some(x)) => {
                return self.expr(any_order(x));
            }
            HirExprKind::Collection {
                op: CollectionOp::Last | CollectionOp::Contains,
                ..
            } => self.report(
                e.span,
                "PLean cannot evaluate this in the right order; store the collection in a \
                 variable first"
                    .into(),
            ),
            HirExprKind::Collection {
                op: CollectionOp::IndexOf,
                args,
            } if holds_container_inside(&args[0].ty) => {
                self.report(
                    e.span,
                    "Lean would compare the elements, which hold a set or map, by the order in \
                     which they were filled"
                        .into(),
                );
            }
            HirExprKind::Collection {
                op: CollectionOp::Least | CollectionOp::Greatest,
                ..
            } if e.ty != PType::Int => self.report(
                e.span,
                "PLean has 'min' and 'max' of a collection only for 'int'".into(),
            ),
            HirExprKind::Collection {
                op: CollectionOp::Sum,
                args,
            } if e.ty == PType::Float && matches!(args[0].ty, PType::Set(_)) => self.report(
                e.span,
                "the elements of a set have another order in Lean, which can change the sum".into(),
            ),
            HirExprKind::Keys(_) | HirExprKind::Values(_) => self.report(
                e.span,
                "'keys' and 'values' as a sequence have another order in Lean; use them only \
                 with 'in', 'sizeof', 'choose' or 'foreach'"
                    .into(),
            ),
            HirExprKind::Index { base, .. } if matches!(base.ty, PType::Set(_)) => self.report(
                e.span,
                "the elements of a set have another order in Lean, so it cannot be indexed".into(),
            ),
            HirExprKind::Cast { expr, target, .. } if cast_of(&expr.ty, target).is_none() => self
                .report(
                    e.span,
                    "Lean cannot check this cast, which fails if the value has another type".into(),
                ),
            HirExprKind::StateOf(_) => self.report(
                e.span,
                "a state is not a number in PLean: name it, as in 'm is Idle', or compare two \
                 'stateOf'"
                    .into(),
            ),
            HirExprKind::Query(q) => return self.query(q, &e.ty),
            HirExprKind::New { .. } if self.in_loop => self.report(
                e.span,
                "PLean cannot follow a machine created and stored inside a loop".into(),
            ),
            HirExprKind::PureCall { pure, .. }
                if !self.in_spec && self.reads_state.contains(pure) =>
            {
                self.report(
                    e.span,
                    "a handler cannot call a 'pure' function that reads the state of machines or \
                     messages"
                        .into(),
                );
            }
            HirExprKind::PureCall { pure, .. } if !self.in_pure => {
                if let Some(f) = endless_check(self.core, *pure) {
                    let name = &self.core.pures[f.0 as usize].name;
                    self.report(
                        e.span,
                        format!(
                            "PLean cannot check that '{name}' does not fail, as it calls itself"
                        ),
                    );
                }
            }
            HirExprKind::Format { args, .. } if !args.is_empty() => self.report(
                e.span,
                "Lean would ignore the arguments of this 'format', whose result the model uses"
                    .into(),
            ),
            _ => {}
        }
        for x in children(e) {
            self.expr(x);
        }
    }
}

pub(crate) fn children(e: &HirExpr) -> Vec<&HirExpr> {
    e.children()
}

/// `m` for `keys(m)` and `values(m)`, where the order does not matter.
fn any_order(e: &HirExpr) -> &HirExpr {
    match &e.kind {
        HirExprKind::Keys(m) | HirExprKind::Values(m) => m,
        _ => e,
    }
}

/// The function that `f` is or calls that can fail and calls itself. There is no formula for when
/// it works.
pub(crate) fn endless_check(core: &CoreProgram, f: PureId) -> Option<PureId> {
    let mut seen = BTreeSet::from([f]);
    let mut todo = vec![f];
    while let Some(f) = todo.pop() {
        let Some(body) = &core.pures[f.0 as usize].body else {
            continue;
        };
        if pure_is_recursive(core, f) && can_fail(core, body) {
            return Some(f);
        }
        let mut called = BTreeSet::new();
        collect_pure_callees(body, &mut called);
        todo.extend(called.into_iter().filter(|g| seen.insert(*g)));
    }
    None
}

/// Whether evaluating `e` can fail, itself or in the pure functions it calls.
pub(crate) fn can_fail(core: &CoreProgram, e: &HirExpr) -> bool {
    fails(core, e, &mut BTreeSet::new())
}

fn fails(core: &CoreProgram, e: &HirExpr, seen: &mut BTreeSet<PureId>) -> bool {
    let here = match &e.kind {
        HirExprKind::Index { .. }
        | HirExprKind::Choose(_)
        | HirExprKind::New { .. }
        | HirExprKind::Call { .. } => true,
        HirExprKind::Binary {
            op: BinOp::Div | BinOp::Mod,
            lhs,
            rhs,
        } => divides_by_zero(lhs, rhs),
        HirExprKind::Collection { op, args } => match op {
            CollectionOp::Value
            | CollectionOp::Slice
            | CollectionOp::Least
            | CollectionOp::Greatest => true,
            CollectionOp::Literal if matches!(e.ty, PType::Map(..)) => {
                !keys_to_compare(args).is_empty()
            }
            _ => false,
        },
        HirExprKind::Cast { expr, target, .. } => {
            matches!(cast_of(&expr.ty, target), Some(Cast::IntToEnum(_)))
        }
        // Each function has to be looked at once, even if it calls itself.
        HirExprKind::PureCall { pure, .. } if seen.insert(*pure) => {
            let body = &core.pures[pure.0 as usize].body;
            body.as_ref().is_some_and(|b| fails(core, b, seen))
        }
        _ => false,
    };
    here || children(e).into_iter().any(|x| fails(core, x, seen))
}

/// Whether `lhs / rhs` could be a division by zero. That is only an error for integers.
pub(crate) fn divides_by_zero(lhs: &HirExpr, rhs: &HirExpr) -> bool {
    is_integer(lhs) && !matches!(int_literal(rhs), Some(n) if n != 0)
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

fn holds_any(ty: &PType) -> bool {
    match ty {
        PType::Any | PType::Data => true,
        PType::Set(t) | PType::Seq(t) | PType::Option(t) => holds_any(t),
        PType::Map(k, v) => holds_any(k) || holds_any(v),
        PType::Tuple(ts) => ts.iter().any(holds_any),
        PType::NamedTuple(fs) => fs.iter().any(|(_, t)| holds_any(t)),
        _ => false,
    }
}

fn holds_foreign(ty: &PType) -> bool {
    match ty {
        PType::Foreign(_) => true,
        PType::Set(t) | PType::Seq(t) | PType::Option(t) => holds_foreign(t),
        PType::Map(k, v) => holds_foreign(k) || holds_foreign(v),
        PType::Tuple(ts) => ts.iter().any(holds_foreign),
        PType::NamedTuple(fs) => fs.iter().any(|(_, t)| holds_foreign(t)),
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
