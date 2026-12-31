//! Finds variables that the program may read before it gives them a value.
//!
//! A machine, an event and `any` have no default value, and neither does a tuple with one of them
//! inside. For a local variable, all ways through its function count. For a field, all ways through
//! the machine do: a state can use the field if each way into the state assigns it.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use p_diag::{Diagnostic, codes};
use p_span::Span;
use p_syntax::ast::{BinOp, MachineKind};

use crate::hir::{
    EVENT_NULL, EventId, FunId, FunRole, HirExpr, HirExprKind, HirLValue, HirLValueKind,
    HirMachine, HirState, HirStateAction, HirStmt, Program, QueryOver, StateId, VarId, VarRole,
};
use crate::ty::{PType, format_type};

/// A variable that may have no value where the program reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnassignedVar {
    pub var: VarId,
    /// Where the program may read it too early, in the order of the source.
    pub reads: Vec<Span>,
    /// How a machine can get to the first of `reads` before the field has a value.
    pub way: Option<Way>,
}

/// A `goto` or `raise` that leaves an assignment out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Way {
    pub span: Span,
    pub to: Jump,
}

impl UnassignedVar {
    pub fn describe(&self, prog: &Program) -> Diagnostic {
        let var = &prog.vars[self.var.0 as usize];
        let name = &var.name;
        let ty = format_type(&var.ty, prog);
        let text = format!("'{name}' may have no value here");
        let mut d = Diagnostic::warning(self.reads[0], text)
            .with_code(codes::L_UNINIT_REF)
            .with_secondary(var.span, "declared here");
        let machine = var.owner_machine.map(|m| &prog.machines[m.0 as usize]);
        if let (Some(way), Some(m)) = (self.way, machine) {
            let text = match way.to {
                Jump::Goto(s) => {
                    let state = &m.states[s.0 as usize].name;
                    format!("this goes to '{state}' before '{name}' has a value")
                }
                Jump::Raise(_) => format!("this runs a handler before '{name}' has a value"),
            };
            d = d.with_secondary(way.span, text);
        }
        for &read in self.reads[1..].iter().take(3) {
            d = d.with_secondary(read, "also read here");
        }
        let first = match (var.role, machine) {
            (VarRole::Field, Some(m)) if m.kind == MachineKind::Machine => format!(
                "assign it on every way that leads here, or make it a parameter of '{}'",
                m.name
            ),
            (VarRole::Field, _) => "assign it on every way that leads here".to_string(),
            _ => "give it a value where it is declared".to_string(),
        };
        d.with_help(format!(
            "{first}; if it can be without a value, its type is `option[{ty}]`"
        ))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Jump {
    Goto(StateId),
    /// `None` if the event is known only when the program runs.
    Raise(Option<EventId>),
}

/// Whether a variable of this type has a value from the start.
pub fn has_default(ty: &PType) -> bool {
    match ty {
        PType::Machine
        | PType::NamedMachine(_)
        | PType::Interface(_)
        | PType::Event
        | PType::EventSet(_)
        | PType::EventInstance(_)
        | PType::Any
        | PType::Data
        | PType::Foreign(_) => false,
        PType::Tuple(parts) => parts.iter().all(has_default),
        PType::NamedTuple(parts) => parts.iter().all(|(_, t)| has_default(t)),
        PType::Null
        | PType::Bool
        | PType::Int
        | PType::Float
        | PType::String
        | PType::Enum(_)
        | PType::Option(_)
        | PType::Seq(_)
        | PType::Set(_)
        | PType::Map(..)
        | PType::Error => true,
    }
}

/// All such variables of a program without errors, in the order of the source.
pub fn unassigned_vars(prog: &Program) -> Vec<UnassignedVar> {
    let machines = prog.machines.iter().filter(|m| !m.is_monitor());
    let mut finder = Finder {
        prog,
        sent: (machines.flat_map(|m| &m.can_send).copied())
            .chain([EVENT_NULL])
            .collect(),
        may_be_null: vars_that_may_be_null(prog),
        summaries: vec![Summary::default(); prog.funs.len()],
        found: BTreeMap::new(),
    };
    finder.summarize();
    for m in &prog.machines {
        finder.machine(m);
    }
    let mut found: Vec<UnassignedVar> = (finder.found.into_iter())
        .map(|(var, reads)| UnassignedVar {
            var,
            way: reads.values().next().copied().flatten(),
            reads: reads.into_keys().collect(),
        })
        .collect();
    found.sort_by_key(|v| v.reads[0]);
    found
}

type Vars = BTreeSet<VarId>;

/// What holds at a place of the program, however it got there.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Known {
    /// They have a value.
    assigned: Vars,
    /// An earlier place has read them without a value, so that this one adds nothing.
    reported: Vars,
}

impl Known {
    fn and_then(&self, later: &Known) -> Known {
        Known {
            assigned: &self.assigned | &later.assigned,
            reported: &self.reported | &later.reported,
        }
    }

    fn in_both(&self, other: &Known) -> Known {
        Known {
            assigned: &self.assigned & &other.assigned,
            reported: &self.reported & &other.reported,
        }
    }
}

/// Two ways lead to the same place. `None` stands for a place that nothing leads to.
fn join(a: Option<Known>, b: Option<Known>) -> Option<Known> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.in_both(&b)),
        (a, b) => a.or(b),
    }
}

/// What a function does to the fields, apart from what its caller has assigned before.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Summary {
    /// Where it returns; `None` if it never does.
    end: Option<Known>,
    /// Fields that it reads and has not assigned itself.
    reads: BTreeSet<(VarId, Span)>,
    /// Where it leaves the code that called it, too.
    jumps: BTreeMap<Way, Known>,
}

struct Finder<'a> {
    prog: &'a Program,
    /// What can arrive as a message. A state handles every other event only after a `raise`.
    sent: BTreeSet<EventId>,
    may_be_null: Vars,
    summaries: Vec<Summary>,
    found: BTreeMap<VarId, BTreeMap<Span, Option<Way>>>,
}

impl Finder<'_> {
    fn is_tracked(&self, var: VarId) -> bool {
        let v = &self.prog.vars[var.0 as usize];
        matches!(v.role, VarRole::Field | VarRole::Local)
            && !has_default(&v.ty)
            && !self.may_be_null.contains(&var)
    }

    /// Functions can call each other in a circle. A function counts as one that never returns
    /// until some way through it is known to.
    fn summarize(&mut self) {
        let is_code = |f: &&crate::hir::HirFun| {
            !f.is_foreign && f.role != FunRole::ReceiveHandler && !f.role.is_test_code()
        };
        let funs: Vec<FunId> = self
            .prog
            .funs
            .iter()
            .filter(is_code)
            .map(|f| f.id)
            .collect();
        loop {
            let mut is_stable = true;
            // Most functions stand in front of the handlers that call them, or are called by few.
            for &fun in &funs {
                let summary = self.function(fun);
                let old = &mut self.summaries[fun.0 as usize];
                if *old != summary {
                    *old = summary;
                    is_stable = false;
                }
            }
            if is_stable {
                break;
            }
        }
        for &fun in &funs {
            for &(var, span) in &self.summaries[fun.0 as usize].reads {
                if self.prog.vars[var.0 as usize].role == VarRole::Local {
                    self.found.entry(var).or_default().insert(span, None);
                }
            }
        }
    }

    fn role(&self, var: VarId) -> VarRole {
        self.prog.vars[var.0 as usize].role
    }

    fn function(&self, fun: FunId) -> Summary {
        let mut code = Code {
            finder: self,
            out: Summary::default(),
            here: Some(Known::default()),
            loops: Vec::new(),
        };
        code.stmts(&self.prog.funs[fun.0 as usize].body);
        let mut out = code.out;
        out.end = join(out.end, code.here);
        // The variables of a function mean nothing to its caller.
        let is_field = |v: &VarId| self.role(*v) == VarRole::Field;
        for known in out.end.iter_mut().chain(out.jumps.values_mut()) {
            known.assigned.retain(is_field);
            known.reported.retain(is_field);
        }
        out
    }
}

/// Goes through the code of one function in the order in which it runs.
struct Code<'a> {
    finder: &'a Finder<'a>,
    out: Summary,
    /// `None` in code that never runs.
    here: Option<Known>,
    /// Where each `break` leaves the loops around this place.
    loops: Vec<Option<Known>>,
}

impl Code<'_> {
    fn assign(&mut self, var: VarId) {
        if let Some(here) = &mut self.here {
            here.assigned.insert(var);
        }
    }

    fn read(&mut self, var: VarId, span: Span) {
        if self.finder.is_tracked(var)
            && let Some(here) = &mut self.here
            && !here.assigned.contains(&var)
            && here.reported.insert(var)
        {
            self.out.reads.insert((var, span));
        }
    }

    fn jump(&mut self, span: Span, to: Jump) {
        if let Some(here) = self.here.take() {
            self.out.jumps.insert(Way { span, to }, here);
        }
    }

    fn call(&mut self, fun: FunId) {
        let Some(here) = self.here.clone() else {
            return;
        };
        let f = &self.finder.prog.funs[fun.0 as usize];
        if f.is_foreign {
            return;
        }
        let callee = &self.finder.summaries[fun.0 as usize];
        let is_missing = |(var, _): &&(VarId, Span)| {
            self.finder.role(*var) == VarRole::Field
                && !here.assigned.contains(var)
                && !here.reported.contains(var)
        };
        self.out
            .reads
            .extend(callee.reads.iter().filter(is_missing));
        for (&way, known) in &callee.jumps {
            let known = here.and_then(known);
            let joined = join(self.out.jumps.remove(&way), Some(known));
            self.out.jumps.extend(joined.map(|known| (way, known)));
        }
        self.here = callee.end.as_ref().map(|end| here.and_then(end));
    }

    fn exprs<'e>(&mut self, es: impl IntoIterator<Item = &'e HirExpr>) {
        es.into_iter().for_each(|e| self.expr(e));
    }

    /// Code that may not run, so that what it assigns does not count.
    fn maybe(&mut self, code: impl FnOnce(&mut Self)) {
        let before = self.here.clone();
        code(self);
        self.here = join(before, self.here.take());
    }

    fn expr(&mut self, e: &HirExpr) {
        match &e.kind {
            HirExprKind::Var(var) => self.read(*var, e.span),
            HirExprKind::Binary {
                op: BinOp::And | BinOp::Or | BinOp::Implies,
                lhs,
                rhs,
            } => {
                self.expr(lhs);
                self.maybe(|code| code.expr(rhs));
            }
            HirExprKind::If(parts) => {
                self.expr(&parts[0]);
                let before = self.here.clone();
                self.expr(&parts[1]);
                let first = std::mem::replace(&mut self.here, before);
                self.expr(&parts[2]);
                self.here = join(first, self.here.take());
            }
            HirExprKind::Query(q) => {
                match &q.over {
                    QueryOver::Collection(all) => self.expr(all),
                    QueryOver::Range(lo, hi) => self.exprs([lo, hi]),
                }
                self.maybe(|code| {
                    q.vars().for_each(|v| code.assign(v));
                    code.exprs(q.cond.iter().chain([&q.body]));
                });
            }
            HirExprKind::Call { fun, args } => {
                self.exprs(args);
                self.call(*fun);
            }
            _ => self.exprs(e.children()),
        }
    }

    /// Changes a part of a variable, or one element of a collection.
    fn change(&mut self, lhs: &HirLValue) {
        match &lhs.kind {
            HirLValueKind::Var(var) => self.read(*var, lhs.span),
            HirLValueKind::NamedField(base, ..) | HirLValueKind::TupleIndex(base, _) => {
                self.change(base);
            }
            HirLValueKind::Index(base, index) => {
                self.change(base);
                self.expr(index);
            }
            HirLValueKind::Error => {}
        }
    }

    fn stmts(&mut self, stmts: &[HirStmt]) {
        stmts.iter().for_each(|s| self.stmt(s));
    }

    fn stmt(&mut self, stmt: &HirStmt) {
        match stmt {
            HirStmt::Block(stmts, _) => self.stmts(stmts),
            HirStmt::Assign { lhs, rhs, .. } => {
                if let HirLValueKind::Var(var) = lhs.kind {
                    if is_null(rhs) {
                        // A declaration without a value: each time that a loop comes here, it is a
                        // new variable.
                        if let Some(here) = &mut self.here {
                            here.assigned.remove(&var);
                        }
                    } else {
                        self.expr(rhs);
                        self.assign(var);
                    }
                } else {
                    self.expr(rhs);
                    self.change(lhs);
                }
            }
            HirStmt::Insert {
                lhs, index, value, ..
            } => {
                self.exprs([index, value]);
                self.change(lhs);
            }
            HirStmt::Add { lhs, value: e, .. } | HirStmt::Remove { lhs, key: e, .. } => {
                self.expr(e);
                self.change(lhs);
            }
            HirStmt::Assert { cond, msg, .. } | HirStmt::Assume { cond, msg, .. } => {
                self.expr(cond);
                self.maybe(|code| code.exprs(msg));
                if matches!(cond.kind, HirExprKind::Bool(false)) {
                    self.here = None;
                }
            }
            HirStmt::Return { value, .. } => {
                self.exprs(value);
                self.out.end = join(self.out.end.take(), self.here.take());
            }
            HirStmt::Break(_) => {
                let here = self.here.take();
                if let Some(after) = self.loops.last_mut() {
                    *after = join(after.take(), here);
                }
            }
            HirStmt::Continue(_) => self.here = None,
            HirStmt::While { cond, body, .. } => {
                self.expr(cond);
                let is_endless = matches!(cond.kind, HirExprKind::Bool(true));
                let after = self.here.clone().filter(|_| !is_endless);
                self.body(body, after);
            }
            HirStmt::Foreach {
                item,
                collection,
                body,
                ..
            } => {
                self.expr(collection);
                let after = self.here.clone();
                self.assign(*item);
                self.body(body, after);
            }
            HirStmt::If {
                cond,
                then_branch,
                else_branch,
                ..
            } => {
                self.expr(cond);
                let before = self.here.clone();
                self.stmt(then_branch);
                let first = std::mem::replace(&mut self.here, before);
                else_branch.iter().for_each(|s| self.stmt(s));
                self.here = join(first, self.here.take());
            }
            HirStmt::FunCall { fun, args, .. } => {
                self.exprs(args);
                self.call(*fun);
            }
            HirStmt::Raise { event, args, span } => {
                self.expr(event);
                self.exprs(args);
                self.jump(*span, Jump::Raise(constant_event(event)));
            }
            HirStmt::Goto { target, args, span } => {
                self.exprs(args);
                self.jump(*span, Jump::Goto(*target));
            }
            HirStmt::Receive { cases, .. } => {
                let before = self.here.take();
                let mut after = None;
                let arrives = |e: &EventId| self.finder.sent.contains(e);
                for case in cases.iter().filter(|c| c.events.iter().any(arrives)) {
                    self.here = before.clone();
                    self.stmts(&self.finder.prog.funs[case.handler.0 as usize].body);
                    after = join(after, self.here.take());
                }
                self.here = after;
            }
            HirStmt::Define(_)
            | HirStmt::Print { .. }
            | HirStmt::Ctor { .. }
            | HirStmt::Send { .. }
            | HirStmt::Announce { .. }
            | HirStmt::Empty(_)
            | HirStmt::Error(_) => stmt.each_expr(&mut |e| self.expr(e)),
        }
    }

    /// The body of a loop. Code after the loop comes from `after` or from a `break`.
    fn body(&mut self, body: &HirStmt, after: Option<Known>) {
        self.loops.push(after);
        self.stmt(body);
        self.here = self.loops.pop().flatten();
    }
}

fn constant_event(e: &HirExpr) -> Option<EventId> {
    match &e.kind {
        HirExprKind::EventRef(event) => Some(*event),
        HirExprKind::Cast { expr, .. } => constant_event(expr),
        _ => None,
    }
}

/// The value of a variable without one. A program can write it too, until `null` is gone.
fn is_null(e: &HirExpr) -> bool {
    match &e.kind {
        HirExprKind::Null => true,
        HirExprKind::Default(ty) => !has_default(ty),
        HirExprKind::Cast { expr, .. } => is_null(expr),
        _ => false,
    }
}

/// A moment in the life of a machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Moment {
    Enter(StateId),
    /// Its entry code has ended, so it can take a message.
    Ready(StateId),
    Handle(StateId, EventId),
}

/// The ways in which one machine can go through its states.
struct Life<'a> {
    m: &'a HirMachine,
    summaries: &'a [Summary],
    /// What can arrive from outside.
    arrives: &'a BTreeSet<EventId>,
    /// What has a value in a new machine.
    initial: Vars,
    at: BTreeMap<Moment, Vars>,
    /// From where it gets to a moment, and with what `goto` or `raise`, if any. Each with what has
    /// a value then.
    arrivals: BTreeMap<Moment, BTreeMap<(Moment, Option<Way>), Vars>>,
    pending: Vec<Moment>,
    /// Set in the last round, which looks for reads without a value.
    reads: Option<BTreeMap<(VarId, Span), Moment>>,
}

impl Finder<'_> {
    fn machine(&mut self, m: &HirMachine) {
        let Some(start) = m.start_state else {
            return;
        };
        let has_value = |v: &VarId| self.prog.vars[v.0 as usize].init.is_some();
        let fields = m
            .vars
            .iter()
            .filter(|v| m.params.contains(v) || has_value(v));
        let initial: Vars = fields.copied().collect();
        let mut life = Life {
            m,
            summaries: &self.summaries,
            arrives: if m.is_monitor() {
                &m.observes
            } else {
                &self.sent
            },
            initial: initial.clone(),
            at: BTreeMap::new(),
            arrivals: BTreeMap::new(),
            pending: Vec::new(),
            reads: None,
        };
        life.reach(Moment::Enter(start), initial, None, Moment::Enter(start));
        while let Some(moment) = life.pending.pop() {
            life.go_on(moment);
        }
        life.reads = Some(BTreeMap::new());
        for moment in life.at.keys().copied().collect::<Vec<_>>() {
            life.go_on(moment);
        }
        for (&(var, span), &moment) in life.reads.iter().flatten() {
            let way = life.way_without(var, moment);
            self.found.entry(var).or_default().insert(span, way);
        }
    }
}

impl Life<'_> {
    fn state(&self, id: StateId) -> &HirState {
        &self.m.states[id.0 as usize]
    }

    fn reach(&mut self, moment: Moment, vars: Vars, way: Option<Way>, from: Moment) {
        if self.reads.is_some() {
            return;
        }
        let arrivals = self.arrivals.entry(moment).or_default();
        arrivals.insert((from, way), vars.clone());
        let vars = match self.at.get(&moment) {
            Some(old) if old.is_subset(&vars) => return,
            Some(old) => old & &vars,
            None => vars,
        };
        self.at.insert(moment, vars);
        self.pending.push(moment);
    }

    fn go_on(&mut self, moment: Moment) {
        let vars = self.at[&moment].clone();
        match moment {
            Moment::Enter(s) => {
                let entry = self.state(s).entry;
                let end = self.run(moment, s, entry, vars);
                self.reach_after(Moment::Ready(s), end, moment);
            }
            Moment::Ready(s) => {
                let state = self.state(s);
                let events = state.handlers.keys().copied();
                let events: Vec<EventId> = events.filter(|e| self.arrives.contains(e)).collect();
                let actions: Vec<_> = state.actions.iter().map(|a| (a.when, a.body)).collect();
                for event in events {
                    self.reach(Moment::Handle(s, event), vars.clone(), None, moment);
                }
                // An action may never run, so what it assigns does not count.
                for (when, body) in actions {
                    self.run(moment, s, when, vars.clone());
                    self.run(moment, s, Some(body), vars.clone());
                }
            }
            Moment::Handle(s, event) => match self.state(s).handlers[&event] {
                HirStateAction::Do { handler, .. } => {
                    let end = self.run(moment, s, Some(handler), vars);
                    self.reach_after(Moment::Ready(s), end, moment);
                }
                HirStateAction::Goto {
                    target,
                    transition_fn,
                    span,
                } => {
                    let to = Jump::Goto(target);
                    self.leave(moment, s, Way { span, to }, transition_fn, vars);
                }
                HirStateAction::Ignore(_) => self.reach(Moment::Ready(s), vars, None, moment),
                HirStateAction::Defer(_) => {}
            },
        }
    }

    fn reach_after(&mut self, moment: Moment, end: Option<Vars>, from: Moment) {
        if let Some(vars) = end {
            self.reach(moment, vars, None, from);
        }
    }

    /// Runs code in state `s`. The result is what has a value at its end, if it gets there.
    fn run(&mut self, now: Moment, s: StateId, fun: Option<FunId>, vars: Vars) -> Option<Vars> {
        let Some(fun) = fun else {
            return Some(vars);
        };
        let all = self.summaries;
        let summary = &all[fun.0 as usize];
        if let Some(reads) = &mut self.reads {
            let is_missing =
                |(var, _): &&(VarId, Span)| self.m.vars.contains(var) && !vars.contains(var);
            for &read in summary.reads.iter().filter(is_missing) {
                reads.entry(read).or_insert(now);
            }
        }
        for (&way, known) in &summary.jumps {
            let vars = &vars | &known.assigned;
            match way.to {
                Jump::Goto(_) => self.leave(now, s, way, None, vars),
                Jump::Raise(event) => {
                    let handlers = self.state(s).handlers.keys().copied();
                    let raised: Vec<EventId> = match event {
                        Some(event) => handlers.filter(|e| *e == event).collect(),
                        None => handlers.collect(),
                    };
                    for event in raised {
                        self.reach(Moment::Handle(s, event), vars.clone(), Some(way), now);
                    }
                }
            }
        }
        summary.end.as_ref().map(|end| &vars | &end.assigned)
    }

    /// Goes from `s` to another state: exit code, the code of the transition, entry code.
    fn leave(&mut self, now: Moment, s: StateId, way: Way, with: Option<FunId>, vars: Vars) {
        let Jump::Goto(target) = way.to else {
            return;
        };
        let exit = self.state(s).exit;
        let end = (self.run(now, s, exit, vars)).and_then(|vars| self.run(now, s, with, vars));
        if let Some(vars) = end {
            self.reach(Moment::Enter(target), vars, Some(way), now);
        }
    }

    /// The last `goto` or `raise` on some way to `moment` without a value for `var`.
    fn way_without(&self, var: VarId, moment: Moment) -> Option<Way> {
        let mut seen = BTreeSet::from([moment]);
        let mut pending = VecDeque::from([moment]);
        while let Some(moment) = pending.pop_front() {
            if Some(moment) == self.m.start_state.map(Moment::Enter) && !self.initial.contains(&var)
            {
                return None;
            }
            let arrivals = self.arrivals[&moment].iter();
            let without = arrivals.filter(|(_, vars)| !vars.contains(&var));
            let without: Vec<(Moment, Option<Way>)> = without.map(|(&from, _)| from).collect();
            if let Some(way) = without.iter().filter_map(|(_, way)| *way).min() {
                return Some(way);
            }
            pending.extend(
                without
                    .iter()
                    .map(|(from, _)| *from)
                    .filter(|m| seen.insert(*m)),
            );
        }
        None
    }
}

/// Variables that the program compares with `null`, so it knows that they may have no machine. They
/// become options once `null` is gone. Also fields that only an `init-condition` gives a value.
fn vars_that_may_be_null(prog: &Program) -> Vars {
    fn root(e: &HirExpr) -> Option<VarId> {
        match &e.kind {
            HirExprKind::Var(var) | HirExprKind::MachineFieldAccess { var, .. } => Some(*var),
            HirExprKind::Cast { expr: e, .. }
            | HirExprKind::FieldAccess { base: e, .. }
            | HirExprKind::TupleAccess { base: e, .. } => root(e),
            _ => None,
        }
    }
    fn compared(e: &HirExpr, out: &mut Vars) {
        if let HirExprKind::Binary { op, lhs, rhs } = &e.kind
            && matches!(op, BinOp::Eq | BinOp::Ne)
        {
            for (a, b) in [(lhs, rhs), (rhs, lhs)] {
                out.extend(root(a).filter(|_| is_null(b)));
            }
        }
        e.children().iter().for_each(|x| compared(x, out));
    }
    fn fields(e: &HirExpr, out: &mut Vars) {
        if let HirExprKind::MachineFieldAccess { var, .. } = e.kind {
            out.insert(var);
        }
        e.children().iter().for_each(|x| fields(x, out));
    }
    let mut out = Vars::new();
    prog.verif
        .inits
        .iter()
        .for_each(|i| fields(&i.body, &mut out));
    let assigned = crate::effects::assigned_vars(prog);
    out.retain(|v| !assigned.contains(v));
    for s in prog.funs.iter().flat_map(|f| &f.body) {
        s.each_expr(&mut |e| compared(e, &mut out));
    }
    out
}
