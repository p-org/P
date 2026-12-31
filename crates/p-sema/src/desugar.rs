//! Statements that stand for simpler ones.
//!
//! Each part of the source is evaluated once, from left to right. A part that the simpler
//! statements need twice is stored in a variable that the program cannot name.

use p_diag::{Diagnostic, StrictAbort, codes};
use p_span::Span;
use p_syntax::ast::BinOp;

use crate::check::{BodyChecker, assign_var};
use crate::env::alloc_var;
use crate::hir::{HirExpr, HirExprKind, HirLValue, HirLValueKind, HirStmt, Program, VarRole};
use crate::ty::{PType, format_type};

impl BodyChecker<'_> {
    /// `x += e` and the like on numbers and strings: `x = x + e`.
    pub(crate) fn op_assign(
        &mut self,
        op: BinOp,
        target: HirLValue,
        value: HirExpr,
        span: Span,
    ) -> Result<HirStmt, StrictAbort> {
        let works = match target.ty {
            PType::Error => return Ok(HirStmt::Block(Vec::new(), span)),
            PType::Int | PType::Float => true,
            PType::String => op == BinOp::Add,
            _ => false,
        };
        if !works {
            self.report_op_assign(op, &target.ty, span)?;
            return Ok(HirStmt::Block(Vec::new(), span));
        }
        self.check_assignable(&target.ty, &value.ty, value.span)?;

        let mut out = Vec::new();
        let target = self.fix_place(target, &[&value], &mut out);
        out.push(HirStmt::Assign {
            rhs: HirExpr {
                ty: target.ty.clone(),
                kind: HirExprKind::Binary {
                    op,
                    lhs: Box::new(read(&target)),
                    rhs: Box::new(value),
                },
                span,
            },
            lhs: target,
            span,
        });
        Ok(block(out, span))
    }

    fn report_op_assign(&mut self, op: BinOp, ty: &PType, span: Span) -> Result<(), StrictAbort> {
        let sign = match op {
            BinOp::Add => "+=",
            BinOp::Sub => "-=",
            BinOp::Mul => "*=",
            BinOp::Div => "/=",
            _ => "%=",
        };
        let help = match ty {
            _ if op != BinOp::Add => None,
            PType::Set(_) => Some("to add an element to a set, write 's += (x);'"),
            PType::Seq(_) => Some("to add an element at index 'i', write 's += (i, x);'"),
            PType::Map(..) => Some("to set the value of a key, write 'm[k] = v;'"),
            _ => None,
        };
        let text = format!("'{sign}' does not work on '{}'", format_type(ty, self.prog));
        let mut error = Diagnostic::error(span, text).with_code(codes::E_INVALID_COLLECTION_OP);
        if let Some(help) = help {
            error = error.with_help(help);
        }
        self.diag.report(error)
    }

    /// Makes `place` mean the same variable or element each time it is used. `later` is what the
    /// source evaluates after it and before the last use.
    pub(crate) fn fix_place(
        &mut self,
        mut place: HirLValue,
        later: &[&HirExpr],
        out: &mut Vec<HirStmt>,
    ) -> HirLValue {
        let is_ghost = place_is_ghost(&place, self.prog);
        let mut calls = later.iter().any(|e| has_call(e));
        let mut indexes = Vec::new();
        collect_indexes(&mut place, &mut indexes);
        // From the last index to the first, as a call in one can change the ones before it.
        let mut stored = Vec::new();
        for index in indexes.into_iter().rev() {
            let has_call = has_call(index);
            if !can_repeat(index, calls, self.prog) {
                let (store, var) = self.store("index", index.clone(), is_ghost);
                *index = var;
                stored.push(store);
            }
            calls |= has_call;
        }
        out.extend(stored.into_iter().rev());
        place
    }

    /// Stores `value` in a new variable. Returns the assignment, and the variable as an expression.
    pub(crate) fn store(
        &mut self,
        name: &str,
        value: HirExpr,
        is_ghost: bool,
    ) -> (HirStmt, HirExpr) {
        let (ty, span) = (value.ty.clone(), value.span);
        let vid = alloc_var(
            self.prog,
            name.into(),
            ty.clone(),
            is_ghost,
            VarRole::Local,
            self.owner,
            Span::DUMMY,
        );
        self.prog.funs[self.fid.0 as usize].locals.push(vid);
        let var = HirExpr {
            kind: HirExprKind::Var(vid),
            ty: ty.clone(),
            span,
        };
        (assign_var(vid, ty, value, span, span), var)
    }
}

/// One statement for `stmts`.
pub(crate) fn block(mut stmts: Vec<HirStmt>, span: Span) -> HirStmt {
    match stmts.len() {
        1 => stmts.remove(0),
        _ => HirStmt::Block(stmts, span),
    }
}

/// The value at `place`.
pub(crate) fn read(place: &HirLValue) -> HirExpr {
    let kind = match &place.kind {
        HirLValueKind::Var(v) => HirExprKind::Var(*v),
        HirLValueKind::NamedField(base, field, index) => HirExprKind::FieldAccess {
            base: Box::new(read(base)),
            field: field.clone(),
            index: *index,
        },
        HirLValueKind::TupleIndex(base, index) => HirExprKind::TupleAccess {
            base: Box::new(read(base)),
            index: *index,
        },
        HirLValueKind::Index(base, index) => HirExprKind::Index {
            base: Box::new(read(base)),
            index: index.clone(),
        },
        HirLValueKind::Error => HirExprKind::Error,
    };
    HirExpr {
        kind,
        ty: place.ty.clone(),
        span: place.span,
    }
}

fn place_is_ghost(place: &HirLValue, prog: &Program) -> bool {
    match &place.kind {
        HirLValueKind::Var(v) => prog.vars[v.0 as usize].is_ghost,
        HirLValueKind::NamedField(base, ..)
        | HirLValueKind::TupleIndex(base, _)
        | HirLValueKind::Index(base, _) => place_is_ghost(base, prog),
        HirLValueKind::Error => false,
    }
}

/// The index expressions of `place`, in the order in which they are evaluated.
fn collect_indexes<'a>(place: &'a mut HirLValue, out: &mut Vec<&'a mut HirExpr>) {
    match &mut place.kind {
        HirLValueKind::NamedField(base, ..) | HirLValueKind::TupleIndex(base, _) => {
            collect_indexes(base, out);
        }
        HirLValueKind::Index(base, index) => {
            collect_indexes(base, out);
            out.push(index);
        }
        HirLValueKind::Var(_) | HirLValueKind::Error => {}
    }
}

/// Only a function can change a field while an expression is evaluated.
fn has_call(e: &HirExpr) -> bool {
    matches!(e.kind, HirExprKind::Call { .. }) || e.children().into_iter().any(has_call)
}

/// Whether `e` gives the same value when it is evaluated again, and does nothing else. `calls`
/// tells whether functions run in between.
fn can_repeat(e: &HirExpr, calls: bool, prog: &Program) -> bool {
    let here = match &e.kind {
        HirExprKind::Var(v) => !calls || prog.vars[v.0 as usize].role != VarRole::Field,
        HirExprKind::EnumElem(..)
        | HirExprKind::EventRef(_)
        | HirExprKind::Bool(_)
        | HirExprKind::Int(_)
        | HirExprKind::Float(_)
        | HirExprKind::Null
        | HirExprKind::String(_)
        | HirExprKind::This(_)
        | HirExprKind::Tuple(_)
        | HirExprKind::NamedTuple(_)
        | HirExprKind::FieldAccess { .. }
        | HirExprKind::TupleAccess { .. }
        | HirExprKind::Index { .. }
        | HirExprKind::Sizeof(_)
        | HirExprKind::Cast { .. }
        | HirExprKind::Unary { .. }
        | HirExprKind::Binary { .. }
        | HirExprKind::Default(_)
        | HirExprKind::Error => true,
        _ => false,
    };
    here && (e.children().into_iter()).all(|c| can_repeat(c, calls, prog))
}
