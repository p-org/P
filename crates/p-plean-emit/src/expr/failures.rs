//! When an expression of a spec or of a query can be evaluated without an error.

use p_ir::p_sema::hir::{CollectionOp, HirExpr, HirExprKind};
use p_ir::p_sema::literals::keys_to_compare;
use p_ir::p_sema::ty::PType;
use p_ir::p_sema::{BinOp, PureId};

use super::{Cast, SpecExprCtx, built_in_works, cast_of, is_enum_value};
use crate::checks::{can_fail, divides_by_zero};

impl SpecExprCtx<'_> {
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
                let right = self.no_failure(rhs);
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
                let then = self.no_failure(&parts[1]);
                let other = self.no_failure(&parts[2]);
                let either = and(implies(&cond, then), implies(&format!("¬ ({cond})"), other));
                return and(fine, either);
            }
            HirExprKind::Query(q) => return self.query_does_not_fail(q),
            HirExprKind::PureCall { pure, args } => {
                let mut fine = "True".to_string();
                for a in args {
                    fine = and(fine, self.no_failure(a));
                }
                let args = self.pure_args(*pure, args);
                return and(fine, self.pure_does_not_fail(*pure, args));
            }
            // Only a proof looks at all values of a type, and there a missing key has some value.
            HirExprKind::Quant { .. } => return "True".into(),
            _ => {}
        }
        let mut ok = "True".to_string();
        for c in e.children() {
            ok = and(ok, self.no_failure(c));
        }
        match &e.kind {
            HirExprKind::Index { base, index } => {
                let (b, i) = (self.emit_val(base), self.emit_val(index));
                ok = and(ok, in_range(&base.ty, &b, &i));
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
                    let (k, l) = (self.emit_val(&args[i]), self.emit_val(&args[j]));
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
