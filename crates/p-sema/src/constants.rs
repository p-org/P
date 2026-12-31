//! Constants: `const N: int = 3;` and the values that fields start with.
//!
//! The value of a constant stands wherever its name is used, so nothing after this crate knows
//! about constants.

use std::collections::BTreeMap;

use p_diag::{Diagnostic, DiagnosticBag, StrictAbort, codes};
use p_span::Span;
use p_syntax::ast::{self, BinOp, Expr, ProgramFile, TopDecl, UnaryOp};
use rustc_hash::FxHashMap;
use smol_str::SmolStr;

use crate::check::{BodyChecker, err_expr};
use crate::env::{AstIndex, resolve_type_expr};
use crate::hir::{
    CollectionOp, ConstId, ConstVal, FunId, HirExpr, HirExprKind, MachineId, Program,
};
use crate::index::SymbolRef;
use crate::literals::constant;
use crate::ty::{PType, format_type};

/// Why an expression has no value that is known before the program runs.
struct NotConstant {
    span: Span,
    why: Why,
}

enum Why {
    NotConstant,
    /// A constant that each test defines.
    Open,
    /// What is wrong with a calculation.
    Calculation(&'static str),
}

impl NotConstant {
    fn at(span: Span) -> Self {
        let why = Why::NotConstant;
        Self { span, why }
    }

    fn report(self, of: &str, help: &str, diag: &mut DiagnosticBag) -> Result<(), StrictAbort> {
        let error = match self.why {
            Why::Calculation(why) => {
                Diagnostic::error(self.span, format!("{why} in the value of {of}"))
            }
            Why::Open => Diagnostic::error(
                self.span,
                format!(
                    "the value of {of} must be known here, but each test gives this constant its \
                     own value"
                ),
            )
            .with_help(help.to_string()),
            Why::NotConstant => Diagnostic::error(
                self.span,
                format!(
                    "the value of {of} must be a constant, such as a number, a string or an enum \
                     value"
                ),
            )
            .with_help(help.to_string()),
        };
        diag.report(error.with_code(codes::E_FIELD_VALUE))
    }
}

/// Finds the types and values of all `const` declarations. They can use each other in any order.
pub(crate) fn check_constants(
    files: &[ProgramFile],
    ast_index: &AstIndex,
    prog: &mut Program,
    diag: &mut DiagnosticBag,
) -> Result<(), StrictAbort> {
    let mut progress = vec![Progress::Open; prog.consts.len()];
    for id in 0..prog.consts.len() {
        check_constant(
            ConstId(id as u32),
            files,
            ast_index,
            &mut progress,
            prog,
            diag,
        )?;
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq)]
enum Progress {
    Open,
    Started,
    Done,
}

fn check_constant(
    id: ConstId,
    files: &[ProgramFile],
    ast_index: &AstIndex,
    progress: &mut Vec<Progress>,
    prog: &mut Program,
    diag: &mut DiagnosticBag,
) -> Result<(), StrictAbort> {
    if progress[id.0 as usize] != Progress::Open {
        return Ok(());
    }
    progress[id.0 as usize] = Progress::Started;
    let (file, decl) = ast_index.const_ast[&id];
    let TopDecl::Const(decl) = &files[file].decls[decl] else {
        return Ok(());
    };
    let mut names = Vec::new();
    let Some(expr) = &decl.value else {
        return Ok(());
    };
    names_in(expr, &mut names);
    for name in names {
        let Some(&other) = prog.const_by_name.get(&prog.full_name(name)) else {
            continue;
        };
        if progress[other.0 as usize] == Progress::Started {
            let text = format!(
                "the value of constant '{}' depends on itself",
                decl.name.as_str()
            );
            diag.report(Diagnostic::error(name.span, text).with_code(codes::E_FIELD_VALUE))?;
            continue;
        }
        check_constant(other, files, ast_index, progress, prog, diag)?;
    }
    progress[id.0 as usize] = Progress::Done;

    let declared = match &decl.ty {
        Some(ty) => Some(resolve_type_expr(ty, prog, diag)?),
        None => None,
    };
    let ty = declared.clone().unwrap_or(PType::Error);
    prog.consts[id.0 as usize].ty = ty;
    let what = format!("constant '{}'", decl.name.as_str());
    let mut ctx = BodyChecker::outside_functions(None, prog, diag);
    let value = match ctx.constant_of(expr, declared.as_ref())? {
        Ok(value) => value,
        Err(problem) => {
            let help = match (&problem.why, &decl.ty) {
                (Why::Open, ty) => {
                    let name = decl.name.as_str();
                    let ty = ty.as_ref().and(declared.as_ref());
                    let ty = ty.map_or("<type>".to_owned(), |ty| format_type(ty, ctx.prog));
                    format!("write a function and call it: `pure {name}(): {ty} = ...;`")
                }
                _ => "use a function for other values".to_owned(),
            };
            return problem.report(&what, &help, diag);
        }
    };
    if let Some(ty) = declared {
        ctx.check_assignable(&ty, &value.ty, value.span)?;
    } else {
        ctx.record_expr_type(decl.name.span, &value.ty);
        ctx.prog.consts[id.0 as usize].ty = value.ty.clone();
    }
    prog.consts[id.0 as usize].value = Some(value);
    Ok(())
}

/// Checks the constants that machine and spec fields start with.
pub(crate) fn check_field_values(
    files: &[ProgramFile],
    ast_index: &AstIndex,
    prog: &mut Program,
    diag: &mut DiagnosticBag,
) -> Result<(), StrictAbort> {
    for m_idx in 0..prog.machines.len() {
        let mid = MachineId(m_idx as u32);
        let Some(&(file, decl)) = ast_index.machine_asts.get(&mid) else {
            continue;
        };
        let TopDecl::Machine(m) = &files[file].decls[decl] else {
            continue;
        };
        for vd in &m.vars {
            let Some(name) = vd.names.first() else {
                continue;
            };
            let vid = prog.machines[m_idx].var_by_name.get(&name.name).copied();
            let Some(vid) = vid.filter(|v| prog.vars[v.0 as usize].span == name.span) else {
                continue; // reported as a duplicate
            };
            let mut ctx = BodyChecker::outside_functions(Some(mid), prog, diag);
            let Some(init) = &vd.init else {
                continue;
            };
            if let Some((what, span)) = ctx.taken_by_constant(name) {
                ctx.report_taken(name, what, span)?;
            }
            let declared = (vd.ty.is_some()).then(|| ctx.prog.vars[vid.0 as usize].ty.clone());
            let value = match ctx.constant_of(init, declared.as_ref())? {
                Ok(value) => value,
                Err(problem) => {
                    let what = format!("field '{}'", name.as_str());
                    let help = "set the field in the entry of the start state instead";
                    problem.report(&what, help, diag)?;
                    continue;
                }
            };
            if let Some(ty) = declared {
                ctx.check_assignable(&ty, &value.ty, value.span)?;
            } else {
                ctx.prog.vars[vid.0 as usize].ty = value.ty.clone();
                ctx.record_expr_type(name.span, &value.ty);
            }
            prog.vars[vid.0 as usize].init = Some(value);
        }
    }
    Ok(())
}

impl<'a> BodyChecker<'a> {
    /// For an expression that is not in a function.
    pub(crate) fn outside_functions(
        owner: Option<MachineId>,
        prog: &'a mut Program,
        diag: &'a mut DiagnosticBag,
    ) -> Self {
        BodyChecker {
            fid: FunId(0),
            owner,
            locals: FxHashMap::default(),
            loop_depth: 0,
            alias: None,
            verif_mode: false,
            quant_binders: Vec::new(),
            prog,
            diag,
        }
    }

    /// The constant with this name, where it is used.
    pub(crate) fn constant(&mut self, id: ConstId, span: Span) -> HirExpr {
        self.prog.index.record_ref(SymbolRef::Const(id), span);
        let of = &self.prog.consts[id.0 as usize];
        match &of.value {
            Some(value) => HirExpr {
                kind: value.kind.clone(),
                ty: of.ty.clone(),
                span,
            },
            None => err_expr(span),
        }
    }

    fn constant_of(
        &mut self,
        e: &Expr,
        expected: Option<&PType>,
    ) -> Result<Result<HirExpr, NotConstant>, StrictAbort> {
        if !is_constant_syntax(e) {
            return Ok(Err(NotConstant::at(e.span())));
        }
        Ok(constant_value(self.check_expr_with(e, expected)?))
    }

    /// The value of a `case`, or nothing if it is not a constant, which this reports.
    pub(crate) fn case_value(
        &mut self,
        e: &Expr,
        expected: &PType,
    ) -> Result<Option<HirExpr>, StrictAbort> {
        match self.constant_of(e, Some(expected))? {
            Ok(value) => Ok(Some(value)),
            Err(problem) => {
                problem.report("a `case`", "use `if` for other conditions", self.diag)?;
                Ok(None)
            }
        }
    }
}

/// The names in `e` that can be constants.
fn names_in<'e>(e: &'e Expr, out: &mut Vec<&'e ast::Ident>) {
    match e {
        Expr::Ident(name) => out.push(name),
        Expr::Unary { expr, .. } | Expr::Sizeof(expr, _) => names_in(expr, out),
        Expr::MethodCall { base, args, .. } if args.is_empty() => names_in(base, out),
        Expr::Binary { lhs, rhs, .. } => {
            names_in(lhs, out);
            names_in(rhs, out);
        }
        Expr::Tuple(es, _) | Expr::Seq(es, _) | Expr::Set(es, _) => {
            es.iter().for_each(|e| names_in(e, out));
        }
        Expr::Map(pairs, _) => {
            for (k, v) in pairs {
                names_in(k, out);
                names_in(v, out);
            }
        }
        Expr::NamedTuple(fs, _) => fs.iter().for_each(|(_, e)| names_in(e, out)),
        Expr::With { base, fields, .. } => {
            names_in(base, out);
            fields.iter().for_each(|(_, e)| names_in(e, out));
        }
        Expr::FieldAccess { base, .. } => names_in(base, out),
        _ => {}
    }
}

/// Whether `e` can be a constant. A name can still turn out to be a variable.
fn is_constant_syntax(e: &Expr) -> bool {
    match e {
        Expr::Ident(_)
        | Expr::Bool(..)
        | Expr::Int(..)
        | Expr::Float(..)
        | Expr::String(..)
        | Expr::Halt(_) => true,
        // `Color.RED`, or a field of another constant
        Expr::FieldAccess { base, .. } => is_constant_syntax(base),
        Expr::Unary { op, expr, .. } => *op == UnaryOp::Neg && is_constant_syntax(expr),
        Expr::Binary { op, lhs, rhs, .. } => {
            matches!(
                op,
                BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Mod
            ) && is_constant_syntax(lhs)
                && is_constant_syntax(rhs)
        }
        Expr::Sizeof(e, _) => is_constant_syntax(e),
        Expr::MethodCall {
            base, method, args, ..
        } => method.as_str() == "size" && args.is_empty() && is_constant_syntax(base),
        Expr::Tuple(es, _) | Expr::Seq(es, _) | Expr::Set(es, _) => {
            es.iter().all(is_constant_syntax)
        }
        Expr::Map(pairs, _) => pairs
            .iter()
            .all(|(k, v)| is_constant_syntax(k) && is_constant_syntax(v)),
        Expr::NamedTuple(fs, _) => fs.iter().all(|(_, e)| is_constant_syntax(e)),
        Expr::With { base, fields, .. } => {
            is_constant_syntax(base) && fields.iter().all(|(_, e)| is_constant_syntax(e))
        }
        Expr::Format {
            args, is_fstring, ..
        } => *is_fstring && args.is_empty(),
        _ => false,
    }
}

/// `e` as a value that every backend can write without computing anything.
fn constant_value(mut e: HirExpr) -> Result<HirExpr, NotConstant> {
    let span = e.span;
    let all = |es: Vec<HirExpr>| -> Result<Vec<HirExpr>, NotConstant> {
        es.into_iter().map(constant_value).collect()
    };
    e.kind = match e.kind {
        HirExprKind::Unary { expr, .. } => match constant_value(*expr)?.kind {
            HirExprKind::Int(n) => HirExprKind::Int(n.checked_neg().ok_or(overflow(span))?),
            HirExprKind::Float(x) => HirExprKind::Float(-x),
            HirExprKind::Error => HirExprKind::Error,
            _ => return Err(NotConstant::at(span)),
        },
        HirExprKind::Binary { op, lhs, rhs } => {
            match (constant_value(*lhs)?.kind, constant_value(*rhs)?.kind) {
                (HirExprKind::Int(a), HirExprKind::Int(b)) => {
                    HirExprKind::Int(calculate(op, a, b, span)?)
                }
                (HirExprKind::Error, _) | (_, HirExprKind::Error) => HirExprKind::Error,
                _ => return Err(NotConstant::at(span)),
            }
        }
        HirExprKind::Sizeof(c) => {
            let c = constant_value(*c)?;
            match constant(&c).and_then(|c| c.size()) {
                Some(size) => HirExprKind::Int(size as i64),
                None if c.ty.is_error() => HirExprKind::Error,
                None => return Err(NotConstant::at(span)),
            }
        }
        HirExprKind::FieldAccess { base, index, .. } => match constant_value(*base)?.kind {
            HirExprKind::NamedTuple(mut fields) if index < fields.len() => {
                fields.swap_remove(index).1.kind
            }
            HirExprKind::Error => HirExprKind::Error,
            _ => return Err(NotConstant::at(span)),
        },
        HirExprKind::Tuple(es) => HirExprKind::Tuple(all(es)?),
        HirExprKind::Collection {
            op: CollectionOp::With(place),
            args,
        } => {
            let mut args = all(args)?;
            let (value, record) = (args.pop(), args.pop());
            match (record.map(|r| r.kind), value) {
                (Some(HirExprKind::NamedTuple(mut fields)), Some(value)) => {
                    fields[place].1 = value;
                    HirExprKind::NamedTuple(fields)
                }
                _ => HirExprKind::Error,
            }
        }
        HirExprKind::Collection {
            op: CollectionOp::Concat,
            args,
        } => {
            let mut joined = Vec::new();
            for part in all(args)? {
                match part.kind {
                    HirExprKind::Collection { args, .. } => joined.extend(args),
                    // An empty one.
                    HirExprKind::Default(_) => {}
                    kind => {
                        e.kind = kind;
                        return Ok(e);
                    }
                }
            }
            HirExprKind::Collection {
                op: CollectionOp::Literal,
                args: joined,
            }
        }
        HirExprKind::Collection {
            op: op @ (CollectionOp::Literal | CollectionOp::Some),
            args,
        } => HirExprKind::Collection {
            op,
            args: all(args)?,
        },
        HirExprKind::NamedTuple(fs) => HirExprKind::NamedTuple(
            fs.into_iter()
                .map(|(n, e)| constant_value(e).map(|e| (n, e)))
                .collect::<Result<_, _>>()?,
        ),
        kind @ (HirExprKind::Bool(_)
        | HirExprKind::Int(_)
        | HirExprKind::Float(_)
        | HirExprKind::String(_)
        | HirExprKind::EnumElem(..)
        | HirExprKind::EventRef(_)
        | HirExprKind::Default(_)
        | HirExprKind::Error) => kind,
        // The syntax of a constant has no calls, so this is the name of a constant.
        HirExprKind::PureCall { .. } => {
            let why = Why::Open;
            return Err(NotConstant { span, why });
        }
        _ => return Err(NotConstant::at(span)),
    };
    Ok(e)
}

fn overflow(span: Span) -> NotConstant {
    NotConstant {
        span,
        why: Why::Calculation("a number is too large"),
    }
}

fn calculate(op: BinOp, a: i64, b: i64, span: Span) -> Result<i64, NotConstant> {
    if b == 0 && matches!(op, BinOp::Div | BinOp::Mod) {
        let why = Why::Calculation("division by zero");
        return Err(NotConstant { span, why });
    }
    let value = match op {
        BinOp::Add => a.checked_add(b),
        BinOp::Sub => a.checked_sub(b),
        BinOp::Mul => a.checked_mul(b),
        BinOp::Div => a.checked_div(b),
        BinOp::Mod => a.checked_rem(b),
        _ => return Err(NotConstant::at(span)),
    };
    value.ok_or(overflow(span))
}

/// How a program writes this constant.
pub fn constant_text(prog: &Program, e: &HirExpr) -> String {
    let list = |es: &[HirExpr]| -> String {
        let texts: Vec<String> = es.iter().map(|e| constant_text(prog, e)).collect();
        texts.join(", ")
    };
    match &e.kind {
        HirExprKind::Bool(b) => b.to_string(),
        HirExprKind::Int(n) => n.to_string(),
        HirExprKind::Float(x) => format!("{x:?}"),
        HirExprKind::String(s) => format!("{s:?}"),
        HirExprKind::EnumElem(eid, elem) => {
            let of = &prog.enums[eid.0 as usize];
            format!("{}.{}", of.name, of.elements[elem.0 as usize].name)
        }
        HirExprKind::EventRef(id) => prog.events[id.0 as usize].name.to_string(),
        HirExprKind::Tuple(es) => format!("({})", list(es)),
        HirExprKind::NamedTuple(fs) => {
            let fields: Vec<String> = (fs.iter())
                .map(|(name, e)| format!("{name} = {}", constant_text(prog, e)))
                .collect();
            format!("({})", fields.join(", "))
        }
        HirExprKind::Default(PType::Option(_)) => "none".to_string(),
        HirExprKind::Default(PType::Seq(_)) => "[]".to_string(),
        HirExprKind::Default(PType::Set(_) | PType::Map(..)) => "{}".to_string(),
        HirExprKind::Collection { args, .. } => match &e.ty {
            PType::Option(_) => list(args),
            PType::Seq(_) => format!("[{}]", list(args)),
            PType::Map(..) => {
                let (pairs, _) = args.as_chunks::<2>();
                let pairs: Vec<String> = (pairs.iter())
                    .map(|[k, v]| format!("{}: {}", constant_text(prog, k), constant_text(prog, v)))
                    .collect();
                format!("{{{}}}", pairs.join(", "))
            }
            _ => format!("{{{}}}", list(args)),
        },
        _ => "?".to_string(),
    }
}

/// The numbers and booleans among the constants. The parameters of tests can use them.
pub(crate) fn simple_constants(prog: &Program) -> BTreeMap<SmolStr, ConstVal> {
    let simple = |id: &ConstId| match prog.consts[id.0 as usize].value.as_ref()?.kind {
        HirExprKind::Int(n) => Some(ConstVal::Int(n)),
        HirExprKind::Bool(b) => Some(ConstVal::Bool(b)),
        _ => None,
    };
    (prog.const_by_name.iter())
        .filter_map(|(name, id)| Some((name.clone(), simple(id)?)))
        .collect()
}
