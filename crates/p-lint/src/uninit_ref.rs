use p_diag::{Diagnostic, codes};
use p_ir::CoreProgram;
use p_ir::p_sema::MachineKind;
use p_ir::p_sema::hir::{HirStmt, VarId, VarRole};
use p_span::Span;
use rustc_hash::FxHashSet;

use crate::util::{is_machine_ref_type, lvalue_root_var, send_target_var};

/// `L0104` (`L_UNINIT_REF`): flags machine fields or local variables of machine/interface type
/// used as the target of a `send` statement without ever being initialized.
pub(crate) fn check(core: &CoreProgram, diags: &mut Vec<Diagnostic>) {
    let mut assigned_vars: FxHashSet<VarId> = FxHashSet::default();
    for fun in &core.funs {
        for stmt in &fun.body {
            collect_assigned_vars(stmt, &mut assigned_vars);
        }
    }

    let mut reported: FxHashSet<(VarId, Span)> = FxHashSet::default();

    for fun in &core.funs {
        if let Some(mid) = fun.owner
            && core.machines[mid.0 as usize].kind != MachineKind::Machine
        {
            continue;
        }
        for stmt in &fun.body {
            check_sends_in_stmt(stmt, core, &assigned_vars, &mut reported, diags);
        }
    }
}

fn collect_assigned_vars(stmt: &HirStmt, assigned: &mut FxHashSet<VarId>) {
    match stmt {
        HirStmt::Assign { lhs, .. } => {
            if let Some(vid) = lvalue_root_var(lhs) {
                assigned.insert(vid);
            }
        }
        HirStmt::Foreach { item, body, .. } => {
            // `foreach (x in coll)` binds `item` on every iteration.
            assigned.insert(*item);
            collect_assigned_vars(body, assigned);
        }
        HirStmt::Block(stmts, _) => {
            for s in stmts {
                collect_assigned_vars(s, assigned);
            }
        }
        HirStmt::If {
            then_branch,
            else_branch,
            ..
        } => {
            collect_assigned_vars(then_branch, assigned);
            if let Some(eb) = else_branch {
                collect_assigned_vars(eb, assigned);
            }
        }
        HirStmt::While { body, .. } => {
            collect_assigned_vars(body, assigned);
        }
        _ => {}
    }
}

fn check_sends_in_stmt(
    stmt: &HirStmt,
    core: &CoreProgram,
    assigned: &FxHashSet<VarId>,
    reported: &mut FxHashSet<(VarId, Span)>,
    diags: &mut Vec<Diagnostic>,
) {
    match stmt {
        HirStmt::Send { target, span, .. } => {
            if let Some(vid) = send_target_var(target)
                && let Some(var) = core.vars.get(vid.0 as usize)
                && matches!(var.role, VarRole::Field | VarRole::Local)
                && is_machine_ref_type(&var.ty)
                && !assigned.contains(&vid)
            {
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
                                "machine reference '{}' is used in send without ever being initialized",
                                var.name
                            ),
                        )
                        .with_code(codes::L_UNINIT_REF)
                        .with_secondary(var.span, "variable declared here")
                        .with_help(format!(
                            "initialize '{}' before sending to it (for example via `new` or from an entry/event payload)",
                            var.name
                        )),
                    );
                }
            }
        }
        HirStmt::Block(stmts, _) => {
            for s in stmts {
                check_sends_in_stmt(s, core, assigned, reported, diags);
            }
        }
        HirStmt::If {
            then_branch,
            else_branch,
            ..
        } => {
            check_sends_in_stmt(then_branch, core, assigned, reported, diags);
            if let Some(eb) = else_branch {
                check_sends_in_stmt(eb, core, assigned, reported, diags);
            }
        }
        HirStmt::While { body, .. } | HirStmt::Foreach { body, .. } => {
            check_sends_in_stmt(body, core, assigned, reported, diags);
        }
        _ => {}
    }
}
