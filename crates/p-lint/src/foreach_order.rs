use p_diag::{Diagnostic, codes};
use p_ir::p_sema::hir::{HirExpr, HirExprKind, HirLValue, HirStmt};
use p_ir::p_sema::ty::PType;
use p_ir::{CoreProgram, IrVar};
use p_span::Span;
use rustc_hash::FxHashSet;

use crate::util::lvalue_root_var;

/// `W0101` (`W_FOREACH_ORDER_DEP`): warns when a verifiable-subset loop iterates over an
/// unordered `set[T]` or `map[K, V]` with a body that mutates state or performs observable effects.
pub(crate) fn check(core: &CoreProgram, diags: &mut Vec<Diagnostic>) {
    let is_verifiable_module = !core.verif.invariants.is_empty()
        || !core.verif.groups.is_empty()
        || !core.verif.inits.is_empty()
        || !core.verif.axioms.is_empty()
        || !core.verif.proofs.is_empty()
        || !core.pures.is_empty();
    if !is_verifiable_module && core.verif.verifiable_foreach_spans.is_empty() {
        return;
    }

    let verifiable_spans: FxHashSet<Span> = core
        .verif
        .verifiable_foreach_spans
        .iter()
        .copied()
        .collect();
    let mut emitted_spans: FxHashSet<Span> = FxHashSet::default();

    for fun in &core.funs {
        for stmt in &fun.body {
            visit_stmt(
                stmt,
                core,
                is_verifiable_module,
                &verifiable_spans,
                &mut emitted_spans,
                diags,
            );
        }
    }
}

fn visit_stmt(
    stmt: &HirStmt,
    core: &CoreProgram,
    is_verifiable_module: bool,
    verifiable_spans: &FxHashSet<Span>,
    emitted_spans: &mut FxHashSet<Span>,
    diags: &mut Vec<Diagnostic>,
) {
    match stmt {
        // A `send all` tries every order.
        HirStmt::Foreach {
            is_send_all: true, ..
        } => {}
        HirStmt::Foreach {
            collection,
            body,
            span,
            ..
        } => {
            if (is_verifiable_module || verifiable_spans.contains(span))
                && !emitted_spans.contains(span)
                && let Some(coll_kind) = unordered_collection_kind(&collection.ty)
                && body_has_order_sensitive_effect(body, &core.vars, *span)
            {
                emitted_spans.insert(*span);
                diags.push(
                    Diagnostic::warning(
                        *span,
                        format!(
                            "loop over unordered {coll_kind} in verifiable subset may be order-dependent"
                        ),
                    )
                    .with_code(codes::W_FOREACH_ORDER_DEP)
                    .with_secondary(collection.span, format!("unordered {coll_kind} iterated here"))
                    .with_help(
                        "ensure the loop body and invariant are commutative/order-independent, or iterate over an ordered `seq[...]` instead",
                    ),
                );
            }
            visit_stmt(
                body,
                core,
                is_verifiable_module,
                verifiable_spans,
                emitted_spans,
                diags,
            );
        }
        HirStmt::Block(stmts, _) => {
            for s in stmts {
                visit_stmt(
                    s,
                    core,
                    is_verifiable_module,
                    verifiable_spans,
                    emitted_spans,
                    diags,
                );
            }
        }
        HirStmt::If {
            then_branch,
            else_branch,
            ..
        } => {
            visit_stmt(
                then_branch,
                core,
                is_verifiable_module,
                verifiable_spans,
                emitted_spans,
                diags,
            );
            if let Some(eb) = else_branch {
                visit_stmt(
                    eb,
                    core,
                    is_verifiable_module,
                    verifiable_spans,
                    emitted_spans,
                    diags,
                );
            }
        }
        HirStmt::While { body, .. } => {
            visit_stmt(
                body,
                core,
                is_verifiable_module,
                verifiable_spans,
                emitted_spans,
                diags,
            );
        }
        _ => {}
    }
}

fn unordered_collection_kind(ty: &PType) -> Option<&'static str> {
    match ty {
        PType::Set(_) => Some("set"),
        PType::Map(_, _) => Some("map"),
        _ => None,
    }
}

/// Returns `true` if `stmt` performs any state mutation, control-flow exit, or observable effect
/// whose result can depend on collection iteration order.
fn body_has_order_sensitive_effect(stmt: &HirStmt, vars: &[IrVar], round: Span) -> bool {
    let sensitive = |s: &HirStmt| body_has_order_sensitive_effect(s, vars, round);
    // A variable declared inside the loop is new in each round. The compiler's own have no span.
    let outlives_round = |place: &HirLValue| {
        lvalue_root_var(place).is_none_or(|vid| {
            let at = vars[vid.0 as usize].span;
            !at.is_dummy() && round.merge(at) != round
        })
    };
    match stmt {
        HirStmt::Assign { lhs, rhs: e, .. }
        | HirStmt::Add { lhs, value: e, .. }
        | HirStmt::Remove { lhs, key: e, .. } => outlives_round(lhs) || expr_has_side_effect(e),
        HirStmt::Insert {
            lhs, index, value, ..
        } => outlives_round(lhs) || expr_has_side_effect(index) || expr_has_side_effect(value),
        HirStmt::Send { .. }
        | HirStmt::Announce { .. }
        | HirStmt::Raise { .. }
        | HirStmt::Goto { .. }
        | HirStmt::Ctor { .. }
        | HirStmt::FunCall { .. }
        | HirStmt::Receive { .. }
        | HirStmt::Return { .. }
        | HirStmt::Break(_)
        | HirStmt::Continue(_)
        | HirStmt::Print { .. } => true,
        HirStmt::Block(stmts, _) => stmts.iter().any(sensitive),
        HirStmt::If {
            cond,
            then_branch,
            else_branch,
            ..
        } => {
            expr_has_side_effect(cond)
                || sensitive(then_branch)
                || else_branch.as_deref().is_some_and(sensitive)
        }
        HirStmt::While { cond, body, .. } => expr_has_side_effect(cond) || sensitive(body),
        HirStmt::Foreach {
            collection, body, ..
        } => expr_has_side_effect(collection) || sensitive(body),
        HirStmt::Assert { cond, msg, .. } | HirStmt::Assume { cond, msg, .. } => {
            expr_has_side_effect(cond) || msg.as_ref().is_some_and(expr_has_side_effect)
        }
        HirStmt::Empty(_) | HirStmt::Error(_) => false,
    }
}

fn expr_has_side_effect(expr: &HirExpr) -> bool {
    match &expr.kind {
        HirExprKind::Call { .. } | HirExprKind::New { .. } => true,
        HirExprKind::Unary { expr: inner, .. }
        | HirExprKind::FieldAccess { base: inner, .. }
        | HirExprKind::MachineFieldAccess { base: inner, .. }
        | HirExprKind::EventPayloadAccess { base: inner, .. }
        | HirExprKind::TupleAccess { base: inner, .. }
        | HirExprKind::Keys(inner)
        | HirExprKind::Values(inner)
        | HirExprKind::Sizeof(inner)
        | HirExprKind::Cast { expr: inner, .. }
        | HirExprKind::Inflight(inner)
        | HirExprKind::Unsent(inner)
        | HirExprKind::Sent(inner)
        | HirExprKind::Received(inner)
        | HirExprKind::StateOf(inner)
        | HirExprKind::Is { expr: inner, .. }
        | HirExprKind::NewSends { body: inner, .. }
        | HirExprKind::Quant { body: inner, .. } => expr_has_side_effect(inner),
        HirExprKind::Binary { lhs, rhs, .. }
        | HirExprKind::Index {
            base: lhs,
            index: rhs,
        }
        | HirExprKind::Targets {
            expr: lhs,
            target: rhs,
        } => expr_has_side_effect(lhs) || expr_has_side_effect(rhs),
        HirExprKind::Tuple(es)
        | HirExprKind::Format { args: es, .. }
        | HirExprKind::Collection { args: es, .. }
        | HirExprKind::If(es)
        | HirExprKind::PureCall { args: es, .. } => es.iter().any(expr_has_side_effect),
        HirExprKind::NamedTuple(fs) => fs.iter().any(|(_, e)| expr_has_side_effect(e)),
        HirExprKind::Choose(inner) => inner.as_deref().is_some_and(expr_has_side_effect),
        _ => false,
    }
}
