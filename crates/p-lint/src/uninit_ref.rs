use p_diag::{Diagnostic, codes};
use p_ir::CoreProgram;
use p_ir::p_sema::MachineKind;
use p_ir::p_sema::hir::{FunRole, HirExpr, HirExprKind, HirLValueKind, HirStmt, VarId, VarRole};
use p_span::Span;
use rustc_hash::FxHashSet;

use crate::util::{is_machine_ref_type, lvalue_root_var, send_target_var};

/// `L0104` (`L_UNINIT_REF`): flags machine fields or local variables of machine/interface type
/// used as the target of a `send` statement when uninitialized (or explicitly assigned `null` /
/// `default(...)`).
///
/// Locals use intra-procedural forward definite-initialization analysis (handling `if/else`,
/// `while`, `foreach`, and inline `receive` handlers); machine fields use whole-machine non-null
/// initialization tracking plus intra-procedural null-kill tracking.
pub(crate) fn check(core: &CoreProgram, diags: &mut Vec<Diagnostic>) {
    // `new` sets the parameters of a machine.
    let params = (core.machines.iter()).flat_map(|m| &m.fields[..m.param_count]);
    let mut assigned_fields: FxHashSet<VarId> = params.copied().collect();
    for fun in &core.funs {
        for stmt in &fun.body {
            collect_assigned_fields(stmt, core, &mut assigned_fields);
        }
    }

    let mut reported: FxHashSet<(VarId, Span)> = FxHashSet::default();

    for fun in &core.funs {
        // Receive handlers are analyzed inline at their enclosing `HirStmt::Receive` site so they
        // inherit the enclosing function's definite-initialization state for outer locals.
        if fun.role == FunRole::ReceiveHandler {
            continue;
        }
        if let Some(mid) = fun.owner
            && core.machines[mid.0 as usize].kind != MachineKind::Machine
        {
            continue;
        }
        let mut init_locals: FxHashSet<VarId> = FxHashSet::default();
        let mut null_fields: FxHashSet<VarId> = FxHashSet::default();
        check_block_flow(
            &fun.body,
            core,
            &assigned_fields,
            &mut init_locals,
            &mut null_fields,
            &mut reported,
            diags,
        );
    }
}

fn is_null_machine_init(expr: &HirExpr) -> bool {
    match &expr.kind {
        HirExprKind::Null => true,
        HirExprKind::Default(ty) => is_machine_ref_type(ty),
        HirExprKind::Cast { expr, .. } => is_null_machine_init(expr),
        _ => false,
    }
}

fn collect_assigned_fields(
    stmt: &HirStmt,
    core: &CoreProgram,
    assigned_fields: &mut FxHashSet<VarId>,
) {
    match stmt {
        HirStmt::Assign { lhs, rhs, .. } => {
            if let Some(vid) = lvalue_root_var(lhs)
                && core
                    .vars
                    .get(vid.0 as usize)
                    .is_some_and(|v| v.role == VarRole::Field)
                && !is_null_machine_init(rhs)
            {
                assigned_fields.insert(vid);
            }
        }
        HirStmt::Foreach { item, body, .. } => {
            if core
                .vars
                .get(item.0 as usize)
                .is_some_and(|v| v.role == VarRole::Field)
            {
                assigned_fields.insert(*item);
            }
            collect_assigned_fields(body, core, assigned_fields);
        }
        HirStmt::Block(stmts, _) => {
            for s in stmts {
                collect_assigned_fields(s, core, assigned_fields);
            }
        }
        HirStmt::If {
            then_branch,
            else_branch,
            ..
        } => {
            collect_assigned_fields(then_branch, core, assigned_fields);
            if let Some(eb) = else_branch {
                collect_assigned_fields(eb, core, assigned_fields);
            }
        }
        HirStmt::While { body, .. } => {
            collect_assigned_fields(body, core, assigned_fields);
        }
        _ => {}
    }
}

fn check_block_flow(
    stmts: &[HirStmt],
    core: &CoreProgram,
    assigned_fields: &FxHashSet<VarId>,
    init_locals: &mut FxHashSet<VarId>,
    null_fields: &mut FxHashSet<VarId>,
    reported: &mut FxHashSet<(VarId, Span)>,
    diags: &mut Vec<Diagnostic>,
) -> bool {
    let mut live = true;
    for stmt in stmts {
        if !live {
            break;
        }
        live = check_stmt_flow(
            stmt,
            core,
            assigned_fields,
            init_locals,
            null_fields,
            reported,
            diags,
        );
    }
    live
}

fn check_stmt_flow(
    stmt: &HirStmt,
    core: &CoreProgram,
    assigned_fields: &FxHashSet<VarId>,
    init_locals: &mut FxHashSet<VarId>,
    null_fields: &mut FxHashSet<VarId>,
    reported: &mut FxHashSet<(VarId, Span)>,
    diags: &mut Vec<Diagnostic>,
) -> bool {
    match stmt {
        HirStmt::Send { target, span, .. } => {
            if let Some(vid) = send_target_var(target)
                && let Some(var) = core.vars.get(vid.0 as usize)
                && is_machine_ref_type(&var.ty)
            {
                let is_uninit = match var.role {
                    VarRole::Local => !init_locals.contains(&vid),
                    VarRole::Field => !assigned_fields.contains(&vid) || null_fields.contains(&vid),
                    _ => false,
                };
                if is_uninit {
                    let primary_span = if target.span.is_dummy() {
                        *span
                    } else {
                        target.span
                    };
                    if reported.insert((vid, primary_span)) {
                        diags.push(
                            Diagnostic::warning(
                                primary_span,
                                format!(
                                    "machine reference '{}' is used in send without being initialized",
                                    var.name
                                ),
                            )
                            .with_code(codes::L_UNINIT_REF)
                            .with_secondary(var.span, "variable declared here")
                            .with_help(format!(
                                "initialize '{}' to a non-null machine reference before sending to it (for example via `new` or from an entry/event payload)",
                                var.name
                            )),
                        );
                    }
                }
            }
            true
        }
        HirStmt::Assign { lhs, rhs, .. } => {
            if let HirLValueKind::Var(vid) = lhs.kind
                && let Some(var) = core.vars.get(vid.0 as usize)
                && is_machine_ref_type(&var.ty)
            {
                let rhs_is_uninit_or_null = is_null_machine_init(rhs)
                    || send_target_var(rhs).is_some_and(|src| {
                        core.vars.get(src.0 as usize).is_some_and(|sv| {
                            is_machine_ref_type(&sv.ty)
                                && match sv.role {
                                    VarRole::Local => !init_locals.contains(&src),
                                    VarRole::Field => {
                                        !assigned_fields.contains(&src)
                                            || null_fields.contains(&src)
                                    }
                                    _ => false,
                                }
                        })
                    });
                match var.role {
                    VarRole::Local => {
                        if rhs_is_uninit_or_null {
                            init_locals.remove(&vid);
                        } else {
                            init_locals.insert(vid);
                        }
                    }
                    VarRole::Field => {
                        if rhs_is_uninit_or_null {
                            null_fields.insert(vid);
                        } else {
                            null_fields.remove(&vid);
                        }
                    }
                    _ => {}
                }
            }
            true
        }
        HirStmt::FunCall { .. } => {
            // A helper call may initialize machine fields.
            null_fields.clear();
            true
        }
        HirStmt::Block(stmts, _) => check_block_flow(
            stmts,
            core,
            assigned_fields,
            init_locals,
            null_fields,
            reported,
            diags,
        ),
        HirStmt::If {
            then_branch,
            else_branch,
            ..
        } => {
            let mut then_init = init_locals.clone();
            let mut then_null = null_fields.clone();
            let then_live = check_stmt_flow(
                then_branch,
                core,
                assigned_fields,
                &mut then_init,
                &mut then_null,
                reported,
                diags,
            );

            let mut else_init = init_locals.clone();
            let mut else_null = null_fields.clone();
            let else_live = match else_branch {
                Some(eb) => check_stmt_flow(
                    eb,
                    core,
                    assigned_fields,
                    &mut else_init,
                    &mut else_null,
                    reported,
                    diags,
                ),
                None => true,
            };

            match (then_live, else_live) {
                (true, true) => {
                    *init_locals = then_init.intersection(&else_init).copied().collect();
                    *null_fields = then_null.intersection(&else_null).copied().collect();
                    true
                }
                (true, false) => {
                    *init_locals = then_init;
                    *null_fields = then_null;
                    true
                }
                (false, true) => {
                    *init_locals = else_init;
                    *null_fields = else_null;
                    true
                }
                (false, false) => false,
            }
        }
        HirStmt::While { body, .. } => {
            let mut body_init = init_locals.clone();
            let mut body_null = null_fields.clone();
            let body_live = check_stmt_flow(
                body,
                core,
                assigned_fields,
                &mut body_init,
                &mut body_null,
                reported,
                diags,
            );
            if body_live {
                // Loop may run 0 or more times: keep locals initialized before the loop that were
                // not nulled out by the loop body.
                *init_locals = init_locals.intersection(&body_init).copied().collect();
                *null_fields = null_fields.intersection(&body_null).copied().collect();
            }
            true
        }
        HirStmt::Foreach { item, body, .. } => {
            let mut body_init = init_locals.clone();
            let mut body_null = null_fields.clone();
            if core
                .vars
                .get(item.0 as usize)
                .is_some_and(|v| v.role == VarRole::Local)
            {
                body_init.insert(*item);
            }
            body_null.remove(item);
            let body_live = check_stmt_flow(
                body,
                core,
                assigned_fields,
                &mut body_init,
                &mut body_null,
                reported,
                diags,
            );
            if body_live {
                *init_locals = init_locals.intersection(&body_init).copied().collect();
                *null_fields = null_fields.intersection(&body_null).copied().collect();
            }
            true
        }
        HirStmt::Receive { cases, .. } => {
            if cases.is_empty() {
                return true;
            }
            let mut joined_init: Option<FxHashSet<VarId>> = None;
            let mut joined_null: Option<FxHashSet<VarId>> = None;
            let mut any_live = false;
            for case in cases {
                let Some(handler) = core.funs.get(case.handler.0 as usize) else {
                    continue;
                };
                let mut case_init = init_locals.clone();
                let mut case_null = null_fields.clone();
                let live = check_block_flow(
                    &handler.body,
                    core,
                    assigned_fields,
                    &mut case_init,
                    &mut case_null,
                    reported,
                    diags,
                );
                if live {
                    any_live = true;
                    joined_init = Some(match joined_init {
                        None => case_init,
                        Some(prev) => prev.intersection(&case_init).copied().collect(),
                    });
                    joined_null = Some(match joined_null {
                        None => case_null,
                        Some(prev) => prev.intersection(&case_null).copied().collect(),
                    });
                }
            }
            if any_live {
                if let Some(ji) = joined_init {
                    *init_locals = ji;
                }
                if let Some(jn) = joined_null {
                    *null_fields = jn;
                }
                true
            } else {
                false
            }
        }
        HirStmt::Return { .. }
        | HirStmt::Goto { .. }
        | HirStmt::Raise { .. }
        | HirStmt::Break(_)
        | HirStmt::Continue(_) => false,
        HirStmt::Assert { cond, .. } | HirStmt::Assume { cond, .. } => {
            !matches!(cond.kind, HirExprKind::Bool(false))
        }
        _ => true,
    }
}
