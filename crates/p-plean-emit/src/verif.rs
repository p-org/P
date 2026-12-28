//! Verification declaration lowering: `pure` -> `function`, `axiom`/`paxiom` -> `paxiom`,
//! `init-condition`/`init-holds` -> `init-holds`, `Lemma`/`Theorem`/`invariant`,
//! auto-synthesized `MachineRef` kind invariants, and `Proof` blocks (omitting `prove default;`).

use std::collections::{BTreeMap, BTreeSet};

use p_ir::CoreProgram;
use p_ir::p_sema::hir::{
    HirExpr, HirExprKind, HirInvariant, HirInvariantGroup, HirProofBlock, IsTarget,
};
use p_ir::p_sema::ty::PType;
use p_ir::p_sema::{BinOp, EventId, InvariantGroupKind, MachineId, VarId};
use p_span::Span;

use crate::expr::{PureMeta, SpecExprCtx};
use crate::types::{TypeRegistry, sanitize_ident};
use crate::writer::LeanWriter;

/// Emits `function` declarations for all `pure` declarations, foreign global functions,
/// and singleton `spec` monitor references used in specifications.
pub(crate) fn emit_functions(
    w: &mut LeanWriter<'_>,
    core: &CoreProgram,
    types: &TypeRegistry,
    pures: &PureMeta,
) -> bool {
    let mut emitted = false;

    // Singleton references for `spec` monitors referenced in invariants (`StrongConsistency.kv`).
    for &mid in &pures.spec_refs_used {
        if let Some(m) = core.machines.get(mid.0 as usize) {
            let m_name = sanitize_ident(&m.name);
            w.writeln(&format!("function {m_name}_ref : PLean.MachineRef"));
            emitted = true;
        }
    }

    // `pure` declarations in deterministic declaration order.
    for p in &core.pures {
        if pures.inlined_pures.contains(&p.id) {
            continue;
        }
        let pname = sanitize_ident(&p.name);
        w.span_marker(format!("pure:{pname}"), p.span);

        let is_state_dep = pures.state_dep_pures.contains(&p.id);
        let is_prop = pures.prop_pures.contains(&p.id);

        let mut binders = Vec::with_capacity(p.params.len() + usize::from(is_state_dep));
        if is_state_dep {
            binders.push("(s : GW)".to_string());
        }
        for &vid in &p.params {
            if let Some(v) = core.vars.get(vid.0 as usize) {
                let vn = sanitize_ident(&v.name);
                let vt = types.format_ptype(core, &v.ty, false);
                binders.push(format!("({vn} : {vt})"));
            }
        }

        let ret_ty = if is_prop {
            "Prop".to_string()
        } else {
            types.format_ptype(core, &p.ret, false)
        };

        let header = if binders.is_empty() {
            format!("function {pname} : {ret_ty}")
        } else {
            format!("function {pname} {} : {ret_ty}", binders.join(" "))
        };

        if let Some(body) = &p.body {
            let sb = if is_state_dep { Some("s") } else { None };
            let mut sc = SpecExprCtx::new(core, types, pures, sb, false);
            let body_str = if is_prop {
                sc.emit_prop(body)
            } else if matches!(p.ret, PType::Bool) {
                format!("decide ({})", sc.emit_prop(body))
            } else {
                sc.emit_val(body)
            };
            w.writeln(&format!("{header} = {body_str}"));
        } else {
            w.writeln(&header);
        }
        emitted = true;
    }

    // Foreign global `fun` declarations (e.g., `fun RandomInt(): int;`).
    for &fid in &core.global_funs {
        let Some(f) = core.funs.get(fid.0 as usize) else {
            continue;
        };
        if !f.is_foreign {
            continue;
        }
        let fname = sanitize_ident(&f.name);
        w.span_marker(format!("fun:{fname}"), f.span);
        let mut binders = Vec::with_capacity(f.params.len());
        for &vid in &f.params {
            if let Some(v) = core.vars.get(vid.0 as usize) {
                let vn = sanitize_ident(&v.name);
                let vt = types.format_ptype(core, &v.ty, false);
                binders.push(format!("({vn} : {vt})"));
            }
        }
        let ret_ty = types.format_ptype(core, &f.ret, false);
        if binders.is_empty() {
            w.writeln(&format!("function {fname} : {ret_ty}"));
        } else {
            w.writeln(&format!(
                "function {fname} {} : {ret_ty}",
                binders.join(" ")
            ));
        }
        emitted = true;
    }

    emitted
}

/// Emits `paxiom` declarations from `core.verif.axioms` in deterministic order.
pub(crate) fn emit_axioms(
    w: &mut LeanWriter<'_>,
    core: &CoreProgram,
    types: &mut TypeRegistry,
    pures: &PureMeta,
) -> bool {
    let mut emitted = false;
    for (idx, ax) in core.verif.axioms.iter().enumerate() {
        let name = match &ax.name {
            Some(n) => sanitize_ident(n),
            None => types.claim_unique_name(&format!("axiom_{idx}")),
        };
        w.span_marker(format!("paxiom:{name}"), ax.span);
        // PLean axioms are stateless (`state_binder = None`).
        let mut sc = SpecExprCtx::new(core, types, pures, None, false);
        let body = sc.emit_prop(&ax.body);
        w.writeln(&format!("paxiom {name} : {body}"));
        emitted = true;
    }
    emitted
}

/// Emits `init-holds (...)` declarations from `core.verif.inits` in deterministic order.
///
/// When a verified program declares invariants but omits explicit `init-condition` / `init-holds`
/// clauses (e.g., `Tutorial/Advanced/7_ShardedKV`), P semantics default-initializes every
/// machine's value/container fields (`PMap.empty`, `PSet.empty`, `[]`, `none`, `0`, `false`).
/// PLean leaves unconstrained initial fields arbitrary unless specified via `init-holds`, so we
/// emit the default-initialization `init-holds` for concrete value/container fields.
pub(crate) fn emit_inits(
    w: &mut LeanWriter<'_>,
    core: &CoreProgram,
    types: &TypeRegistry,
    pures: &PureMeta,
) -> bool {
    let mut emitted = false;
    for (idx, ic) in core.verif.inits.iter().enumerate() {
        w.span_marker(format!("init:{idx}"), ic.span);
        let mut sc = SpecExprCtx::new(core, types, pures, Some("s"), false);
        let body = sc.emit_prop(&ic.body);
        w.writeln(&format!("init-holds ({body})"));
        emitted = true;
    }

    if !emitted && !core.verif.invariants.is_empty() {
        for m in &core.machines {
            let m_name = sanitize_ident(&m.name);
            let mut clauses = Vec::new();
            for &vid in &m.fields {
                let Some(v) = core.vars.get(vid.0 as usize) else {
                    continue;
                };
                if is_default_init_field_type(&v.ty) {
                    let v_name = sanitize_ident(&v.name);
                    let dflt = types.default_expr(core, &v.ty);
                    clauses.push(format!("(m.{v_name} = {dflt})"));
                }
            }
            if !clauses.is_empty() {
                w.writeln(&format!(
                    "init-holds (∀ (m : {m_name}), {})",
                    clauses.join(" ∧ ")
                ));
                emitted = true;
            }
        }
    }

    emitted
}

fn is_default_init_field_type(ty: &PType) -> bool {
    matches!(
        ty,
        PType::Bool
            | PType::Int
            | PType::String
            | PType::Set(_)
            | PType::Map(_, _)
            | PType::Seq(_)
            | PType::Option(_)
            | PType::Enum(_)
    )
}

/// Emits standalone `invariant`s, `Lemma`/`Theorem` groups, optional auto-synthesized
/// `MachineRef` kind invariants, and `Proof` blocks.
pub(crate) fn emit_invariants_and_proofs(
    w: &mut LeanWriter<'_>,
    core: &CoreProgram,
    types: &mut TypeRegistry,
    pures: &PureMeta,
    auto_machine_kind_invariants: bool,
) {
    // Identify standalone invariant names referenced as `prove` targets so we wrap them
    // in a `Theorem <name> { ... }` (required by PLean `Verify.lean:265`).
    let mut proved_names: BTreeSet<String> = BTreeSet::new();
    for pb in &core.verif.proofs {
        for item in &pb.items {
            for t in &item.targets {
                proved_names.insert(sanitize_ident(t));
            }
            for p in &item.premises {
                proved_names.insert(sanitize_ident(p));
            }
        }
    }

    // Build deterministic source-span ordered list of top-level verification items.
    enum VerifItem<'a> {
        Group(&'a HirInvariantGroup),
        Standalone(&'a HirInvariant),
    }

    let mut items: Vec<((u32, u32, u8, u32), VerifItem<'_>)> = Vec::new();
    for g in &core.verif.groups {
        items.push((span_sort_key(g.span, 0, g.id.0), VerifItem::Group(g)));
    }
    for inv in &core.verif.invariants {
        if inv.group.is_none() {
            items.push((
                span_sort_key(inv.span, 1, inv.id.0),
                VerifItem::Standalone(inv),
            ));
        }
    }
    items.sort_by_key(|(k, _)| *k);

    let mut declared_groups: Vec<String> = Vec::new();
    let mut declared_group_set: BTreeSet<String> = BTreeSet::new();
    // Maps `<group>_<inv>` and `<inv>` -> `<group>` so legacy UCLID5 premise names resolve cleanly.
    let mut member_to_group: BTreeMap<String, String> = BTreeMap::new();

    for (_, item) in items {
        w.blank();
        match item {
            VerifItem::Group(grp) => {
                let gname = sanitize_ident(&grp.name);
                let kw = match grp.kind {
                    InvariantGroupKind::Lemma => "Lemma",
                    InvariantGroupKind::Theorem => "Theorem",
                };
                w.span_marker(format!("group:{gname}"), grp.span);
                w.writeln(&format!("{kw} {gname} {{"));
                w.indent();
                for &iid in &grp.invariants {
                    if let Some(inv) = core.verif.invariants.get(iid.0 as usize) {
                        let iname = sanitize_ident(&inv.name);
                        w.span_marker(format!("invariant:{iname}"), inv.span);
                        let mut sc = SpecExprCtx::new(core, types, pures, Some("s"), false);
                        let body = sc.emit_prop(&inv.body);
                        w.writeln(&format!("invariant {iname} : {body}"));
                        member_to_group.insert(format!("{gname}_{iname}"), gname.clone());
                        member_to_group
                            .entry(iname)
                            .or_insert_with(|| gname.clone());
                    }
                }
                w.dedent();
                w.writeln("}");
                if declared_group_set.insert(gname.clone()) {
                    declared_groups.push(gname);
                }
            }
            VerifItem::Standalone(inv) => {
                let iname = sanitize_ident(&inv.name);
                let mut sc = SpecExprCtx::new(core, types, pures, Some("s"), false);
                let body = sc.emit_prop(&inv.body);
                if proved_names.contains(&iname) {
                    let inner_name = types.claim_unique_name(&format!("{iname}_prop"));
                    w.span_marker(format!("invariant:{iname}"), inv.span);
                    w.writeln(&format!("Theorem {iname} {{"));
                    w.indent();
                    w.writeln(&format!("invariant {inner_name} : {body}"));
                    w.dedent();
                    w.writeln("}");
                    if declared_group_set.insert(iname.clone()) {
                        declared_groups.push(iname);
                    }
                } else {
                    w.span_marker(format!("invariant:{iname}"), inv.span);
                    w.writeln(&format!("invariant {iname} : {body}"));
                }
            }
        }
    }

    // Auto-synthesize `MachineRef` kind invariants (`is_<Machine>`) from typed `p-ir`
    // event payloads and machine fields when enabled.
    let auto_group = if auto_machine_kind_invariants {
        emit_auto_machine_kind_invariants(
            w,
            core,
            types,
            &mut declared_groups,
            &mut declared_group_set,
        )
    } else {
        None
    };

    // Emit `Proof` blocks in deterministic source-span order, omitting redundant `prove default;`.
    emit_proofs(
        w,
        core,
        &declared_groups,
        &declared_group_set,
        &member_to_group,
        auto_group.as_deref(),
    );
}

struct SynthKindInv {
    name: String,
    prop: String,
}

fn emit_auto_machine_kind_invariants(
    w: &mut LeanWriter<'_>,
    core: &CoreProgram,
    types: &mut TypeRegistry,
    declared_groups: &mut Vec<String>,
    declared_group_set: &mut BTreeSet<String>,
) -> Option<String> {
    let mut synth: Vec<SynthKindInv> = Vec::new();

    // 1. Event payloads in deterministic declaration order.
    for ev in &core.events {
        if ev.is_builtin {
            continue;
        }
        let ev_name = sanitize_ident(&ev.name);
        match &ev.payload {
            PType::NamedTuple(fields) => {
                for (fname, fty) in fields {
                    if let PType::NamedMachine(mid) = fty
                        && let Some(m) = core.machines.get(mid.0 as usize)
                        && !has_existing_event_field_kind_inv(core, ev.id, fname, *mid)
                    {
                        let f_clean = sanitize_ident(fname);
                        let m_name = sanitize_ident(&m.name);
                        let inv_name =
                            types.claim_unique_name(&format!("auto_kind_{ev_name}_{f_clean}"));
                        synth.push(SynthKindInv {
                            name: inv_name,
                            prop: format!(
                                "∀ e : {ev_name}, inflight e s → is_{m_name} e.{f_clean} s"
                            ),
                        });
                    }
                }
            }
            PType::NamedMachine(mid) => {
                if let Some(m) = core.machines.get(mid.0 as usize)
                    && !has_existing_event_payload_kind_inv(core, ev.id, *mid)
                {
                    let m_name = sanitize_ident(&m.name);
                    let inv_name = types.claim_unique_name(&format!("auto_kind_{ev_name}_payload"));
                    synth.push(SynthKindInv {
                        name: inv_name,
                        prop: format!(
                            "∀ e : {ev_name}, inflight e s → is_{m_name} ({ev_name}_payload_of e) s"
                        ),
                    });
                }
            }
            _ => {}
        }
    }

    // 2. Machine fields in deterministic declaration order.
    for m in &core.machines {
        let m_name = sanitize_ident(&m.name);
        for &vid in &m.fields {
            let Some(v) = core.vars.get(vid.0 as usize) else {
                continue;
            };
            let v_name = sanitize_ident(&v.name);
            match &v.ty {
                PType::NamedMachine(target_mid) => {
                    if let Some(tm) = core.machines.get(target_mid.0 as usize)
                        && !has_existing_machine_field_kind_inv(core, m.id, vid, *target_mid)
                    {
                        let tm_name = sanitize_ident(&tm.name);
                        let inv_name =
                            types.claim_unique_name(&format!("auto_kind_{m_name}_{v_name}"));
                        synth.push(SynthKindInv {
                            name: inv_name,
                            prop: format!("∀ m : {m_name}, is_{tm_name} m.{v_name} s"),
                        });
                    }
                }
                PType::Set(inner) => {
                    if let PType::NamedMachine(target_mid) = inner.as_ref()
                        && let Some(tm) = core.machines.get(target_mid.0 as usize)
                        && !has_existing_machine_field_kind_inv(core, m.id, vid, *target_mid)
                    {
                        let tm_name = sanitize_ident(&tm.name);
                        let inv_name =
                            types.claim_unique_name(&format!("auto_kind_{m_name}_{v_name}"));
                        synth.push(SynthKindInv {
                            name: inv_name,
                            prop: format!(
                                "∀ (m : {m_name}) (r : PLean.MachineRef), r ∈ m.{v_name} → is_{tm_name} r s"
                            ),
                        });
                    }
                }
                _ => {}
            }
        }
    }

    if synth.is_empty() {
        return None;
    }

    let grp_name = types.claim_unique_name("auto_machine_kinds");
    w.blank();
    w.writeln(&format!("Lemma {grp_name} {{"));
    w.indent();
    for item in synth {
        w.writeln(&format!("invariant {} : {}", item.name, item.prop));
    }
    w.dedent();
    w.writeln("}");

    if declared_group_set.insert(grp_name.clone()) {
        declared_groups.push(grp_name.clone());
    }
    Some(grp_name)
}

fn has_existing_event_field_kind_inv(
    core: &CoreProgram,
    ev_id: EventId,
    field: &str,
    target_machine: MachineId,
) -> bool {
    core.verif
        .invariants
        .iter()
        .any(|inv| expr_has_event_field_is(&inv.body, ev_id, field, target_machine))
}

fn has_existing_event_payload_kind_inv(
    core: &CoreProgram,
    ev_id: EventId,
    target_machine: MachineId,
) -> bool {
    core.verif
        .invariants
        .iter()
        .any(|inv| expr_has_event_field_is(&inv.body, ev_id, "payload", target_machine))
}

fn expr_has_event_field_is(
    e: &HirExpr,
    ev_id: EventId,
    field: &str,
    target_machine: MachineId,
) -> bool {
    match &e.kind {
        HirExprKind::Quant { body, .. } => {
            expr_has_event_field_is(body, ev_id, field, target_machine)
        }
        HirExprKind::Binary {
            op: BinOp::Implies | BinOp::And,
            lhs,
            rhs,
        } => {
            expr_has_event_field_is(lhs, ev_id, field, target_machine)
                || expr_has_event_field_is(rhs, ev_id, field, target_machine)
        }
        HirExprKind::Is {
            expr,
            target: IsTarget::Machine(mid),
        } if *mid == target_machine => {
            if let HirExprKind::EventPayloadAccess { base, field: f } = &expr.kind
                && f == field
                && matches!(base.ty, PType::EventInstance(eid) if eid == ev_id)
            {
                return true;
            }
            false
        }
        _ => false,
    }
}

fn has_existing_machine_field_kind_inv(
    core: &CoreProgram,
    owner_machine: MachineId,
    field_var: VarId,
    target_machine: MachineId,
) -> bool {
    core.verif
        .invariants
        .iter()
        .any(|inv| expr_has_machine_field_is(&inv.body, owner_machine, field_var, target_machine))
}

fn expr_has_machine_field_is(
    e: &HirExpr,
    owner_machine: MachineId,
    field_var: VarId,
    target_machine: MachineId,
) -> bool {
    match &e.kind {
        HirExprKind::Quant { body, .. } => {
            expr_has_machine_field_is(body, owner_machine, field_var, target_machine)
        }
        HirExprKind::Binary {
            op: BinOp::Implies | BinOp::And,
            lhs,
            rhs,
        } => {
            expr_has_machine_field_is(lhs, owner_machine, field_var, target_machine)
                || expr_has_machine_field_is(rhs, owner_machine, field_var, target_machine)
        }
        HirExprKind::Is {
            expr,
            target: IsTarget::Machine(mid),
        } if *mid == target_machine => matches!(
            &expr.kind,
            HirExprKind::MachineFieldAccess { machine, var, .. }
                if *machine == owner_machine && *var == field_var
        ),
        _ => false,
    }
}

type SpanSortKey = (u32, u32, u8, u32);

fn emit_proofs(
    w: &mut LeanWriter<'_>,
    core: &CoreProgram,
    declared_groups: &[String],
    declared_group_set: &BTreeSet<String>,
    member_to_group: &BTreeMap<String, String>,
    auto_group: Option<&str>,
) {
    let mut proof_blocks: Vec<(SpanSortKey, &HirProofBlock)> = core
        .verif
        .proofs
        .iter()
        .map(|pb| (span_sort_key(pb.span, 0, pb.id.0), pb))
        .collect();
    proof_blocks.sort_by_key(|(k, _)| *k);

    let mut already_proved: BTreeSet<String> = BTreeSet::new();
    let mut emitted_any_proof = false;

    for (_, pb) in proof_blocks {
        let mut directives: Vec<String> = Vec::new();
        for item in &pb.items {
            // Contract 3: omit redundant `prove default;`.
            if item.prove_default {
                continue;
            }
            let excludes: BTreeSet<String> = item
                .excludes
                .iter()
                .filter_map(|n| resolve_group(n, declared_group_set, member_to_group))
                .collect();

            if item.prove_all {
                for g in declared_groups {
                    if !excludes.contains(g) && already_proved.insert(g.clone()) {
                        directives.push(format!("prove {g} ;"));
                    }
                }
                continue;
            }

            let raw_premises: Vec<String> = if item.premises_all {
                declared_groups.to_vec()
            } else {
                item.premises
                    .iter()
                    .filter_map(|n| resolve_group(n, declared_group_set, member_to_group))
                    .collect()
            };

            for raw_tgt in &item.targets {
                let Some(tgt) = resolve_group(raw_tgt, declared_group_set, member_to_group) else {
                    continue;
                };
                if tgt == "default" || !already_proved.insert(tgt.clone()) {
                    continue;
                }
                let mut seen_p = BTreeSet::new();
                let mut premises = Vec::new();
                for p in &raw_premises {
                    if p != "default" && p != &tgt && !excludes.contains(p) && seen_p.insert(p) {
                        premises.push(p.clone());
                    }
                }
                if premises.is_empty() {
                    directives.push(format!("prove {tgt} ;"));
                } else {
                    directives.push(format!("prove {tgt} using {} ;", premises.join(", ")));
                }
            }
        }

        if directives.is_empty() {
            continue;
        }
        w.blank();
        let label = pb
            .name
            .as_deref()
            .map(sanitize_ident)
            .unwrap_or_else(|| format!("proof_{}", pb.id.0));
        w.span_marker(format!("proof:{label}"), pb.span);
        if let Some(name) = &pb.name {
            w.writeln(&format!("Proof {} {{", sanitize_ident(name)));
        } else {
            w.writeln("Proof {");
        }
        w.indent();
        for d in directives {
            w.writeln(&d);
        }
        w.dedent();
        w.writeln("}");
        emitted_any_proof = true;
    }

    if emitted_any_proof
        && let Some(ag) = auto_group
        && already_proved.insert(ag.to_string())
    {
        w.blank();
        w.writeln("Proof {");
        w.indent();
        w.writeln(&format!("prove {ag} ;"));
        w.dedent();
        w.writeln("}");
    }
}

fn resolve_group(
    raw: &str,
    declared_group_set: &BTreeSet<String>,
    member_to_group: &BTreeMap<String, String>,
) -> Option<String> {
    let clean = sanitize_ident(raw);
    if clean == "default" {
        return None;
    }
    if declared_group_set.contains(&clean) {
        return Some(clean);
    }
    member_to_group.get(&clean).cloned()
}

fn span_sort_key(span: Span, kind_order: u8, id: u32) -> (u32, u32, u8, u32) {
    if span.is_dummy() {
        (u32::MAX, u32::MAX, kind_order, id)
    } else {
        (span.file.0, span.start, kind_order, id)
    }
}
