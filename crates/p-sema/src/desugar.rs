//! Statements that stand for simpler ones.
//!
//! Each part of the source is evaluated once, from left to right. A part that the simpler
//! statements need twice is stored in a variable that the program cannot name.

use p_diag::{Diagnostic, StrictAbort, codes};
use p_span::Span;
use p_syntax::ast::{BinOp, ForOver, Ident, LoopInvariant, Stmt, UnaryOp};

use crate::check::{BodyChecker, assign_var};
use crate::env::alloc_var;
use crate::hir::{
    HirExpr, HirExprKind, HirFun, HirLValue, HirLValueKind, HirLoopInvariant, HirStmt, Program,
    ReadOnly, VarId, VarRole,
};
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
        let target = self.fix_place(target, &[&value], None, &mut out);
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

    /// Checks the invariants of a loop, which hold before and after each round.
    pub(crate) fn check_loop_invariants(
        &mut self,
        invariants: &[LoopInvariant],
    ) -> Result<Vec<HirLoopInvariant>, StrictAbort> {
        let outer = std::mem::replace(&mut self.verif_mode, true);
        let mut out = Vec::with_capacity(invariants.len());
        for inv in invariants {
            let body = self.check_expr(&inv.body)?;
            self.check_assignable(&PType::Bool, &body.ty, body.span)?;
            out.push(HirLoopInvariant {
                name: inv.name.as_ref().map(|i| i.name.clone()),
                body,
                span: inv.span,
            });
        }
        self.verif_mode = outer;
        Ok(out)
    }

    #[inline(never)]
    pub(crate) fn check_for(
        &mut self,
        vars: &[Ident],
        over: &ForOver,
        invariants: &[LoopInvariant],
        body: &Stmt,
        span: Span,
    ) -> Result<HirStmt, StrictAbort> {
        let outer = self.locals.clone();
        let out = match over {
            ForOver::Range(lo, hi) => {
                let bounds = [self.check_expr(lo)?, self.check_expr(hi)?];
                for bound in &bounds {
                    self.check_assignable(&PType::Int, &bound.ty, bound.span)?;
                }
                if let Some(extra) = vars.get(1) {
                    let text = format!("a range has one variable; remove '{}'", extra.as_str());
                    self.report_loop(extra.span, text)?;
                }
                self.range_loop(&vars[0], bounds, invariants, body, span)
            }
            ForOver::Collection(e) => {
                let collection = self.check_expr(e)?;
                self.collection_loop(vars, collection, invariants, body, span)
            }
        };
        self.locals = outer;
        out
    }

    fn report_loop(&mut self, span: Span, text: String) -> Result<(), StrictAbort> {
        self.diag
            .report(Diagnostic::error(span, text).with_code(codes::E_FOREACH_ITERATOR))
    }

    fn declare_loop_var(&mut self, name: &Ident, ty: PType) -> Result<VarId, StrictAbort> {
        let vid = self.declare_local(name, ty, false)?;
        self.prog.vars[vid.0 as usize].read_only = Some(ReadOnly::Loop);
        Ok(vid)
    }

    fn check_loop_body(&mut self, body: &Stmt) -> Result<HirStmt, StrictAbort> {
        self.loop_depth += 1;
        let body = self.check_stmt(body);
        self.loop_depth -= 1;
        body
    }

    /// `next = lo; while (next < hi) { i = next; body; next = next + 1; }`, with the step also
    /// before each `continue`. In the body `next` is `i`, so where the loop ends early, its
    /// invariants still speak about this round.
    fn range_loop(
        &mut self,
        name: &Ident,
        [lo, hi]: [HirExpr; 2],
        invariants: &[LoopInvariant],
        body: &Stmt,
        span: Span,
    ) -> Result<HirStmt, StrictAbort> {
        let mut out = Vec::new();
        let lo = self.keep(&format!("first_{}", name.as_str()), lo, &mut out);
        let hi = self.keep(&format!("end_{}", name.as_str()), hi, &mut out);
        let (store, next) = self.store(&format!("next_{}", name.as_str()), lo.clone(), false);
        out.push(store);
        let HirExprKind::Var(next_vid) = next.kind else {
            unreachable!("a stored value is a variable")
        };
        let var = self.declare_loop_var(name, PType::Int)?;

        // Between two rounds, the variable is the number of the next round.
        let outer = self.alias.replace((var, next_vid));
        let invariants = self.check_loop_invariants(invariants);
        self.alias = outer;
        let mut invariants = invariants?;
        // The program cannot name `next`, so it cannot state these.
        let not_empty = binary(BinOp::Le, lo.clone(), hi.clone(), span);
        let in_range = binary(BinOp::Le, next.clone(), hi.clone(), span);
        for bound in [
            binary(BinOp::Le, lo, next.clone(), span),
            binary(BinOp::Implies, not_empty, in_range, span),
        ] {
            invariants.push(HirLoopInvariant {
                name: None,
                body: bound,
                span,
            });
        }

        let body = self.check_loop_body(body)?;
        let step = binary(BinOp::Add, next.clone(), int(1, span), span);
        let step = assign_var(next_vid, PType::Int, step, name.span, name.span);
        let first = assign_var(var, PType::Int, next.clone(), name.span, name.span);
        let mut round = vec![first, body];
        let ends_early = step_before_continue(&mut round[1], &step, false, &mut self.prog.funs);
        if !leaves(&round[1]) {
            round.push(step);
        }
        // Otherwise the loop ends when its condition is false.
        let done_with = ends_early.then_some(HirExpr {
            kind: HirExprKind::Bool(true),
            ty: PType::Bool,
            span,
        });
        out.push(HirStmt::While {
            cond: binary(BinOp::Lt, next.clone(), hi.clone(), span),
            invariants,
            done_with,
            decreasing: Some(binary(BinOp::Sub, hi, next.clone(), span)),
            body: Box::new(HirStmt::Block(round, span)),
            span,
        });
        Ok(HirStmt::Block(out, span))
    }

    /// Stores `value`, unless it is a number.
    fn keep(&mut self, name: &str, value: HirExpr, out: &mut Vec<HirStmt>) -> HirExpr {
        let is_number = match &value.kind {
            HirExprKind::Int(_) => true,
            HirExprKind::Unary { op, expr } => {
                *op == UnaryOp::Neg && matches!(expr.kind, HirExprKind::Int(_))
            }
            _ => false,
        };
        if is_number {
            return value;
        }
        let (store, var) = self.store(name, value, false);
        out.push(store);
        var
    }

    fn collection_loop(
        &mut self,
        names: &[Ident],
        collection: HirExpr,
        invariants: &[LoopInvariant],
        body: &Stmt,
        span: Span,
    ) -> Result<HirStmt, StrictAbort> {
        let (key_ty, value_ty) = match (&collection.ty, names.len()) {
            (PType::Map(k, v), 2) => ((**k).clone(), (**v).clone()),
            (PType::Seq(t) | PType::Set(t) | PType::Map(t, _), 1) => ((**t).clone(), PType::Error),
            (PType::Error, _) => (PType::Error, PType::Error),
            (ty, count) => {
                let found = format_type(ty, self.prog);
                let text = match (ty, count) {
                    (PType::Int, _) => {
                        "a number is not a collection; to count, write '0 ..< n'".to_string()
                    }
                    (PType::Seq(_) | PType::Set(_), _) => {
                        format!("two variables go through a map, found '{found}'")
                    }
                    _ => format!(
                        "a 'for' loop goes through a seq, a set, a map or a range, found '{found}'"
                    ),
                };
                self.report_loop(collection.span, text)?;
                (PType::Error, PType::Error)
            }
        };
        let failed = key_ty.is_error();
        let mut out = Vec::new();
        // The loop goes through the map as it is now, and the values come from the same copy.
        let collection = match names.len() {
            1 => collection,
            _ => {
                let (store, copy) = self.store("entries", collection, false);
                out.push(store);
                copy
            }
        };
        let key = self.declare_loop_var(&names[0], key_ty.clone())?;
        let value = match names.get(1) {
            Some(name) => Some((name, self.declare_loop_var(name, value_ty.clone())?)),
            None => None,
        };

        let invariants = self.check_loop_invariants(invariants)?;
        for inv in &invariants {
            for (vid, name) in [
                (Some(key), &names[0]),
                (value.map(|v| v.1), &names[names.len() - 1]),
            ] {
                if let Some(at) = vid.and_then(|vid| find_var(&inv.body, vid)) {
                    let text = format!(
                        "an invariant holds between two rounds of the loop, where '{}' has no value",
                        name.as_str()
                    );
                    self.report_loop(at, text)?;
                }
            }
        }
        if !invariants.is_empty() {
            self.prog.verif.verifiable_foreach_spans.push(span);
        }

        let mut body = self.check_loop_body(body)?;
        if failed {
            return Ok(HirStmt::Error(span));
        }
        if let Some((name, value)) = value {
            let index = HirExpr {
                kind: HirExprKind::Var(key),
                ty: key_ty,
                span: names[0].span,
            };
            let read = HirExpr {
                kind: HirExprKind::Index {
                    base: Box::new(collection.clone()),
                    index: Box::new(index),
                },
                ty: value_ty.clone(),
                span: name.span,
            };
            let read = assign_var(value, value_ty, read, name.span, name.span);
            body = HirStmt::Block(vec![read, body], span);
        }
        out.push(HirStmt::Foreach {
            item: key,
            collection,
            is_send_all: false,
            invariants,
            body: Box::new(body),
            span,
        });
        Ok(block(out, span))
    }

    /// Makes `place` mean the same variable or element each time it is used. `later` is what the
    /// source evaluates after it and before the last use. In that time, `changed` changes too.
    pub(crate) fn fix_place(
        &mut self,
        mut place: HirLValue,
        later: &[&HirExpr],
        changed: Option<VarId>,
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
            let repeats = can_repeat(index, calls, self.prog)
                && changed.is_none_or(|vid| find_var(index, vid).is_none());
            if !repeats {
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

pub(crate) fn int(n: i64, span: Span) -> HirExpr {
    HirExpr {
        kind: HirExprKind::Int(n),
        ty: PType::Int,
        span,
    }
}

/// `lhs op rhs` for two numbers or two truth values.
pub(crate) fn binary(op: BinOp, lhs: HirExpr, rhs: HirExpr, span: Span) -> HirExpr {
    let ty = match op {
        BinOp::Add | BinOp::Sub => lhs.ty.clone(),
        _ => PType::Bool,
    };
    HirExpr {
        kind: HirExprKind::Binary {
            op,
            lhs: Box::new(lhs),
            rhs: Box::new(rhs),
        },
        ty,
        span,
    }
}

/// Where `e` reads this variable.
pub(crate) fn find_var(e: &HirExpr, vid: VarId) -> Option<Span> {
    if matches!(e.kind, HirExprKind::Var(v) if v == vid) {
        return Some(e.span);
    }
    (e.children().into_iter()).find_map(|c| find_var(c, vid))
}

/// Puts `step` before each 'continue' of the loop around `stmt`. Returns whether `stmt` can end the
/// loop early.
fn step_before_continue(
    stmt: &mut HirStmt,
    step: &HirStmt,
    in_inner: bool,
    funs: &mut [HirFun],
) -> bool {
    let mut ends = false;
    match stmt {
        HirStmt::Return { .. } | HirStmt::Goto { .. } | HirStmt::Raise { .. } => ends = true,
        HirStmt::Break(_) => ends = !in_inner,
        HirStmt::Continue(span) if !in_inner => {
            let span = *span;
            *stmt = HirStmt::Block(vec![step.clone(), HirStmt::Continue(span)], span);
        }
        HirStmt::Block(stmts, _) => {
            for s in stmts {
                ends |= step_before_continue(s, step, in_inner, funs);
            }
        }
        HirStmt::If {
            then_branch,
            else_branch,
            ..
        } => {
            ends = step_before_continue(then_branch, step, in_inner, funs);
            if let Some(e) = else_branch {
                ends |= step_before_continue(e, step, in_inner, funs);
            }
        }
        HirStmt::While { body, .. } | HirStmt::Foreach { body, .. } => {
            ends = step_before_continue(body, step, true, funs);
        }
        HirStmt::Receive { cases, .. } => {
            for case in cases {
                let id = case.handler.0 as usize;
                let mut body = std::mem::take(&mut funs[id].body);
                for s in &mut body {
                    ends |= step_before_continue(s, step, in_inner, funs);
                }
                funs[id].body = body;
            }
        }
        _ => {}
    }
    ends
}

/// Whether nothing after `stmt` can run, as its last statement leaves.
fn leaves(stmt: &HirStmt) -> bool {
    match stmt {
        HirStmt::Block(stmts, _) => stmts.last().is_some_and(leaves),
        HirStmt::If {
            then_branch,
            else_branch: Some(other),
            ..
        } => leaves(then_branch) && leaves(other),
        HirStmt::Assert { cond, .. } => matches!(cond.kind, HirExprKind::Bool(false)),
        HirStmt::Break(_)
        | HirStmt::Continue(_)
        | HirStmt::Return { .. }
        | HirStmt::Goto { .. }
        | HirStmt::Raise { .. } => true,
        _ => false,
    }
}

pub(crate) fn place_is_ghost(place: &HirLValue, prog: &Program) -> bool {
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
pub(crate) fn has_call(e: &HirExpr) -> bool {
    matches!(e.kind, HirExprKind::Call { .. }) || e.children().into_iter().any(has_call)
}

/// Whether `e` gives the same value when it is evaluated again, and does nothing else. `calls`
/// tells whether functions run in between.
pub(crate) fn can_repeat(e: &HirExpr, calls: bool, prog: &Program) -> bool {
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
        | HirExprKind::Keys(_)
        | HirExprKind::Values(_)
        | HirExprKind::If(_)
        | HirExprKind::Collection { .. }
        | HirExprKind::Cast { .. }
        | HirExprKind::Unary { .. }
        | HirExprKind::Binary { .. }
        | HirExprKind::Default(_)
        | HirExprKind::Error => true,
        _ => false,
    };
    here && (e.children().into_iter()).all(|c| can_repeat(c, calls, prog))
}
