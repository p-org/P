//! Decides which values a quantified variable has to take.
//!
//! `forall (k: int) :: k in m.log ==> P(k)` is checked for the elements of `m.log`: for any other
//! `k` the body is true. In general, [`Analysis::range`] looks for a set that contains every
//! value for which the body can have the result that matters (`false` for `forall`, `true` for
//! `exists`) or can fail. If it finds none, the property is not checked.
//!
//! For messages, the same question decides whether the past matters: if the body is true for
//! every message that no longer waits in a buffer, only those that wait are looked at.

use std::cell::Cell;

use p_ir::p_sema::hir::{CollectionOp, QueryOp};
use p_ir::p_sema::ty::PType;
use p_ir::p_sema::{BinOp, CastKind};
use smol_str::SmolStr;

use super::lower::Reason;
use super::{Binder, Body, Domain, Ex, Over, Plan, Quant, QuantType, QuantVar, Range};
use crate::code::{CODE_EVENT_NULL, Code, CodeConst};

/// How deep and how often to follow calls for one property. Beyond that, nothing is known about
/// an expression.
const MAX_DEPTH: usize = 12;
const MAX_CALLS: usize = 100_000;

pub(super) struct Analysis<'a> {
    pures: &'a [Body],
    code: &'a Code,
    calls_left: Cell<usize>,
}

/// The variables around an expression.
struct Scope<'a> {
    names: &'a [SmolStr],
    /// Those that hold a machine.
    machines: Slots,
}

impl<'a> Scope<'a> {
    fn new(names: &'a [SmolStr]) -> Self {
        Self {
            names,
            machines: Slots::none(names.len()),
        }
    }

    fn inside(&self, q: &Quant) -> Self {
        Self {
            names: self.names,
            machines: self.machines.with_machines_of(q),
        }
    }
}

/// What is known about the message in one variable.
#[derive(Clone, Copy)]
struct Message {
    slot: usize,
    event: u32,
    /// It no longer waits in a buffer.
    left: bool,
}

/// What an expression is, as far as that can be told without a state.
#[derive(Clone, Copy)]
struct Known {
    value: Option<bool>,
    can_fail: bool,
}

/// A set of variables.
#[derive(Clone)]
struct Slots(Vec<bool>);

impl Slots {
    fn none(len: usize) -> Self {
        Self(vec![false; len])
    }

    fn has(&self, slot: usize) -> bool {
        self.0.get(slot).copied().unwrap_or(false)
    }

    fn with(&self, slot: usize) -> Self {
        self.set(slot, true)
    }

    fn without(&self, slot: usize) -> Self {
        self.set(slot, false)
    }

    fn with_machines_of(&self, q: &Quant) -> Self {
        (q.vars.iter())
            .filter(|v| matches!(v.ty, QuantType::Machine(_)))
            .fold(self.clone(), |all, v| all.with(v.slot))
    }

    /// Of the parameters of a function, those whose argument is one of these variables.
    fn as_params(&self, args: &[Ex], len: usize) -> Self {
        let mut inner = Self::none(len);
        for (i, a) in args.iter().enumerate() {
            inner.0[i] = matches!(a, Ex::Local(s) if self.has(*s));
        }
        inner
    }

    fn set(&self, slot: usize, to: bool) -> Self {
        let mut out = self.clone();
        if out.0.len() <= slot {
            out.0.resize(slot + 1, false);
        }
        out.0[slot] = to;
        out
    }

    fn occur_in(&self, ex: &Ex) -> bool {
        if let Ex::Local(slot) = ex {
            return self.has(*slot);
        }
        let mut found = false;
        ex.each_child(&mut |c| found = found || self.occur_in(c));
        found
    }
}

fn is(ex: &Ex, slot: usize) -> bool {
    matches!(ex, Ex::Local(s) if *s == slot)
}

/// If `ex` is a call with the variable as argument, the function with each parameter that stands
/// for it, except those in `seen`.
fn passed_to(ex: &Ex, slot: usize, seen: &mut Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    let Ex::Call(f, args) = ex else {
        return Vec::new();
    };
    let new: Vec<_> = (args.iter().enumerate())
        .filter(|(_, a)| is(a, slot))
        .map(|(param, _)| (*f, param))
        .filter(|p| !seen.contains(p))
        .collect();
    seen.extend(&new);
    new
}

fn is_null(ex: &Ex) -> bool {
    matches!(ex, Ex::Const(CodeConst::Null))
}

impl<'a> Analysis<'a> {
    pub(super) fn new(pures: &'a [Body], code: &'a Code) -> Self {
        Self {
            pures,
            code,
            calls_left: Cell::new(MAX_CALLS),
        }
    }

    /// Whether to look into a function at this depth.
    fn may_call(&self, depth: usize) -> bool {
        let left = self.calls_left.get();
        self.calls_left.set(left.saturating_sub(1));
        depth < MAX_DEPTH && left > 0
    }

    /// Finds out how to evaluate each quantifier in `body`.
    pub(super) fn plan(&self, body: &Body, plans: &mut [Option<Plan>]) -> Result<(), Reason> {
        self.calls_left.set(MAX_CALLS);
        self.plan_in(&body.ex, &Scope::new(&body.slots), plans)
    }

    fn plan_in(&self, ex: &Ex, scope: &Scope, plans: &mut [Option<Plan>]) -> Result<(), Reason> {
        if let Ex::Quant(q) = ex {
            let scope = scope.inside(q);
            plans[q.id] = Some(Plan {
                binders: self.binders(q, &Slots::none(scope.names.len()), &scope, 0)?,
                can_fail: self.can_fail(&q.body, &scope.machines, 0),
            });
            return self.plan_in(&q.body, &scope, plans);
        }
        let mut result = Ok(());
        ex.each_child(&mut |c| {
            if result.is_ok() {
                result = self.plan_in(c, scope, plans);
            }
        });
        result
    }

    /// The variables of `q` with their domains, in an order in which each domain depends only on
    /// earlier ones. `open` are other variables that have no value yet, and `scope` is that of the
    /// body.
    fn binders(
        &self,
        q: &Quant,
        open: &Slots,
        scope: &Scope,
        depth: usize,
    ) -> Result<Vec<Binder>, Reason> {
        let mut open = open.clone();
        for v in &q.vars {
            open = open.with(v.slot);
        }
        let mut done = Vec::new();
        let mut rest = Vec::new();
        for v in &q.vars {
            match self.plain_domain(v, q, scope) {
                Some(domain) if !matches!(domain, Domain::Subsets(_)) => {
                    open = open.without(v.slot);
                    done.push(Binder {
                        slot: v.slot,
                        domain,
                    });
                }
                plain => rest.push((v, plain)),
            }
        }
        while !rest.is_empty() {
            let limited = rest.iter().enumerate().find_map(|(i, (v, _))| {
                let others = open.without(v.slot);
                self.range(&q.body, !q.forall, v.slot, &others, scope, depth)
                    .filter(|r| matches!(v.ty, QuantType::Value(PType::Int)) || !r.is_interval())
                    .map(|range| (i, Domain::Limited(range)))
            });
            // Trying all subsets is the last resort: there can be very many.
            let found = limited.or_else(|| {
                (rest.iter().enumerate()).find_map(|(i, (_, plain))| plain.clone().map(|d| (i, d)))
            });
            let Some((i, domain)) = found else {
                let name = &scope.names[rest[0].0.slot];
                return Err(format!(
                    "`{name}` can have too many values. Limit it in the condition, as in \
                     `forall ({name}: ..) :: {name} in s ==> ..`"
                ));
            };
            let (v, _) = rest.remove(i);
            open = open.without(v.slot);
            done.push(Binder {
                slot: v.slot,
                domain,
            });
        }
        Ok(done)
    }

    /// The domain of a variable whose values can be listed without looking at the body.
    fn plain_domain(&self, v: &QuantVar, q: &Quant, scope: &Scope) -> Option<Domain> {
        match &v.ty {
            QuantType::Machine(kind) => {
                let mut needs = Vec::new();
                if kind.is_some() {
                    self.fields_needed(&q.body, v.slot, &mut needs, &mut Vec::new());
                }
                needs.sort_unstable();
                needs.dedup();
                Some(Domain::Machines { kind: *kind, needs })
            }
            QuantType::Message(event) => {
                let events = match event {
                    Some(event) => vec![*event],
                    None => (self.code.events.iter().map(|e| e.id))
                        .filter(|&id| id != CODE_EVENT_NULL)
                        .collect(),
                };
                let ordered = self.compares_order(&q.body, v.slot);
                let vacuous = |event: u32, left: bool| {
                    let message = Message {
                        slot: v.slot,
                        event,
                        left,
                    };
                    let known = self.known(&q.body, Some(message), &scope.machines, 0);
                    known.value == Some(q.forall) && !known.can_fail
                };
                Some(Domain::Messages(
                    (events.into_iter())
                        .filter(|&event| !vacuous(event, false))
                        .map(|event| (event, !ordered && vacuous(event, true)))
                        .collect(),
                ))
            }
            QuantType::Value(ty) => self.listed(ty),
        }
    }

    fn listed(&self, ty: &PType) -> Option<Domain> {
        match ty {
            PType::Bool => Some(Domain::Listed(vec![
                CodeConst::Bool(false),
                CodeConst::Bool(true),
            ])),
            PType::Enum(id) => Some(Domain::Listed(
                (self.code.enums[id.0 as usize].elements.iter())
                    .map(|(_, v)| CodeConst::Enum(id.0, *v))
                    .collect(),
            )),
            PType::Set(of) => {
                let of = match &**of {
                    PType::Machine => Domain::Machines {
                        kind: None,
                        needs: Vec::new(),
                    },
                    PType::NamedMachine(id) => Domain::Machines {
                        kind: Some(id.0),
                        needs: Vec::new(),
                    },
                    of => match self.listed(of)? {
                        listed @ Domain::Listed(_) => listed,
                        _ => return None,
                    },
                };
                Some(Domain::Subsets(Box::new(of)))
            }
            _ => None,
        }
    }

    // ---- Facts about expressions ----

    /// Whether `ex` can fail to have a value. `sure` are variables that hold a machine.
    fn can_fail(&self, ex: &Ex, sure: &Slots, depth: usize) -> bool {
        let here = match ex {
            Ex::MachineField { base, .. } => !matches!(&**base, Ex::Local(s) if sure.has(*s)),
            Ex::Index(_, _)
            | Ex::Collection(
                CollectionOp::Last
                | CollectionOp::Value
                | CollectionOp::Slice
                | CollectionOp::Least
                | CollectionOp::Greatest,
                _,
                _,
            ) => true,
            // Two keys can be equal.
            Ex::Collection(CollectionOp::Literal, PType::Map(_, _), parts) => parts.len() > 2,
            Ex::Bin(BinOp::Div | BinOp::Mod, _, by) => {
                !matches!(&**by, Ex::Const(CodeConst::Int(n)) if *n != 0)
            }
            Ex::Cast(_, kind, ty) => {
                *kind == CastKind::As || !matches!(ty, PType::Int | PType::Float)
            }
            Ex::Call(f, args) => {
                let body = &self.pures[*f];
                let sure = sure.as_params(args, body.slots.len());
                !self.may_call(depth) || self.can_fail(&body.ex, &sure, depth + 1)
            }
            // The limits of a variable are parts of the body, so they need no look of their own.
            Ex::Quant(q) => return self.can_fail(&q.body, &sure.with_machines_of(q), depth),
            _ => false,
        };
        let mut found = here;
        ex.each_child(&mut |c| found = found || self.can_fail(c, sure, depth));
        found
    }

    /// Whether `ex` is true in every state.
    pub(super) fn is_always_true(&self, ex: &Ex) -> bool {
        self.calls_left.set(MAX_CALLS);
        let known = self.known(ex, None, &Slots::none(0), 0);
        known.value == Some(true) && !known.can_fail
    }

    /// The value of a condition if it is the same in every state, given what is known about one
    /// message.
    fn known(&self, ex: &Ex, message: Option<Message>, machines: &Slots, depth: usize) -> Known {
        let about = |m: &Ex| message.filter(|k| is(m, k.slot));
        let safe = |value: Option<bool>| Known {
            value,
            can_fail: false,
        };
        match ex {
            Ex::Const(CodeConst::Bool(b)) => safe(Some(*b)),
            // Only messages that were sent are looked at, and never during a handler.
            Ex::Sent(_) => safe(Some(true)),
            Ex::Unsent(_) => safe(Some(false)),
            Ex::Inflight(m) => safe(about(m).filter(|k| k.left).map(|_| false)),
            Ex::IsEvent(m, event) if about(m).is_some() => {
                safe(about(m).map(|k| k.event == *event))
            }
            Ex::Not(a) => {
                let a = self.known(a, message, machines, depth);
                Known {
                    value: a.value.map(|v| !v),
                    ..a
                }
            }
            Ex::Bin(op @ (BinOp::And | BinOp::Or | BinOp::Implies), a, b) => {
                let a = self.known(a, message, machines, depth);
                // The value of `a` that decides the result, and that result.
                let (decides, result) = match op {
                    BinOp::And => (false, false),
                    BinOp::Or => (true, true),
                    _ => (false, true),
                };
                if a.value == Some(decides) {
                    return Known {
                        value: Some(result),
                        ..a
                    };
                }
                let b = self.known(b, message, machines, depth);
                let value = match a.value {
                    Some(_) => b.value,
                    None => b.value.filter(|&v| v == result),
                };
                Known {
                    value,
                    can_fail: a.can_fail || b.can_fail,
                }
            }
            Ex::If(parts) => {
                let [c, a, b] = &**parts;
                let c = self.known(c, message, machines, depth);
                let value = |ex: &Ex| self.known(ex, message, machines, depth);
                let chosen = match c.value {
                    Some(true) => value(a),
                    Some(false) => value(b),
                    None => {
                        let (a, b) = (value(a), value(b));
                        Known {
                            value: a.value.filter(|_| a.value == b.value),
                            can_fail: a.can_fail || b.can_fail,
                        }
                    }
                };
                Known {
                    can_fail: c.can_fail || chosen.can_fail,
                    ..chosen
                }
            }
            Ex::Call(f, args) if self.may_call(depth) => {
                let inner = message.and_then(|k| {
                    let slot = args.iter().position(|a| is(a, k.slot))?;
                    Some(Message { slot, ..k })
                });
                let machines_inside = machines.as_params(args, self.pures[*f].slots.len());
                let body = self.known(&self.pures[*f].ex, inner, &machines_inside, depth + 1);
                Known {
                    // Two parameters can stand for the message; the second is not followed.
                    value: body.value,
                    can_fail: self.can_fail(ex, machines, depth),
                }
            }
            Ex::Quant(q) => {
                let inside = machines.with_machines_of(q);
                let body = self.known(&q.body, message, &inside, depth);
                Known {
                    // There may be nothing to quantify over.
                    value: body.value.filter(|&v| v == q.forall),
                    can_fail: self.can_fail(ex, machines, depth),
                }
            }
            Ex::Query(q) if q.op != QueryOp::Build => {
                let body = self.known(&q.body, message, machines, depth);
                Known {
                    value: body.value.filter(|&v| v == (q.op == QueryOp::All)),
                    can_fail: self.can_fail(ex, machines, depth),
                }
            }
            _ => Known {
                value: None,
                can_fail: self.can_fail(ex, machines, depth),
            },
        }
    }

    /// Whether the message in `slot` is compared by order (`a ≺ b`).
    pub(super) fn compares_order(&self, ex: &Ex, slot: usize) -> bool {
        self.used_by(
            ex,
            slot,
            &mut Vec::new(),
            &|ex, slot| matches!(ex, Ex::Before(a, b) if is(a, slot) || is(b, slot)),
        )
    }

    /// Whether it is compared by identity (`a == b`).
    pub(super) fn compares_identity(&self, ex: &Ex, slot: usize) -> bool {
        self.used_by(
            ex,
            slot,
            &mut Vec::new(),
            &|ex, slot| matches!(ex, Ex::SameMessage(a, b) if is(a, slot) || is(b, slot)),
        )
    }

    /// Whether something asks who sent it.
    pub(super) fn asks_for_sender(&self, ex: &Ex, slot: usize) -> bool {
        self.used_by(
            ex,
            slot,
            &mut Vec::new(),
            &|ex, slot| matches!(ex, Ex::SentBy(m, _) if is(m, slot)),
        )
    }

    /// `seen` are the functions, with the parameter, that were looked at already.
    fn used_by(
        &self,
        ex: &Ex,
        slot: usize,
        seen: &mut Vec<(usize, usize)>,
        test: &dyn Fn(&Ex, usize) -> bool,
    ) -> bool {
        let mut found = test(ex, slot);
        for (f, param) in passed_to(ex, slot, seen) {
            found = found || self.used_by(&self.pures[f].ex, param, seen, test);
        }
        ex.each_child(&mut |c| found = found || self.used_by(c, slot, seen, test));
        found
    }

    /// The fields of the machine in `slot` that have to have a value. A comparison with `null`
    /// or `default(M)` asks whether there is one, so it does not need it.
    fn fields_needed(
        &self,
        ex: &Ex,
        slot: usize,
        needs: &mut Vec<u16>,
        seen: &mut Vec<(usize, usize)>,
    ) {
        match ex {
            Ex::Bin(BinOp::Eq | BinOp::Ne, a, b) if is_null(a) || is_null(b) => {
                for side in [a, b] {
                    if !matches!(&**side, Ex::MachineField { base, .. } if is(base, slot)) {
                        self.fields_needed(side, slot, needs, seen);
                    }
                }
                return;
            }
            Ex::MachineField {
                base,
                field,
                always_set: false,
                ..
            } if is(base, slot) => needs.push(*field),
            _ => {}
        }
        for (f, param) in passed_to(ex, slot, seen) {
            self.fields_needed(&self.pures[f].ex, param, needs, seen);
        }
        ex.each_child(&mut |c| self.fields_needed(c, slot, needs, seen));
    }

    // ---- Ranges ----

    /// A set with every value of `slot` for which `ex` is `want` or fails, or `None` if no such
    /// set is found. The variables in `open` have no value yet, so the range cannot use them.
    fn range(
        &self,
        ex: &Ex,
        want: bool,
        slot: usize,
        open: &Slots,
        scope: &Scope,
        depth: usize,
    ) -> Option<Range> {
        let mut parts = Vec::new();
        conjuncts(ex, want, &mut parts);
        self.range_of_all(&parts, slot, open, scope, depth)
    }

    /// The same for the case that all `parts` have the given values. They are evaluated in this
    /// order, and only as long as they do.
    fn range_of_all(
        &self,
        parts: &[(&Ex, bool)],
        slot: usize,
        open: &Slots,
        scope: &Scope,
        depth: usize,
    ) -> Option<Range> {
        let hidden = open.with(slot);
        let fails = |ex: &Ex| self.can_fail(ex, &scope.machines, depth);
        let mut guards: Vec<(&Ex, bool)> = Vec::new();
        let (mut low, mut high) = (Vec::new(), Vec::new());
        // Earlier parts that depend on the variable: later ones may never be evaluated.
        let mut in_doubt = 0;
        let mut found = None;
        for &(part, want) in parts {
            if matches!(part, Ex::Const(CodeConst::Bool(b)) if *b != want) {
                found = Some(Range::Nothing);
                break;
            }
            if !hidden.occur_in(part) {
                if in_doubt > 0 && fails(part) {
                    return None;
                }
                guards.push((part, want));
                continue;
            }
            if let Some(range) = self.range_of_one(part, want, slot, open, scope, depth) {
                if in_doubt > 0 && self.range_can_fail(&range, scope, depth) {
                    return None;
                }
                found = Some(range);
                break;
            }
            let limit = bound(part, want, slot).filter(|(_, limit, _)| !hidden.occur_in(limit));
            if let Some((below, limit, adjust)) = limit {
                let (side, other) = if below {
                    (&mut high, low.len())
                } else {
                    (&mut low, high.len())
                };
                // Some integer passes any number of limits on the other side.
                if in_doubt > other && fails(limit) {
                    return None;
                }
                side.push((limit.clone(), adjust));
                if other > 0 {
                    found = Some(Range::Between(low, high));
                    break;
                }
            } else if fails(part) {
                return None;
            }
            in_doubt += 1;
        }
        let range = found?;
        Some(guards.into_iter().rev().fold(range, |inner, (g, want)| {
            Range::If(g.clone(), want, Box::new(inner))
        }))
    }

    fn range_of_one(
        &self,
        ex: &Ex,
        want: bool,
        slot: usize,
        open: &Slots,
        scope: &Scope,
        depth: usize,
    ) -> Option<Range> {
        let hidden = open.with(slot);
        match ex {
            Ex::Not(a) => self.range(a, !want, slot, open, scope, depth),
            Ex::Bin(BinOp::In, x, of) if want && is(x, slot) && !hidden.occur_in(of) => {
                Some(Range::ElementsOf((**of).clone()))
            }
            Ex::Bin(op @ (BinOp::Eq | BinOp::Ne), a, b) if want == (*op == BinOp::Eq) => {
                let value = if is(a, slot) {
                    b
                } else if is(b, slot) {
                    a
                } else {
                    return None;
                };
                (!hidden.occur_in(value)).then(|| Range::Only((**value).clone()))
            }
            // `a || b` and the like: `a` has the result, or it has not and `b` has it.
            Ex::Bin(op @ (BinOp::And | BinOp::Or | BinOp::Implies), a, b) => {
                let decides = *op == BinOp::Or;
                let first = self.range(a, decides, slot, open, scope, depth)?;
                let mut parts = Vec::new();
                conjuncts(a, !decides, &mut parts);
                conjuncts(b, want, &mut parts);
                let second = self.range_of_all(&parts, slot, open, scope, depth)?;
                Some(Range::AnyOf(vec![first, second]))
            }
            Ex::Call(f, args) if self.may_call(depth) => {
                let body = &self.pures[*f];
                let param = args.iter().position(|a| is(a, slot))?;
                let mut unknown = Slots::none(body.slots.len());
                let mut known = Vec::with_capacity(args.len());
                for (i, a) in args.iter().enumerate() {
                    let usable = i != param && !hidden.occur_in(a);
                    if !usable && i != param {
                        unknown = unknown.with(i);
                        if self.can_fail(a, &scope.machines, depth) {
                            return None;
                        }
                    }
                    known.push(usable.then(|| a.clone()));
                }
                let inner = Scope {
                    names: &body.slots,
                    machines: scope.machines.as_params(args, body.slots.len()),
                };
                let inner = self.range(&body.ex, want, param, &unknown, &inner, depth + 1)?;
                Some(Range::InCall(*f, known, Box::new(inner)))
            }
            // Like `(c && a) || (!c && b)`.
            Ex::If(parts) => {
                let [c, a, b] = &**parts;
                let one = |of_c: bool, value: &Ex| {
                    let mut parts = Vec::new();
                    conjuncts(c, of_c, &mut parts);
                    conjuncts(value, want, &mut parts);
                    self.range_of_all(&parts, slot, open, scope, depth)
                };
                Some(Range::AnyOf(vec![one(true, a)?, one(false, b)?]))
            }
            // `exists (m: M) :: x in m.s`: the elements for all `m` together. The other way
            // round there may be no `m`, and then every value counts.
            Ex::Quant(q) if q.forall != want && depth < MAX_DEPTH => {
                let scope = &scope.inside(q);
                let binders = self.binders(q, &hidden, scope, depth + 1).ok()?;
                let inner = self.range(&q.body, want, slot, open, scope, depth + 1)?;
                Some(Range::Over(binders, Box::new(inner)))
            }
            // The same for the elements of a collection.
            Ex::Query(q) if q.op.is_decided_by(want) && depth < MAX_DEPTH => {
                let mut unknown = false;
                q.over
                    .each(&mut |part| unknown = unknown || hidden.occur_in(part));
                if unknown {
                    return None;
                }
                let all = match &q.over {
                    Over::Elements(all) => Range::ElementsOf(all.clone()),
                    Over::Range(low, high) => {
                        Range::Between(vec![(low.clone(), 0)], vec![(high.clone(), -1)])
                    }
                };
                let mut binders = vec![Binder {
                    slot: q.item,
                    domain: Domain::Limited(all),
                }];
                if let (Some(value), Over::Elements(map)) = (q.value, &q.over) {
                    let of_the_key = Ex::Index(Box::new(map.clone()), Box::new(Ex::Local(q.item)));
                    binders.push(Binder {
                        slot: value,
                        domain: Domain::Limited(Range::Only(of_the_key)),
                    });
                }
                let inner = self.range(&q.body, want, slot, open, scope, depth + 1)?;
                Some(Range::Over(binders, Box::new(inner)))
            }
            _ => None,
        }
    }

    fn range_can_fail(&self, range: &Range, scope: &Scope, depth: usize) -> bool {
        let fails = |ex: &Ex| self.can_fail(ex, &scope.machines, depth);
        match range {
            Range::Nothing => false,
            Range::ElementsOf(ex) | Range::Only(ex) => fails(ex),
            Range::Between(low, high) => low.iter().chain(high).any(|(ex, _)| fails(ex)),
            Range::AnyOf(all) => all.iter().any(|r| self.range_can_fail(r, scope, depth)),
            Range::If(guard, _, inner) => fails(guard) || self.range_can_fail(inner, scope, depth),
            Range::InCall(_, args, _) if args.iter().flatten().any(fails) => true,
            // Their variables are other ones, about which nothing is known here.
            Range::InCall(_, _, inner) => {
                self.range_can_fail(inner, &Scope::new(scope.names), depth)
            }
            Range::Over(binders, inner) => {
                let scope = &Scope::new(scope.names);
                self.range_can_fail(inner, scope, depth)
                    || (binders.iter()).any(|b| match &b.domain {
                        Domain::Limited(range) => self.range_can_fail(range, scope, depth),
                        _ => false,
                    })
            }
        }
    }
}

impl Range {
    /// Uses `<` and the like, whose values can be listed only for integers.
    fn is_interval(&self) -> bool {
        match self {
            Range::Between(_, _) => true,
            Range::AnyOf(all) => all.iter().any(Self::is_interval),
            Range::If(_, _, inner) | Range::InCall(_, _, inner) | Range::Over(_, inner) => {
                inner.is_interval()
            }
            Range::Nothing | Range::ElementsOf(_) | Range::Only(_) => false,
        }
    }
}

/// Splits "`ex` has the value `want`" into conditions that all have to hold.
fn conjuncts<'e>(ex: &'e Ex, want: bool, out: &mut Vec<(&'e Ex, bool)>) {
    match ex {
        Ex::Not(a) => conjuncts(a, !want, out),
        Ex::Bin(BinOp::And, a, b) if want => {
            conjuncts(a, true, out);
            conjuncts(b, true, out);
        }
        Ex::Bin(BinOp::Or, a, b) if !want => {
            conjuncts(a, false, out);
            conjuncts(b, false, out);
        }
        Ex::Bin(BinOp::Implies, a, b) if !want => {
            conjuncts(a, true, out);
            conjuncts(b, false, out);
        }
        _ => out.push((ex, want)),
    }
}

/// Reads a comparison as a limit of the variable: whether it is the upper one, the expression,
/// and what to add to it.
fn bound(ex: &Ex, want: bool, slot: usize) -> Option<(bool, &Ex, i64)> {
    let Ex::Bin(op, a, b) = ex else { return None };
    let (mut op, limit) = if is(a, slot) {
        (*op, &**b)
    } else if is(b, slot) {
        let turned = match op {
            BinOp::Lt => BinOp::Gt,
            BinOp::Le => BinOp::Ge,
            BinOp::Gt => BinOp::Lt,
            BinOp::Ge => BinOp::Le,
            _ => return None,
        };
        (turned, &**a)
    } else {
        return None;
    };
    if !want {
        op = match op {
            BinOp::Lt => BinOp::Ge,
            BinOp::Le => BinOp::Gt,
            BinOp::Gt => BinOp::Le,
            BinOp::Ge => BinOp::Lt,
            _ => return None,
        };
    }
    match op {
        BinOp::Lt => Some((true, limit, -1)),
        BinOp::Le => Some((true, limit, 0)),
        BinOp::Gt => Some((false, limit, 1)),
        BinOp::Ge => Some((false, limit, 0)),
        _ => None,
    }
}
