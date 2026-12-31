//! The `when` condition of an action reads the machine's own fields and does nothing else. So only
//! the machine's own steps can make an action possible or impossible, and the checker may evaluate
//! the condition once each time the machine becomes ready.
//!
//! The arguments that a test gives its driver and its specs are computed before anything exists, so
//! the same rules hold for them.

use std::collections::BTreeSet;

use p_diag::{Diagnostic, DiagnosticBag, StrictAbort, codes};
use p_span::Span;

use crate::hir::{
    FunId, FunRole, HirExpr, HirExprKind, HirLValue, HirLValueKind, HirStmt, IsTarget, Program,
    PureId, VarRole,
};

/// Reports every `when` condition and every argument of a test that does more than read. Run it only
/// on programs without errors.
pub fn check_code_without_effects(
    prog: &Program,
    diag: &mut DiagnosticBag,
) -> Result<(), StrictAbort> {
    for f in &prog.funs {
        let in_test = match f.role {
            FunRole::ActionCondition => false,
            FunRole::TestArguments => true,
            _ => continue,
        };
        let mut search = Search {
            prog,
            in_test,
            seen: BTreeSet::new(),
            seen_pures: BTreeSet::new(),
            found: None,
        };
        search.function(f.id);
        let Some((span, what)) = search.found else {
            continue;
        };
        let (message, code) = if in_test {
            let message = format!(
                "the arguments in a test only use constants and its parameters, but this {what}"
            );
            (message, codes::E_TEST_ARGUMENT)
        } else {
            let message = format!(
                "a `when` condition only reads the machine's own fields, but this one {what}"
            );
            (message, codes::E_ACTION_CONDITION)
        };
        let own = f.span.start <= span.start && span.end <= f.span.end && f.span.file == span.file;
        let d = if own {
            Diagnostic::error(span, message)
        } else {
            Diagnostic::error(f.span, message).with_secondary(span, "here")
        };
        diag.report(d.with_code(code))?;
    }
    Ok(())
}

/// Looks for the first thing that a condition may not do, in its own code and in what it calls.
struct Search<'a> {
    prog: &'a Program,
    in_test: bool,
    seen: BTreeSet<FunId>,
    seen_pures: BTreeSet<PureId>,
    found: Option<(Span, String)>,
}

impl Search<'_> {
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
            HirStmt::Assert { span, .. } => self.note(*span, "contains an `assert`"),
            HirStmt::Assume { span, .. } => self.note(*span, "contains an `assume`"),
            HirStmt::Print { span, .. } => self.note(*span, "prints something"),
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
        match &e.kind {
            HirExprKind::Nondet | HirExprKind::FairNondet | HirExprKind::Choose(_) => {
                self.note(
                    e.span,
                    if self.in_test {
                        "makes a choice"
                    } else {
                        "makes a choice; choose in the body of the action instead"
                    },
                );
            }
            HirExprKind::New { .. } => self.note(e.span, "creates a machine"),
            HirExprKind::Call { fun, args } => {
                args.iter().for_each(|a| self.expr(a));
                self.call(*fun, e.span);
            }
            HirExprKind::PureCall { pure, args } => {
                args.iter().for_each(|a| self.expr(a));
                if let Some(body) = &self.prog.pures[pure.0 as usize].body
                    && self.seen_pures.insert(*pure)
                {
                    self.expr(body);
                }
            }
            HirExprKind::SpecRef(_)
            | HirExprKind::MachineFieldAccess { .. }
            | HirExprKind::StateOf(_) => {
                self.note(e.span, "reads the state of another machine or of a spec");
            }
            HirExprKind::Is {
                expr,
                target: IsTarget::Machine(_) | IsTarget::State(..),
            } => {
                self.expr(expr);
                self.note(e.span, "reads the state of another machine or of a spec");
            }
            HirExprKind::Targets { .. }
            | HirExprKind::Inflight(_)
            | HirExprKind::Sent(_)
            | HirExprKind::Received(_)
            | HirExprKind::Unsent(_)
            | HirExprKind::NewSends { .. }
            | HirExprKind::EventPayloadAccess { .. } => {
                self.note(e.span, "asks about messages, which only a proof can do");
            }
            HirExprKind::Quant { body, .. } => self.expr(body),
            HirExprKind::Format { args, .. }
            | HirExprKind::If(args)
            | HirExprKind::Collection { args, .. }
            | HirExprKind::Tuple(args) => {
                args.iter().for_each(|a| self.expr(a));
            }
            HirExprKind::NamedTuple(fields) => fields.iter().for_each(|(_, a)| self.expr(a)),
            HirExprKind::FieldAccess { base: a, .. }
            | HirExprKind::TupleAccess { base: a, .. }
            | HirExprKind::Keys(a)
            | HirExprKind::Values(a)
            | HirExprKind::Sizeof(a)
            | HirExprKind::Unary { expr: a, .. }
            | HirExprKind::Cast { expr: a, .. }
            | HirExprKind::Is { expr: a, .. } => self.expr(a),
            HirExprKind::Index { base: a, index: b }
            | HirExprKind::Binary { lhs: a, rhs: b, .. } => {
                self.expr(a);
                self.expr(b);
            }
            HirExprKind::Var(vid) => {
                let v = &self.prog.vars[vid.0 as usize];
                if self.in_test && v.role == VarRole::GlobalParam {
                    self.note(e.span, format!("reads the global param '{}'", v.name));
                }
            }
            HirExprKind::EnumElem(..)
            | HirExprKind::EventRef(_)
            | HirExprKind::Bool(_)
            | HirExprKind::Int(_)
            | HirExprKind::Float(_)
            | HirExprKind::Null
            | HirExprKind::String(_)
            | HirExprKind::This(_)
            | HirExprKind::Default(_)
            | HirExprKind::Error => {}
        }
    }
}
