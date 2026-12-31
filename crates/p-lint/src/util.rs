use p_ir::p_sema::MachineKind;
use p_ir::p_sema::hir::{HirLValue, HirLValueKind, HirStateAction, HirStmt, VarId};
use p_span::Span;

pub(crate) fn action_span(action: &HirStateAction) -> Span {
    match action {
        HirStateAction::Defer(s)
        | HirStateAction::Ignore(s)
        | HirStateAction::Do { span: s, .. }
        | HirStateAction::Goto { span: s, .. } => *s,
    }
}

pub(crate) fn stmt_span(stmt: &HirStmt) -> Span {
    match stmt {
        HirStmt::Block(_, sp)
        | HirStmt::Assert { span: sp, .. }
        | HirStmt::Assume { span: sp, .. }
        | HirStmt::Print { span: sp, .. }
        | HirStmt::Return { span: sp, .. }
        | HirStmt::Break(sp)
        | HirStmt::Continue(sp)
        | HirStmt::Assign { span: sp, .. }
        | HirStmt::Insert { span: sp, .. }
        | HirStmt::Add { span: sp, .. }
        | HirStmt::Remove { span: sp, .. }
        | HirStmt::While { span: sp, .. }
        | HirStmt::Foreach { span: sp, .. }
        | HirStmt::If { span: sp, .. }
        | HirStmt::Ctor { span: sp, .. }
        | HirStmt::FunCall { span: sp, .. }
        | HirStmt::Raise { span: sp, .. }
        | HirStmt::Send { span: sp, .. }
        | HirStmt::Announce { span: sp, .. }
        | HirStmt::Goto { span: sp, .. }
        | HirStmt::Receive { span: sp, .. }
        | HirStmt::Empty(sp)
        | HirStmt::Error(sp) => *sp,
        HirStmt::Define(d) => d.span,
    }
}

pub(crate) fn machine_kind_label(kind: MachineKind) -> &'static str {
    match kind {
        MachineKind::Machine => "machine",
        MachineKind::Spec => "spec",
        MachineKind::Scenario => "scenario",
    }
}

pub(crate) fn lvalue_root_var(lv: &HirLValue) -> Option<VarId> {
    match &lv.kind {
        HirLValueKind::Var(vid) => Some(*vid),
        HirLValueKind::NamedField(base, _, _)
        | HirLValueKind::TupleIndex(base, _)
        | HirLValueKind::Index(base, _) => lvalue_root_var(base),
        HirLValueKind::Error => None,
    }
}
