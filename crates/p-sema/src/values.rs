//! `if (c) a else b`, `r with (f = x)` and `f"a {x}"`.

use p_diag::{Diagnostic, StrictAbort, codes};
use p_span::Span;
use p_syntax::ast::{Expr, Ident};
use rustc_hash::FxHashMap;
use smol_str::SmolStr;

use crate::check::{BodyChecker, err_expr};
use crate::hir::{CollectionOp, HirExpr, HirExprKind};
use crate::ty::{PType, format_type, is_assignable_from, is_same_type};

impl BodyChecker<'_> {
    /// `expected` is the type that the place asks for, if it is known. Without it, one of the two
    /// values must have a type that also fits the other.
    #[inline(never)]
    pub(crate) fn check_if_expr(
        &mut self,
        [cond, then, other]: [&Expr; 3],
        expected: Option<&PType>,
        span: Span,
    ) -> Result<HirExpr, StrictAbort> {
        let cond = self.check_expr(cond)?;
        self.check_assignable(&PType::Bool, &cond.ty, cond.span)?;
        let (then, other) = match expected {
            Some(_) => (
                self.check_expr_with(then, expected)?,
                self.check_expr_with(other, expected)?,
            ),
            None if self.says_less(then, other) => {
                let other = self.check_expr(other)?;
                (self.check_expr_with(then, Some(&other.ty.beside()))?, other)
            }
            None => {
                let then = self.check_expr(then)?;
                let other = self.check_expr_with(other, Some(&then.ty.beside()))?;
                (then, other)
            }
        };

        // With an option on one side, the other can be a value that it could hold.
        let then = self.as_option(then, Some(&other.ty));
        let other = self.as_option(other, Some(&then.ty));

        let fits = |ty: &PType, value: &HirExpr| is_assignable_from(ty, &value.ty, self.prog);
        let fits_both = |ty: &PType| fits(ty, &then) && fits(ty, &other);
        // `if (c) { a } else { b }` holds two sets.
        let is_block = |value: &HirExpr| match (&value.ty, expected) {
            (PType::Set(t), Some(ty)) => is_assignable_from(ty, t, self.prog),
            _ => false,
        };
        let blocks = is_block(&then) && is_block(&other) && !expected.is_some_and(fits_both);
        let is_same = is_same_type(&then.ty, &other.ty, self.prog);
        let ty = if then.ty.is_error() || other.ty.is_error() {
            PType::Error
        } else if is_same && !blocks {
            then.ty.clone()
        } else if let Some(ty) = expected.filter(|ty| fits_both(ty)) {
            ty.clone()
        } else if let Some(ty) = [&then.ty, &other.ty]
            .into_iter()
            .find(|ty| !blocks && fits_both(ty))
        {
            ty.clone()
        } else if expected.is_none() && then.ty.is_machine() && other.ty.is_machine() {
            PType::Machine
        } else {
            let wrong = expected.map_or(Vec::new(), |ty| {
                let wrong = [&then, &other].into_iter().filter(|value| !fits(ty, value));
                wrong.map(|value| (ty, value)).collect()
            });
            if wrong.is_empty() {
                self.report_different(&then, &other)?;
            }
            for (ty, value) in wrong {
                let expected = format_type(ty, self.prog);
                let found = format_type(&value.ty, self.prog);
                let text = format!("type mismatch: expected '{expected}', found '{found}'");
                let mut error =
                    Diagnostic::error(value.span, text).with_code(codes::E_TYPE_MISMATCH);
                if matches!(&value.ty, PType::Set(t) if is_assignable_from(ty, t, self.prog)) {
                    error = error.with_help(NO_BLOCKS);
                }
                self.diag.report(error)?;
            }
            PType::Error
        };
        Ok(HirExpr {
            kind: HirExprKind::If(vec![cond, then, other]),
            ty,
            span,
        })
    }

    fn report_different(&mut self, then: &HirExpr, other: &HirExpr) -> Result<(), StrictAbort> {
        let found = format_type(&other.ty, self.prog);
        let first = format_type(&then.ty, self.prog);
        let text = format!(
            "type mismatch: this has type '{found}', but the value before `else` has type '{first}'"
        );
        let error = Diagnostic::error(other.span, text).with_code(codes::E_TYPE_MISMATCH);
        self.diag
            .report(error.with_secondary(then.span, "this value"))
    }

    #[inline(never)]
    pub(crate) fn check_with(
        &mut self,
        base: &Expr,
        fields: &[(Ident, Expr)],
        expected: Option<&PType>,
        span: Span,
    ) -> Result<HirExpr, StrictAbort> {
        let mut out = self.check_expr_with(base, expected)?;
        let ty = out.ty.clone();
        let known: &[(SmolStr, PType)] = match &ty {
            PType::NamedTuple(known) => known,
            _ => {
                if !ty.is_error() {
                    let found = format_type(&ty, self.prog);
                    let text = format!("`with` needs a named tuple, but this has type '{found}'");
                    self.diag.report(
                        Diagnostic::error(out.span, text).with_code(codes::E_INVALID_FIELD),
                    )?;
                }
                &[]
            }
        };
        let mut seen: FxHashMap<&SmolStr, Span> = FxHashMap::default();
        for (name, value) in fields {
            let place = known.iter().position(|(n, _)| *n == name.name);
            let field = place.map(|i| &known[i].1);
            let value = self.check_expr_with(value, field)?;
            if let Some(&first) = seen.get(&name.name) {
                let text = format!("field '{}' has two values", name.as_str());
                self.diag.report(
                    Diagnostic::error(name.span, text)
                        .with_code(codes::E_DUP_DECL)
                        .with_secondary(first, "here"),
                )?;
                continue;
            }
            seen.insert(&name.name, name.span);
            let (Some(place), Some(field)) = (place, field) else {
                if !known.is_empty() {
                    let text = format!("unknown field '{}' on named tuple", name.as_str());
                    self.diag.report(crate::with_did_you_mean(
                        Diagnostic::error(name.span, text).with_code(codes::E_INVALID_FIELD),
                        name.as_str(),
                        known.iter().map(|(n, _)| n.as_str()),
                    ))?;
                }
                continue;
            };
            self.check_assignable(field, &value.ty, value.span)?;
            self.record_expr_type(name.span, field);
            out = HirExpr {
                kind: HirExprKind::Collection {
                    op: CollectionOp::With(place),
                    args: vec![out, value],
                },
                ty: ty.clone(),
                span,
            };
        }
        match known.is_empty() {
            true => Ok(err_expr(span)),
            false => Ok(out),
        }
    }
}

const NO_BLOCKS: &str = "write the values without `{` and `}`, which make a set";

/// The text of `f"a {{b}}"`, which has no values.
pub(crate) fn plain_text(template: &str) -> String {
    template.replace("{{", "{").replace("}}", "}")
}
