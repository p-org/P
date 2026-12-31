//! Finds entry code that can lead back to its own state: `own(q)` in
//! `Docs/p4-rust/FORMAL_SEMANTICS.md`, A2 (rule 2.5b of `Docs/p4-rust/SEMANTICS.md`).

use std::collections::BTreeSet;

use p_sema::BinOp;
use p_sema::hir::{
    EventId, FunId, HirExpr, HirExprKind, HirLValue, HirLValueKind, HirStateAction, HirStmt,
    StateId,
};
use rustc_hash::FxHashMap;

use crate::{CoreProgram, IrMachine, IrState};

/// The states of `machine` whose entry code can lead back to the same state through `goto` and
/// `raise` alone, with no `receive` on the way.
///
/// After a `goto` to such a state the entry code is a segment of its own, because otherwise the
/// segment of the `goto` might never end. The result can contain too many states: every branch is
/// taken to be possible, and so is every handler for a `raise` of an event that is not a constant.
/// That is safe, since one more pause before entry code changes no result (Theorem 6 there).
pub fn looping_entry_states(core: &CoreProgram, machine: &IrMachine) -> BTreeSet<StateId> {
    let next: FxHashMap<StateId, BTreeSet<StateId>> = machine
        .states
        .iter()
        .map(|state| (state.id, Flow::from_entry(core, state)))
        .collect();
    let leads_back = |start: StateId| {
        let mut seen = BTreeSet::new();
        let mut todo = vec![start];
        while let Some(state) = todo.pop() {
            for &target in next.get(&state).into_iter().flatten() {
                if target == start {
                    return true;
                }
                if seen.insert(target) {
                    todo.push(target);
                }
            }
        }
        false
    };
    machine
        .states
        .iter()
        .map(|state| state.id)
        .filter(|&id| leads_back(id))
        .collect()
}

/// Follows the code that can run in one state before the first `receive`.
///
/// The methods return `true` if control can go past the given code without a `receive`.
struct Flow<'a> {
    core: &'a CoreProgram,
    state: &'a IrState,
    /// States that a `goto` can reach.
    targets: BTreeSet<StateId>,
    /// Functions already followed. One that is still being followed counts as passable.
    funs: FxHashMap<FunId, bool>,
    /// The current function has a `return` that can be reached.
    returns: bool,
}

impl<'a> Flow<'a> {
    /// The states that a `goto` can reach from the entry code of `state`.
    fn from_entry(core: &'a CoreProgram, state: &'a IrState) -> BTreeSet<StateId> {
        let mut flow = Self {
            core,
            state,
            targets: BTreeSet::new(),
            funs: FxHashMap::default(),
            returns: false,
        };
        if let Some(entry) = state.entry {
            flow.fun(entry);
        }
        flow.targets
    }

    fn fun(&mut self, id: FunId) -> bool {
        if let Some(&passable) = self.funs.get(&id) {
            return passable;
        }
        self.funs.insert(id, true);
        let core = self.core;
        let Some(fun) = core.funs.get(id.0 as usize) else {
            return true;
        };
        let outer_returns = std::mem::replace(&mut self.returns, false);
        let ends = self.stmts(&fun.body);
        let passable = ends || self.returns;
        self.returns = outer_returns;
        self.funs.insert(id, passable);
        passable
    }

    fn leave_for(&mut self, target: StateId, transition_fn: Option<FunId>) {
        if self.state.exit.is_none_or(|f| self.fun(f)) && transition_fn.is_none_or(|f| self.fun(f))
        {
            self.targets.insert(target);
        }
    }

    /// `event` is `None` if it is only known at run time.
    fn raise(&mut self, event: Option<EventId>) {
        for (handled, action) in &self.state.handlers {
            if event.is_some_and(|e| e != *handled) {
                continue;
            }
            match action {
                HirStateAction::Do { handler, .. } => {
                    self.fun(*handler);
                }
                HirStateAction::Goto {
                    target,
                    transition_fn,
                    ..
                } => self.leave_for(*target, *transition_fn),
                HirStateAction::Defer(_) | HirStateAction::Ignore(_) => {}
            }
        }
    }

    fn stmts(&mut self, stmts: &[HirStmt]) -> bool {
        stmts.iter().all(|s| self.stmt(s))
    }

    fn stmt(&mut self, stmt: &HirStmt) -> bool {
        match stmt {
            HirStmt::Block(stmts, _) => self.stmts(stmts),
            HirStmt::Goto { target, args, .. } => {
                if self.exprs(args) {
                    self.leave_for(*target, None);
                }
                false
            }
            HirStmt::Raise { event, args, .. } => {
                if self.expr(event) && self.exprs(args) {
                    self.raise(match event.kind {
                        HirExprKind::EventRef(id) => Some(id),
                        _ => None,
                    });
                }
                false
            }
            HirStmt::Return { value, .. } => {
                self.returns |= value.as_ref().is_none_or(|v| self.expr(v));
                false
            }
            HirStmt::Receive { .. } | HirStmt::Break(_) | HirStmt::Continue(_) => false,
            HirStmt::If {
                cond,
                then_branch,
                else_branch,
                ..
            } => {
                self.expr(cond) && {
                    let then_passes = self.stmt(then_branch);
                    let else_passes = else_branch.as_ref().is_none_or(|b| self.stmt(b));
                    then_passes || else_passes
                }
            }
            HirStmt::While { cond, body, .. } => {
                self.expr(cond) && {
                    self.stmt(body);
                    true
                }
            }
            HirStmt::Foreach {
                collection, body, ..
            } => {
                self.expr(collection) && {
                    self.stmt(body);
                    true
                }
            }
            HirStmt::FunCall { fun, args, .. } => self.exprs(args) && self.fun(*fun),
            HirStmt::Ctor { args, .. } => self.exprs(args),
            HirStmt::Assign { lhs, rhs, .. } => self.lvalue(lhs) && self.expr(rhs),
            HirStmt::Insert {
                lhs, index, value, ..
            } => self.lvalue(lhs) && self.expr(index) && self.expr(value),
            HirStmt::Add { lhs, value, .. } => self.lvalue(lhs) && self.expr(value),
            HirStmt::Remove { lhs, key, .. } => self.lvalue(lhs) && self.expr(key),
            HirStmt::Assert { cond, msg, .. } | HirStmt::Assume { cond, msg, .. } => {
                self.expr(cond) && {
                    if let Some(msg) = msg {
                        self.expr(msg);
                    }
                    true
                }
            }
            HirStmt::Print { msg, .. } => self.expr(msg),
            HirStmt::Send {
                target,
                event,
                args,
                ..
            } => self.expr(target) && self.expr(event) && self.exprs(args),
            HirStmt::Announce { event, args, .. } => self.expr(event) && self.exprs(args),
            HirStmt::Empty(_) | HirStmt::Error(_) => true,
        }
    }

    fn lvalue(&mut self, lv: &HirLValue) -> bool {
        match &lv.kind {
            HirLValueKind::Var(_) | HirLValueKind::Error => true,
            HirLValueKind::NamedField(base, _, _) | HirLValueKind::TupleIndex(base, _) => {
                self.lvalue(base)
            }
            HirLValueKind::Index(base, index) => self.lvalue(base) && self.expr(index),
        }
    }

    fn exprs(&mut self, exprs: &[HirExpr]) -> bool {
        exprs.iter().all(|e| self.expr(e))
    }

    fn expr(&mut self, expr: &HirExpr) -> bool {
        match &expr.kind {
            HirExprKind::Call { fun, args } => self.exprs(args) && self.fun(*fun),
            HirExprKind::Binary {
                op: BinOp::And | BinOp::Or | BinOp::Implies,
                lhs,
                rhs,
            } => {
                // The right side may be skipped.
                self.expr(lhs) && {
                    self.expr(rhs);
                    true
                }
            }
            HirExprKind::If(parts) => {
                let (cond, values) = parts.split_at(1);
                // Only one of the two values is computed.
                self.exprs(cond) && {
                    let goes_on: Vec<bool> = values.iter().map(|v| self.expr(v)).collect();
                    goes_on.contains(&true)
                }
            }
            HirExprKind::Binary { lhs, rhs, .. }
            | HirExprKind::Index {
                base: lhs,
                index: rhs,
            }
            | HirExprKind::Targets {
                expr: lhs,
                target: rhs,
            } => self.expr(lhs) && self.expr(rhs),
            HirExprKind::Tuple(es)
            | HirExprKind::Format { args: es, .. }
            | HirExprKind::Collection { args: es, .. }
            | HirExprKind::New { args: es, .. }
            | HirExprKind::PureCall { args: es, .. } => self.exprs(es),
            HirExprKind::NamedTuple(fields) => fields.iter().all(|(_, e)| self.expr(e)),
            HirExprKind::Unary { expr: inner, .. }
            | HirExprKind::FieldAccess { base: inner, .. }
            | HirExprKind::MachineFieldAccess { base: inner, .. }
            | HirExprKind::EventPayloadAccess { base: inner, .. }
            | HirExprKind::TupleAccess { base: inner, .. }
            | HirExprKind::Keys(inner)
            | HirExprKind::Values(inner)
            | HirExprKind::Sizeof(inner)
            | HirExprKind::Cast { expr: inner, .. }
            | HirExprKind::Choose(Some(inner))
            | HirExprKind::Is { expr: inner, .. }
            | HirExprKind::Inflight(inner)
            | HirExprKind::Sent(inner)
            | HirExprKind::Received(inner)
            | HirExprKind::Unsent(inner)
            | HirExprKind::StateOf(inner)
            | HirExprKind::NewSends { body: inner, .. }
            | HirExprKind::Quant { body: inner, .. } => self.expr(inner),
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
            | HirExprKind::Default(_)
            | HirExprKind::Choose(None)
            | HirExprKind::Error => true,
        }
    }
}
