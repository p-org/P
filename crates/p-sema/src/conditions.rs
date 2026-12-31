//! Code that may only read.
//!
//! The `when` condition of an action reads the machine's own fields and does nothing else. So only
//! the machine's own steps can make an action possible or impossible, and the checker may evaluate
//! the condition once each time the machine becomes ready.
//!
//! The arguments that a test gives its driver and its specs are computed before anything exists, so
//! the same rules hold for them.
//!
//! A query such as `forall (x in s) :: e` evaluates `e` for the elements in some order, so `e` must
//! not do anything for which the order matters.

use std::collections::BTreeSet;

use p_diag::{Diagnostic, DiagnosticBag, StrictAbort, codes};
use p_span::Span;

use crate::hir::{
    FunId, FunRole, HirExpr, HirExprKind, HirLValue, HirLValueKind, HirStmt, IsTarget, Program,
    PureId, QueryOver, VarRole,
};

/// Reports every `when` condition, every argument of a test and every query that does more than
/// read. Those in `pure` functions cannot. Run it only on programs without errors.
pub fn check_code_without_effects(
    prog: &Program,
    diag: &mut DiagnosticBag,
) -> Result<(), StrictAbort> {
    for f in &prog.funs {
        let place = match f.role {
            FunRole::ActionCondition => Place::Condition,
            FunRole::TestArguments => Place::Test,
            _ => {
                let mut roots = Vec::new();
                f.body
                    .iter()
                    .for_each(|s| s.each_expr(&mut |e| roots.push(e)));
                (roots.into_iter()).try_for_each(|e| check_queries(e, prog, diag))?;
                continue;
            }
        };
        let mut search = Search::new(prog, place);
        search.function(f.id);
        search.report(f.span, diag)?;
    }
    Ok(())
}

/// Reports the queries in `e`. What a query goes through is evaluated once, before the elements.
fn check_queries(e: &HirExpr, prog: &Program, diag: &mut DiagnosticBag) -> Result<(), StrictAbort> {
    let HirExprKind::Query(q) = &e.kind else {
        return (e.children().into_iter()).try_for_each(|x| check_queries(x, prog, diag));
    };
    let mut search = Search::new(prog, Place::Query);
    q.cond.iter().for_each(|c| search.expr(c));
    search.expr(&q.body);
    search.report(e.span, diag)?;
    match &q.over {
        QueryOver::Collection(all) => check_queries(all, prog, diag),
        QueryOver::Range(lo, hi) => {
            check_queries(lo, prog, diag)?;
            check_queries(hi, prog, diag)
        }
    }
}

/// Where code may only read.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    Condition,
    Test,
    Query,
}

/// Looks for the first thing that the code may not do, itself and in what it calls.
struct Search<'a> {
    prog: &'a Program,
    place: Place,
    seen: BTreeSet<FunId>,
    seen_pures: BTreeSet<PureId>,
    found: Option<(Span, String)>,
}

impl<'a> Search<'a> {
    fn new(prog: &'a Program, place: Place) -> Self {
        Search {
            prog,
            place,
            seen: BTreeSet::new(),
            seen_pures: BTreeSet::new(),
            found: None,
        }
    }

    /// `code` is the condition, the argument or the query.
    fn report(self, code: Span, diag: &mut DiagnosticBag) -> Result<(), StrictAbort> {
        let Some((span, what)) = self.found else {
            return Ok(());
        };
        let (message, error) = match self.place {
            Place::Condition => (
                format!(
                    "a `when` condition only reads the machine's own fields, but this one {what}"
                ),
                codes::E_ACTION_CONDITION,
            ),
            Place::Test => (
                format!(
                    "the arguments in a test only use constants and its parameters, but this {what}"
                ),
                codes::E_TEST_ARGUMENT,
            ),
            Place::Query => (
                format!("what is evaluated for each element only reads, but this {what}"),
                codes::E_QUERY_EFFECT,
            ),
        };
        let own = code.start <= span.start && span.end <= code.end && code.file == span.file;
        let d = if own {
            Diagnostic::error(span, message)
        } else {
            Diagnostic::error(code, message).with_secondary(span, "here")
        };
        diag.report(d.with_code(error))
    }

    fn note(&mut self, span: Span, what: impl Into<String>) {
        if self.found.is_none() {
            self.found = Some((span, what.into()));
        }
    }

    fn function(&mut self, fid: FunId) {
        let prog = self.prog;
        if self.seen.insert(fid) {
            prog.funs[fid.0 as usize]
                .body
                .iter()
                .for_each(|s| self.stmt(s));
        }
    }

    fn call(&mut self, fid: FunId, span: Span) {
        let f = &self.prog.funs[fid.0 as usize];
        if f.is_foreign {
            let what = format!(
                "calls the foreign function '{}', and nobody can tell what that does",
                f.name
            );
            self.note(span, what);
        } else {
            self.function(fid);
        }
    }

    /// `lv` is assigned.
    fn target(&mut self, lv: &HirLValue) {
        match &lv.kind {
            HirLValueKind::Var(vid) => {
                let v = &self.prog.vars[vid.0 as usize];
                if v.role == VarRole::Field {
                    self.note(lv.span, format!("changes the field '{}'", v.name));
                }
            }
            HirLValueKind::NamedField(base, _, _) | HirLValueKind::TupleIndex(base, _) => {
                self.target(base);
            }
            HirLValueKind::Index(base, index) => {
                self.target(base);
                self.expr(index);
            }
            HirLValueKind::Error => {}
        }
    }

    fn stmt(&mut self, stmt: &HirStmt) {
        match stmt {
            HirStmt::Block(stmts, _) => stmts.iter().for_each(|s| self.stmt(s)),
            HirStmt::Return { value, .. } => value.iter().for_each(|e| self.expr(e)),
            HirStmt::Assign { lhs, rhs, .. } => {
                self.target(lhs);
                self.expr(rhs);
            }
            HirStmt::Insert {
                lhs, index, value, ..
            } => {
                self.target(lhs);
                self.expr(index);
                self.expr(value);
            }
            HirStmt::Add { lhs, value: e, .. } | HirStmt::Remove { lhs, key: e, .. } => {
                self.target(lhs);
                self.expr(e);
            }
            HirStmt::While { cond, body, .. } => {
                self.expr(cond);
                self.stmt(body);
            }
            HirStmt::Foreach {
                item,
                collection,
                body,
                span,
                ..
            } => {
                let v = &self.prog.vars[item.0 as usize];
                if v.role == VarRole::Field {
                    self.note(*span, format!("changes the field '{}'", v.name));
                }
                self.expr(collection);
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
                else_branch.iter().for_each(|s| self.stmt(s));
            }
            HirStmt::FunCall { fun, args, span } => {
                args.iter().for_each(|e| self.expr(e));
                self.call(*fun, *span);
            }
            // An error is the same for every order.
            HirStmt::Assert { cond, msg, .. } if self.place == Place::Query => {
                self.expr(cond);
                msg.iter().for_each(|m| self.expr(m));
            }
            HirStmt::Assert { span, .. } => self.note(*span, "contains an `assert`"),
            HirStmt::Assume { span, .. } => self.note(*span, "contains an `assume`"),
            HirStmt::Print { span, .. } => self.note(*span, "prints something"),
            HirStmt::Define(d) => self.note(d.span, "defines something"),
            HirStmt::Ctor { span, .. } => self.note(*span, "creates a machine"),
            HirStmt::Raise { span, .. } => self.note(*span, "raises an event"),
            HirStmt::Send { span, .. } => self.note(*span, "sends an event"),
            HirStmt::Announce { span, .. } => self.note(*span, "announces an event"),
            HirStmt::Goto { span, .. } => self.note(*span, "changes the state"),
            HirStmt::Receive { span, .. } => self.note(*span, "waits for an event"),
            HirStmt::Break(_) | HirStmt::Continue(_) | HirStmt::Empty(_) | HirStmt::Error(_) => {}
        }
    }

    fn expr(&mut self, e: &HirExpr) {
        e.children().into_iter().for_each(|x| self.expr(x));
        match &e.kind {
            HirExprKind::Nondet | HirExprKind::FairNondet | HirExprKind::Choose(_) => {
                let what = match self.place {
                    Place::Condition => "makes a choice; choose in the body of the action instead",
                    Place::Test => "makes a choice",
                    Place::Query => "makes a choice; use a loop instead",
                };
                self.note(e.span, what);
            }
            HirExprKind::New { .. } => self.note(e.span, "creates a machine"),
            HirExprKind::Call { fun, .. } => self.call(*fun, e.span),
            HirExprKind::PureCall { pure, .. } => {
                if let Some(body) = &self.prog.pures[pure.0 as usize].body
                    && self.seen_pures.insert(*pure)
                {
                    self.expr(body);
                }
            }
            // Only specifications have these, and their queries can use them.
            _ if self.place == Place::Query => {}
            HirExprKind::SpecRef(_)
            | HirExprKind::MachineFieldAccess { .. }
            | HirExprKind::StateOf(_)
            | HirExprKind::Is {
                target: IsTarget::Machine(_) | IsTarget::State(..),
                ..
            } => self.note(e.span, "reads the state of another machine or of a spec"),
            HirExprKind::Targets { .. }
            | HirExprKind::SentBy { .. }
            | HirExprKind::Inflight(_)
            | HirExprKind::Sent(_)
            | HirExprKind::Received(_)
            | HirExprKind::Unsent(_)
            | HirExprKind::NewSends { .. }
            | HirExprKind::EventPayloadAccess { .. } => {
                self.note(e.span, "asks about messages, which only a proof can do");
            }
            HirExprKind::Var(vid) => {
                let v = &self.prog.vars[vid.0 as usize];
                if self.place == Place::Test && v.role == VarRole::GlobalParam {
                    self.note(e.span, format!("reads the global param '{}'", v.name));
                }
            }
            _ => {}
        }
    }
}
