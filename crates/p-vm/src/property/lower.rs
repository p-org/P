//! HIR expressions to [`Ex`], and the reasons why some declarations cannot be evaluated.

use std::collections::{BTreeMap, BTreeSet};

use p_ir::p_sema::hir::{
    CollectionOp, EVENT_NULL, EventId, HirExpr, HirExprKind, HirReachable, HirStmt, IsTarget,
    MachineId, PureId, QueryOver, VarId,
};
use p_ir::p_sema::ty::PType;
use p_ir::p_sema::{BinOp, MachineKind, QuantKind, UnaryOp};
use p_ir::{CoreProgram, Expected, IrVar};
use p_span::Span;
use rustc_hash::FxHashMap;
use smol_str::SmolStr;

use super::range::Analysis;
use super::{
    Body, Domain, Ex, History, Over, Properties, Property, PropertyKind, Quant, QuantType,
    QuantVar, Query, UncheckedProperty,
};
use crate::code::{Code, CodeConst, FuncId};
use crate::value::Value;

/// Why a declaration cannot be evaluated. Reads as the end of "not checked: ..".
pub(super) type Reason = String;

/// A type whose variables have no value until the program assigns one.
fn lacks_default(ty: &PType) -> bool {
    match ty {
        PType::Machine
        | PType::NamedMachine(_)
        | PType::Interface(_)
        | PType::EventSet(_)
        | PType::Event
        | PType::EventInstance(_)
        | PType::Any
        | PType::Data
        | PType::Foreign(_) => true,
        PType::Tuple(ts) => ts.iter().any(lacks_default),
        PType::NamedTuple(fs) => fs.iter().any(|(_, t)| lacks_default(t)),
        _ => false,
    }
}

/// Whether values of `ty` can contain a reference to a machine.
fn holds_machines(ty: &PType) -> bool {
    match ty {
        PType::Machine
        | PType::NamedMachine(_)
        | PType::Interface(_)
        | PType::EventSet(_)
        | PType::Any => true,
        PType::Seq(t) | PType::Set(t) | PType::Option(t) => holds_machines(t),
        PType::Map(k, v) => holds_machines(k) || holds_machines(v),
        PType::Tuple(ts) => ts.iter().any(holds_machines),
        PType::NamedTuple(fs) => fs.iter().any(|(_, t)| holds_machines(t)),
        _ => false,
    }
}

fn is_message_type(ty: &PType) -> bool {
    matches!(ty, PType::Event | PType::EventInstance(_))
}

impl Properties {
    /// Prepares what `p check --invariants` evaluates in the test at `plan_idx`.
    pub fn compile(core: &CoreProgram, code: &Code, plan_idx: usize) -> Self {
        Self::for_test(core, code, plan_idx, true).unwrap_or_default()
    }

    /// Prepares what the test at `plan_idx` looks at, or `None` if that is nothing. `all` stands
    /// for `--invariants`. Without it, only what the block of the test names is evaluated.
    ///
    /// A test that expects a violation evaluates nothing else: it may break other declarations
    /// too, also an axiom, and that is no news.
    pub fn for_test(core: &CoreProgram, code: &Code, plan_idx: usize, all: bool) -> Option<Self> {
        let plan = &core.plans[plan_idx];
        let wanted = |kind: PropertyKind, name: &SmolStr| match &plan.expect {
            Some(Expected::Invariant(it)) => kind == PropertyKind::Invariant && name == it,
            Some(Expected::Spec(..)) => false,
            None => all,
        };
        let mut lower = Lower {
            core,
            code,
            plan_idx,
            pures: Vec::new(),
            pure_index: FxHashMap::default(),
            failed: BTreeMap::new(),
            quants: 0,
            by_name: false,
            of_driver: code.definitions_of_driver(plan_idx),
            captured: FxHashMap::default(),
        };
        let mut out = Properties::default();
        let verif = &core.verif;
        let named = |name: &Option<SmolStr>, kind: &str, at: usize| {
            name.clone()
                .unwrap_or_else(|| SmolStr::new(format!("{kind} {}", at + 1)))
        };
        let axioms = verif.axioms.iter().enumerate().map(|(i, a)| {
            let name = named(&a.name, "axiom", i);
            (name, PropertyKind::Axiom, a.span, &a.body)
        });
        let inits = verif.inits.iter().enumerate().map(|(i, c)| {
            let name = named(&None, "init-condition", i);
            (name, PropertyKind::InitCondition, c.span, &c.body)
        });
        let invariants = (verif.invariants.iter())
            .map(|i| (i.name.clone(), PropertyKind::Invariant, i.span, &i.body));
        let (of_tests, global): (Vec<&HirReachable>, Vec<&HirReachable>) =
            (verif.reachables.iter()).partition(|r| r.test.is_some());
        let mut chosen: Vec<(SmolStr, PropertyKind, Span, &HirExpr)> = (axioms.chain(inits))
            .chain(invariants)
            .chain(global.into_iter().map(reachable))
            .filter(|(name, kind, ..)| wanted(*kind, name))
            .collect();
        let global = chosen.len();
        let of_this_test = of_tests
            .into_iter()
            .filter(|r| plan.reachables.contains(&r.id));
        chosen.extend(of_this_test.map(reachable));
        if chosen.is_empty() && (!all || plan.expect.is_some()) {
            return None;
        }

        let mut lowered = Vec::new();
        for (i, (name, kind, span, body)) in chosen.into_iter().enumerate() {
            // A name order that only an unchecked property looks at does not matter.
            let by_name = lower.by_name;
            let missing = lower.missing_spec(body, &mut BTreeSet::new());
            // What a test expects or has in its block is about this test.
            let needs_other_test = missing.is_some() && plan.expect.is_none() && i < global;
            let ready = missing.map_or(Ok(()), |spec| {
                Err(format!(
                    "it reads spec `{}`, which test `{}` does not check",
                    core.machines[spec.0 as usize].name, code.plans[plan_idx].name
                ))
            });
            match ready.and_then(|()| lower.property(body)) {
                Ok(mut body) => {
                    // A state that satisfies it is found like one that breaks an invariant.
                    if kind == PropertyKind::Reachable {
                        body.ex = Ex::Not(Box::new(body.ex));
                    }
                    lowered.push(Property {
                        name,
                        kind,
                        span,
                        of_this_test: i >= global,
                        specs: Vec::new(),
                        needs: Vec::new(),
                        body,
                    });
                }
                Err(reason) => {
                    lower.by_name = by_name;
                    out.unchecked.push(UncheckedProperty {
                        name,
                        kind,
                        span,
                        reason,
                        needs_other_test,
                    });
                }
            }
        }

        // The values of a variable depend on what the functions called with it do, so this needs
        // all functions.
        let analysis = Analysis::new(&lower.pures, code);
        let mut plans = vec![None; lower.quants];
        let pures: Vec<Result<(), Reason>> = (lower.pures.iter().enumerate())
            .map(|(i, p)| match lower.failed.get(&i) {
                Some(reason) => Err(reason.clone()),
                None => analysis.plan(p, &mut plans),
            })
            .collect();
        for mut property in lowered {
            let planned = (analysis.plan(&property.body, &mut plans)).and_then(|()| {
                let ex = &property.body.ex;
                for used in calls(ex, &lower.pures) {
                    pures[used].clone()?;
                }
                if ex.mentions_unsent(&lower.pures) && analysis.is_always_true(ex) {
                    return Err(
                        "it only speaks of `unsent` messages, and there are none when no \
                                handler is running; `p verify` checks it"
                            .to_string(),
                    );
                }
                Ok(())
            });
            match planned {
                Ok(()) => {
                    property.specs = specs(&property.body.ex, &lower.pures);
                    property.needs = (calls(&property.body.ex, &lower.pures).into_iter())
                        .filter_map(|f| lower.pures[f].open)
                        .collect();
                    out.list.push(property);
                }
                Err(reason) => out.unchecked.push(UncheckedProperty {
                    name: property.name,
                    kind: property.kind,
                    span: property.span,
                    reason,
                    needs_other_test: false,
                }),
            }
        }
        out.pures = lower.pures;
        out.plans = plans;
        out.by_name = lower.by_name;
        out.note_needs(code);
        Some(out)
    }

    /// Finds out what the runs have to remember for the properties.
    fn note_needs(&mut self, code: &Code) {
        let analysis = Analysis::new(&self.pures, code);
        let mut history = vec![History::default(); code.events.len()];
        let used: BTreeSet<usize> = (self.list.iter())
            .flat_map(|p| calls(&p.body.ex, &self.pures))
            .collect();
        let bodies =
            (self.list.iter().map(|p| &p.body.ex)).chain(used.iter().map(|&i| &self.pures[i].ex));
        for body in bodies {
            each_quant(body, &mut |q| {
                for b in self.plans[q.id].iter().flat_map(|plan| &plan.binders) {
                    match &b.domain {
                        Domain::Machines {
                            kind: Some(kind),
                            needs,
                        } => (self.watched).extend(needs.iter().map(|&f| (*kind, f))),
                        Domain::Messages(events) => {
                            let ordered = analysis.compares_order(&q.body, b.slot);
                            let counted = analysis.compares_identity(&q.body, b.slot);
                            let sender = analysis.asks_for_sender(&q.body, b.slot);
                            for &(event, waiting_only) in events {
                                let h = &mut history[event as usize];
                                h.left |= !waiting_only;
                                h.ordered |= ordered;
                                h.sender |= sender;
                                h.counted |= counted && !waiting_only;
                            }
                        }
                        _ => {}
                    }
                }
            });
        }
        self.history = history;
    }
}

fn reachable(r: &HirReachable) -> (SmolStr, PropertyKind, Span, &HirExpr) {
    (r.name.clone(), PropertyKind::Reachable, r.span, &r.body)
}

/// The functions that `ex` calls, directly or not.
fn calls(ex: &Ex, pures: &[Body]) -> BTreeSet<usize> {
    fn walk(ex: &Ex, pures: &[Body], seen: &mut BTreeSet<usize>) {
        if let Ex::Call(f, _) = ex
            && seen.insert(*f)
        {
            walk(&pures[*f].ex, pures, seen);
        }
        ex.each_child(&mut |c| walk(c, pures, seen));
    }
    let mut seen = BTreeSet::new();
    walk(ex, pures, &mut seen);
    seen
}

/// The specs whose variables or states `ex` reads, also inside functions.
fn specs(ex: &Ex, pures: &[Body]) -> Vec<u32> {
    fn walk(ex: &Ex, found: &mut BTreeSet<u32>) {
        if let Ex::SpecField { spec, .. } | Ex::SpecInState(spec, _) = ex {
            found.insert(*spec);
        }
        ex.each_child(&mut |c| walk(c, found));
    }
    let mut found = BTreeSet::new();
    walk(ex, &mut found);
    for f in calls(ex, pures) {
        walk(&pures[f].ex, &mut found);
    }
    found.into_iter().collect()
}

fn each_quant<'a>(ex: &'a Ex, f: &mut dyn FnMut(&'a Quant)) {
    if let Ex::Quant(q) = ex {
        f(q);
    }
    ex.each_child(&mut |c| each_quant(c, f));
}

impl Ex {
    fn mentions_unsent(&self, pures: &[Body]) -> bool {
        fn here(ex: &Ex) -> bool {
            let mut found = matches!(ex, Ex::Unsent(_));
            ex.each_child(&mut |c| found |= here(c));
            found
        }
        here(self) || calls(self, pures).iter().any(|&f| here(&pures[f].ex))
    }
}

struct Lower<'a> {
    core: &'a CoreProgram,
    code: &'a Code,
    plan_idx: usize,
    pures: Vec<Body>,
    pure_index: FxHashMap<PureId, Result<usize, Reason>>,
    /// Functions that cannot be evaluated but may have been called before that was known.
    failed: BTreeMap<usize, Reason>,
    quants: usize,
    by_name: bool,
    /// See [`Code::definitions_of_driver`].
    of_driver: Vec<(FuncId, FuncId, u16)>,
    /// The parameters of definitions that stand for a value of the driver.
    captured: FxHashMap<VarId, Ex>,
}

/// The variables of the property or function being lowered.
#[derive(Default)]
struct Frame {
    slot_of: FxHashMap<VarId, usize>,
    names: Vec<SmolStr>,
    /// The variables that stand for an element of a collection: a value, even if it is an event.
    elements: Vec<VarId>,
}

impl Frame {
    fn add_value(&mut self, var: &IrVar) -> usize {
        self.elements.push(var.id);
        self.add(var)
    }

    fn add(&mut self, var: &IrVar) -> usize {
        let slot = self.names.len();
        self.slot_of.insert(var.id, slot);
        self.names.push(var.name.clone());
        slot
    }
}

impl Lower<'_> {
    fn property(&mut self, body: &HirExpr) -> Result<Body, Reason> {
        let mut frame = Frame::default();
        let ex = self.expr(body, &mut frame)?;
        Ok(Body {
            name: SmolStr::default(),
            is_const: false,
            open: None,
            ex,
            slots: frame.names,
        })
    }

    fn var(&self, id: VarId) -> &IrVar {
        &self.core.vars[id.0 as usize]
    }

    fn event(&self, id: EventId) -> Result<u32, Reason> {
        self.code.map_hir_event(id).ok_or_else(|| {
            format!(
                "it reads the ghost event `{}`, which exists only in proofs",
                self.core.events[id.0 as usize].name
            )
        })
    }

    fn field(&self, machine: MachineId, var: VarId) -> Result<u16, Reason> {
        let mut slot = 0;
        for &field in &self.core.machines[machine.0 as usize].fields {
            if field == var {
                break;
            }
            slot += u16::from(!self.var(field).is_ghost);
        }
        if self.var(var).is_ghost {
            return Err(format!(
                "it reads the ghost variable `{}`, which exists only in proofs",
                self.var(var).name
            ));
        }
        Ok(slot)
    }

    /// A spec that `e` reads, also inside functions, and that this test does not check.
    fn missing_spec(&self, e: &HirExpr, seen: &mut BTreeSet<PureId>) -> Option<MachineId> {
        if let HirExprKind::SpecRef(spec) = e.kind
            && self.core.machines[spec.0 as usize].kind != MachineKind::Machine
            && !(self.code.plans[self.plan_idx].monitors.iter()).any(|m| m.machine_id == spec.0)
        {
            return Some(spec);
        }
        if let HirExprKind::PureCall { pure, .. } = &e.kind
            && seen.insert(*pure)
            && let Some(body) = &self.core.pures[pure.0 as usize].body
            && let Some(spec) = self.missing_spec(body, seen)
        {
            return Some(spec);
        }
        (e.children().into_iter()).find_map(|part| self.missing_spec(part, seen))
    }

    /// The spec with this name, which has to be one.
    fn spec(&self, spec: MachineId) -> Result<u32, Reason> {
        let machine = &self.core.machines[spec.0 as usize];
        if machine.kind == MachineKind::Machine {
            return Err(format!(
                "it uses the machine `{0}` as if there were exactly one; write \
                 `forall (m: {0}) :: ..`",
                machine.name
            ));
        }
        Ok(spec.0)
    }

    /// Lowers an expression that has to be a message, and not an event held in a variable.
    fn message(&self, e: &HirExpr, frame: &Frame) -> Result<Box<Ex>, Reason> {
        match &e.kind {
            HirExprKind::Var(v) if self.is_message(e, frame) => {
                Ok(Box::new(Ex::Local(frame.slot_of[v])))
            }
            HirExprKind::If(_) => Err(
                "it chooses a message with `if`; let the `if` choose between conditions about \
                 each message"
                    .to_string(),
            ),
            _ => Err(
                "it asks about a message, but names an event; take the message from \
                 `forall (e: E)` or `exists (e: E)`"
                    .to_string(),
            ),
        }
    }

    /// Lowers an expression that can be a message or any other value.
    fn argument(&mut self, e: &HirExpr, frame: &mut Frame) -> Result<Ex, Reason> {
        if self.is_message(e, frame) {
            self.message(e, frame).map(|m| *m)
        } else {
            self.expr(e, frame)
        }
    }

    fn is_message(&self, e: &HirExpr, frame: &Frame) -> bool {
        is_message_type(&e.ty)
            && matches!(&e.kind, HirExprKind::Var(v)
                if frame.slot_of.contains_key(v) && !frame.elements.contains(v))
    }

    fn boxed(&mut self, e: &HirExpr, frame: &mut Frame) -> Result<Box<Ex>, Reason> {
        self.expr(e, frame).map(Box::new)
    }

    fn all(&mut self, es: &[HirExpr], frame: &mut Frame) -> Result<Vec<Ex>, Reason> {
        es.iter().map(|e| self.expr(e, frame)).collect()
    }

    /// Lowers a container whose elements are looked at in no particular order.
    fn unordered(&mut self, e: &HirExpr, frame: &mut Frame) -> Result<Box<Ex>, Reason> {
        Ok(Box::new(match &e.kind {
            HirExprKind::Keys(m) => Ex::Keys(self.boxed(m, frame)?),
            HirExprKind::Values(m) => Ex::Values(self.boxed(m, frame)?),
            _ => self.expr(e, frame)?,
        }))
    }

    fn expr(&mut self, e: &HirExpr, frame: &mut Frame) -> Result<Ex, Reason> {
        Ok(match &e.kind {
            HirExprKind::Var(_) if self.is_message(e, frame) => {
                return Err(
                    "it uses a message as a value; look at its event with `e is E`, or at its \
                     payload"
                        .to_string(),
                );
            }
            HirExprKind::Var(v) => {
                if let Some(&slot) = frame.slot_of.get(v) {
                    Ex::Local(slot)
                } else if let Some(value) = self.captured.get(v) {
                    value.clone()
                } else {
                    let param = (self.code.global_params.iter())
                        .find(|p| p.var_id == v.0)
                        .ok_or_else(|| {
                            format!("it reads `{}`, which has no value here", self.var(*v).name)
                        })?;
                    Ex::Param(param.slot)
                }
            }
            HirExprKind::EnumElem(id, elem) => {
                let value = self.core.enums[id.0 as usize].elements[elem.0 as usize].1;
                let value = i32::try_from(value).map_err(|_| "an enum value is too large")?;
                Ex::Const(CodeConst::Enum(id.0, value))
            }
            HirExprKind::EventRef(id) if *id == EVENT_NULL => Ex::Const(CodeConst::Null),
            HirExprKind::EventRef(id) => Ex::Const(CodeConst::Event(self.event(*id)?)),
            HirExprKind::Bool(b) => Ex::Const(CodeConst::Bool(*b)),
            HirExprKind::Int(i) => Ex::Const(CodeConst::Int(*i)),
            HirExprKind::Float(f) => Ex::Const(CodeConst::Float(Value::canonical_f64_bits(*f))),
            HirExprKind::Null => Ex::Const(CodeConst::Null),
            HirExprKind::String(s) => Ex::Str(SmolStr::new(s)),
            HirExprKind::Default(ty) => {
                if lacks_default(ty) && !matches!(ty, PType::Tuple(_) | PType::NamedTuple(_)) {
                    Ex::Const(CodeConst::Null)
                } else {
                    Ex::Default(ty.clone())
                }
            }
            HirExprKind::Format { template, args } => {
                self.by_name |= args.iter().any(|a| holds_machines(&a.ty));
                Ex::Format(SmolStr::new(template), self.all(args, frame)?)
            }
            HirExprKind::Tuple(es) => Ex::Tuple(self.all(es, frame)?),
            HirExprKind::NamedTuple(fs) => {
                let types: Vec<(SmolStr, PType)> =
                    fs.iter().map(|(n, x)| (n.clone(), x.ty.clone())).collect();
                let schema = (self.code.named_tuple_schema_for_fields(&types))
                    .ok_or("it builds a named tuple of a type that the model never uses")?;
                let items: Result<Vec<Ex>, Reason> =
                    fs.iter().map(|(_, x)| self.expr(x, frame)).collect();
                Ex::NamedTuple(schema, items?)
            }
            HirExprKind::FieldAccess { base, index, field } => {
                Ex::Item(self.boxed(base, frame)?, *index, field.clone())
            }
            HirExprKind::TupleAccess { base, index } => {
                let name = SmolStr::new(index.to_string());
                Ex::Item(self.boxed(base, frame)?, *index, name)
            }
            HirExprKind::MachineFieldAccess { base, machine, var } => {
                if let HirExprKind::SpecRef(spec) = base.kind {
                    let spec = self.spec(spec)?;
                    let field = self.field(*machine, *var)?;
                    Ex::SpecField { spec, field }
                } else {
                    let field = self.field(*machine, *var)?;
                    let code = &self.code.machines[machine.0 as usize];
                    let set_at_start = usize::from(field) < code.param_count
                        || code.fields[usize::from(field)].init.is_some();
                    Ex::MachineField {
                        base: self.boxed(base, frame)?,
                        kind: machine.0,
                        field,
                        always_set: set_at_start || !lacks_default(&self.var(*var).ty),
                    }
                }
            }
            HirExprKind::EventPayloadAccess { base, field } => {
                let message = self.message(base, frame)?;
                let whole = Ex::Payload(message);
                let PType::EventInstance(event) = base.ty else {
                    if field != "payload" {
                        return Err(format!(
                            "it reads `.{field}` of a message of any event; name the event in \
                             the quantifier"
                        ));
                    }
                    return Ok(whole);
                };
                let fields = match &self.core.events[event.0 as usize].payload {
                    PType::NamedTuple(fields) => fields.as_slice(),
                    _ => &[],
                };
                match fields.iter().position(|(name, _)| name == field) {
                    Some(index) => Ex::Item(Box::new(whole), index, field.clone()),
                    // The whole payload, unless that has a field of this name.
                    None if field == "payload" => whole,
                    None => return Err("it reads a payload field that does not exist".into()),
                }
            }
            HirExprKind::Index { base, index } => {
                self.by_name |= matches!(&base.ty, PType::Set(t) if holds_machines(t));
                Ex::Index(self.boxed(base, frame)?, self.boxed(index, frame)?)
            }
            HirExprKind::Keys(m) => {
                self.by_name |= matches!(&m.ty, PType::Map(k, _) if holds_machines(k));
                Ex::Keys(self.boxed(m, frame)?)
            }
            HirExprKind::Values(m) => {
                self.by_name |= matches!(&m.ty, PType::Map(k, _) if holds_machines(k));
                Ex::Values(self.boxed(m, frame)?)
            }
            HirExprKind::Sizeof(c) => Ex::Size(self.unordered(c, frame)?),
            HirExprKind::Collection { op, args } => match (op, args.as_slice()) {
                (CollectionOp::Contains, [all, x]) => {
                    let all = self.unordered(all, frame)?;
                    Ex::Bin(BinOp::In, self.boxed(x, frame)?, all)
                }
                _ => Ex::Collection(*op, e.ty.clone(), self.all(args, frame)?),
            },
            HirExprKind::If(parts) => {
                let [cond, then, other] = parts.as_slice() else {
                    return Err("it contains an incomplete `if`".to_string());
                };
                Ex::If(Box::new([
                    self.expr(cond, frame)?,
                    self.expr(then, frame)?,
                    self.expr(other, frame)?,
                ]))
            }
            HirExprKind::PureCall { pure, args } => {
                let f = self.pure(*pure)?;
                for a in args {
                    if is_message_type(&a.ty) && !self.is_message(a, frame) {
                        return Err(format!(
                            "it calls `{}` with an event that is not a message",
                            self.core.pures[pure.0 as usize].name
                        ));
                    }
                }
                let args: Result<Vec<Ex>, Reason> =
                    args.iter().map(|a| self.argument(a, frame)).collect();
                Ex::Call(f, args?)
            }
            HirExprKind::Unary { op, expr } => {
                let x = self.boxed(expr, frame)?;
                match op {
                    UnaryOp::Not => Ex::Not(x),
                    UnaryOp::Neg => Ex::Neg(x),
                }
            }
            HirExprKind::Binary { op, lhs, rhs } => self.binary(*op, lhs, rhs, frame)?,
            HirExprKind::Cast { expr, kind, target } => {
                Ex::Cast(self.boxed(expr, frame)?, *kind, target.clone())
            }
            HirExprKind::Is { expr, target } => match target {
                IsTarget::Event(id) => {
                    let of = Box::new(self.argument(expr, frame)?);
                    Ex::IsEvent(of, self.event(*id)?)
                }
                IsTarget::Machine(id) => Ex::IsKind(self.boxed(expr, frame)?, id.0),
                IsTarget::State(id, state) => {
                    if let HirExprKind::SpecRef(spec) = expr.kind {
                        Ex::SpecInState(self.spec(spec)?, state.0)
                    } else {
                        Ex::InState(self.boxed(expr, frame)?, id.0, state.0)
                    }
                }
                IsTarget::Unresolved(name) => return Err(format!("`{name}` is unknown")),
            },
            HirExprKind::Targets { expr, target } => {
                Ex::Targets(self.message(expr, frame)?, self.boxed(target, frame)?)
            }
            HirExprKind::SentBy { expr, sender } => {
                Ex::SentBy(self.message(expr, frame)?, self.boxed(sender, frame)?)
            }
            HirExprKind::Sent(m) => Ex::Sent(self.message(m, frame)?),
            HirExprKind::Unsent(m) => Ex::Unsent(self.message(m, frame)?),
            HirExprKind::Inflight(m) => Ex::Inflight(self.message(m, frame)?),
            HirExprKind::Received(m) => Ex::Received(self.message(m, frame)?),
            HirExprKind::StateOf(_) => {
                return Err(
                    "it uses a state as a number; write `m is S`, or compare two `stateOf`"
                        .to_string(),
                );
            }
            HirExprKind::Quant { diff: true, .. } | HirExprKind::NewSends { .. } => {
                return Err("`new` messages exist only in loop invariants".to_string());
            }
            HirExprKind::Quant {
                kind,
                binders,
                body,
                ..
            } => {
                let mut bound = Vec::with_capacity(binders.len());
                for &v in binders {
                    let var = self.var(v).clone();
                    bound.push(QuantVar {
                        ty: self.quant_type(&var)?,
                        slot: frame.add(&var),
                    });
                }
                let id = self.quants;
                self.quants += 1;
                Ex::Quant(Box::new(Quant {
                    id,
                    forall: *kind == QuantKind::Forall,
                    vars: bound,
                    body: self.expr(body, frame)?,
                }))
            }
            HirExprKind::Query(q) => {
                let over = match &q.over {
                    QueryOver::Collection(all) => Over::Elements(match &e.ty {
                        PType::Seq(_) => self.expr(all, frame)?,
                        _ => *self.unordered(all, frame)?,
                    }),
                    QueryOver::Range(low, high) => {
                        Over::Range(self.expr(low, frame)?, self.expr(high, frame)?)
                    }
                };
                let mut add = |v| frame.add_value(&self.core.vars[v]);
                Ex::Query(Box::new(Query {
                    op: q.op,
                    ty: e.ty.clone(),
                    item: add(q.item.0 as usize),
                    value: q.value.map(|v| add(v.0 as usize)),
                    over,
                    cond: (q.cond.as_ref()).map(|c| self.expr(c, frame)).transpose()?,
                    body: self.expr(&q.body, frame)?,
                }))
            }
            HirExprKind::SpecRef(id) => {
                self.spec(*id)?;
                return Err(format!(
                    "it uses spec `{}` as a value; only its variables and states can be read",
                    self.core.machines[id.0 as usize].name
                ));
            }
            HirExprKind::This(_) => return Err("`this` has no meaning here".to_string()),
            HirExprKind::Nondet
            | HirExprKind::FairNondet
            | HirExprKind::Choose(_)
            | HirExprKind::New { .. }
            | HirExprKind::Call { .. }
            | HirExprKind::Error => {
                return Err("it contains an expression with effects".to_string());
            }
        })
    }

    fn binary(
        &mut self,
        op: BinOp,
        lhs: &HirExpr,
        rhs: &HirExpr,
        frame: &mut Frame,
    ) -> Result<Ex, Reason> {
        let negate = |ex: Ex| {
            if op == BinOp::Ne {
                Ex::Not(Box::new(ex))
            } else {
                ex
            }
        };
        if matches!(op, BinOp::Eq | BinOp::Ne) {
            if let (HirExprKind::StateOf(a), HirExprKind::StateOf(b)) = (&lhs.kind, &rhs.kind) {
                let (a, b) = (self.boxed(a, frame)?, self.boxed(b, frame)?);
                return Ok(negate(Ex::SameState(a, b)));
            }
            match (self.is_message(lhs, frame), self.is_message(rhs, frame)) {
                (true, true) => {
                    let (a, b) = (self.message(lhs, frame)?, self.message(rhs, frame)?);
                    return Ok(negate(Ex::SameMessage(a, b)));
                }
                (false, false) => {}
                _ => {
                    return Err(
                        "it compares a message with an event; write `e is eName`".to_string()
                    );
                }
            }
        }
        if op == BinOp::Precedes {
            return Ok(Ex::Before(
                self.message(lhs, frame)?,
                self.message(rhs, frame)?,
            ));
        }
        let a = self.boxed(lhs, frame)?;
        let b = if op == BinOp::In {
            self.unordered(rhs, frame)?
        } else {
            self.boxed(rhs, frame)?
        };
        Ok(Ex::Bin(op, a, b))
    }

    fn quant_type(&self, var: &IrVar) -> Result<QuantType, Reason> {
        Ok(match &var.ty {
            PType::Machine => QuantType::Machine(None),
            PType::NamedMachine(id) => {
                let machine = &self.core.machines[id.0 as usize];
                if machine.kind != MachineKind::Machine {
                    return Err(format!(
                        "it quantifies over the spec `{0}`; write `{0}` itself, there is only one",
                        machine.name
                    ));
                }
                QuantType::Machine(Some(id.0))
            }
            PType::Event => QuantType::Message(None),
            PType::EventInstance(id) => QuantType::Message(Some(self.event(*id)?)),
            PType::Interface(_) | PType::EventSet(_) => {
                return Err(format!(
                    "`{}` ranges over an interface or a set of events; name a machine or write \
                     `machine`",
                    var.name
                ));
            }
            ty => QuantType::Value(ty.clone()),
        })
    }

    fn pure(&mut self, id: PureId) -> Result<usize, Reason> {
        if let Some(known) = self.pure_index.get(&id) {
            return known.clone();
        }
        let f = &self.core.pures[id.0 as usize];
        let open = self.core.funs.len() as FuncId + id.0;
        let in_test = (self.code.plans[self.plan_idx].defines.iter())
            .filter(|(name, _)| *name == open)
            .map(|&(_, fun)| (fun, 0));
        let by_driver = (self.of_driver.iter())
            .filter(|(name, _, _)| *name == open)
            .map(|&(_, fun, captured)| (fun, captured));
        let definitions: Vec<(FuncId, u16)> = match f.body {
            Some(_) => Vec::new(),
            None => in_test.chain(by_driver.clone()).collect(),
        };
        if f.body.is_none() && definitions.is_empty() {
            let reason = format!(
                "it uses `{}`, which neither the test nor its driver defines",
                f.name
            );
            self.pure_index.insert(id, Err(reason.clone()));
            return Err(reason);
        }
        // The index is known before the body, so that the function can call itself.
        let index = self.pures.len();
        self.pure_index.insert(id, Ok(index));
        self.pures.push(Body {
            name: f.name.clone(),
            is_const: f.is_const,
            open: (by_driver.count() > 0).then_some(open),
            ex: Ex::Const(CodeConst::Null),
            slots: Vec::new(),
        });
        let mut frame = Frame::default();
        for &p in &f.params {
            frame.add(self.var(p));
        }
        let ex = match &f.body {
            Some(body) => self.expr(body, &mut frame),
            None => self.definitions(open, &definitions, &mut frame),
        };
        match ex {
            Ok(ex) => {
                self.pures[index].ex = ex;
                self.pures[index].slots = frame.names;
                Ok(index)
            }
            Err(reason) => {
                self.pure_index.insert(id, Err(reason.clone()));
                self.failed.insert(index, reason.clone());
                Err(reason)
            }
        }
    }

    /// The value of an open function. A driver can have more than one definition for it, of which
    /// it uses one.
    fn definitions(
        &mut self,
        open: FuncId,
        all: &[(FuncId, u16)],
        frame: &mut Frame,
    ) -> Result<Ex, Reason> {
        let mut result = None;
        for &(fun, captured) in all {
            let definition = &self.core.funs[fun as usize];
            let (captured, own) = definition.params.split_at(captured as usize);
            for (place, &p) in captured.iter().enumerate() {
                let value = Ex::Captured(open, place as u16, self.var(p).name.clone());
                self.captured.insert(p, value);
            }
            for (slot, &p) in own.iter().enumerate() {
                frame.slot_of.insert(p, slot);
            }
            let Some(HirStmt::Return {
                value: Some(value), ..
            }) = definition.body.first()
            else {
                unreachable!("a definition returns a value");
            };
            let value = self.expr(value, frame)?;
            result = Some(match result {
                None => value,
                Some(others) => {
                    let this_one = Ex::DefinedBy(open, fun);
                    Ex::If(Box::new([this_one, value, others]))
                }
            });
        }
        Ok(result.expect("there is a definition"))
    }
}
