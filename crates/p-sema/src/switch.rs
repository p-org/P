//! `switch (e) { case A, B { } default { } }`, which stands for `if` statements.

use std::collections::BTreeMap;

use p_diag::{Diagnostic, StrictAbort, codes};
use p_span::Span;
use p_syntax::ast::{BinOp, Expr, Stmt, SwitchCase};

use crate::check::BodyChecker;
use crate::desugar::can_repeat;
use crate::hir::{HirExpr, HirExprKind, HirStmt};
use crate::literals::{Constant, constant};
use crate::ty::{PType, format_type};

impl BodyChecker<'_> {
    /// The value is computed once. The last block of a `switch` that covers every value has no
    /// condition, so a function can return in each of them.
    #[inline(never)]
    pub(crate) fn check_switch(
        &mut self,
        value: &Expr,
        cases: &[SwitchCase],
        default: Option<&Stmt>,
        span: Span,
    ) -> Result<HirStmt, StrictAbort> {
        let mut value = self.check_expr(value)?;
        let ty = value.ty.clone();
        let mut out = Vec::new();
        if !can_repeat(&value, false, self.prog) {
            let (store, var) = self.store("value", value, false);
            out.push(store);
            value = var;
        }

        let mut seen: BTreeMap<Constant, Span> = BTreeMap::new();
        let mut blocks = Vec::new();
        for case in cases {
            let mut condition: Option<HirExpr> = None;
            for v in &case.values {
                let Some(wanted) = self.case_value(v, &ty)? else {
                    continue;
                };
                if wanted.ty.is_error() || ty.is_error() {
                    continue;
                }
                self.check_assignable(&ty, &wanted.ty, wanted.span)?;
                if let Some(key) = constant(&wanted) {
                    if let Some(&first) = seen.get(&key) {
                        let text = "this value already has a `case`";
                        self.diag.report(
                            Diagnostic::error(wanted.span, text)
                                .with_code(codes::E_SWITCH)
                                .with_secondary(first, "here"),
                        )?;
                        continue;
                    }
                    seen.insert(key, wanted.span);
                }
                let span = wanted.span;
                let equal = binary(BinOp::Eq, value.clone(), wanted, span);
                condition = Some(match condition {
                    Some(others) => binary(BinOp::Or, others, equal, span),
                    None => equal,
                });
            }
            blocks.push((condition, self.check_case(&case.body)?, case.span));
        }

        let mut rest = match default {
            Some(body) => Some(self.check_case(body)?),
            None => {
                if !ty.is_error() && !self.covers_every_value(&ty, &seen, value.span)? {
                    return Ok(HirStmt::Error(span));
                }
                // The conditions before it are false, so the last one must be true.
                blocks.pop().map(|(_, body, _)| body)
            }
        };
        for (condition, body, span) in blocks.into_iter().rev() {
            // Without a condition, there was an error in it.
            let Some(cond) = condition else {
                continue;
            };
            rest = Some(HirStmt::If {
                cond,
                then_branch: Box::new(body),
                else_branch: rest.map(Box::new),
                span,
            });
        }
        out.extend(rest);
        Ok(match out.len() {
            1 => out.remove(0),
            _ => HirStmt::Block(out, span),
        })
    }

    /// `break` in a `case` leaves the loop around the `switch`. Without a loop, it is a habit from
    /// other languages.
    fn check_case(&mut self, body: &Stmt) -> Result<HirStmt, StrictAbort> {
        if self.loop_depth == 0
            && let Stmt::Block(stmts, span) = body
            && let Some((Stmt::Break(at), before)) = stmts.split_last()
        {
            let text = "a `case` ends by itself; remove this `break`";
            self.diag
                .report(Diagnostic::error(*at, text).with_code(codes::E_INVALID_LOOP_CTRL))?;
            return self.check_stmt(&Stmt::Block(before.to_vec(), *span));
        }
        self.check_stmt(body)
    }

    /// Reports the values that no `case` has.
    fn covers_every_value(
        &mut self,
        ty: &PType,
        seen: &BTreeMap<Constant, Span>,
        span: Span,
    ) -> Result<bool, StrictAbort> {
        let missing: Vec<String> = match ty {
            PType::Bool => [false, true]
                .into_iter()
                .filter(|b| !seen.contains_key(&Constant::Bool(*b)))
                .map(|b| format!("'{b}'"))
                .collect(),
            PType::Enum(eid) => (self.prog.enums[eid.0 as usize].elements.iter())
                .filter(|e| !seen.contains_key(&Constant::Enum(*eid, e.id)))
                .map(|e| format!("'{}'", e.name))
                .collect(),
            _ => {
                let text = format!(
                    "a `switch` on '{}' needs a `default`",
                    format_type(ty, self.prog)
                );
                self.diag
                    .report(Diagnostic::error(span, text).with_code(codes::E_SWITCH))?;
                return Ok(false);
            }
        };
        if missing.is_empty() {
            return Ok(true);
        }
        let text = format!("this `switch` has no `case` for {}", missing.join(", "));
        self.diag.report(
            Diagnostic::error(span, text)
                .with_code(codes::E_SWITCH)
                .with_help("add the missing cases, or `default { }` if nothing happens for them"),
        )?;
        Ok(false)
    }
}

fn binary(op: BinOp, lhs: HirExpr, rhs: HirExpr, span: Span) -> HirExpr {
    HirExpr {
        kind: HirExprKind::Binary {
            op,
            lhs: Box::new(lhs),
            rhs: Box::new(rhs),
        },
        ty: PType::Bool,
        span,
    }
}
