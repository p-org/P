//! Pass 4: Verification constructs (`pure`, `invariant`, `Lemma`/`Theorem`, `axiom`/`paxiom`,
//! `init-condition`/`init-holds`, `Proof` blocks) and **`ghost` isolation** enforcement.

use p_diag::{Diagnostic, DiagnosticBag, StrictAbort, codes};
use p_syntax::ast::{Expr, ProgramFile, ProofPremises, ProofTarget, TopDecl};
use rustc_hash::{FxHashMap, FxHashSet};
use smol_str::SmolStr;

use crate::check::BodyChecker;
use crate::env::AstIndex;
use crate::hir::{
    AxiomId, FunId, GroupId, HirAxiom, HirExpr, HirExprKind, HirInitCondition, HirInvariant,
    HirInvariantGroup, HirLValue, HirLValueKind, HirProofBlock, HirProofItem, HirStmt, InitId,
    InvariantId, MachineId, Program, ProofId, PureId,
};
use crate::index::SymbolRef;
use crate::ty::{PType, format_type, is_assignable_from, is_same_type};

/// Runs Pass 4: type-checks verification declarations and enforces `ghost` isolation.
pub fn check_verification_and_ghosts(
    files: &[ProgramFile],
    ast_index: &AstIndex,
    prog: &mut Program,
    diag: &mut DiagnosticBag,
) -> Result<(), StrictAbort> {
    // 1. Type-check `pure` function bodies.
    for idx in 0..prog.pures.len() {
        let pid = PureId(idx as u32);
        let Some(&(file_idx, decl_idx)) = ast_index.pure_ast.get(&pid) else {
            continue;
        };
        let TopDecl::Pure(pure_ast) = &files[file_idx].decls[decl_idx] else {
            continue;
        };
        let Some(body_expr) = &pure_ast.body else {
            continue;
        };
        let mut locals = FxHashMap::default();
        for &vid in &prog.pures[idx].params {
            locals.insert(prog.vars[vid.0 as usize].name.clone(), vid);
        }
        let ret = prog.pures[idx].ret.clone();
        let hbody = check_verif_expr(body_expr, FunId(0), None, locals, prog, diag)?;
        if !ret.is_error() && !hbody.ty.is_error() && !is_assignable_from(&ret, &hbody.ty, prog) {
            diag.report(
                Diagnostic::error(
                    hbody.span,
                    format!(
                        "pure function '{}' body has type '{}', expected '{}'",
                        pure_ast.name.as_str(),
                        format_type(&hbody.ty, prog),
                        format_type(&ret, prog)
                    ),
                )
                .with_code(codes::E_PURE_ERROR),
            )?;
        }
        prog.pures[idx].body = Some(hbody);
    }

    // 2. Type-check top-level `invariant` declarations.
    let mut known_verif_names: FxHashSet<SmolStr> = FxHashSet::default();
    for &(file_idx, decl_idx) in &ast_index.invariant_asts {
        let TopDecl::Invariant(inv) = &files[file_idx].decls[decl_idx] else {
            continue;
        };
        let hb = check_bool_verif_expr(&inv.body, "invariant", prog, diag)?;
        let id = InvariantId(prog.verif.invariants.len() as u32);
        known_verif_names.insert(inv.name.name.clone());
        prog.index
            .record_def(SymbolRef::Invariant(id), inv.name.span);
        prog.verif.invariants.push(HirInvariant {
            id,
            name: inv.name.name.clone(),
            group: None,
            body: hb,
            span: inv.span,
        });
    }

    // 3. Type-check `Lemma` / `Theorem` groups.
    for &(file_idx, decl_idx) in &ast_index.group_asts {
        let TopDecl::InvariantGroup(grp) = &files[file_idx].decls[decl_idx] else {
            continue;
        };
        let gid = GroupId(prog.verif.groups.len() as u32);
        known_verif_names.insert(grp.name.name.clone());
        prog.index.record_def(SymbolRef::Group(gid), grp.name.span);
        let mut member_ids = Vec::with_capacity(grp.invariants.len());
        for inv in &grp.invariants {
            let hb = check_bool_verif_expr(&inv.body, "invariant", prog, diag)?;
            let iid = InvariantId(prog.verif.invariants.len() as u32);
            known_verif_names.insert(inv.name.name.clone());
            known_verif_names.insert(SmolStr::new(format!(
                "{}_{}",
                grp.name.as_str(),
                inv.name.as_str()
            )));
            known_verif_names.insert(SmolStr::new(format!(
                "{}.{}",
                grp.name.as_str(),
                inv.name.as_str()
            )));
            prog.index
                .record_def(SymbolRef::Invariant(iid), inv.name.span);
            prog.verif.invariants.push(HirInvariant {
                id: iid,
                name: inv.name.name.clone(),
                group: Some(gid),
                body: hb,
                span: inv.span,
            });
            member_ids.push(iid);
        }
        prog.verif.groups.push(HirInvariantGroup {
            id: gid,
            kind: grp.kind,
            name: grp.name.name.clone(),
            invariants: member_ids,
            span: grp.span,
        });
    }

    // 4. Type-check `axiom` / `paxiom` declarations.
    for &(file_idx, decl_idx) in &ast_index.axiom_asts {
        let TopDecl::Axiom(ax) = &files[file_idx].decls[decl_idx] else {
            continue;
        };
        let hb = check_bool_verif_expr(&ax.body, "axiom", prog, diag)?;
        let aid = AxiomId(prog.verif.axioms.len() as u32);
        if let Some(n) = &ax.name {
            known_verif_names.insert(n.name.clone());
        }
        prog.verif.axioms.push(HirAxiom {
            id: aid,
            name: ax.name.as_ref().map(|n| n.name.clone()),
            body: hb,
            span: ax.span,
        });
    }

    // 5. Type-check `init-condition` / `init-holds` declarations.
    for &(file_idx, decl_idx) in &ast_index.init_asts {
        let TopDecl::InitCondition(ic) = &files[file_idx].decls[decl_idx] else {
            continue;
        };
        let hb = check_bool_verif_expr(&ic.body, "init-holds", prog, diag)?;
        let iid = InitId(prog.verif.inits.len() as u32);
        prog.verif.inits.push(HirInitCondition {
            id: iid,
            body: hb,
            span: ic.span,
        });
    }

    // 6. Type-check `requires` / `ensures` on foreign functions.
    for f_idx in 0..prog.funs.len() {
        let fid = FunId(f_idx as u32);
        if !prog.funs[f_idx].is_foreign {
            continue;
        }
        let Some(&ast_ref) = ast_index.fun_ast.get(&fid) else {
            continue;
        };
        let (reqs, enss) = match ast_ref {
            crate::env::FunAstRef::GlobalFun { file_idx, decl_idx } => {
                if let TopDecl::Fun(f) = &files[file_idx].decls[decl_idx] {
                    (&f.requires, &f.ensures)
                } else {
                    continue;
                }
            }
            crate::env::FunAstRef::MachineFun {
                file_idx,
                decl_idx,
                fun_idx,
            } => {
                if let TopDecl::Machine(m) = &files[file_idx].decls[decl_idx] {
                    (&m.funs[fun_idx].requires, &m.funs[fun_idx].ensures)
                } else {
                    continue;
                }
            }
            _ => continue,
        };
        if reqs.is_empty() && enss.is_empty() {
            continue;
        }
        let owner = prog.funs[f_idx].owner;
        let mut locals = FxHashMap::default();
        for &vid in &prog.funs[f_idx].params {
            locals.insert(prog.vars[vid.0 as usize].name.clone(), vid);
        }
        if let Some(rv) = prog.funs[f_idx].ret_var {
            locals.insert(prog.vars[rv.0 as usize].name.clone(), rv);
        }
        let mut hreqs = Vec::with_capacity(reqs.len());
        for r in reqs {
            hreqs.push(check_bool_verif_expr_with_owner(
                r,
                "requires",
                fid,
                owner,
                locals.clone(),
                prog,
                diag,
            )?);
        }
        let mut henss = Vec::with_capacity(enss.len());
        for e in enss {
            henss.push(check_bool_verif_expr_with_owner(
                e,
                "ensures",
                fid,
                owner,
                locals.clone(),
                prog,
                diag,
            )?);
        }
        prog.funs[f_idx].requires = hreqs;
        prog.funs[f_idx].ensures = henss;
    }

    // 7. Record and validate `Proof` blocks.
    for &(file_idx, decl_idx) in &ast_index.proof_asts {
        let TopDecl::ProofBlock(pb) = &files[file_idx].decls[decl_idx] else {
            continue;
        };
        let pid = ProofId(prog.verif.proofs.len() as u32);
        let mut items = Vec::with_capacity(pb.items.len());
        for item in &pb.items {
            let (targets, prove_all, prove_default) = match &item.targets {
                ProofTarget::All => (Vec::new(), true, false),
                ProofTarget::Default => (Vec::new(), false, true),
                ProofTarget::Exprs(exprs) => (
                    validate_proof_exprs(exprs, "target", &known_verif_names, diag)?,
                    false,
                    false,
                ),
            };
            let (premises, premises_all) = match &item.premises {
                None => (Vec::new(), false),
                Some(ProofPremises::All) => (Vec::new(), true),
                Some(ProofPremises::Exprs(exprs)) => (
                    validate_proof_exprs(exprs, "premise", &known_verif_names, diag)?,
                    false,
                ),
            };
            let excludes = validate_proof_exprs(
                &item.excludes,
                "excluded invariant",
                &known_verif_names,
                diag,
            )?;
            items.push(HirProofItem {
                targets,
                prove_all,
                prove_default,
                premises,
                premises_all,
                excludes,
                span: item.span,
            });
        }
        prog.verif.proofs.push(HirProofBlock {
            id: pid,
            name: pb.name.as_ref().map(|n| n.name.clone()),
            items,
            span: pb.span,
        });
    }

    // 8. Enforce `ghost` isolation across all function bodies:
    //    Concrete code (conditions, assignments to non-ghost lvalues, concrete sends/announces/raises/calls)
    //    must NEVER read a `ghost` variable or send/announce/raise a `ghost` event!
    for f_idx in 0..prog.funs.len() {
        let body = prog.funs[f_idx].body.clone();
        for stmt in &body {
            check_ghost_isolation_stmt(stmt, prog, diag)?;
        }
    }

    Ok(())
}

fn validate_proof_exprs(
    exprs: &[Expr],
    role: &str,
    known_verif_names: &FxHashSet<SmolStr>,
    diag: &mut DiagnosticBag,
) -> Result<Vec<SmolStr>, StrictAbort> {
    let mut out = Vec::with_capacity(exprs.len());
    for e in exprs {
        if let Some(name) = extract_proof_name(e) {
            if !known_verif_names.contains(&name) {
                diag.report(crate::with_did_you_mean(
                    Diagnostic::error(
                        e.span(),
                        format!(
                            "undefined proof {role} '{}' (no matching invariant, group, or axiom)",
                            name.as_str()
                        ),
                    )
                    .with_code(codes::E_PROOF_ERROR),
                    name.as_str(),
                    known_verif_names.iter().map(SmolStr::as_str),
                ))?;
            }
            out.push(name);
        } else {
            diag.report(
                Diagnostic::error(e.span(), format!("invalid proof {role} expression"))
                    .with_code(codes::E_PROOF_ERROR),
            )?;
        }
    }
    Ok(out)
}

fn check_verif_expr(
    expr: &Expr,
    fid: FunId,
    owner: Option<MachineId>,
    locals: FxHashMap<SmolStr, crate::hir::VarId>,
    prog: &mut Program,
    diag: &mut DiagnosticBag,
) -> Result<HirExpr, StrictAbort> {
    let mut checker = BodyChecker {
        fid,
        owner,
        locals,
        loop_depth: 0,
        verif_mode: true,
        quant_binders: Vec::new(),
        prog,
        diag,
    };
    checker.check_expr(expr)
}

fn check_bool_verif_expr(
    expr: &Expr,
    kind: &str,
    prog: &mut Program,
    diag: &mut DiagnosticBag,
) -> Result<HirExpr, StrictAbort> {
    check_bool_verif_expr_with_owner(expr, kind, FunId(0), None, FxHashMap::default(), prog, diag)
}

fn check_bool_verif_expr_with_owner(
    expr: &Expr,
    kind: &str,
    fid: FunId,
    owner: Option<MachineId>,
    locals: FxHashMap<SmolStr, crate::hir::VarId>,
    prog: &mut Program,
    diag: &mut DiagnosticBag,
) -> Result<HirExpr, StrictAbort> {
    let hb = check_verif_expr(expr, fid, owner, locals, prog, diag)?;
    if !hb.ty.is_error() && !is_same_type(&hb.ty, &PType::Bool, prog) {
        diag.report(
            Diagnostic::error(
                hb.span,
                format!(
                    "{kind} expression must have type 'bool', found '{}'",
                    format_type(&hb.ty, prog)
                ),
            )
            .with_code(codes::E_VERIF_TYPE),
        )?;
    }
    Ok(hb)
}

fn extract_proof_name(e: &Expr) -> Option<SmolStr> {
    match e {
        Expr::Ident(id) => Some(id.name.clone()),
        Expr::FieldAccess { base, field, .. } => {
            extract_proof_name(base).map(|b| SmolStr::new(format!("{b}.{}", field.as_str())))
        }
        _ => None,
    }
}

fn lvalue_is_ghost(lv: &HirLValue, prog: &Program) -> bool {
    match &lv.kind {
        HirLValueKind::Var(vid) => prog.vars[vid.0 as usize].is_ghost,
        HirLValueKind::NamedField(base, _, _)
        | HirLValueKind::TupleIndex(base, _)
        | HirLValueKind::Index(base, _) => lvalue_is_ghost(base, prog),
        HirLValueKind::Error => false,
    }
}

fn check_ghost_isolation_stmt(
    stmt: &HirStmt,
    prog: &Program,
    diag: &mut DiagnosticBag,
) -> Result<(), StrictAbort> {
    match stmt {
        HirStmt::Block(stmts, _) => {
            for s in stmts {
                check_ghost_isolation_stmt(s, prog, diag)?;
            }
        }
        HirStmt::Assign { lhs, rhs, .. } => {
            // Assigning to a `ghost` variable may read `ghost` variables; assigning to concrete may NOT.
            if !lvalue_is_ghost(lhs, prog) {
                forbid_ghost_reads_lvalue_indices(lhs, prog, diag)?;
                forbid_ghost_reads(rhs, "concrete assignment", prog, diag)?;
            }
        }
        HirStmt::Insert {
            lhs, index, value, ..
        } => {
            if !lvalue_is_ghost(lhs, prog) {
                forbid_ghost_reads_lvalue_indices(lhs, prog, diag)?;
                forbid_ghost_reads(index, "concrete insert", prog, diag)?;
                forbid_ghost_reads(value, "concrete insert", prog, diag)?;
            }
        }
        HirStmt::Add { lhs, value, .. } => {
            if !lvalue_is_ghost(lhs, prog) {
                forbid_ghost_reads_lvalue_indices(lhs, prog, diag)?;
                forbid_ghost_reads(value, "concrete add", prog, diag)?;
            }
        }
        HirStmt::Remove { lhs, key, .. } => {
            if !lvalue_is_ghost(lhs, prog) {
                forbid_ghost_reads_lvalue_indices(lhs, prog, diag)?;
                forbid_ghost_reads(key, "concrete remove", prog, diag)?;
            }
        }
        HirStmt::If {
            cond,
            then_branch,
            else_branch,
            ..
        } => {
            forbid_ghost_reads(cond, "branch condition", prog, diag)?;
            check_ghost_isolation_stmt(then_branch, prog, diag)?;
            if let Some(eb) = else_branch {
                check_ghost_isolation_stmt(eb, prog, diag)?;
            }
        }
        HirStmt::While { cond, body, .. } => {
            forbid_ghost_reads(cond, "while condition", prog, diag)?;
            check_ghost_isolation_stmt(body, prog, diag)?;
        }
        HirStmt::Foreach {
            collection, body, ..
        } => {
            forbid_ghost_reads(collection, "foreach collection", prog, diag)?;
            check_ghost_isolation_stmt(body, prog, diag)?;
        }
        HirStmt::Send {
            is_ghost,
            target,
            event,
            args,
            span,
        } => {
            if !*is_ghost {
                forbid_ghost_reads(target, "concrete send target", prog, diag)?;
                forbid_ghost_reads(event, "concrete send event", prog, diag)?;
                if let HirExprKind::EventRef(eid) = event.kind
                    && prog.events[eid.0 as usize].is_ghost
                {
                    let ev_name = &prog.events[eid.0 as usize].name;
                    diag.report(
                        Diagnostic::error(
                            *span,
                            format!(
                                "ghost event '{ev_name}' cannot be sent in a concrete send (use 'ghost send')"
                            ),
                        )
                        .with_code(codes::E_GHOST_ISOLATION),
                    )?;
                }
                for a in args {
                    forbid_ghost_reads(a, "concrete send payload", prog, diag)?;
                }
            }
        }
        HirStmt::Announce {
            is_ghost,
            event,
            args,
            span,
        } => {
            if !*is_ghost {
                forbid_ghost_reads(event, "concrete announce event", prog, diag)?;
                if let HirExprKind::EventRef(eid) = event.kind
                    && prog.events[eid.0 as usize].is_ghost
                {
                    let ev_name = &prog.events[eid.0 as usize].name;
                    diag.report(
                        Diagnostic::error(
                            *span,
                            format!(
                                "ghost event '{ev_name}' cannot be announced concretely (use 'ghost announce')"
                            ),
                        )
                        .with_code(codes::E_GHOST_ISOLATION),
                    )?;
                }
                for a in args {
                    forbid_ghost_reads(a, "concrete announce payload", prog, diag)?;
                }
            }
        }
        HirStmt::Raise { event, args, span } => {
            forbid_ghost_reads(event, "raise event", prog, diag)?;
            if let HirExprKind::EventRef(eid) = event.kind
                && prog.events[eid.0 as usize].is_ghost
            {
                let ev_name = &prog.events[eid.0 as usize].name;
                diag.report(
                    Diagnostic::error(
                        *span,
                        format!("ghost event '{ev_name}' cannot be raised in concrete code"),
                    )
                    .with_code(codes::E_GHOST_ISOLATION),
                )?;
            }
            for a in args {
                forbid_ghost_reads(a, "raise payload", prog, diag)?;
            }
        }
        HirStmt::Goto { args, .. } | HirStmt::Ctor { args, .. } | HirStmt::FunCall { args, .. } => {
            for a in args {
                forbid_ghost_reads(a, "concrete call argument", prog, diag)?;
            }
        }
        HirStmt::Return { value: Some(v), .. } => {
            forbid_ghost_reads(v, "return expression", prog, diag)?;
        }
        HirStmt::Print { msg, .. } => {
            forbid_ghost_reads(msg, "print expression", prog, diag)?;
        }
        HirStmt::Assert { .. }
        | HirStmt::Assume { .. }
        | HirStmt::Return { value: None, .. }
        | HirStmt::Break(_)
        | HirStmt::Continue(_)
        | HirStmt::Receive { .. }
        | HirStmt::Empty(_)
        | HirStmt::Error(_) => {}
    }
    Ok(())
}

fn forbid_ghost_reads_lvalue_indices(
    lv: &HirLValue,
    prog: &Program,
    diag: &mut DiagnosticBag,
) -> Result<(), StrictAbort> {
    match &lv.kind {
        HirLValueKind::Index(base, idx) => {
            forbid_ghost_reads_lvalue_indices(base, prog, diag)?;
            forbid_ghost_reads(idx, "concrete lvalue index", prog, diag)?;
        }
        HirLValueKind::NamedField(base, _, _) | HirLValueKind::TupleIndex(base, _) => {
            forbid_ghost_reads_lvalue_indices(base, prog, diag)?;
        }
        HirLValueKind::Var(_) | HirLValueKind::Error => {}
    }
    Ok(())
}

fn forbid_ghost_reads(
    expr: &HirExpr,
    context: &str,
    prog: &Program,
    diag: &mut DiagnosticBag,
) -> Result<(), StrictAbort> {
    match &expr.kind {
        HirExprKind::Var(vid) => {
            let v = &prog.vars[vid.0 as usize];
            if v.is_ghost {
                diag.report(
                    Diagnostic::error(
                        expr.span,
                        format!("concrete {context} cannot read ghost variable '{}'", v.name),
                    )
                    .with_code(codes::E_GHOST_ISOLATION),
                )?;
            }
        }
        HirExprKind::Unary { expr, .. }
        | HirExprKind::FieldAccess { base: expr, .. }
        | HirExprKind::MachineFieldAccess { base: expr, .. }
        | HirExprKind::EventPayloadAccess { base: expr, .. }
        | HirExprKind::TupleAccess { base: expr, .. }
        | HirExprKind::Keys(expr)
        | HirExprKind::Values(expr)
        | HirExprKind::Sizeof(expr)
        | HirExprKind::Cast { expr, .. }
        | HirExprKind::Inflight(expr)
        | HirExprKind::Unsent(expr)
        | HirExprKind::Sent(expr)
        | HirExprKind::Received(expr)
        | HirExprKind::StateOf(expr)
        | HirExprKind::Is { expr, .. } => {
            forbid_ghost_reads(expr, context, prog, diag)?;
        }
        HirExprKind::Binary { lhs, rhs, .. }
        | HirExprKind::Index {
            base: lhs,
            index: rhs,
        }
        | HirExprKind::Targets {
            expr: lhs,
            target: rhs,
        } => {
            forbid_ghost_reads(lhs, context, prog, diag)?;
            forbid_ghost_reads(rhs, context, prog, diag)?;
        }
        HirExprKind::Tuple(es)
        | HirExprKind::Format { args: es, .. }
        | HirExprKind::New { args: es, .. }
        | HirExprKind::Call { args: es, .. }
        | HirExprKind::PureCall { args: es, .. } => {
            for e in es {
                forbid_ghost_reads(e, context, prog, diag)?;
            }
        }
        HirExprKind::NamedTuple(fs) => {
            for (_, e) in fs {
                forbid_ghost_reads(e, context, prog, diag)?;
            }
        }
        HirExprKind::Choose(Some(e)) => {
            forbid_ghost_reads(e, context, prog, diag)?;
        }
        HirExprKind::NewSends { body, .. } | HirExprKind::Quant { body, .. } => {
            forbid_ghost_reads(body, context, prog, diag)?;
        }
        HirExprKind::EnumElem(_, _)
        | HirExprKind::EventRef(_)
        | HirExprKind::Bool(_)
        | HirExprKind::Int(_)
        | HirExprKind::Float(_)
        | HirExprKind::Null
        | HirExprKind::String(_)
        | HirExprKind::This(_)
        | HirExprKind::SpecRef(_)
        | HirExprKind::Nondet
        | HirExprKind::FairNondet
        | HirExprKind::Default(_)
        | HirExprKind::Choose(None)
        | HirExprKind::Error => {}
    }
    Ok(())
}
