//! Collections written out, such as `[1, 2]`, `{a, b}` and `{1: a}`.

use std::collections::{BTreeMap, BTreeSet};

use p_diag::{Diagnostic, StrictAbort, codes};
use p_syntax::ast::{Expr, UnaryOp};
use smol_str::SmolStr;

use crate::check::{BodyChecker, err_expr};
use crate::hir::{CollectionOp, EnumElemId, EnumId, EventId, HirExpr, HirExprKind};
use crate::ty::{PType, format_type, is_assignable_from};

/// Whether the type of `e` can depend on the place where it stands.
pub(crate) fn has_literal(e: &Expr) -> bool {
    match e {
        Expr::Seq(..) | Expr::Set(..) | Expr::Map(..) | Expr::Build { .. } => true,
        Expr::Tuple(es, _) => es.iter().any(has_literal),
        Expr::NamedTuple(fs, _) => fs.iter().any(|(_, e)| has_literal(e)),
        Expr::If { then, other, .. } => has_literal(then) && has_literal(other),
        _ => false,
    }
}

/// A value that is known before the model runs.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Constant {
    Bool(bool),
    Int(i64),
    Float(u64),
    String(SmolStr),
    Enum(EnumId, EnumElemId),
    Event(EventId),
    /// An empty option. One that is not empty is the value in it.
    None,
    Tuple(Vec<Constant>),
    NamedTuple(Vec<(SmolStr, Constant)>),
    Seq(Vec<Constant>),
    Set(BTreeSet<Constant>),
    Map(BTreeMap<Constant, Constant>),
}

impl Constant {
    /// The number of elements of a collection.
    pub(crate) fn size(&self) -> Option<usize> {
        match self {
            Constant::Seq(es) => Some(es.len()),
            Constant::Set(es) => Some(es.len()),
            Constant::Map(es) => Some(es.len()),
            _ => None,
        }
    }
}

pub(crate) fn constant(e: &HirExpr) -> Option<Constant> {
    let all = |es: &[HirExpr]| es.iter().map(constant).collect::<Option<Vec<_>>>();
    // Zero has two encodings.
    let float = |x: f64| Constant::Float(if x == 0.0 { 0 } else { x.to_bits() });
    Some(match &e.kind {
        HirExprKind::Bool(b) => Constant::Bool(*b),
        HirExprKind::Int(n) => Constant::Int(*n),
        HirExprKind::Float(x) => float(*x),
        HirExprKind::String(s) => Constant::String(s.as_str().into()),
        HirExprKind::EnumElem(e, elem) => Constant::Enum(*e, *elem),
        HirExprKind::EventRef(event) => Constant::Event(*event),
        HirExprKind::Unary {
            op: UnaryOp::Neg,
            expr,
        } => match expr.kind {
            HirExprKind::Int(n) => Constant::Int(n.checked_neg()?),
            HirExprKind::Float(x) => float(-x),
            _ => return None,
        },
        HirExprKind::Tuple(es) => Constant::Tuple(all(es)?),
        HirExprKind::NamedTuple(fs) => Constant::NamedTuple(
            fs.iter()
                .map(|(n, e)| Some((n.clone(), constant(e)?)))
                .collect::<Option<_>>()?,
        ),
        HirExprKind::Default(PType::Option(_)) => Constant::None,
        HirExprKind::Default(ty) => collection(ty, Vec::new())?,
        HirExprKind::Collection {
            op: CollectionOp::Some,
            args,
        } => constant(args.first()?)?,
        HirExprKind::Collection {
            op: CollectionOp::Literal,
            args,
        } => collection(&e.ty, all(args)?)?,
        _ => return None,
    })
}

fn collection(ty: &PType, parts: Vec<Constant>) -> Option<Constant> {
    Some(match ty {
        PType::Seq(_) => Constant::Seq(parts),
        PType::Set(_) => Constant::Set(parts.into_iter().collect()),
        PType::Map(..) => {
            let mut parts = parts.into_iter();
            let pairs = std::iter::from_fn(|| Some((parts.next()?, parts.next()?)));
            Constant::Map(pairs.collect())
        }
        _ => return None,
    })
}

/// The pairs of keys of a map literal that could be equal when the model runs, as places in
/// `args`, which holds the keys and values in turn.
pub fn keys_to_compare(args: &[HirExpr]) -> Vec<(usize, usize)> {
    let known: Vec<bool> = args.iter().map(|k| constant(k).is_some()).collect();
    let keys = || (0..args.len()).step_by(2);
    keys()
        .flat_map(|j| keys().take_while(move |i| *i < j).map(move |i| (i, j)))
        .filter(|&(i, j)| !known[i] || !known[j])
        .collect()
}

impl BodyChecker<'_> {
    /// `expected` is the type that the place of the collection asks for, if it is known.
    pub(crate) fn check_literal(
        &mut self,
        e: &Expr,
        expected: Option<&PType>,
    ) -> Result<HirExpr, StrictAbort> {
        let span = e.span();
        if matches!(e, Expr::Seq(es, _) | Expr::Set(es, _) if es.is_empty()) {
            return self.empty_literal(e, expected);
        }
        let (args, ty) = match e {
            Expr::Seq(es, _) | Expr::Set(es, _) => {
                let element = match expected {
                    Some(PType::Seq(t) | PType::Set(t)) => Some((**t).clone()),
                    _ => None,
                };
                let mut args = Vec::with_capacity(es.len());
                let mut element = Elements::new(element);
                for e in es {
                    args.push(self.check_element(e, &mut element)?);
                }
                let element = Box::new(element.ty());
                let ty = match e {
                    Expr::Seq(..) => PType::Seq(element),
                    _ => PType::Set(element),
                };
                (args, ty)
            }
            Expr::Map(pairs, _) => {
                let (key, value) = match expected {
                    Some(PType::Map(k, v)) => (Some((**k).clone()), Some((**v).clone())),
                    _ => (None, None),
                };
                let (mut key, mut value) = (Elements::new(key), Elements::new(value));
                let mut args = Vec::with_capacity(pairs.len() * 2);
                for (k, v) in pairs {
                    args.push(self.check_element(k, &mut key)?);
                    args.push(self.check_element(v, &mut value)?);
                }
                self.check_keys(&args)?;
                (args, PType::Map(Box::new(key.ty()), Box::new(value.ty())))
            }
            _ => return Ok(err_expr(span)),
        };
        let is_error = match &ty {
            PType::Seq(t) | PType::Set(t) => t.is_error(),
            PType::Map(k, v) => k.is_error() || v.is_error(),
            _ => false,
        };
        if is_error {
            return Ok(err_expr(span));
        }
        Ok(HirExpr {
            kind: HirExprKind::Collection {
                op: CollectionOp::Literal,
                args,
            },
            ty,
            span,
        })
    }

    fn empty_literal(
        &mut self,
        e: &Expr,
        expected: Option<&PType>,
    ) -> Result<HirExpr, StrictAbort> {
        let span = e.span();
        let is_seq = matches!(e, Expr::Seq(..));
        let error = match expected.filter(|ty| !matches!(ty, PType::Any | PType::Data)) {
            Some(PType::Error) => return Ok(err_expr(span)),
            Some(ty) if ty.is_container() && is_seq == matches!(ty, PType::Seq(_)) => {
                return Ok(HirExpr {
                    kind: HirExprKind::Default(ty.clone()),
                    ty: ty.clone(),
                    span,
                });
            }
            Some(ty) => {
                let (what, other) = match is_seq {
                    true => ("'[]' is a sequence", "{}"),
                    false => ("'{}' is a set or a map", "[]"),
                };
                let name = format_type(ty, self.prog);
                let error =
                    Diagnostic::error(span, format!("{what}, but the type here is '{name}'"));
                match ty.is_container() {
                    true => error.with_help(format!("write '{other}'")),
                    false => error,
                }
            }
            None => {
                let (what, example) = match is_seq {
                    true => ("'[]' does not say what it holds", "seq[int] = []"),
                    false => ("'{}' does not say what it holds", "set[int] = {}"),
                };
                Diagnostic::error(span, format!("{what}, and nothing else here does"))
                    .with_help(format!("give it a type: 'var x: {example};'"))
            }
        };
        self.diag.report(error.with_code(codes::E_TYPE_MISMATCH))?;
        Ok(err_expr(span))
    }

    pub(crate) fn check_element(
        &mut self,
        e: &Expr,
        all: &mut Elements,
    ) -> Result<HirExpr, StrictAbort> {
        let beside = (all.ty.as_ref()).map(|ty| match all.is_inferred {
            true => ty.beside(),
            false => ty.clone(),
        });
        let checked = self.check_expr_with(e, beside.as_ref())?;
        let Some(ty) = &all.ty else {
            if checked.ty == PType::Null {
                let error = Diagnostic::error(
                    checked.span,
                    "'null' does not say what the collection holds; declare its type",
                );
                self.diag.report(error.with_code(codes::E_TYPE_MISMATCH))?;
                all.ty = Some(PType::Error);
            } else {
                all.ty = Some(checked.ty.clone());
            }
            return Ok(checked);
        };
        if !all.is_inferred {
            self.check_assignable(ty, &checked.ty, checked.span)?;
        } else if ty.is_machine() && checked.ty.is_machine() {
            if !is_assignable_from(ty, &checked.ty, self.prog) {
                all.ty = Some(PType::Machine);
            }
        } else if !is_assignable_from(ty, &checked.ty, self.prog) {
            let first = format_type(ty, self.prog);
            let found = format_type(&checked.ty, self.prog);
            self.diag.report(
                Diagnostic::error(
                    checked.span,
                    format!(
                        "type mismatch: the first element has type '{first}', but this has type '{found}'"
                    ),
                )
                .with_code(codes::E_TYPE_MISMATCH)
                .with_help("declare the type of the collection if it holds both"),
            )?;
        }
        Ok(checked)
    }

    /// Reports the keys that are there twice for certain. `args` holds keys and values in turn.
    fn check_keys(&mut self, args: &[HirExpr]) -> Result<(), StrictAbort> {
        let mut seen = BTreeSet::new();
        for key in args.iter().step_by(2) {
            if constant(key).is_some_and(|k| !seen.insert(k)) {
                self.diag.report(
                    Diagnostic::error(key.span, "this key is already in the map")
                        .with_code(codes::E_DUP_KEY)
                        .with_help("remove one of the two"),
                )?;
            }
        }
        Ok(())
    }
}

/// The type of the elements of a collection: the declared one, or else that of the first element.
pub(crate) struct Elements {
    ty: Option<PType>,
    is_inferred: bool,
}

impl Elements {
    pub(crate) fn new(declared: Option<PType>) -> Self {
        Elements {
            is_inferred: declared.is_none(),
            ty: declared,
        }
    }

    pub(crate) fn ty(self) -> PType {
        self.ty.unwrap_or(PType::Error)
    }
}
