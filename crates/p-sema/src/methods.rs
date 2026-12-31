//! Methods of sequences, sets and maps, such as `s.append(x)` and `m.get(k, d)`. They stand for
//! operations that every engine has.

use p_diag::{Diagnostic, StrictAbort, codes};
use p_span::Span;
use p_syntax::ast::{BinOp, Expr, Ident, LValue, VarDecl};

use crate::check::{BodyChecker, err_expr};
use crate::desugar::{binary, block, can_repeat, find_var, has_call, int, place_is_ghost, read};
use crate::hir::{CollectionOp, HirExpr, HirExprKind, HirLValue, HirLValueKind, HirStmt, VarId};
use crate::options::invalid_option;
use crate::ty::{PType, format_type, is_assignable_from};

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// Gives a value and changes nothing.
    Value,
    /// Changes the collection and gives nothing.
    Change,
    /// Does both.
    Pop,
}
use Kind::{Change, Pop as Pops, Value};

type Method = (&'static str, usize, Kind);

const SEQ: &[Method] = &[
    ("append", 1, Change),
    ("insert", 2, Change),
    ("removeAt", 1, Change),
    ("popFront", 0, Pops),
    ("popBack", 0, Pops),
    ("first", 0, Value),
    ("last", 0, Value),
    ("contains", 1, Value),
    ("indexOf", 1, Value),
    ("slice", 2, Value),
    ("size", 0, Value),
    ("isEmpty", 0, Value),
    ("sum", 0, Value),
    ("min", 0, Value),
    ("max", 0, Value),
];
const SET: &[Method] = &[
    ("add", 1, Change),
    ("remove", 1, Change),
    ("contains", 1, Value),
    ("size", 0, Value),
    ("isEmpty", 0, Value),
    ("union", 1, Value),
    ("intersect", 1, Value),
    ("difference", 1, Value),
    ("isSubsetOf", 1, Value),
    ("sum", 0, Value),
    ("min", 0, Value),
    ("max", 0, Value),
];
const MAP: &[Method] = &[
    ("get", 1, Value),
    ("get", 2, Value),
    ("insertNew", 2, Change),
    ("remove", 1, Change),
    ("keys", 0, Value),
    ("values", 0, Value),
    ("contains", 1, Value),
    ("size", 0, Value),
    ("isEmpty", 0, Value),
];

const OPTION: &[Method] = &[("value", 0, Value), ("getOr", 1, Value)];

/// `s.popFront()` or `s.popBack()`, as the whole right side of an assignment.
pub(crate) struct Pop<'a> {
    base: &'a Expr,
    method: &'a Ident,
}

impl<'a> Pop<'a> {
    pub(crate) fn of(e: &'a Expr) -> Option<Self> {
        match e {
            Expr::MethodCall {
                base, method, args, ..
            } if args.is_empty() && matches!(method.as_str(), "popFront" | "popBack") => {
                Some(Pop { base, method })
            }
            _ => None,
        }
    }
}

impl BodyChecker<'_> {
    pub(crate) fn method_expr(
        &mut self,
        base: &Expr,
        method: &Ident,
        args: &[Expr],
        span: Span,
    ) -> Result<HirExpr, StrictAbort> {
        let base = self.check_expr(base)?;
        let Some(kind) = self.find_method(&base.ty, method, args.len())? else {
            return Ok(err_expr(span));
        };
        let name = method.as_str();
        if kind != Value {
            let text = match kind {
                Pops => format!(
                    "'{name}' changes the sequence, so it must be the whole right side of an \
                     assignment: 'var x = s.{name}();'"
                ),
                _ => format!(
                    "'{name}' changes the collection and gives no value; write it as a statement \
                     of its own"
                ),
            };
            self.report_method(method.span, text, None)?;
            return Ok(err_expr(span));
        }
        let size = |c: HirExpr| HirExpr {
            kind: HirExprKind::Sizeof(Box::new(c)),
            ty: PType::Int,
            span,
        };
        let element = |c: HirExpr, index: HirExpr, ty: PType| HirExpr {
            kind: HirExprKind::Index {
                base: Box::new(c),
                index: Box::new(index),
            },
            ty,
            span,
        };
        let once = |op: CollectionOp, args: Vec<HirExpr>, ty: PType| HirExpr {
            kind: HirExprKind::Collection { op, args },
            ty,
            span,
        };
        Ok(match (name, base.ty.clone()) {
            ("size", _) => size(base),
            ("isEmpty", _) => binary(BinOp::Eq, size(base), int(0, span), span),
            ("contains", PType::Seq(t) | PType::Set(t) | PType::Map(t, _)) => {
                let x = self.check_expr_as(&args[0], &t)?;
                // 'x in c' evaluates 'x' first.
                let same = !has_call(&x) && (!has_call(&base) || can_repeat(&x, true, self.prog));
                if same {
                    binary(BinOp::In, x, base, span)
                } else {
                    once(CollectionOp::Contains, vec![base, x], PType::Bool)
                }
            }
            ("first", PType::Seq(t)) => element(base, int(0, span), *t),
            ("last", PType::Seq(t)) => {
                if can_repeat(&base, false, self.prog) {
                    let last = binary(BinOp::Sub, size(base.clone()), int(1, span), span);
                    element(base, last, *t)
                } else {
                    once(CollectionOp::Last, vec![base], *t)
                }
            }
            ("get", PType::Map(k, v)) if args.len() == 1 => {
                let key = self.check_expr_as(&args[0], &k)?;
                if let Some(why) = invalid_option(&v) {
                    let text = format!("'get' with one argument gives an option, but {why}");
                    let help = "use 'k in m' and 'm[k]', or give the value for a missing key: \
                                'm.get(k, d)'";
                    self.report_method(method.span, text, Some(help.to_string()))?;
                    return Ok(err_expr(span));
                }
                once(CollectionOp::Find, vec![base, key], PType::Option(v))
            }
            ("get", PType::Map(k, v)) => {
                let key = self.check_expr_as(&args[0], &k)?;
                let other = self.check_expr_as(&args[1], &v)?;
                once(CollectionOp::Get, vec![base, key, other], *v)
            }
            ("value", PType::Option(_)) if self.verif_mode => {
                let text = "'value' can fail, so it cannot be used here";
                let help = "compare the option itself, as in 'x == 3', or use 'x.getOr(d)'";
                self.report_method(method.span, text.to_string(), Some(help.to_string()))?;
                err_expr(span)
            }
            ("value", PType::Option(t)) => once(CollectionOp::Value, vec![base], *t),
            ("getOr", PType::Option(t)) => {
                let other = self.check_expr_as(&args[0], &t)?;
                once(CollectionOp::ValueOr, vec![base, other], *t)
            }
            ("indexOf", PType::Seq(t)) => {
                let x = self.check_expr_as(&args[0], &t)?;
                let ty = PType::Option(Box::new(PType::Int));
                once(CollectionOp::IndexOf, vec![base, x], ty)
            }
            ("slice", ty @ PType::Seq(_)) => {
                let from = self.check_expr_as(&args[0], &PType::Int)?;
                let to = self.check_expr_as(&args[1], &PType::Int)?;
                once(CollectionOp::Slice, vec![base, from, to], ty)
            }
            ("union" | "intersect" | "difference" | "isSubsetOf", ty) => {
                let other = self.check_expr_as(&args[0], &ty)?;
                let (op, ty) = match name {
                    "union" => (CollectionOp::Union, ty),
                    "intersect" => (CollectionOp::Intersect, ty),
                    "difference" => (CollectionOp::Difference, ty),
                    _ => (CollectionOp::IsSubset, PType::Bool),
                };
                once(op, vec![base, other], ty)
            }
            ("sum" | "min" | "max", PType::Seq(t) | PType::Set(t)) => {
                let works = match &*t {
                    PType::Error => return Ok(err_expr(span)),
                    PType::Int | PType::Float => true,
                    PType::String => name != "sum",
                    _ => false,
                };
                if !works {
                    let text = format!("'{name}' does not work on '{}'", self.show(&base.ty));
                    self.report_method(method.span, text, None)?;
                    return Ok(err_expr(span));
                }
                if name != "sum" && self.verif_mode {
                    let text = format!(
                        "'{name}' fails if there are no elements, so it cannot be used here"
                    );
                    let bound = match name {
                        "min" => "limit <= x",
                        _ => "x <= limit",
                    };
                    let ty = self.show(&t);
                    let help = format!(
                        "say what holds for each element: 'forall (x: {ty}) :: x in c ==> {bound}'"
                    );
                    self.report_method(method.span, text, Some(help))?;
                    return Ok(err_expr(span));
                }
                let op = match name {
                    "sum" => CollectionOp::Sum,
                    "min" => CollectionOp::Least,
                    _ => CollectionOp::Greatest,
                };
                once(op, vec![base], *t)
            }
            ("keys", PType::Map(k, _)) => once(CollectionOp::KeySet, vec![base], PType::Set(k)),
            ("values", PType::Map(_, v)) => HirExpr {
                kind: HirExprKind::Values(Box::new(base)),
                ty: PType::Seq(v),
                span,
            },
            _ => err_expr(span),
        })
    }

    pub(crate) fn method_stmt(
        &mut self,
        base: &LValue,
        method: &Ident,
        args: &[Expr],
        span: Span,
    ) -> Result<HirStmt, StrictAbort> {
        let place = self.check_lvalue(base)?;
        let Some(kind) = self.find_method(&place.ty, method, args.len())? else {
            return Ok(HirStmt::Error(span));
        };
        let name = method.as_str();
        match kind {
            Value => {
                let text = format!("nothing uses the value that '{name}' gives");
                self.report_method(method.span, text, None)?;
                return Ok(HirStmt::Error(span));
            }
            Pops => {
                let text = format!("nothing uses the element that '{name}' gives");
                let help = match name {
                    "popFront" => "to drop the element, write 's.removeAt(0);'",
                    _ => "to drop the element, write 's.removeAt(s.size() - 1);'",
                };
                self.report_method(method.span, text, Some(help.to_string()))?;
                return Ok(HirStmt::Error(span));
            }
            Change => {}
        }
        Ok(match (name, place.ty.clone()) {
            ("append", PType::Seq(t)) => {
                let mut value = self.check_expr_as(&args[0], &t)?;
                let mut out = Vec::new();
                let place = self.fix_place(place, &[&value], None, &mut out);
                // A function in 'value' may add to the sequence, so it runs before 'sizeof'.
                if has_call(&value) {
                    let is_ghost = place_is_ghost(&place, self.prog);
                    let (store, var) = self.store("value", value, is_ghost);
                    out.push(store);
                    value = var;
                }
                out.push(HirStmt::Insert {
                    index: HirExpr {
                        kind: HirExprKind::Sizeof(Box::new(read(&place))),
                        ty: PType::Int,
                        span: place.span,
                    },
                    lhs: place,
                    value,
                    span,
                });
                block(out, span)
            }
            ("insert", PType::Seq(t)) => HirStmt::Insert {
                lhs: place,
                index: self.check_expr_as(&args[0], &PType::Int)?,
                value: self.check_expr_as(&args[1], &t)?,
                span,
            },
            ("insertNew", PType::Map(k, v)) => HirStmt::Insert {
                lhs: place,
                index: self.check_expr_as(&args[0], &k)?,
                value: self.check_expr_as(&args[1], &v)?,
                span,
            },
            ("add", PType::Set(t)) => HirStmt::Add {
                lhs: place,
                value: self.check_expr_as(&args[0], &t)?,
                span,
            },
            ("removeAt", PType::Seq(_)) => HirStmt::Remove {
                lhs: place,
                key: self.check_expr_as(&args[0], &PType::Int)?,
                span,
            },
            ("remove", PType::Set(t) | PType::Map(t, _)) => HirStmt::Remove {
                lhs: place,
                key: self.check_expr_as(&args[0], &t)?,
                span,
            },
            _ => HirStmt::Error(span),
        })
    }

    /// `target = s.popFront();`
    pub(crate) fn pop_assign(
        &mut self,
        target: HirLValue,
        pop: Pop<'_>,
        span: Span,
    ) -> Result<HirStmt, StrictAbort> {
        let Some((seq, element)) = self.check_pop(&pop)? else {
            return Ok(HirStmt::Error(span));
        };
        self.check_assignable(&target.ty, &element, pop.method.span)?;
        let mut out = Vec::new();
        let target = self.fix_place(target, &[&read(&seq)], root(&seq), &mut out);
        self.pop_into(target, seq, &pop, out, span)
    }

    /// `var x = s.popFront();`
    pub(crate) fn pop_declare(
        &mut self,
        decl: &VarDecl,
        declared: Option<PType>,
        pop: Pop<'_>,
    ) -> Result<HirStmt, StrictAbort> {
        let popped = self.check_pop(&pop)?;
        let element = popped.as_ref().map_or(PType::Error, |(_, t)| t.clone());
        let ty = declared.unwrap_or_else(|| element.clone());
        self.check_assignable(&ty, &element, pop.method.span)?;
        let name = &decl.names[0];
        let vid = self.declare_local(name, ty.clone(), decl.is_ghost)?;
        let Some((seq, _)) = popped else {
            return Ok(HirStmt::Error(decl.span));
        };
        let target = HirLValue {
            kind: HirLValueKind::Var(vid),
            ty,
            span: name.span,
        };
        self.pop_into(target, seq, &pop, Vec::new(), decl.span)
    }

    fn check_pop(&mut self, pop: &Pop<'_>) -> Result<Option<(HirLValue, PType)>, StrictAbort> {
        let Some(place) = as_place(pop.base) else {
            let base = self.check_expr(pop.base)?;
            if self.find_method(&base.ty, pop.method, 0)?.is_some() {
                let text = format!(
                    "'{}' changes a variable; store this sequence in one first",
                    pop.method.as_str()
                );
                self.report_method(pop.base.span(), text, None)?;
            }
            return Ok(None);
        };
        let place = self.check_lvalue(&place)?;
        let found = self.find_method(&place.ty, pop.method, 0)?;
        Ok(match place.ty.clone() {
            PType::Seq(t) if found.is_some() => Some((place, *t)),
            _ => None,
        })
    }

    fn pop_into(
        &mut self,
        target: HirLValue,
        seq: HirLValue,
        pop: &Pop<'_>,
        mut out: Vec<HirStmt>,
        span: Span,
    ) -> Result<HirStmt, StrictAbort> {
        let seq = self.fix_place(seq, &[], None, &mut out);
        let at = pop.method.span;
        let index = match pop.method.as_str() {
            "popFront" => int(0, at),
            _ => {
                let size = HirExpr {
                    kind: HirExprKind::Sizeof(Box::new(read(&seq))),
                    ty: PType::Int,
                    span: at,
                };
                binary(BinOp::Sub, size, int(1, at), at)
            }
        };
        let PType::Seq(t) = &seq.ty else {
            return Ok(HirStmt::Error(span));
        };
        let element = HirExpr {
            ty: (**t).clone(),
            kind: HirExprKind::Index {
                base: Box::new(read(&seq)),
                index: Box::new(index.clone()),
            },
            span: at,
        };
        // Where the assignment would change what is removed, the element waits in a variable.
        let apart =
            matches!(target.kind, HirLValueKind::Var(v) if find_var(&read(&seq), v).is_none());
        let (value, late) = if apart {
            (element, None)
        } else {
            let is_ghost = place_is_ghost(&target, self.prog);
            let (store, var) = self.store("element", element, is_ghost);
            (var, Some(store))
        };
        let assign = HirStmt::Assign {
            lhs: target,
            rhs: value,
            span,
        };
        let remove = HirStmt::Remove {
            lhs: seq,
            key: index,
            span,
        };
        match late {
            None => out.extend([assign, remove]),
            Some(store) => out.extend([store, remove, assign]),
        }
        Ok(block(out, span))
    }

    /// `min(a, b)`, `max(a, b)` and `abs(x)`, unless the model declares a function of that name.
    pub(crate) fn built_in_function(
        &mut self,
        name: &Ident,
        args: &[Expr],
        span: Span,
    ) -> Result<Option<HirExpr>, StrictAbort> {
        let op = match name.as_str() {
            "min" => CollectionOp::Min,
            "max" => CollectionOp::Max,
            "abs" => CollectionOp::Abs,
            _ => return Ok(None),
        };
        let is_declared = self
            .prog
            .pure_by_name
            .contains_key(&self.prog.full_name(name));
        if is_declared || self.lookup_fun(name).is_some() {
            return Ok(None);
        }
        let mut values = Vec::with_capacity(args.len());
        for arg in args {
            values.push(self.check_expr(arg)?);
        }
        if values.iter().any(|v| v.ty.is_error()) {
            return Ok(Some(err_expr(span)));
        }
        let name = name.as_str();
        let (fits, count) = match op {
            CollectionOp::Abs => (values.len() == 1, "1 argument"),
            _ => (values.len() >= 2, "2 arguments or more"),
        };
        if !fits {
            let found = values.len();
            let text = format!("'{name}' takes {count}, found {found}");
            let mut error = Diagnostic::error(span, text).with_code(codes::E_ARITY_MISMATCH);
            if let [only] = values.as_slice()
                && matches!(only.ty, PType::Seq(_) | PType::Set(_))
            {
                let help = format!("for the elements of a collection, write 'c.{name}()'");
                error = error.with_help(help);
            }
            self.diag.report(error)?;
            return Ok(Some(err_expr(span)));
        }
        let ty = values[0].ty.clone();
        for value in &values {
            let works = match value.ty {
                PType::Int | PType::Float => true,
                PType::String => op != CollectionOp::Abs,
                _ => false,
            };
            let text = if !works {
                format!("'{name}' does not work on '{}'", self.show(&value.ty))
            } else if value.ty != ty {
                let (first, other) = (self.show(&ty), self.show(&value.ty));
                format!("'{name}' needs values of one type, found '{first}' and '{other}'")
            } else {
                continue;
            };
            let error = Diagnostic::error(value.span, text).with_code(codes::E_TYPE_MISMATCH);
            self.diag.report(error)?;
            return Ok(Some(err_expr(span)));
        }
        let node = |args| HirExpr {
            kind: HirExprKind::Collection { op, args },
            ty: ty.clone(),
            span,
        };
        let mut values = values.into_iter();
        let first = values.next().map(|v| match op {
            CollectionOp::Abs => node(vec![v]),
            _ => v,
        });
        Ok(first.map(|first| values.fold(first, |so_far, v| node(vec![so_far, v]))))
    }

    /// `s + t`, if both are sequences and one of them could hold the elements of the other.
    pub(crate) fn concat(&self, s: &HirExpr, t: &HirExpr, span: Span) -> Option<HirExpr> {
        let ty = match (&s.ty, &t.ty) {
            (a @ PType::Seq(_), b @ PType::Seq(_)) => [(a, b), (b, a)]
                .into_iter()
                .find(|(all, some)| is_assignable_from(all, some, self.prog))
                .map(|(all, _)| all.clone())?,
            _ => return None,
        };
        Some(HirExpr {
            ty,
            kind: HirExprKind::Collection {
                op: CollectionOp::Concat,
                args: vec![s.clone(), t.clone()],
            },
            span,
        })
    }

    fn show(&self, ty: &PType) -> String {
        format_type(ty, self.prog)
    }

    /// Checks `e`, which must be a `ty`.
    fn check_expr_as(&mut self, e: &Expr, ty: &PType) -> Result<HirExpr, StrictAbort> {
        let checked = self.check_expr_with(e, Some(ty))?;
        self.check_assignable(ty, &checked.ty, checked.span)?;
        Ok(checked)
    }

    /// Reports an unknown method or a wrong number of arguments, and gives `None` then.
    fn find_method(
        &mut self,
        ty: &PType,
        method: &Ident,
        args: usize,
    ) -> Result<Option<Kind>, StrictAbort> {
        let methods = match methods_of(ty) {
            Some(methods) => methods,
            None if ty.is_error() => return Ok(None),
            None => {
                let text = format!(
                    "'{}' has no methods; a seq, a set, a map and an option have them",
                    format_type(ty, self.prog)
                );
                let is_machine = matches!(ty, PType::NamedMachine(_) | PType::Machine);
                let help = is_machine.then(|| self.hint_for_machine_call(method));
                self.report_method(method.span, text, help)?;
                return Ok(None);
            }
        };
        let name = method.as_str();
        let named = || methods.iter().filter(|m| m.0 == name);
        let Some(&(_, count, kind)) = named().find(|m| m.1 == args).or(named().next()) else {
            let text = format!("'{}' has no method '{name}'", format_type(ty, self.prog));
            let help = match usual_name(ty, name) {
                Some(usual) => format!("write '{usual}'"),
                None => {
                    let mut names: Vec<&str> = methods.iter().map(|m| m.0).collect();
                    names.dedup();
                    format!("it has {}", names.join(", "))
                }
            };
            self.report_method(method.span, text, Some(help))?;
            return Ok(None);
        };
        if args != count {
            let count = match name {
                "get" => "1 or 2 arguments".to_string(),
                _ if count == 1 => "1 argument".to_string(),
                _ => format!("{count} arguments"),
            };
            let text = format!("'{name}' takes {count}, found {args}");
            self.diag
                .report(Diagnostic::error(method.span, text).with_code(codes::E_ARITY_MISMATCH))?;
            return Ok(None);
        }
        Ok(Some(kind))
    }

    fn report_method(
        &mut self,
        span: Span,
        text: String,
        help: Option<String>,
    ) -> Result<(), StrictAbort> {
        let error = Diagnostic::error(span, text).with_code(codes::E_INVALID_COLLECTION_OP);
        self.diag.report(error.with_hint(help))
    }

    /// `s.size` instead of `s.size()`, or `s.length`.
    pub(crate) fn hint_for_missing_parentheses(&self, ty: &PType, field: &str) -> Option<String> {
        let method = match methods_of(ty)?.iter().find(|m| m.0 == field) {
            Some((name, 0, _)) => format!("c.{name}()"),
            Some((name, ..)) => format!("c.{name}(..)"),
            None => usual_name(ty, field)?.to_string(),
        };
        Some(format!("write '{method}'"))
    }
}

pub(crate) const FOUND_HELP: &str =
    "it gives 'none' for a missing element: write 's.indexOf(x) == none', or 'x in s'";

pub(crate) fn is_index_of(e: &HirExpr) -> bool {
    let op = CollectionOp::IndexOf;
    matches!(&e.kind, HirExprKind::Collection { op: found, .. } if *found == op)
}

/// Whether `place` is an `indexOf` and `number` is below 0: in other languages, -1 stands for an
/// element that is not there.
pub(crate) fn no_place(place: &HirExpr, number: &HirExpr) -> bool {
    match &number.kind {
        HirExprKind::Collection { args, .. } if args.len() == 1 => no_place(place, &args[0]),
        HirExprKind::Unary { expr, .. } => {
            is_index_of(place) && matches!(expr.kind, HirExprKind::Int(1..))
        }
        HirExprKind::Int(n) => is_index_of(place) && *n < 0,
        _ => false,
    }
}

/// The method that other languages call `name`.
fn methods_of(ty: &PType) -> Option<&'static [Method]> {
    Some(match ty {
        PType::Seq(_) => SEQ,
        PType::Set(_) => SET,
        PType::Map(..) => MAP,
        PType::Option(_) => OPTION,
        _ => return None,
    })
}

fn usual_name(ty: &PType, name: &str) -> Option<&'static str> {
    let is_seq = matches!(ty, PType::Seq(_));
    let is_set = matches!(ty, PType::Set(_));
    let is_map = matches!(ty, PType::Map(..));
    if matches!(ty, PType::Option(_)) {
        return Some(match name {
            "get" | "unwrap" | "some" => "x.value()",
            "unwrapOr" | "valueOr" | "getOrElse" | "orElse" => "x.getOr(d)",
            "isSome" | "hasValue" | "isPresent" | "is_some" | "nonEmpty" => "x != none",
            "isNone" | "isEmpty" | "is_none" => "x == none",
            _ => return None,
        });
    }
    Some(match name {
        "add" | "push" | "pushBack" if is_seq => "s.append(x)",
        "pushFront" | "prepend" if is_seq => "s.insert(0, x)",
        "remove" | "delete" | "erase" if is_seq => "s.removeAt(i)",
        "pop" if is_seq => "s.popBack()",
        "dequeue" if is_seq => "s.popFront()",
        "add" | "put" | "set" | "insert" | "update" if is_map => "m[k] = v",
        "append" | "insert" | "push" if !is_map => "s.add(x)",
        "removeAt" | "removeKey" | "delete" | "erase" => "c.remove(x)",
        "length" | "len" | "count" | "sizeof" => "c.size()",
        "empty" | "is_empty" => "c.isEmpty()",
        "has" | "containsKey" | "includes" => "c.contains(x)",
        "concat" | "extend" | "addAll" | "appendAll" if is_seq => "s + t",
        "sublist" | "subList" | "subseq" | "subsequence" | "take" | "drop" if is_seq => {
            "s.slice(from, to)"
        }
        "index" | "find" | "findIndex" | "position" | "firstIndexOf" if is_seq => "s.indexOf(x)",
        "addAll" | "extend" | "unionWith" | "merge" if is_set => "a.union(b)",
        "intersection" | "intersectWith" | "retainAll" | "inter" if is_set => "a.intersect(b)",
        "minus" | "subtract" | "except" | "without" | "diff" | "removeAll" if is_set => {
            "a.difference(b)"
        }
        "isSubset" | "issubset" | "subsetOf" | "is_subset" if is_set => "a.isSubsetOf(b)",
        "containsAll" | "isSuperset" | "isSupersetOf" | "issuperset" if is_set => "b.isSubsetOf(a)",
        "minimum" | "least" | "smallest" if !is_map => "c.min()",
        "maximum" | "greatest" | "largest" if !is_map => "c.max()",
        "total" if !is_map => "c.sum()",
        _ => return None,
    })
}

/// `e` as something that can be assigned.
fn as_place(e: &Expr) -> Option<LValue> {
    Some(match e {
        Expr::Ident(name) => LValue::Var(name.clone()),
        Expr::FieldAccess { base, field, span } => {
            LValue::NamedField(Box::new(as_place(base)?), field.clone(), *span)
        }
        Expr::TupleAccess { base, index, span } => {
            LValue::TupleIndex(Box::new(as_place(base)?), *index, *span)
        }
        Expr::Index { base, index, span } => {
            LValue::Index(Box::new(as_place(base)?), index.clone(), *span)
        }
        _ => return None,
    })
}

/// The variable that `place` is a part of.
fn root(place: &HirLValue) -> Option<VarId> {
    match &place.kind {
        HirLValueKind::Var(v) => Some(*v),
        HirLValueKind::NamedField(base, ..)
        | HirLValueKind::TupleIndex(base, _)
        | HirLValueKind::Index(base, _) => root(base),
        HirLValueKind::Error => None,
    }
}
