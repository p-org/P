//! `option[T]`: `none`, a value where an option is asked for, and `if (var x = e)`.

use p_diag::{Diagnostic, StrictAbort, codes};
use p_span::Span;
use p_syntax::ast::{BinOp, Expr, Ident, Stmt};

use crate::check::{BodyChecker, assign_var, err_expr};
use crate::desugar::{binary, block};
use crate::hir::{CollectionOp, HirExpr, HirExprKind, HirStmt, ReadOnly};
use crate::ty::{PType, format_type, is_assignable_from};

/// Why there is no `option[inner]`, if there is none.
pub(crate) fn invalid_option(inner: &PType) -> Option<&'static str> {
    Some(match inner {
        PType::Option(_) => "an option cannot hold another option",
        PType::Any | PType::Data => {
            "an option cannot hold 'any' or 'data': its value must have a known type"
        }
        _ => return None,
    })
}

fn none(ty: PType, span: Span) -> HirExpr {
    HirExpr {
        kind: HirExprKind::Default(ty.clone()),
        ty,
        span,
    }
}

impl BodyChecker<'_> {
    /// Whether `e` is the empty option, and not something that the model declares.
    pub(crate) fn is_none(&self, e: &Expr) -> bool {
        matches!(e, Expr::Ident(name) if name.as_str() == "none"
            && self.find_var(name).is_none()
            && !self.prog.enum_elem_by_name.contains_key(&self.prog.full_name(name))
            && self.prog.span_of_const(name).is_none()
            && !self.prog.event_by_name.contains_key(&self.prog.full_name(name)))
    }

    pub(crate) fn none_value(
        &mut self,
        span: Span,
        expected: Option<&PType>,
    ) -> Result<HirExpr, StrictAbort> {
        let error = match expected {
            Some(PType::Error) => return Ok(err_expr(span)),
            Some(ty @ PType::Option(_)) => return Ok(none(ty.clone(), span)),
            Some(ty) => {
                let name = format_type(ty, self.prog);
                let error = Diagnostic::error(
                    span,
                    format!("'none' is an empty option, but the type here is '{name}'"),
                );
                match invalid_option(ty) {
                    None => error.with_help(format!("declare it as 'option[{name}]'")),
                    Some(_) => error,
                }
            }
            None => Diagnostic::error(
                span,
                "'none' does not say what the option can hold, and nothing else here does",
            )
            .with_help("give it a type: 'var x: option[int] = none;'"),
        };
        self.diag.report(error.with_code(codes::E_TYPE_MISMATCH))?;
        Ok(err_expr(span))
    }

    /// The type that `e` itself should have where `expected` is asked for: a value can stand for
    /// an option that holds it.
    pub(crate) fn expected_inside<'t>(
        &self,
        e: &Expr,
        expected: Option<&'t PType>,
    ) -> Option<&'t PType> {
        match expected {
            Some(PType::Option(t)) if !matches!(e, Expr::If { .. }) && !self.is_none(e) => Some(t),
            _ => expected,
        }
    }

    /// The type that `e` should have in a comparison with a value of type `other`:
    /// `x == (if (c) n else none)` compares two options, also for a number `x`.
    pub(crate) fn compared_with(&self, other: &PType, e: &Expr) -> PType {
        fn some_side_is_none(checker: &BodyChecker<'_>, e: &Expr) -> bool {
            match e {
                Expr::If { then, other, .. } => {
                    some_side_is_none(checker, then) || some_side_is_none(checker, other)
                }
                _ => checker.is_none(e),
            }
        }
        let is_choice = matches!(e, Expr::If { .. }) && some_side_is_none(self, e);
        match other {
            PType::Error => PType::Error,
            ty if is_choice && invalid_option(ty).is_none() => PType::Option(Box::new(ty.beside())),
            ty => ty.beside(),
        }
    }

    /// Where an option is asked for, a value of the type inside becomes an option that holds it.
    pub(crate) fn as_option(&self, value: HirExpr, expected: Option<&PType>) -> HirExpr {
        match expected {
            Some(ty @ PType::Option(inner))
                if !matches!(value.ty, PType::Option(_) | PType::Null | PType::Error)
                    && is_assignable_from(inner, &value.ty, self.prog) =>
            {
                HirExpr {
                    ty: ty.clone(),
                    span: value.span,
                    kind: HirExprKind::Collection {
                        op: CollectionOp::Some,
                        args: vec![value],
                    },
                }
            }
            _ => value,
        }
    }

    /// `if (var x = e) a else b`. The value of `e` is computed once, and `x` is a copy of what is
    /// inside.
    #[inline(never)]
    pub(crate) fn check_if_var(
        &mut self,
        name: &Ident,
        value: &Expr,
        then_branch: &Stmt,
        else_branch: Option<&Stmt>,
        span: Span,
    ) -> Result<HirStmt, StrictAbort> {
        let checked = self.check_expr(value)?;
        let inner = match &checked.ty {
            PType::Option(t) => (**t).clone(),
            PType::Error => PType::Error,
            ty => {
                let found = format_type(ty, self.prog);
                let text = format!(
                    "`if (var {} = ..)` looks into an option, but this has type '{found}'",
                    name.as_str()
                );
                let error = Diagnostic::error(checked.span, text).with_code(codes::E_TYPE_MISMATCH);
                self.diag.report(match ty {
                    PType::Bool => error.with_help(
                        "for a condition, declare the variable before: 'var x = ..; if (x) { .. }'",
                    ),
                    _ => error.with_help("declare the variable before the `if`"),
                })?;
                PType::Error
            }
        };

        let mut out = Vec::new();
        let option = match checked.kind {
            HirExprKind::Var(_) => checked,
            _ => {
                let (store, var) = self.store("option", checked, false);
                out.push(store);
                var
            }
        };
        let outer = self.locals.clone();
        let var = self.declare_local(name, inner.clone(), false)?;
        self.prog.vars[var.0 as usize].read_only = Some(ReadOnly::InsideOption);
        let body = self.check_stmt(then_branch);
        self.locals = outer;
        let body = body?;
        let otherwise = match else_branch {
            Some(e) => Some(Box::new(self.check_stmt(e)?)),
            None => None,
        };
        if inner.is_error() {
            return Ok(HirStmt::Error(span));
        }

        let at = option.span;
        let is_some = binary(BinOp::Ne, option.clone(), none(option.ty.clone(), at), at);
        // It holds a value here, so the other one is never used.
        let inside = HirExpr {
            kind: HirExprKind::Collection {
                op: CollectionOp::ValueOr,
                args: vec![option, none(inner.clone(), at)],
            },
            ty: inner.clone(),
            span: at,
        };
        let copy = assign_var(var, inner, inside, name.span, at);
        out.push(HirStmt::If {
            cond: is_some,
            then_branch: Box::new(block(vec![copy, body], then_branch.span())),
            else_branch: otherwise,
            span,
        });
        Ok(block(out, span))
    }
}
