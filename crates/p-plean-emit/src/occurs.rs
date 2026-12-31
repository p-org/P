//! The events that cannot occur in the proof. PLean starts without messages, so an event that no
//! machine sends, or that only code nothing leads to sends, is never delivered: the proof then
//! covers only runs without it.

use crate::checks::children;
use p_ir::CoreProgram;
use p_ir::p_sema::MachineKind;
use p_ir::p_sema::hir::{
    EventId, FunId, HirExpr, HirExprKind, HirLValue, HirLValueKind, HirStateAction, HirStmt,
    MachineId, StateId,
};
use std::collections::BTreeSet;

/// What can happen, as far as the machines' code shows (never less than what can).
#[derive(Default, PartialEq, Eq, Clone)]
struct Reach {
    /// Sent to some machine.
    sent: BTreeSet<EventId>,
    /// Raised by a machine.
    raised: BTreeSet<(MachineId, EventId)>,
    states: BTreeSet<(MachineId, StateId)>,
    /// A machine sends or raises an event that the code does not name.
    any: bool,
}

impl Reach {
    fn takes(&self, m: MachineId, e: EventId) -> bool {
        self.any || self.sent.contains(&e) || self.raised.contains(&(m, e))
    }
}

/// The events that a machine handles or receives, but that can never occur.
pub(crate) fn never_occurring(core: &CoreProgram) -> Vec<EventId> {
    let mut reach = Reach::default();
    // Any number of machines of every kind can exist at the start.
    for m in core.machines.iter() {
        if m.kind == MachineKind::Machine {
            reach.states.extend(m.start_state.map(|s| (m.id, s)));
        }
    }
    loop {
        let mut next = reach.clone();
        for m in core.machines.iter() {
            let mut run = Run {
                core,
                machine: m.id,
                known: &reach,
                next: &mut next,
                seen: BTreeSet::new(),
            };
            for s in (m.states.iter()).filter(|s| reach.states.contains(&(m.id, s.id))) {
                s.entry.iter().chain(&s.exit).for_each(|f| run.fun(*f));
                for (e, action) in &s.handlers {
                    if reach.takes(m.id, *e) {
                        run.action(action);
                    }
                }
            }
        }
        if next == reach {
            break;
        }
        reach = next;
    }

    let mut taken = BTreeSet::new();
    for m in (core.machines.iter()).filter(|m| m.kind == MachineKind::Machine) {
        for (e, action) in m.states.iter().flat_map(|s| &s.handlers) {
            if matches!(
                action,
                HirStateAction::Do { .. } | HirStateAction::Goto { .. }
            ) && !reach.takes(m.id, *e)
            {
                taken.insert(*e);
            }
        }
        for f in (core.funs.iter()).filter(|f| f.owner == Some(m.id)) {
            each_stmt(&f.body, &mut |s| {
                if let HirStmt::Receive { cases, .. } = s {
                    let events = cases.iter().flat_map(|c| &c.events);
                    taken.extend(events.filter(|e| !reach.takes(m.id, **e)));
                }
            });
        }
    }
    taken.retain(|e| {
        !reach.sent.contains(e) && core.events.get(e.0 as usize).is_some_and(|e| !e.is_builtin)
    });
    taken.into_iter().collect()
}

/// The code that one machine can run, given what is `known` to happen.
struct Run<'a> {
    core: &'a CoreProgram,
    machine: MachineId,
    known: &'a Reach,
    next: &'a mut Reach,
    seen: BTreeSet<FunId>,
}

impl Run<'_> {
    fn action(&mut self, action: &HirStateAction) {
        match action {
            HirStateAction::Do { handler, .. } => self.fun(*handler),
            HirStateAction::Goto {
                target,
                transition_fn,
                ..
            } => {
                self.next.states.insert((self.machine, *target));
                transition_fn.iter().for_each(|f| self.fun(*f));
            }
            HirStateAction::Defer(_) | HirStateAction::Ignore(_) => {}
        }
    }

    fn fun(&mut self, f: FunId) {
        let Some(fun) = self.core.funs.get(f.0 as usize) else {
            return;
        };
        if self.seen.insert(f) {
            each_stmt(&fun.body, &mut |s| self.stmt(s));
        }
    }

    fn stmt(&mut self, s: &HirStmt) {
        exprs(s).into_iter().for_each(|e| self.calls(e));
        match s {
            HirStmt::FunCall { fun, .. } => self.fun(*fun),
            HirStmt::Goto { target, .. } => {
                self.next.states.insert((self.machine, *target));
            }
            HirStmt::Send { event, .. } => match event.kind {
                HirExprKind::EventRef(e) => {
                    self.next.sent.insert(e);
                }
                _ => self.next.any = true,
            },
            HirStmt::Raise { event, .. } => match event.kind {
                HirExprKind::EventRef(e) => {
                    self.next.raised.insert((self.machine, e));
                }
                _ => self.next.any = true,
            },
            HirStmt::Receive { cases, .. } => {
                for c in cases {
                    if c.events.iter().any(|e| self.known.takes(self.machine, *e)) {
                        self.fun(c.handler);
                    }
                }
            }
            _ => {}
        }
    }

    fn calls(&mut self, e: &HirExpr) {
        if let HirExprKind::Call { fun, .. } = &e.kind {
            self.fun(*fun);
        }
        children(e).into_iter().for_each(|x| self.calls(x));
    }
}

/// `f` on every statement of `stmts`, also inside other statements.
fn each_stmt(stmts: &[HirStmt], f: &mut dyn FnMut(&HirStmt)) {
    crate::specs::visit(stmts, &mut |s| f(s));
}

/// The expressions of `s` itself, without those of the statements inside it.
fn exprs(s: &HirStmt) -> Vec<&HirExpr> {
    let mut lhs = match s {
        HirStmt::Assign { lhs, .. }
        | HirStmt::Insert { lhs, .. }
        | HirStmt::Add { lhs, .. }
        | HirStmt::Remove { lhs, .. } => indices(lhs),
        _ => Vec::new(),
    };
    let rest: Vec<&HirExpr> = match s {
        HirStmt::Assert { cond, msg, .. } | HirStmt::Assume { cond, msg, .. } => {
            std::iter::once(cond).chain(msg).collect()
        }
        HirStmt::Print { msg, .. } => vec![msg],
        HirStmt::Define(d) => d.captured.iter().collect(),
        HirStmt::Return { value, .. } => value.iter().collect(),
        HirStmt::Assign { rhs, .. } => vec![rhs],
        HirStmt::Insert { index, value, .. } => vec![index, value],
        HirStmt::Add { value, .. } => vec![value],
        HirStmt::Remove { key, .. } => vec![key],
        HirStmt::While { cond, .. } | HirStmt::If { cond, .. } => vec![cond],
        HirStmt::Foreach { collection, .. } => vec![collection],
        HirStmt::Ctor { args, .. } | HirStmt::FunCall { args, .. } | HirStmt::Goto { args, .. } => {
            args.iter().collect()
        }
        HirStmt::Raise { event, args, .. } | HirStmt::Announce { event, args, .. } => {
            std::iter::once(event).chain(args).collect()
        }
        HirStmt::Send {
            target,
            event,
            args,
            ..
        } => [target, event].into_iter().chain(args).collect(),
        HirStmt::Block(..)
        | HirStmt::Receive { .. }
        | HirStmt::Break(_)
        | HirStmt::Continue(_)
        | HirStmt::Empty(_)
        | HirStmt::Error(_) => Vec::new(),
    };
    lhs.extend(rest);
    lhs
}

fn indices(lv: &HirLValue) -> Vec<&HirExpr> {
    match &lv.kind {
        HirLValueKind::NamedField(base, ..) | HirLValueKind::TupleIndex(base, _) => indices(base),
        HirLValueKind::Index(base, index) => {
            let mut all = indices(base);
            all.push(index);
            all
        }
        HirLValueKind::Var(_) | HirLValueKind::Error => Vec::new(),
    }
}
