//! Verification declaration lowering: `pure` -> `function`, `axiom`/`paxiom` -> `paxiom`,
//! `init-condition`/`init-holds` -> `init-holds`, `Lemma`/`Theorem`/`invariant`,
//! auto-synthesized `MachineRef` kind invariants, and `Proof` blocks (omitting `prove default;`).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

use p_diag::{Diagnostic, codes};
use p_ir::p_sema::hir::{
    HirExpr, HirExprKind, HirInvariant, HirInvariantGroup, HirProofBlock, HirStmt, IsTarget,
    VarRole,
};
use p_ir::p_sema::projects::split_project;
use p_ir::p_sema::ty::PType;
use p_ir::p_sema::{BinOp, EventId, InvariantGroupKind, MachineId, MachineKind, QuantKind, VarId};
use p_ir::{CoreProgram, IrFun};
use p_span::Span;

use crate::LeanClaim;
use crate::checks::children;
use crate::expr::{
    PureMeta, SpecExprCtx, can_check_at_call, collect_spec_refs_transitive, state_names,
};
use crate::specs::spec_params;
use crate::types::{TypeRegistry, sanitize_ident};
use crate::writer::LeanWriter;

/// Tells the calls of a foreign function apart.
const FOREIGN_CALL_PARAM: &str = "__call";

/// Emits `function` declarations for all `pure` declarations, global `param`s,
/// foreign global functions, and singleton `spec` monitor references used in specifications.
pub(crate) fn emit_functions(
    w: &mut LeanWriter<'_>,
    core: &CoreProgram,
    types: &TypeRegistry,
    pures: &PureMeta,
) -> bool {
    let mut emitted = false;

    // Singleton references for `spec` monitors referenced in invariants (`StrongConsistency.kv`).
    for &mid in &pures.spec_refs_used {
        if pures.specs.lowered.contains_key(&mid) {
            continue;
        }
        if let Some(m) = core.machines.get(mid.0 as usize) {
            let m_name = sanitize_ident(&m.name);
            w.writeln(&format!("function {m_name}_ref : PLean.MachineRef"));
            emitted = true;
        }
    }

    // Global `param` constants are uninterpreted functions: the proof covers every value.
    for v in &core.vars {
        if v.role != VarRole::GlobalParam {
            continue;
        }
        let vname = sanitize_ident(&v.name);
        let vty = types.format_ptype(core, &v.ty, false);
        w.span_marker(format!("param:{vname}"), v.span);
        w.writeln(&format!("function {vname} : {vty}"));
        emitted = true;
    }

    // So are the parameters of specs.
    for &mid in pures.specs.lowered.keys() {
        for (v, constant) in spec_params(core, &core.machines[mid.0 as usize]) {
            let vty = types.format_ptype(core, &v.ty, false);
            w.span_marker(format!("param:{constant}"), v.span);
            w.writeln(&format!("function {constant} : {vty}"));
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

        let (mut binders, names) = param_binders(
            core,
            types,
            &p.params,
            if is_state_dep { &["s"] } else { &[] },
        );
        if is_state_dep {
            binders.insert(0, "(s : GW)".to_string());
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
            let mut sc = SpecExprCtx::new(core, types, pures, sb, false).with_var_renames(names);
            let body_str = if is_prop {
                sc.emit_prop_open(body)
            } else if matches!(p.ret, PType::Bool) {
                sc.emit_bool_val(body)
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
        // Two calls with the same arguments can return different values, so every call passes a
        // number of its own (`HandlerExprCtx::emit_foreign_call`).
        let (mut binders, _) = param_binders(core, types, &f.params, &[FOREIGN_CALL_PARAM]);
        let ret_ty = types.format_ptype(core, &f.ret, false);
        binders.push(format!("({FOREIGN_CALL_PARAM} : Nat)"));
        w.writeln(&format!(
            "function {fname} {} : {ret_ty}",
            binders.join(" ")
        ));
        emitted = true;
    }

    emitted
}

/// `(<name> : <type>)` for every parameter, and the names, which are all different.
fn param_binders(
    core: &CoreProgram,
    types: &TypeRegistry,
    params: &[VarId],
    taken: &[&str],
) -> (Vec<String>, BTreeMap<VarId, String>) {
    let mut used: BTreeSet<String> = taken.iter().map(|n| n.to_string()).collect();
    let (mut binders, mut names) = (Vec::new(), BTreeMap::new());
    for v in (params.iter()).filter_map(|id| core.vars.get(id.0 as usize)) {
        let mut name = sanitize_ident(&v.name);
        while !used.insert(name.clone()) {
            name.push('_');
        }
        let ty = types.format_ptype(core, &v.ty, false);
        binders.push(format!("({name} : {ty})"));
        names.insert(v.id, name);
    }
    (binders, names)
}

/// Emits `paxiom` declarations from `core.verif.axioms` in deterministic order.
pub(crate) fn emit_axioms(
    w: &mut LeanWriter<'_>,
    core: &CoreProgram,
    types: &mut TypeRegistry,
    pures: &PureMeta,
) -> Vec<String> {
    let mut emitted = Vec::new();
    for (idx, ax) in core.verif.axioms.iter().enumerate() {
        let name = match &ax.name {
            Some(n) => sanitize_ident(n),
            None => types.claim_unique_name(&format!("axiom_{idx}")),
        };
        w.span_marker(format!("paxiom:{name}"), ax.span);
        let mut sc = SpecExprCtx::for_axiom(core, types, pures);
        let body = sc.emit_holds_open(&ax.body);
        w.writeln(&format!("paxiom {name} : {body}"));
        emitted.push(name);
    }
    emitted
}

/// A `paxiom` for each foreign function with `ensures`: they hold for the result of every call
/// that its `requires` allow. The proof trusts them, and the report names those it used.
pub(crate) fn emit_contracts(
    w: &mut LeanWriter<'_>,
    core: &CoreProgram,
    types: &mut TypeRegistry,
    pures: &PureMeta,
) -> Vec<String> {
    let mut emitted = Vec::new();
    for f in (core.global_funs.iter()).filter_map(|id| core.funs.get(id.0 as usize)) {
        if !has_usable_ensures(core, f) {
            continue;
        }
        let name = types.claim_unique_name(&format!("{}_ensures", sanitize_ident(&f.name)));
        w.span_marker(format!("paxiom:{name}"), f.span);
        let state: Vec<String> = state_names(core).collect();
        let taken: Vec<&str> = (state.iter().map(String::as_str))
            .chain([FOREIGN_CALL_PARAM])
            .collect();
        let (mut binders, mut names) = param_binders(core, types, &f.params, &taken);
        binders.push(format!("({FOREIGN_CALL_PARAM} : Nat)"));
        let args: Vec<&str> = (f.params.iter())
            .filter_map(|p| names.get(p).map(String::as_str))
            .chain([FOREIGN_CALL_PARAM])
            .collect();
        let call = format!("({} {})", sanitize_ident(&f.name), args.join(" "));
        names.extend(f.ret_var.map(|r| (r, call)));
        let mut sc = SpecExprCtx::for_axiom(core, types, pures).with_var_renames(names);
        let mut all = |es: &[HirExpr]| -> String {
            let props: Vec<String> = es
                .iter()
                .map(|e| format!("({})", sc.emit_holds(e)))
                .collect();
            props.join(" ∧ ")
        };
        let ensures = all(&f.ensures);
        let body = if f.requires.is_empty() {
            ensures
        } else {
            format!("{} → {ensures}", all(&f.requires))
        };
        w.writeln(&format!("paxiom {name} : ∀ {}, {body}", binders.join(" ")));
        emitted.push(name);
    }
    emitted
}

/// Whether the proof can use the `ensures` of `f`. One about the state of the system would hold
/// only at the call, and one behind a `requires` that no call checks would hold for no reason.
pub(crate) fn has_usable_ensures(core: &CoreProgram, f: &IrFun) -> bool {
    f.is_foreign
        && f.owner.is_none()
        && !f.ensures.is_empty()
        && (f.requires.iter().chain(&f.ensures)).all(|e| can_check_at_call(core, e))
}

/// Emits `init-holds (...)` declarations from `core.verif.inits` in deterministic order.
///
/// A variable of a machine that no `init-condition` mentions starts with the default of its type,
/// as in P. PLean would leave it arbitrary. For a variable that holds a machine, the proof covers
/// more than the default, `null`: it can also be any machine that exists.
///
/// A parameter can have any value that its type allows: the proof begins when the driver has created
/// the machines, and then they have their arguments.
pub(crate) fn emit_inits(
    w: &mut LeanWriter<'_>,
    core: &CoreProgram,
    types: &TypeRegistry,
    pures: &PureMeta,
) -> bool {
    let mut emitted = false;
    for (idx, ic) in core.verif.inits.iter().enumerate() {
        w.span_marker(format!("init:{idx}"), ic.span);
        let mut sc = SpecExprCtx::new(core, types, pures, Some("s"), false).for_initial_state();
        let body = sc.emit_holds_open(&ic.body);
        w.writeln(&format!("init-holds ({body})"));
        emitted = true;
    }

    if !core.verif.invariants.is_empty() {
        let given = fields_with_init_condition(core);
        for m in core
            .machines
            .iter()
            .filter(|m| m.kind == MachineKind::Machine)
        {
            let m_name = sanitize_ident(&m.name);
            let mut clauses = Vec::new();
            for (i, &vid) in m.fields.iter().enumerate() {
                let Some(v) = core.vars.get(vid.0 as usize) else {
                    continue;
                };
                let v_name = sanitize_ident(&v.name);
                if i < m.param_count {
                    clauses.extend(existing_machine(core, &v.ty, &format!("m.{v_name}")));
                } else if let Some(init) = &v.init {
                    let mut sc = SpecExprCtx::new(core, types, pures, None, false);
                    let value = sc.emit_val(init);
                    clauses.push(format!("(m.{v_name} = {value})"));
                } else if is_default_init_field_type(&v.ty) && !given.contains(&vid) {
                    let dflt = types.default_expr(core, &v.ty);
                    clauses.push(format!("(m.{v_name} = {dflt})"));
                } else if !given.contains(&vid) {
                    clauses.extend(existing_machine(core, &v.ty, &format!("m.{v_name}")));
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

    for f in pure_machines(core, types) {
        w.writeln(&format!("init-holds ({})", f.prop));
        emitted = true;
    }

    emitted
}

/// Says that a `value` with a machine type is a machine that exists, or `null`. PLean's references
/// do not have to be.
fn existing_machine(core: &CoreProgram, ty: &PType, value: &str) -> Option<String> {
    let exists = |t: &PType, r: &str| match t {
        PType::Machine => Some(format!("stateOf {r} s ≠ none")),
        PType::NamedMachine(mid) => {
            let m = core.machines.get(mid.0 as usize)?;
            Some(format!("is_{} {r} s", sanitize_ident(&m.name)))
        }
        _ => None,
    };
    match ty {
        PType::Set(t) => Some(format!("(∀ r, r ∈ {value} → {})", exists(t, "r")?)),
        t => {
            let exists = exists(t, value)?;
            Some(format!("({value} ≠ PLean.MachineRef.null → {exists})"))
        }
    }
}

/// The machine variables that an `init-condition` reads, also through `pure` functions.
pub(crate) fn fields_with_init_condition(core: &CoreProgram) -> BTreeSet<VarId> {
    let mut fields = BTreeSet::new();
    let mut seen = BTreeSet::new();
    let mut todo: Vec<&HirExpr> = core.verif.inits.iter().map(|i| &i.body).collect();
    while let Some(e) = todo.pop() {
        match &e.kind {
            HirExprKind::MachineFieldAccess { var, .. } => {
                fields.insert(*var);
            }
            HirExprKind::PureCall { pure, .. } if seen.insert(*pure) => {
                todo.extend(
                    core.pures
                        .get(pure.0 as usize)
                        .and_then(|p| p.body.as_ref()),
                );
            }
            _ => {}
        }
        todo.extend(children(e));
    }
    fields
}

/// A `pure` function without a body whose value is a machine or a set of machines.
struct PureMachines {
    name: String,
    prop: String,
}

/// A value of type `machine` is a machine that exists. PLean's references do not have to be, and
/// for a function without a body nothing else says so.
fn pure_machines(core: &CoreProgram, types: &TypeRegistry) -> Vec<PureMachines> {
    let is_machine = |t: &PType| matches!(t, PType::Machine | PType::NamedMachine(_));
    let mut out = Vec::new();
    for p in core.pures.iter().filter(|p| p.body.is_none()) {
        let in_set = match &p.ret {
            t if is_machine(t) => false,
            PType::Set(t) if is_machine(t) => true,
            _ => continue,
        };
        let name = sanitize_ident(&p.name);
        let (mut binders, mut guards, mut args) = (String::new(), String::new(), String::new());
        for (i, v) in p
            .params
            .iter()
            .filter_map(|v| core.vars.get(v.0 as usize))
            .enumerate()
        {
            let _ = write!(
                binders,
                " (a{i} : {})",
                types.format_ptype(core, &v.ty, false)
            );
            let _ = write!(args, " a{i}");
            if is_machine(&v.ty) {
                let _ = write!(guards, "stateOf a{i} s ≠ none → ");
            }
        }
        if in_set {
            binders += " (r : PLean.MachineRef)";
            let _ = write!(guards, "r ∈ ({name}{args}) → ");
        }
        let value = if in_set {
            "r".to_string()
        } else {
            format!("({name}{args})")
        };
        let all = if binders.is_empty() {
            String::new()
        } else {
            format!("∀{binders}, ")
        };
        out.push(PureMachines {
            name: p.name.to_string(),
            prop: format!("{all}{guards}stateOf {value} s ≠ none"),
        });
    }
    out
}

/// The `pure` functions whose values the proof takes to be machines that exist.
pub(crate) fn assumed_machines(core: &CoreProgram, types: &TypeRegistry) -> Vec<String> {
    pure_machines(core, types)
        .into_iter()
        .map(|p| p.name)
        .collect()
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
    diags: &mut Vec<Diagnostic>,
) -> Vec<LeanClaim> {
    // Identify standalone invariant names referenced as `prove` targets so we wrap them
    // in a `Theorem <name> { ... }` (required by PLean `Verify.lean:265`). Without any proof
    // directive, and with `prove *`, every invariant is proved.
    let prove_everything = !has_proof_directives(core)
        || (core.verif.proofs.iter()).any(|pb| pb.items.iter().any(|i| i.prove_all));
    let mut claims: Vec<LeanClaim> = Vec::new();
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
                        let body = sc.emit_holds_open(&inv.body);
                        w.writeln(&format!("invariant {iname} : {body}"));
                        claims.push(claim(core, types, pures, inv, iname.clone()));
                        // Both names can start with a project: `common.L.safe`.
                        let (_, short) = split_project(&inv.name);
                        member_to_group.insert(
                            sanitize_ident(&format!("{}_{short}", grp.name)),
                            gname.clone(),
                        );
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
                let body = sc.emit_holds_open(&inv.body);
                if prove_everything || proved_names.contains(&iname) {
                    let inner_name = types.claim_unique_name(&format!("{iname}_prop"));
                    w.span_marker(format!("invariant:{iname}"), inv.span);
                    w.writeln(&format!("Theorem {iname} {{"));
                    w.indent();
                    w.writeln(&format!("invariant {inner_name} : {body}"));
                    claims.push(claim(core, types, pures, inv, inner_name));
                    w.dedent();
                    w.writeln("}");
                    if declared_group_set.insert(iname.clone()) {
                        declared_groups.push(iname);
                    }
                } else {
                    w.span_marker(format!("invariant:{iname}"), inv.span);
                    w.writeln(&format!("invariant {iname} : {body}"));
                    claims.push(claim(core, types, pures, inv, iname));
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

    let facts = pure_machines(core, types);
    let facts_group = (!facts.is_empty()).then(|| {
        let group = types.claim_unique_name("auto_pure_machines");
        w.blank();
        w.writeln(&format!("Lemma {group} {{"));
        w.indent();
        for f in facts {
            let name = types.claim_unique_name(&format!("auto_exists_{}", sanitize_ident(&f.name)));
            w.writeln(&format!("invariant {name} : {}", f.prop));
        }
        w.dedent();
        w.writeln("}");
        declared_group_set.insert(group.clone());
        declared_groups.push(group.clone());
        group
    });

    // Emit `Proof` blocks in deterministic source-span order, omitting redundant `prove default;`.
    emit_proofs(
        w,
        core,
        &declared_groups,
        &declared_group_set,
        &member_to_group,
        auto_group.as_deref(),
        facts_group.as_deref(),
        diags,
    );
    claims
}

/// Whether some `Proof` block asks for more than the redundant `prove default;`.
fn has_proof_directives(core: &CoreProgram) -> bool {
    (core.verif.proofs.iter()).any(|pb| pb.items.iter().any(|i| !i.prove_default))
}

/// The invariants that read a spec. They are proved about the state between two handlers and
/// while events wait to be released, not about a machine in the middle of a handler.
pub(crate) fn invariants_reading_specs(core: &CoreProgram) -> Vec<&HirInvariant> {
    (core.verif.invariants.iter())
        .filter(|inv| {
            let mut specs = BTreeSet::new();
            collect_spec_refs_transitive(core, &inv.body, &mut specs);
            !specs.is_empty()
        })
        .collect()
}

fn claim(
    core: &CoreProgram,
    types: &TypeRegistry,
    pures: &PureMeta,
    inv: &HirInvariant,
    lean_name: String,
) -> LeanClaim {
    let mut specs = BTreeSet::new();
    collect_spec_refs_transitive(core, &inv.body, &mut specs);
    specs.retain(|s| !pures.specs.lowered.contains_key(s));
    let names: Vec<&str> = specs
        .iter()
        .filter_map(|mid| core.machines.get(mid.0 as usize))
        .map(|m| m.name.as_str())
        .collect();
    let mut sc = SpecExprCtx::new(core, types, pures, Some("s"), false);
    let needs_values = sc.emit_holds_open(&inv.body) != sc.emit_prop_open(&inv.body);
    LeanClaim {
        name: inv.name.to_string(),
        needs_values,
        lean_name,
        span: inv.span,
        meaningless: (!names.is_empty()).then(|| {
            format!(
                "it reads the state of spec {}, which the Lean model does not connect to the real spec",
                names.join(", ")
            )
        }),
    }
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
                        // Guard with `≠ null` if any send site may pass a nullable value (`H4`).
                        let prop = if event_field_maybe_null_at_send(core, ev.id, Some(fname)) {
                            format!(
                                "∀ e : {ev_name}, inflight e s → e.{f_clean} ≠ PLean.MachineRef.null → is_{m_name} e.{f_clean} s"
                            )
                        } else {
                            format!("∀ e : {ev_name}, inflight e s → is_{m_name} e.{f_clean} s")
                        };
                        synth.push(SynthKindInv {
                            name: inv_name,
                            prop,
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
                    let prop = if event_field_maybe_null_at_send(core, ev.id, None) {
                        format!(
                            "∀ e : {ev_name}, inflight e s → ({ev_name}_payload_of e) ≠ PLean.MachineRef.null → is_{m_name} ({ev_name}_payload_of e) s"
                        )
                    } else {
                        format!(
                            "∀ e : {ev_name}, inflight e s → is_{m_name} ({ev_name}_payload_of e) s"
                        )
                    };
                    synth.push(SynthKindInv {
                        name: inv_name,
                        prop,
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
                        // Default machine reference fields start at `PLean.MachineRef.null` unless
                        // `init-holds` explicitly constrains them to be non-null (`H4`).
                        let prop = if init_holds_establishes_non_null_field(
                            core,
                            m.id,
                            vid,
                            *target_mid,
                        ) {
                            format!("∀ m : {m_name}, is_{tm_name} m.{v_name} s")
                        } else {
                            format!(
                                "∀ m : {m_name}, m.{v_name} ≠ PLean.MachineRef.null → is_{tm_name} m.{v_name} s"
                            )
                        };
                        synth.push(SynthKindInv {
                            name: inv_name,
                            prop,
                        });
                    }
                }
                PType::Set(inner) => {
                    if let PType::NamedMachine(target_mid) = inner.as_ref()
                        && let Some(tm) = core.machines.get(target_mid.0 as usize)
                        && !has_existing_machine_set_field_kind_inv(core, m.id, vid, *target_mid)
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

/// Returns `true` if any `send` / `raise` / `announce` of `ev_id` in the program passes a
/// possibly-nullable expression (anything other than `this` or `new`) for `field_opt` (`H4`).
fn event_field_maybe_null_at_send(
    core: &CoreProgram,
    ev_id: EventId,
    field_opt: Option<&str>,
) -> bool {
    core.funs
        .iter()
        .any(|f| stmts_send_nullable_event_field(&f.body, ev_id, field_opt))
}

fn stmts_send_nullable_event_field(
    stmts: &[HirStmt],
    ev_id: EventId,
    field_opt: Option<&str>,
) -> bool {
    stmts
        .iter()
        .any(|s| stmt_sends_nullable_event_field(s, ev_id, field_opt))
}

fn stmt_sends_nullable_event_field(
    stmt: &HirStmt,
    ev_id: EventId,
    field_opt: Option<&str>,
) -> bool {
    match stmt {
        HirStmt::Send { event, args, .. }
        | HirStmt::Raise { event, args, .. }
        | HirStmt::Announce { event, args, .. } => {
            if matches!(event.kind, HirExprKind::EventRef(eid) if eid == ev_id)
                && let Some(p) = args.first()
            {
                return payload_field_maybe_null(p, field_opt);
            }
            false
        }
        HirStmt::Block(stmts, _) => stmts_send_nullable_event_field(stmts, ev_id, field_opt),
        HirStmt::If {
            then_branch,
            else_branch,
            ..
        } => {
            stmt_sends_nullable_event_field(then_branch, ev_id, field_opt)
                || else_branch
                    .as_ref()
                    .is_some_and(|e| stmt_sends_nullable_event_field(e, ev_id, field_opt))
        }
        HirStmt::While { body, .. } | HirStmt::Foreach { body, .. } => {
            stmt_sends_nullable_event_field(body, ev_id, field_opt)
        }
        _ => false,
    }
}

fn payload_field_maybe_null(payload: &HirExpr, field_opt: Option<&str>) -> bool {
    let field_expr = match field_opt {
        Some(fname) => match &payload.kind {
            HirExprKind::NamedTuple(fields) => {
                match fields.iter().find(|(n, _)| n.as_str() == fname) {
                    Some((_, e)) => e,
                    None => return true,
                }
            }
            _ => return true,
        },
        None => payload,
    };
    !matches!(
        field_expr.kind,
        HirExprKind::This(_) | HirExprKind::New { .. }
    )
}

/// Returns `true` if `core.verif.inits` explicitly constrains `owner_machine.field_var` to be
/// non-null (either `m.field != null` or `m.field is Target`) (`H4`).
fn init_holds_establishes_non_null_field(
    core: &CoreProgram,
    owner_machine: MachineId,
    field_var: VarId,
    target_machine: MachineId,
) -> bool {
    core.verif.inits.iter().any(|ic| {
        expr_establishes_non_null_machine_field(&ic.body, owner_machine, field_var, target_machine)
    })
}

fn expr_establishes_non_null_machine_field(
    e: &HirExpr,
    owner_machine: MachineId,
    field_var: VarId,
    target_machine: MachineId,
) -> bool {
    match &e.kind {
        HirExprKind::Quant {
            kind: QuantKind::Forall,
            body,
            ..
        } => {
            expr_establishes_non_null_machine_field(body, owner_machine, field_var, target_machine)
        }
        HirExprKind::Binary {
            op: BinOp::And,
            lhs,
            rhs,
        } => {
            expr_establishes_non_null_machine_field(lhs, owner_machine, field_var, target_machine)
                || expr_establishes_non_null_machine_field(
                    rhs,
                    owner_machine,
                    field_var,
                    target_machine,
                )
        }
        HirExprKind::Binary {
            op: BinOp::Ne,
            lhs,
            rhs,
        } => {
            let is_field = |x: &HirExpr| {
                matches!(
                    &x.kind,
                    HirExprKind::MachineFieldAccess { machine, var, .. }
                        if *machine == owner_machine && *var == field_var
                )
            };
            (is_field(lhs) && matches!(rhs.kind, HirExprKind::Null))
                || (is_field(rhs) && matches!(lhs.kind, HirExprKind::Null))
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
        HirExprKind::Quant {
            kind: QuantKind::Forall,
            body,
            ..
        } => expr_has_event_field_is(body, ev_id, field, target_machine),
        // Only inspect consequents (RHS of `Implies`), never antecedents (`H4`).
        HirExprKind::Binary {
            op: BinOp::Implies,
            rhs,
            ..
        } => expr_has_event_field_is(rhs, ev_id, field, target_machine),
        HirExprKind::Binary {
            op: BinOp::And,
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
        HirExprKind::Quant {
            kind: QuantKind::Forall,
            body,
            ..
        } => expr_has_machine_field_is(body, owner_machine, field_var, target_machine),
        // Only inspect consequents (RHS of `Implies`), never antecedents (`H4`).
        HirExprKind::Binary {
            op: BinOp::Implies,
            rhs,
            ..
        } => expr_has_machine_field_is(rhs, owner_machine, field_var, target_machine),
        HirExprKind::Binary {
            op: BinOp::And,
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

/// Detects existing `∀ m r, r ∈ m.field → is_Target r s` invariants for `set[Target]` fields (`H4`).
fn has_existing_machine_set_field_kind_inv(
    core: &CoreProgram,
    owner_machine: MachineId,
    field_var: VarId,
    target_machine: MachineId,
) -> bool {
    let mut member_vars = BTreeSet::new();
    core.verif.invariants.iter().any(|inv| {
        member_vars.clear();
        expr_has_machine_set_field_is(
            &inv.body,
            owner_machine,
            field_var,
            target_machine,
            &member_vars,
        )
    })
}

fn collect_set_membership_vars(
    e: &HirExpr,
    owner_machine: MachineId,
    field_var: VarId,
    out: &mut BTreeSet<VarId>,
) {
    match &e.kind {
        HirExprKind::Binary {
            op: BinOp::In,
            lhs,
            rhs,
        } => {
            if let HirExprKind::Var(vid) = lhs.kind
                && matches!(
                    &rhs.kind,
                    HirExprKind::MachineFieldAccess { machine, var, .. }
                        if *machine == owner_machine && *var == field_var
                )
            {
                out.insert(vid);
            }
        }
        HirExprKind::Binary {
            op: BinOp::And,
            lhs,
            rhs,
        } => {
            collect_set_membership_vars(lhs, owner_machine, field_var, out);
            collect_set_membership_vars(rhs, owner_machine, field_var, out);
        }
        _ => {}
    }
}

fn expr_has_machine_set_field_is(
    e: &HirExpr,
    owner_machine: MachineId,
    field_var: VarId,
    target_machine: MachineId,
    member_vars: &BTreeSet<VarId>,
) -> bool {
    match &e.kind {
        HirExprKind::Quant {
            kind: QuantKind::Forall,
            body,
            ..
        } => expr_has_machine_set_field_is(
            body,
            owner_machine,
            field_var,
            target_machine,
            member_vars,
        ),
        HirExprKind::Binary {
            op: BinOp::Implies,
            lhs,
            rhs,
        } => {
            let mut next_vars = member_vars.clone();
            collect_set_membership_vars(lhs, owner_machine, field_var, &mut next_vars);
            expr_has_machine_set_field_is(rhs, owner_machine, field_var, target_machine, &next_vars)
        }
        HirExprKind::Binary {
            op: BinOp::And,
            lhs,
            rhs,
        } => {
            expr_has_machine_set_field_is(
                lhs,
                owner_machine,
                field_var,
                target_machine,
                member_vars,
            ) || expr_has_machine_set_field_is(
                rhs,
                owner_machine,
                field_var,
                target_machine,
                member_vars,
            )
        }
        HirExprKind::Is {
            expr,
            target: IsTarget::Machine(mid),
        } if *mid == target_machine => {
            matches!(expr.kind, HirExprKind::Var(vid) if member_vars.contains(&vid))
        }
        _ => false,
    }
}

type SpanSortKey = (u32, u32, u8, u32);

#[allow(clippy::too_many_arguments)]
fn emit_proofs(
    w: &mut LeanWriter<'_>,
    core: &CoreProgram,
    declared_groups: &[String],
    declared_group_set: &BTreeSet<String>,
    member_to_group: &BTreeMap<String, String>,
    auto_group: Option<&str>,
    facts_group: Option<&str>,
    diags: &mut Vec<Diagnostic>,
) {
    let mut proof_blocks: Vec<(SpanSortKey, &HirProofBlock)> = core
        .verif
        .proofs
        .iter()
        .map(|pb| (span_sort_key(pb.span, 0, pb.id.0), pb))
        .collect();
    proof_blocks.sort_by_key(|(k, _)| *k);

    // Without any proof directive every invariant is proved, each assuming the others: the
    // legacy verifier did the same, and an induction may need all of them at once.
    if !has_proof_directives(core) {
        if declared_groups.is_empty() {
            return;
        }
        w.blank();
        w.writeln("Proof {");
        w.indent();
        for g in declared_groups {
            let others: Vec<&str> = (declared_groups.iter())
                .filter(|o| *o != g)
                .map(String::as_str)
                .collect();
            write_prove(w, g, &others);
        }
        w.dedent();
        w.writeln("}");
        return;
    }

    let mut resolve = |n: &str, span: Span| {
        if n == "default" {
            return None;
        }
        let found = resolve_group(n, declared_group_set, member_to_group);
        if found.is_none() {
            diags.push(
                Diagnostic::error(
                    span,
                    format!("'{n}' in this proof is not an invariant, lemma or theorem"),
                )
                .with_code(codes::V_UNSUPPORTED_PLEAN),
            );
        }
        found
    };

    // PLean accepts one `prove` per target, so the premises of repeated ones are merged into the
    // first. A premise can only help: every target is proved for the same final theorem.
    let mut blocks: Vec<(&HirProofBlock, Vec<String>)> = Vec::new();
    let mut premises_of: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (_, pb) in proof_blocks {
        let mut targets_here: Vec<String> = Vec::new();
        for item in &pb.items {
            // Contract 3: omit redundant `prove default;`.
            if item.prove_default {
                continue;
            }
            let excludes: BTreeSet<String> = (item.excludes.iter())
                .filter_map(|n| resolve(n, item.span))
                .collect();
            let targets: Vec<String> = if item.prove_all {
                (declared_groups.iter())
                    .filter(|g| !excludes.contains(*g))
                    .cloned()
                    .collect()
            } else {
                (item.targets.iter())
                    .filter_map(|n| resolve(n, item.span))
                    .collect()
            };
            let premises: Vec<String> = if item.premises_all {
                declared_groups.to_vec()
            } else {
                (item.premises.iter())
                    .filter_map(|n| resolve(n, item.span))
                    .collect()
            };
            for tgt in targets {
                if !premises_of.contains_key(&tgt) {
                    targets_here.push(tgt.clone());
                }
                premises_of.entry(tgt.clone()).or_default().extend(
                    (premises.iter())
                        .filter(|p| **p != tgt && !excludes.contains(*p))
                        .cloned(),
                );
            }
        }
        blocks.push((pb, targets_here));
    }

    for (pb, targets) in &blocks {
        if targets.is_empty() {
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
        for tgt in targets {
            // Premises keep the order in which the model declares them.
            let wanted = &premises_of[tgt];
            let premises: Vec<&str> = (declared_groups.iter())
                .filter(|g| wanted.contains(*g) || (facts_group == Some(g.as_str()) && *g != tgt))
                .map(String::as_str)
                .collect();
            write_prove(w, tgt, &premises);
        }
        w.dedent();
        w.writeln("}");
    }

    for ag in auto_group.into_iter().chain(facts_group) {
        if premises_of.contains_key(ag) || premises_of.is_empty() {
            continue;
        }
        w.blank();
        w.writeln("Proof {");
        w.indent();
        write_prove(w, ag, &[]);
        w.dedent();
        w.writeln("}");
    }
}

fn write_prove(w: &mut LeanWriter<'_>, target: &str, premises: &[&str]) {
    if premises.is_empty() {
        w.writeln(&format!("prove {target} ;"));
    } else {
        w.writeln(&format!("prove {target} using {} ;", premises.join(", ")));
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
