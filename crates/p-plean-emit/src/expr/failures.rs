//! When an expression can be evaluated without an error.

use p_ir::p_sema::hir::{CollectionOp, HirExpr, HirExprKind, QueryOp};
use p_ir::p_sema::literals::keys_to_compare;
use p_ir::p_sema::ty::PType;
use p_ir::p_sema::{BinOp, PureId, QuantKind, UnaryOp};

use super::{Cast, SpecExprCtx, built_in_works, cast_of, closed, is_enum_value};
use crate::checks::{can_fail, divides_by_zero};

impl SpecExprCtx<'_> {
    /// Says that `e` can be evaluated without an error and is true, for a place where nothing
    /// follows it. Everything that is claimed or assumed has to be written this way: in Lean, `m[k]`
    /// has some value for a missing key too, so `m[k] == m[k]` alone would be true.
    pub(crate) fn emit_holds_open(&mut self, e: &HirExpr) -> String {
        if !can_fail(self.core, e) {
            return self.emit_prop_open(e);
        }
        match &e.kind {
            HirExprKind::Binary { op, lhs, rhs }
                if matches!(op, BinOp::And | BinOp::Or | BinOp::Implies) =>
            {
                // The right side only runs if the left side does not decide.
                let fine = self.no_failure(lhs);
                let right = self.given(lhs, *op != BinOp::Or, &fine, |cx| cx.emit_holds_open(rhs));
                let (left, sign) = match op {
                    BinOp::And => return format!("({} ∧ {right})", self.emit_holds(lhs)),
                    BinOp::Or => (self.emit_prop(lhs), "∨"),
                    _ => (self.emit_prop(lhs), "→"),
                };
                and(fine, format!("({left} {sign} {right})"))
            }
            HirExprKind::If(parts) => {
                let fine = self.no_failure(&parts[0]);
                let cond = self.emit_prop(&parts[0]);
                let then = self.given(&parts[0], true, &fine, |cx| cx.emit_holds(&parts[1]));
                let other = self.given(&parts[0], false, &fine, |cx| cx.emit_holds(&parts[2]));
                let either = format!("(({cond} → {then}) ∧ (¬ ({cond}) → {other}))");
                and(fine, either)
            }
            HirExprKind::Quant {
                kind: QuantKind::Forall,
                body,
                ..
            }
            | HirExprKind::NewSends { body, .. } => {
                self.quantified(e, QuantKind::Forall, |cx| cx.emit_holds_open(body))
            }
            HirExprKind::Query(q) if q.op == QueryOp::All => self.query_holds(q),
            _ => {
                let fine = self.no_failure(e);
                and(fine, self.emit_prop(e))
            }
        }
    }

    /// The same as a term that can stand inside a larger one.
    pub(crate) fn emit_holds(&mut self, e: &HirExpr) -> String {
        closed(self.emit_holds_open(e))
    }

    /// Runs `write` for a place that is only reached if evaluating `cond` gave `value`, which
    /// needed `fine`.
    pub(super) fn given(
        &mut self,
        cond: &HirExpr,
        value: bool,
        fine: &str,
        write: impl FnOnce(&mut Self) -> String,
    ) -> String {
        let outer = self.given.len();
        self.given.push(fine.into());
        self.learn(cond, value);
        let term = write(self);
        self.given.truncate(outer);
        term
    }

    /// Adds to `given` what follows from `e` being `value`.
    fn learn(&mut self, e: &HirExpr, value: bool) {
        match &e.kind {
            HirExprKind::Binary {
                op: op @ (BinOp::And | BinOp::Or),
                lhs,
                rhs,
            } if (*op == BinOp::And) == value => {
                self.learn(lhs, value);
                self.learn(rhs, value);
            }
            HirExprKind::Unary {
                op: UnaryOp::Not,
                expr,
            } => self.learn(expr, !value),
            HirExprKind::Binary { op: BinOp::In, .. } if value => {
                let known = self.emit_prop(e);
                self.given.push(known);
            }
            _ => {}
        }
    }

    /// `cond`, or "True" if the formula already says so here.
    fn needed(&self, cond: String) -> String {
        match self.given.contains(&cond) {
            true => "True".into(),
            false => cond,
        }
    }

    /// The condition for evaluating `e` without an error, or "True".
    pub(crate) fn no_failure(&mut self, e: &HirExpr) -> String {
        if !can_fail(self.core, e) {
            return "True".into();
        }
        match &e.kind {
            HirExprKind::Binary { op, lhs, rhs }
                if matches!(op, BinOp::And | BinOp::Or | BinOp::Implies) =>
            {
                // The right side only runs if the left side does not decide.
                let left = self.no_failure(lhs);
                let right = self.given(lhs, *op != BinOp::Or, &left, |cx| cx.no_failure(rhs));
                let l = self.emit_prop(lhs);
                let runs = if *op == BinOp::Or {
                    format!("¬ ({l})")
                } else {
                    l
                };
                return and(left, implies(&runs, right));
            }
            HirExprKind::If(parts) => {
                let fine = self.no_failure(&parts[0]);
                let cond = self.emit_prop(&parts[0]);
                let then = self.given(&parts[0], true, &fine, |cx| cx.no_failure(&parts[1]));
                let other = self.given(&parts[0], false, &fine, |cx| cx.no_failure(&parts[2]));
                let either = and(implies(&cond, then), implies(&format!("¬ ({cond})"), other));
                return and(fine, either);
            }
            HirExprKind::Query(q) => return self.query_does_not_fail(q),
            HirExprKind::PureCall { pure, args } => {
                let mut fine = "True".to_string();
                for a in args {
                    fine = and(fine, self.no_failure(a));
                }
                if let Some(inlined) = self.try_inline_pure(*pure, args) {
                    self.inline_stack.push(*pure);
                    fine = and(fine, self.no_failure(&inlined));
                    self.inline_stack.pop();
                    return fine;
                }
                let args = self.pure_args(*pure, args);
                return and(fine, self.pure_does_not_fail(*pure, args));
            }
            // No value may fail, whatever the others give.
            HirExprKind::Quant { body, .. } | HirExprKind::NewSends { body, .. } => {
                let mut fine = String::new();
                let all = self.quantified(e, QuantKind::Forall, |cx| {
                    fine = cx.no_failure(body);
                    fine.clone()
                });
                return if fine == "True" { fine } else { closed(all) };
            }
            _ => {}
        }
        let mut ok = "True".to_string();
        for c in e.children() {
            ok = and(ok, self.no_failure(c));
        }
        match &e.kind {
            HirExprKind::Index { base, index } => {
                let key = match &base.ty {
                    PType::Map(k, _) => Some(k.as_ref()),
                    _ => None,
                };
                let (b, i) = (self.emit_val(base), self.emit_ref_expected(index, key));
                ok = and(ok, self.needed(in_range(&base.ty, &b, &i)));
            }
            HirExprKind::Binary {
                op: BinOp::Div | BinOp::Mod,
                lhs,
                rhs,
            } if divides_by_zero(lhs, rhs) => ok = and(ok, format!("({} ≠ 0)", self.emit_val(rhs))),
            HirExprKind::Cast { expr, target, .. } => {
                if let Some(Cast::IntToEnum(en)) = cast_of(&expr.ty, target) {
                    ok = and(ok, is_enum_value(self.core, en, &self.emit_val(expr)));
                }
            }
            HirExprKind::Collection {
                op: CollectionOp::Value,
                args,
            } => ok = and(ok, format!("({} ≠ none)", self.emit_val(&args[0]))),
            HirExprKind::Collection {
                op: op @ (CollectionOp::Slice | CollectionOp::Least | CollectionOp::Greatest),
                args,
            } => {
                let names: Vec<String> = args.iter().map(|a| self.emit_val(a)).collect();
                if let Some(works) = built_in_works(*op, &names, &args[0].ty) {
                    ok = and(ok, works);
                }
            }
            HirExprKind::Collection {
                op: CollectionOp::Literal,
                args,
            } if matches!(e.ty, PType::Map(..)) => {
                for (i, j) in keys_to_compare(args) {
                    let (k, l) = (self.emit_ref(&args[i]), self.emit_ref(&args[j]));
                    ok = and(ok, format!("({k} ≠ {l})"));
                }
            }
            _ => {}
        }
        ok
    }

    /// The condition for calling `pure` with the terms `args` without an error, or "True".
    pub(super) fn pure_does_not_fail(&mut self, pure: PureId, args: Vec<String>) -> String {
        let function = &self.core.pures[pure.0 as usize];
        // `checks.rs` reports the functions that call themselves.
        let Some(body) = (function.body.as_ref()).filter(|_| !self.inline_stack.contains(&pure))
        else {
            return "True".into();
        };
        self.inline_stack.push(pure);
        let outer = self.var_renames.clone();
        (self.var_renames).extend(function.params.iter().copied().zip(args));
        let fine = self.no_failure(body);
        self.var_renames = outer;
        self.inline_stack.pop();
        fine
    }

    fn pure_args(&mut self, pure: PureId, args: &[HirExpr]) -> Vec<String> {
        let params = &self.core.pures[pure.0 as usize].params;
        (args.iter().zip(params))
            .map(|(a, p)| {
                let ty = &self.core.vars[p.0 as usize].ty;
                self.emit_ref_expected(a, Some(ty))
            })
            .collect()
    }
}

/// Both conditions, each of which can be "True".
pub(crate) fn and(a: String, b: String) -> String {
    match (a.as_str(), b.as_str()) {
        ("True", _) => b,
        (_, "True") => a,
        _ if a == b => a,
        _ => format!("({a} ∧ {b})"),
    }
}

/// `cond → then`, or "True" if that is easy to see: what fails is often guarded by the condition
/// that it needs, as in `k in m && m[k] > 0`.
pub(super) fn implies(cond: &str, then: String) -> String {
    match then == "True" || then == cond {
        true => "True".into(),
        false => format!("({cond} → {then})"),
    }
}

pub(crate) fn in_range(collection: &PType, c: &str, index: &str) -> String {
    match collection {
        PType::Map(..) => format!("({index} ∈ {c})"),
        _ => format!("(0 ≤ {index} ∧ {index} < Int.ofNat ({c}).length)"),
    }
}
