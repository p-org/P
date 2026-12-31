//! Expressions about all elements of a collection: `forall (x in s) :: e`, `exists (x in s) :: e`,
//! `{e for x in s if c}` and `[e for x in s if c]`.

use p_diag::{Diagnostic, StrictAbort, codes};
use p_span::Span;
use p_syntax::ast::{Expr, ForOver, Ident, InBinder, Param, QuantBinder, QuantKind};
use rustc_hash::FxHashMap;

use crate::check::{BodyChecker, QUANTIFIED, err_expr};
use crate::env::{alloc_var, check_constant_collision, resolve_type_expr};
use crate::hir::{
    CollectionOp, HirExpr, HirExprKind, HirQuery, QueryOp, QueryOver, VarId, VarRole,
};
use crate::literals::Elements;
use crate::ty::{PType, format_type};

impl BodyChecker<'_> {
    /// `forall` or `exists`. Each variable in `x in s` gets a quantifier of its own, inside those
    /// before it.
    pub(crate) fn check_quant(
        &mut self,
        kind: QuantKind,
        diff: bool,
        binders: &[QuantBinder],
        body: &Expr,
        span: Span,
    ) -> Result<HirExpr, StrictAbort> {
        let typed = |b: &&QuantBinder| matches!(b, QuantBinder::Typed(_));
        let (first, rest) = binders.split_at(binders.iter().take_while(typed).count());
        if !first.is_empty() {
            let first = first.iter().filter_map(|b| match b {
                QuantBinder::Typed(p) => Some(p),
                QuantBinder::In(_) => None,
            });
            return self.check_unbounded(kind, diff, first.collect(), rest, body, span);
        }
        let Some((QuantBinder::In(binder), rest)) = rest.split_first() else {
            let body = self.check_expr(body)?;
            if !body.ty.is_error() && body.ty != PType::Bool {
                let found = format_type(&body.ty, self.prog);
                let text = format!("quantifier body must have type 'bool', found '{found}'");
                let code = match self.verif_mode {
                    true => codes::E_VERIF_TYPE,
                    false => codes::E_TYPE_MISMATCH,
                };
                self.diag
                    .report(Diagnostic::error(body.span, text).with_code(code))?;
            }
            return Ok(body);
        };
        if diff {
            let text = "'new' is about messages, so its variables have types: write 'e: E'";
            let error = Diagnostic::error(binder.span, text);
            self.diag.report(error.with_code(codes::E_VERIF_TYPE))?;
        }
        let (op, who) = match kind {
            QuantKind::Forall => (QueryOp::All, "'forall'"),
            QuantKind::Exists => (QueryOp::Any, "'exists'"),
        };
        let query = self.check_query(op, who, binder, |me| {
            Ok((None, me.check_quant(kind, diff, rest, body, span)?))
        })?;
        Ok(query_expr(query, PType::Bool, span))
    }

    /// `{e for x in s if c}` or `[e for x in s if c]`.
    pub(crate) fn check_build(
        &mut self,
        is_seq: bool,
        element: &Expr,
        binder: &InBinder,
        cond: Option<&Expr>,
        expected: Option<&PType>,
        span: Span,
    ) -> Result<HirExpr, StrictAbort> {
        let mut elements = Elements::new(match expected {
            Some(PType::Seq(t)) if is_seq => Some((**t).clone()),
            Some(PType::Set(t)) if !is_seq => Some((**t).clone()),
            _ => None,
        });
        let query = self.check_query(QueryOp::Build, "'for'", binder, |me| {
            let cond = match cond {
                Some(cond) => {
                    let cond = me.check_expr(cond)?;
                    me.check_assignable(&PType::Bool, &cond.ty, cond.span)?;
                    Some(cond)
                }
                None => None,
            };
            Ok((cond, me.check_element(element, &mut elements)?))
        })?;
        if let QueryOver::Collection(all) = &query.over
            && is_seq
            && matches!(all.ty, PType::Set(_) | PType::Map(..))
        {
            let what = match all.ty {
                PType::Set(_) => "the elements of a set",
                _ => "the keys of a map",
            };
            let text = format!("{what} have no order, so they cannot make a sequence");
            let error = Diagnostic::error(all.span, text).with_help("build a set: '{.. for ..}'");
            self.diag.report(error.with_code(codes::E_TYPE_MISMATCH))?;
        }
        let element = elements.ty();
        let ty = match (is_seq, element.is_error()) {
            (_, true) => PType::Error,
            (true, _) => PType::Seq(Box::new(element)),
            (false, _) => PType::Set(Box::new(element)),
        };
        Ok(query_expr(query, ty, span))
    }

    /// Checks what `binder` goes through, and then `parts` with its variables.
    fn check_query(
        &mut self,
        op: QueryOp,
        who: &str,
        binder: &InBinder,
        parts: impl FnOnce(&mut Self) -> Result<(Option<HirExpr>, HirExpr), StrictAbort>,
    ) -> Result<HirQuery, StrictAbort> {
        let (over, types) = self.check_over(&binder.vars, &binder.over, who)?;
        let mut frame = FxHashMap::default();
        let mut vars = Vec::with_capacity(binder.vars.len());
        for (name, ty) in binder.vars.iter().zip(types) {
            // Both variables of one binder are new, so they are compared as well.
            self.quant_binders.push(std::mem::take(&mut frame));
            let taken = self.report_if_taken(name);
            frame = self.quant_binders.pop().unwrap_or_default();
            taken?;
            let vid = self.bind(name, ty);
            frame.insert(name.name.clone(), vid);
            vars.push(vid);
        }
        self.quant_binders.push(frame);
        let parts = parts(self);
        self.quant_binders.pop();
        let (cond, body) = parts?;
        Ok(HirQuery {
            op,
            item: vars[0],
            value: vars.get(1).copied(),
            over,
            cond,
            body,
        })
    }

    /// What a `for` or a query goes through, with the types of its one or two variables.
    pub(crate) fn check_over(
        &mut self,
        vars: &[Ident],
        over: &ForOver,
        who: &str,
    ) -> Result<(QueryOver, [PType; 2]), StrictAbort> {
        match over {
            ForOver::Range(lo, hi) => {
                let bounds = [self.check_expr(lo)?, self.check_expr(hi)?];
                for bound in &bounds {
                    self.check_assignable(&PType::Int, &bound.ty, bound.span)?;
                }
                if let Some(extra) = vars.get(1) {
                    let text = format!("a range has one variable; remove '{}'", extra.as_str());
                    self.report_loop(extra.span, text)?;
                }
                let [lo, hi] = bounds;
                Ok((QueryOver::Range(lo, hi), [PType::Int, PType::Error]))
            }
            ForOver::Collection(e) => {
                let all = self.check_expr(e)?;
                let types = self.element_types(&all, vars.len(), who)?;
                Ok((QueryOver::Collection(all), types))
            }
        }
    }

    fn element_types(
        &mut self,
        collection: &HirExpr,
        vars: usize,
        who: &str,
    ) -> Result<[PType; 2], StrictAbort> {
        Ok(match (&collection.ty, vars) {
            (PType::Map(k, v), 2) => [(**k).clone(), (**v).clone()],
            (PType::Seq(t) | PType::Set(t) | PType::Map(t, _), 1) => [(**t).clone(), PType::Error],
            (PType::Error, _) => [PType::Error, PType::Error],
            (ty, _) => {
                let found = format_type(ty, self.prog);
                let text = match ty {
                    PType::Int => {
                        "a number is not a collection; to count, write '0 ..< n'".to_string()
                    }
                    PType::Seq(_) | PType::Set(_) => {
                        format!("two variables go through a map, found '{found}'")
                    }
                    _ => {
                        format!(
                            "{who} goes through a seq, a set, a map or a range, found '{found}'"
                        )
                    }
                };
                self.report_loop(collection.span, text)?;
                [PType::Error, PType::Error]
            }
        })
    }

    /// `forall (n: Node) :: ..`, which only specifications have.
    fn check_unbounded(
        &mut self,
        kind: QuantKind,
        diff: bool,
        binders: Vec<&Param>,
        rest: &[QuantBinder],
        body: &Expr,
        span: Span,
    ) -> Result<HirExpr, StrictAbort> {
        if !self.verif_mode {
            let (word, name) = match kind {
                QuantKind::Forall => ("forall", binders[0].name.as_str()),
                QuantKind::Exists => ("exists", binders[0].name.as_str()),
            };
            let text = "quantifier expression is only allowed in verification specifications";
            let error = Diagnostic::error(span, text).with_help(format!(
                "for the elements of a collection, write '{word} ({name} in s) :: ..'"
            ));
            self.diag.report(error.with_code(codes::E_VERIF_TYPE))?;
            return Ok(err_expr(span));
        }
        let mut frame = FxHashMap::default();
        let mut ids = Vec::with_capacity(binders.len());
        for b in binders {
            check_constant_collision(&b.name, QUANTIFIED, self.prog, self.diag)?;
            let ty = resolve_type_expr(&b.ty, self.prog, self.diag)?;
            let vid = self.bind(&b.name, ty);
            frame.insert(b.name.name.clone(), vid);
            ids.push(vid);
        }
        self.quant_binders.push(frame);
        let body = self.check_quant(kind, diff, rest, body, span);
        self.quant_binders.pop();
        Ok(HirExpr {
            kind: HirExprKind::Quant {
                kind,
                diff,
                binders: ids,
                body: Box::new(body?),
            },
            ty: PType::Bool,
            span,
        })
    }

    fn bind(&mut self, name: &Ident, ty: PType) -> VarId {
        let role = VarRole::QuantBinder;
        alloc_var(
            self.prog,
            name.name.clone(),
            ty,
            false,
            role,
            None,
            name.span,
        )
    }
}

fn query_expr(mut query: HirQuery, ty: PType, span: Span) -> HirExpr {
    // Only a sequence can show the order of the keys. For anything else, the map itself will do.
    if let QueryOver::Collection(all) = &mut query.over
        && !matches!(ty, PType::Seq(_))
    {
        let map = match &mut all.kind {
            HirExprKind::Keys(map) => Some(&mut **map),
            HirExprKind::Collection { op, args } if *op == CollectionOp::KeySet => args.first_mut(),
            _ => None,
        };
        if let Some(map) = map {
            *all = std::mem::replace(map, err_expr(span));
        }
    }
    HirExpr {
        kind: HirExprKind::Query(Box::new(query)),
        ty,
        span,
    }
}
