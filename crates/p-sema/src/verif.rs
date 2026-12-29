//! Pass 4: Verification constructs (`pure`, `invariant`, `Lemma`/`Theorem`, `axiom`/`paxiom`,
//! `init-condition`/`init-holds`, `Proof` blocks) and **`ghost` isolation** enforcement.

use std::collections::{BTreeSet, VecDeque};

use p_diag::{Diagnostic, DiagnosticBag, StrictAbort, codes};
use p_span::Span;
use p_syntax::ast::{Expr, ProgramFile, ProofPremises, ProofTarget, TopDecl};
use rustc_hash::{FxHashMap, FxHashSet};
use smol_str::SmolStr;

use crate::check::BodyChecker;
use crate::env::AstIndex;
use crate::hir::{
    AxiomId, FunId, GroupId, HirAxiom, HirExpr, HirExprKind, HirInitCondition, HirInvariant,
    HirInvariantGroup, HirLValue, HirLValueKind, HirProofBlock, HirProofItem, HirStateAction,
    HirStmt, InitId, InvariantId, MachineId, Program, ProofId, PureId,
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
    let mut sym_by_name: FxHashMap<SmolStr, SymbolRef> = FxHashMap::default();
    let mut members_by_name: FxHashMap<SmolStr, Vec<InvariantId>> = FxHashMap::default();
    for &(file_idx, decl_idx) in &ast_index.invariant_asts {
        let TopDecl::Invariant(inv) = &files[file_idx].decls[decl_idx] else {
            continue;
        };
        let hb = check_bool_verif_expr(&inv.body, "invariant", prog, diag)?;
        let id = InvariantId(prog.verif.invariants.len() as u32);
        known_verif_names.insert(inv.name.name.clone());
        sym_by_name.insert(inv.name.name.clone(), SymbolRef::Invariant(id));
        members_by_name.insert(inv.name.name.clone(), vec![id]);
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
        sym_by_name.insert(grp.name.name.clone(), SymbolRef::Group(gid));
        prog.index.record_def(SymbolRef::Group(gid), grp.name.span);
        let mut member_ids = Vec::with_capacity(grp.invariants.len());
        for inv in &grp.invariants {
            let hb = check_bool_verif_expr(&inv.body, "invariant", prog, diag)?;
            let iid = InvariantId(prog.verif.invariants.len() as u32);
            let under_name = SmolStr::new(format!("{}_{}", grp.name.as_str(), inv.name.as_str()));
            let dot_name = SmolStr::new(format!("{}.{}", grp.name.as_str(), inv.name.as_str()));
            known_verif_names.insert(inv.name.name.clone());
            known_verif_names.insert(under_name.clone());
            known_verif_names.insert(dot_name.clone());
            sym_by_name
                .entry(inv.name.name.clone())
                .or_insert(SymbolRef::Invariant(iid));
            sym_by_name.insert(under_name.clone(), SymbolRef::Invariant(iid));
            sym_by_name.insert(dot_name.clone(), SymbolRef::Invariant(iid));
            members_by_name
                .entry(inv.name.name.clone())
                .or_default()
                .push(iid);
            members_by_name.insert(under_name, vec![iid]);
            members_by_name.insert(dot_name, vec![iid]);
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
        members_by_name.insert(grp.name.name.clone(), member_ids.clone());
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

    // 7. Record and validate `Proof` blocks (including semantic references & cycle detection).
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
                    validate_proof_exprs(
                        exprs,
                        "target",
                        &known_verif_names,
                        &sym_by_name,
                        prog,
                        diag,
                    )?,
                    false,
                    false,
                ),
            };
            let (premises, premises_all) = match &item.premises {
                None => (Vec::new(), false),
                Some(ProofPremises::All) => (Vec::new(), true),
                Some(ProofPremises::Exprs(exprs)) => (
                    validate_proof_exprs(
                        exprs,
                        "premise",
                        &known_verif_names,
                        &sym_by_name,
                        prog,
                        diag,
                    )?,
                    false,
                ),
            };
            let excludes = validate_proof_exprs(
                &item.excludes,
                "excluded invariant",
                &known_verif_names,
                &sym_by_name,
                prog,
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
    detect_proof_cycles(prog, &members_by_name, diag)?;

    // 8. Enforce `ghost` isolation across all function bodies and concrete machine handlers:
    //    - Concrete code must NEVER read a `ghost` variable or reference/send/announce/raise/handle a `ghost` event.
    //    - Ghost contexts must NEVER call non-pure functions or perform `new` / `$` / `$$` / `choose`.
    //    - `ghost send` / `ghost announce` must target a `ghost event`.
    for m in &prog.machines {
        if m.is_monitor() {
            continue;
        }
        for st in &m.states {
            for (&eid, action) in &st.handlers {
                if prog.events[eid.0 as usize].is_ghost {
                    let ev_name = &prog.events[eid.0 as usize].name;
                    let sp = match action {
                        HirStateAction::Defer(s)
                        | HirStateAction::Ignore(s)
                        | HirStateAction::Do { span: s, .. }
                        | HirStateAction::Goto { span: s, .. } => *s,
                    };
                    diag.report(
                        Diagnostic::error(
                            sp,
                            format!(
                                "concrete machine '{}' cannot handle, defer, or ignore ghost event '{ev_name}'",
                                m.name
                            ),
                        )
                        .with_code(codes::E_GHOST_ISOLATION),
                    )?;
                }
            }
        }
    }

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
    sym_by_name: &FxHashMap<SmolStr, SymbolRef>,
    prog: &mut Program,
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
            } else {
                record_proof_expr_refs(e, &name, sym_by_name, prog);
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

fn record_proof_expr_refs(
    e: &Expr,
    full_name: &SmolStr,
    sym_by_name: &FxHashMap<SmolStr, SymbolRef>,
    prog: &mut Program,
) {
    match e {
        Expr::Ident(id) => {
            if let Some(&sym) = sym_by_name.get(&id.name) {
                prog.index.record_ref(sym, id.span);
            }
        }
        Expr::FieldAccess { base, field, .. } => {
            if let Expr::Ident(base_id) = base.as_ref()
                && let Some(&bsym) = sym_by_name.get(&base_id.name)
            {
                prog.index.record_ref(bsym, base_id.span);
            }
            if let Some(&fsym) = sym_by_name.get(full_name) {
                prog.index.record_ref(fsym, field.span);
            }
        }
        _ => {}
    }
}

fn detect_proof_cycles(
    prog: &Program,
    members_by_name: &FxHashMap<SmolStr, Vec<InvariantId>>,
    diag: &mut DiagnosticBag,
) -> Result<(), StrictAbort> {
    let n = prog.verif.invariants.len();
    if n == 0 || prog.verif.proofs.is_empty() {
        return Ok(());
    }
    let mut adj: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); n];
    let mut edge_span: FxHashMap<(usize, usize), Span> = FxHashMap::default();

    for pb in &prog.verif.proofs {
        for item in &pb.items {
            if item.prove_default {
                continue;
            }
            let mut excl: BTreeSet<usize> = BTreeSet::new();
            for name in &item.excludes {
                if let Some(ids) = members_by_name.get(name) {
                    for id in ids {
                        excl.insert(id.0 as usize);
                    }
                }
            }
            let mut goals: BTreeSet<usize> = BTreeSet::new();
            if item.prove_all {
                for i in 0..n {
                    if !excl.contains(&i) {
                        goals.insert(i);
                    }
                }
            } else {
                for name in &item.targets {
                    if let Some(ids) = members_by_name.get(name) {
                        for id in ids {
                            goals.insert(id.0 as usize);
                        }
                    }
                }
            }
            let mut prems: BTreeSet<usize> = BTreeSet::new();
            if item.premises_all {
                for i in 0..n {
                    if !excl.contains(&i) {
                        prems.insert(i);
                    }
                }
            } else {
                for name in &item.premises {
                    if let Some(ids) = members_by_name.get(name) {
                        for id in ids {
                            let idx = id.0 as usize;
                            if !excl.contains(&idx) {
                                prems.insert(idx);
                            }
                        }
                    }
                }
            }
            for &g in &goals {
                for &p in &prems {
                    adj[g].insert(p);
                    edge_span.entry((g, p)).or_insert(item.span);
                }
            }
        }
    }

    // Kahn's topological sort on directed (goal -> premise) graph.
    let mut in_deg = vec![0usize; n];
    for nbrs in &adj {
        for &v in nbrs {
            in_deg[v] += 1;
        }
    }
    let mut queue: VecDeque<usize> = VecDeque::new();
    for (u, &deg) in in_deg.iter().enumerate() {
        if deg == 0 {
            queue.push_back(u);
        }
    }
    let mut removed = vec![false; n];
    let mut visited = 0usize;
    while let Some(u) = queue.pop_front() {
        removed[u] = true;
        visited += 1;
        for &v in &adj[u] {
            in_deg[v] -= 1;
            if in_deg[v] == 0 {
                queue.push_back(v);
            }
        }
    }
    if visited == n {
        return Ok(());
    }

    // Peel sinks (out-degree 0 in the residual graph) so only true cycle participants remain.
    let mut rev: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut out_deg = vec![0usize; n];
    for u in 0..n {
        if removed[u] {
            continue;
        }
        for &v in &adj[u] {
            if !removed[v] {
                out_deg[u] += 1;
                rev[v].push(u);
            }
        }
    }
    for u in 0..n {
        if !removed[u] && out_deg[u] == 0 {
            queue.push_back(u);
        }
    }
    while let Some(u) = queue.pop_front() {
        if removed[u] {
            continue;
        }
        removed[u] = true;
        for &pred in &rev[u] {
            if !removed[pred] {
                out_deg[pred] -= 1;
                if out_deg[pred] == 0 {
                    queue.push_back(pred);
                }
            }
        }
    }

    let mut cycle_names: Vec<String> = Vec::new();
    let mut first_span = Span::DUMMY;
    for u in 0..n {
        if !removed[u] {
            cycle_names.push(prog.verif.invariants[u].name.to_string());
            if first_span.is_dummy() {
                for &v in &adj[u] {
                    if !removed[v]
                        && let Some(&sp) = edge_span.get(&(u, v))
                    {
                        first_span = sp;
                        break;
                    }
                }
            }
        }
    }
    if first_span.is_dummy() {
        first_span = prog.verif.proofs[0].span;
    }
    diag.report(
        Diagnostic::error(
            first_span,
            format!(
                "cyclic proof dependency involving invariant(s): {}",
                cycle_names.join(", ")
            ),
        )
        .with_code(codes::E_PROOF_ERROR),
    )?;
    Ok(())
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
            // Assigning to a `ghost` variable may read `ghost` variables, but cannot perform
            // side-effecting or nondeterministic operations; assigning to concrete may NOT read ghost.
            if !lvalue_is_ghost(lhs, prog) {
                forbid_ghost_reads_lvalue_indices(lhs, prog, diag)?;
                forbid_ghost_reads(rhs, "concrete assignment", prog, diag)?;
            } else {
                forbid_side_effects_in_ghost_lvalue_indices(lhs, prog, diag)?;
                forbid_side_effects_in_ghost_expr(rhs, "ghost assignment", prog, diag)?;
            }
        }
        HirStmt::Insert {
            lhs, index, value, ..
        } => {
            if !lvalue_is_ghost(lhs, prog) {
                forbid_ghost_reads_lvalue_indices(lhs, prog, diag)?;
                forbid_ghost_reads(index, "concrete insert", prog, diag)?;
                forbid_ghost_reads(value, "concrete insert", prog, diag)?;
            } else {
                forbid_side_effects_in_ghost_lvalue_indices(lhs, prog, diag)?;
                forbid_side_effects_in_ghost_expr(index, "ghost insert", prog, diag)?;
                forbid_side_effects_in_ghost_expr(value, "ghost insert", prog, diag)?;
            }
        }
        HirStmt::Add { lhs, value, .. } => {
            if !lvalue_is_ghost(lhs, prog) {
                forbid_ghost_reads_lvalue_indices(lhs, prog, diag)?;
                forbid_ghost_reads(value, "concrete add", prog, diag)?;
            } else {
                forbid_side_effects_in_ghost_lvalue_indices(lhs, prog, diag)?;
                forbid_side_effects_in_ghost_expr(value, "ghost add", prog, diag)?;
            }
        }
        HirStmt::Remove { lhs, key, .. } => {
            if !lvalue_is_ghost(lhs, prog) {
                forbid_ghost_reads_lvalue_indices(lhs, prog, diag)?;
                forbid_ghost_reads(key, "concrete remove", prog, diag)?;
            } else {
                forbid_side_effects_in_ghost_lvalue_indices(lhs, prog, diag)?;
                forbid_side_effects_in_ghost_expr(key, "ghost remove", prog, diag)?;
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
                } else {
                    forbid_ghost_reads(event, "concrete send event", prog, diag)?;
                }
                for a in args {
                    forbid_ghost_reads(a, "concrete send payload", prog, diag)?;
                }
            } else {
                match event.kind {
                    HirExprKind::EventRef(eid) if prog.events[eid.0 as usize].is_ghost => {}
                    HirExprKind::EventRef(eid) => {
                        let ev_name = &prog.events[eid.0 as usize].name;
                        diag.report(
                            Diagnostic::error(
                                *span,
                                format!(
                                    "'ghost send' requires a ghost event, found concrete event '{ev_name}'"
                                ),
                            )
                            .with_code(codes::E_GHOST_ISOLATION),
                        )?;
                    }
                    HirExprKind::Error => {}
                    _ => {
                        diag.report(
                            Diagnostic::error(
                                *span,
                                "'ghost send' requires a statically known ghost event",
                            )
                            .with_code(codes::E_GHOST_ISOLATION),
                        )?;
                    }
                }
                forbid_side_effects_in_ghost_expr(target, "ghost send target", prog, diag)?;
                forbid_side_effects_in_ghost_expr(event, "ghost send event", prog, diag)?;
                for a in args {
                    forbid_side_effects_in_ghost_expr(a, "ghost send payload", prog, diag)?;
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
                } else {
                    forbid_ghost_reads(event, "concrete announce event", prog, diag)?;
                }
                for a in args {
                    forbid_ghost_reads(a, "concrete announce payload", prog, diag)?;
                }
            } else {
                match event.kind {
                    HirExprKind::EventRef(eid) if prog.events[eid.0 as usize].is_ghost => {}
                    HirExprKind::EventRef(eid) => {
                        let ev_name = &prog.events[eid.0 as usize].name;
                        diag.report(
                            Diagnostic::error(
                                *span,
                                format!(
                                    "'ghost announce' requires a ghost event, found concrete event '{ev_name}'"
                                ),
                            )
                            .with_code(codes::E_GHOST_ISOLATION),
                        )?;
                    }
                    HirExprKind::Error => {}
                    _ => {
                        diag.report(
                            Diagnostic::error(
                                *span,
                                "'ghost announce' requires a statically known ghost event",
                            )
                            .with_code(codes::E_GHOST_ISOLATION),
                        )?;
                    }
                }
                forbid_side_effects_in_ghost_expr(event, "ghost announce event", prog, diag)?;
                for a in args {
                    forbid_side_effects_in_ghost_expr(a, "ghost announce payload", prog, diag)?;
                }
            }
        }
        HirStmt::Raise { event, args, span } => {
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
            } else {
                forbid_ghost_reads(event, "raise event", prog, diag)?;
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
        HirStmt::Assert { cond, msg, .. } | HirStmt::Assume { cond, msg, .. } => {
            if expr_reads_ghost(cond, prog) {
                forbid_side_effects_in_ghost_expr(cond, "ghost assertion/assumption", prog, diag)?;
            }
            if let Some(m) = msg
                && expr_reads_ghost(m, prog)
            {
                forbid_side_effects_in_ghost_expr(
                    m,
                    "ghost assertion/assumption message",
                    prog,
                    diag,
                )?;
            }
        }
        HirStmt::Receive { cases, .. } => {
            for case in cases {
                for &eid in &case.events {
                    if prog.events[eid.0 as usize].is_ghost {
                        let ev_name = &prog.events[eid.0 as usize].name;
                        diag.report(
                            Diagnostic::error(
                                case.span,
                                format!("receive statement cannot handle ghost event '{ev_name}'"),
                            )
                            .with_code(codes::E_GHOST_ISOLATION),
                        )?;
                    }
                }
            }
        }
        HirStmt::Return { value: None, .. }
        | HirStmt::Break(_)
        | HirStmt::Continue(_)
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

fn forbid_side_effects_in_ghost_lvalue_indices(
    lv: &HirLValue,
    prog: &Program,
    diag: &mut DiagnosticBag,
) -> Result<(), StrictAbort> {
    match &lv.kind {
        HirLValueKind::Index(base, idx) => {
            forbid_side_effects_in_ghost_lvalue_indices(base, prog, diag)?;
            forbid_side_effects_in_ghost_expr(idx, "ghost lvalue index", prog, diag)?;
        }
        HirLValueKind::NamedField(base, _, _) | HirLValueKind::TupleIndex(base, _) => {
            forbid_side_effects_in_ghost_lvalue_indices(base, prog, diag)?;
        }
        HirLValueKind::Var(_) | HirLValueKind::Error => {}
    }
    Ok(())
}

fn expr_reads_ghost(expr: &HirExpr, prog: &Program) -> bool {
    match &expr.kind {
        HirExprKind::Var(vid) => prog.vars[vid.0 as usize].is_ghost,
        HirExprKind::EventRef(eid) => prog.events[eid.0 as usize].is_ghost,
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
        | HirExprKind::Sent(expr)
        | HirExprKind::Received(expr)
        | HirExprKind::StateOf(expr)
        | HirExprKind::Is { expr, .. } => expr_reads_ghost(expr, prog),
        HirExprKind::Binary { lhs, rhs, .. }
        | HirExprKind::Index {
            base: lhs,
            index: rhs,
        }
        | HirExprKind::Targets {
            expr: lhs,
            target: rhs,
        } => expr_reads_ghost(lhs, prog) || expr_reads_ghost(rhs, prog),
        HirExprKind::Tuple(es)
        | HirExprKind::Format { args: es, .. }
        | HirExprKind::New { args: es, .. }
        | HirExprKind::Call { args: es, .. }
        | HirExprKind::PureCall { args: es, .. } => es.iter().any(|e| expr_reads_ghost(e, prog)),
        HirExprKind::NamedTuple(fs) => fs.iter().any(|(_, e)| expr_reads_ghost(e, prog)),
        HirExprKind::Choose(Some(e)) => expr_reads_ghost(e, prog),
        HirExprKind::NewSends { body, .. } | HirExprKind::Quant { body, .. } => {
            expr_reads_ghost(body, prog)
        }
        HirExprKind::EnumElem(_, _)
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
        | HirExprKind::Error => false,
    }
}

fn forbid_side_effects_in_ghost_expr(
    expr: &HirExpr,
    context: &str,
    prog: &Program,
    diag: &mut DiagnosticBag,
) -> Result<(), StrictAbort> {
    match &expr.kind {
        HirExprKind::Call { fun, args } => {
            let fname = &prog.funs[fun.0 as usize].name;
            diag.report(
                Diagnostic::error(
                    expr.span,
                    format!("{context} cannot call non-pure function '{fname}'"),
                )
                .with_code(codes::E_GHOST_ISOLATION),
            )?;
            for a in args {
                forbid_side_effects_in_ghost_expr(a, context, prog, diag)?;
            }
        }
        HirExprKind::New { args, .. } => {
            diag.report(
                Diagnostic::error(expr.span, format!("{context} cannot allocate with 'new'"))
                    .with_code(codes::E_GHOST_ISOLATION),
            )?;
            for a in args {
                forbid_side_effects_in_ghost_expr(a, context, prog, diag)?;
            }
        }
        HirExprKind::Nondet | HirExprKind::FairNondet => {
            diag.report(
                Diagnostic::error(
                    expr.span,
                    format!("{context} cannot use nondeterministic choice"),
                )
                .with_code(codes::E_GHOST_ISOLATION),
            )?;
        }
        HirExprKind::Choose(opt) => {
            diag.report(
                Diagnostic::error(expr.span, format!("{context} cannot use 'choose'"))
                    .with_code(codes::E_GHOST_ISOLATION),
            )?;
            if let Some(e) = opt {
                forbid_side_effects_in_ghost_expr(e, context, prog, diag)?;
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
        | HirExprKind::Sent(expr)
        | HirExprKind::Received(expr)
        | HirExprKind::StateOf(expr)
        | HirExprKind::Is { expr, .. } => {
            forbid_side_effects_in_ghost_expr(expr, context, prog, diag)?;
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
            forbid_side_effects_in_ghost_expr(lhs, context, prog, diag)?;
            forbid_side_effects_in_ghost_expr(rhs, context, prog, diag)?;
        }
        HirExprKind::Tuple(es)
        | HirExprKind::Format { args: es, .. }
        | HirExprKind::PureCall { args: es, .. } => {
            for e in es {
                forbid_side_effects_in_ghost_expr(e, context, prog, diag)?;
            }
        }
        HirExprKind::NamedTuple(fs) => {
            for (_, e) in fs {
                forbid_side_effects_in_ghost_expr(e, context, prog, diag)?;
            }
        }
        HirExprKind::NewSends { body, .. } | HirExprKind::Quant { body, .. } => {
            forbid_side_effects_in_ghost_expr(body, context, prog, diag)?;
        }
        HirExprKind::Var(_)
        | HirExprKind::EnumElem(_, _)
        | HirExprKind::EventRef(_)
        | HirExprKind::Bool(_)
        | HirExprKind::Int(_)
        | HirExprKind::Float(_)
        | HirExprKind::Null
        | HirExprKind::String(_)
        | HirExprKind::This(_)
        | HirExprKind::SpecRef(_)
        | HirExprKind::Default(_)
        | HirExprKind::Error => {}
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
        HirExprKind::EventRef(eid) => {
            let ev = &prog.events[eid.0 as usize];
            if ev.is_ghost {
                diag.report(
                    Diagnostic::error(
                        expr.span,
                        format!(
                            "concrete {context} cannot reference ghost event '{}'",
                            ev.name
                        ),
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
