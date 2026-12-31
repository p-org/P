//! The names of enum values: `RED`, or `Color.RED`.

use p_diag::{Diagnostic, StrictAbort, codes};
use p_span::Span;
use p_syntax::ast::{Expr, Ident};
use smol_str::SmolStr;

use crate::check::{BodyChecker, err_expr};
use crate::hir::{EnumElemId, EnumId, HirExpr, HirExprKind};
use crate::index::SymbolRef;
use crate::literals::has_literal;
use crate::ty::PType;

impl BodyChecker<'_> {
    /// The enums with a value called `name`.
    fn enums_with(&self, name: &Ident) -> Vec<(EnumId, EnumElemId)> {
        let name = &self.prog.full_name(name);
        let first = self.prog.enum_elem_by_name.get(name);
        let others = self.prog.shared_enum_elems.get(name);
        (first.into_iter())
            .chain(others.into_iter().flatten())
            .copied()
            .collect()
    }

    /// Whether `e` only has a meaning together with the type that its place asks for, because it
    /// is the name of values of several enums.
    pub(crate) fn is_shared_enum_value(&self, e: &Expr) -> bool {
        let Expr::Ident(id) = e else {
            return false;
        };
        self.prog
            .shared_enum_elems
            .contains_key(&self.prog.full_name(id))
            && self.find_var(id).is_none()
    }

    /// Whether the type of `e` can depend on the place where it stands.
    fn needs_type(&self, e: &Expr) -> bool {
        match e {
            Expr::Tuple(es, _) => es.iter().any(|e| self.needs_type(e)),
            Expr::NamedTuple(fs, _) => fs.iter().any(|(_, e)| self.needs_type(e)),
            Expr::If { then, other, .. } => self.needs_type(then) && self.needs_type(other),
            Expr::Build { element, .. } => self.needs_type(element),
            _ => has_literal(e) || self.is_shared_enum_value(e) || self.is_none(e),
        }
    }

    /// Whether `e` can be of more than one type: `(1, 2)` is also an `(option[int], int)`.
    fn can_adapt(&self, e: &Expr) -> bool {
        matches!(e, Expr::Tuple(..) | Expr::NamedTuple(..) | Expr::If { .. }) || self.needs_type(e)
    }

    /// Whether `e` has no type of its own, as `{}`, `none` or `[none, none]`.
    fn has_no_type(&self, e: &Expr) -> bool {
        match e {
            Expr::Seq(es, _) | Expr::Set(es, _) => es.iter().all(|e| self.has_no_type(e)),
            Expr::Map(es, _) => {
                (es.iter()).all(|(k, v)| self.has_no_type(k) || self.has_no_type(v))
            }
            Expr::Build { element, .. } => self.has_no_type(element),
            Expr::Tuple(es, _) => es.iter().any(|e| self.has_no_type(e)),
            Expr::NamedTuple(fs, _) => fs.iter().any(|(_, e)| self.has_no_type(e)),
            Expr::If { then, other, .. } => self.has_no_type(then) && self.has_no_type(other),
            _ => self.is_shared_enum_value(e) || self.is_none(e),
        }
    }

    /// Whether to look at `other` first, as it says more about the type of `e` than `e` itself.
    pub(crate) fn type_comes_from(&self, other: &Expr, e: &Expr) -> bool {
        self.says_less(e, other) || self.can_adapt(e) && !self.can_adapt(other)
    }

    /// Whether `other` says something about its type that `e` does not say.
    pub(crate) fn says_less(&self, e: &Expr, other: &Expr) -> bool {
        self.has_no_type(e) && !self.has_no_type(other)
            || self.needs_type(e) && !self.needs_type(other)
    }

    fn enum_expr(&mut self, (eid, elem): (EnumId, EnumElemId), name: Span, span: Span) -> HirExpr {
        self.prog
            .index
            .record_ref(SymbolRef::EnumElem(eid, elem), name);
        HirExpr {
            kind: HirExprKind::EnumElem(eid, elem),
            ty: PType::Enum(eid),
            span,
        }
    }

    /// `RED`: the value of the enum that the place asks for, or of the only enum that has it.
    pub(crate) fn enum_value(
        &mut self,
        name: &Ident,
        expected: Option<&PType>,
    ) -> Result<HirExpr, StrictAbort> {
        let found = self.enums_with(name);
        let of_expected = |&&(eid, _): &&(EnumId, EnumElemId)| Some(&PType::Enum(eid)) == expected;
        if let Some(&value) = found.iter().find(of_expected).or(match &found[..] {
            [only] => Some(only),
            _ => None,
        }) {
            return Ok(self.enum_expr(value, name.span, name.span));
        }
        let of = |&(eid, _): &(EnumId, EnumElemId)| self.prog.enums[eid.0 as usize].name.clone();
        let enums: Vec<String> = found.iter().map(|v| format!("'{}'", of(v))).collect();
        let message = format!("'{}' is a value of {}", name.as_str(), enums.join(" and "));
        let help = format!("write `{}.{}`", of(&found[0]), name.as_str());
        self.diag.report(
            Diagnostic::error(name.span, message)
                .with_code(codes::E_UNDEF_VAR)
                .with_help(help),
        )?;
        Ok(err_expr(name.span))
    }

    /// `Color.RED`, unless `Color` is a variable here.
    pub(crate) fn qualified_enum_value(
        &mut self,
        base: &Expr,
        field: &Ident,
        span: Span,
    ) -> Result<Option<HirExpr>, StrictAbort> {
        let Expr::Ident(name) = base else {
            return Ok(None);
        };
        let Some(&eid) = self.prog.enum_by_name.get(&self.prog.full_name(name)) else {
            return Ok(None);
        };
        if self.find_var(name).is_some() {
            return Ok(None);
        }
        self.prog.index.record_ref(SymbolRef::Enum(eid), name.span);
        let elements = &self.prog.enums[eid.0 as usize].elements;
        if let Some(elem) = elements.iter().find(|e| e.name == field.name) {
            let value = (eid, elem.id);
            return Ok(Some(self.enum_expr(value, field.span, span)));
        }
        let message = format!("enum '{}' has no value '{}'", name.as_str(), field.as_str());
        let names: Vec<SmolStr> = elements.iter().map(|e| e.name.clone()).collect();
        self.diag.report(crate::with_did_you_mean(
            Diagnostic::error(field.span, message).with_code(codes::E_UNDEF_VAR),
            field.as_str(),
            names.iter().map(SmolStr::as_str),
        ))?;
        Ok(Some(err_expr(span)))
    }
}
