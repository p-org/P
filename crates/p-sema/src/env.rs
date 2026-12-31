//! Pass 1: Global and machine-level declaration collection, duplicate detection,
//! `typedef` cycle detection, and `TypeExpr -> PType` resolution.

use std::collections::{BTreeMap, BTreeSet};

use p_diag::{Diagnostic, DiagnosticBag, StrictAbort, codes};
use p_span::Span;
use p_syntax::ast::{
    self, EventRef, FunDecl, HandlerParam, HandlerRef, Ident, InvariantGroupKind, MachineDecl,
    MachineKind, ProgramFile, StateItem, Temperature, TopDecl, TypeExpr,
};
use rustc_hash::{FxHashMap, FxHashSet};
use smol_str::SmolStr;

use crate::hir::{
    ConstId, EVENT_HALT, EVENT_NULL, EnumElemId, EnumId, EventId, EventSetId, ForeignTypeId, FunId,
    FunRole, HirAction, HirConst, HirEnum, HirEnumElem, HirEvent, HirEventSet, HirFun,
    HirInterface, HirMachine, HirModuleDecl, HirPure, HirSpecGroup, HirState, HirStateAction,
    HirTestDecl, HirTypeDef, HirVar, ImplId, InterfaceId, MachineId, ModuleId, Program, PureId,
    SpecGroupId, StateId, TestId, TypeDefId, VarId, VarRole,
};
use crate::index::SymbolRef;
use crate::options::invalid_option;
use crate::slips::hint_for_type_name;
use crate::ty::{PType, is_same_type};

/// Maps AST function/handler/decl locations to allocated HIR IDs so Pass 2–4 can lower bodies.
#[derive(Debug, Default)]
pub struct AstIndex {
    pub typedef_ast: FxHashMap<TypeDefId, (usize, usize)>,
    pub fun_ast: FxHashMap<FunId, FunAstRef>,
    pub pure_ast: FxHashMap<PureId, (usize, usize)>,
    pub module_ast: FxHashMap<ModuleId, (usize, usize)>,
    pub spec_group_ast: FxHashMap<SpecGroupId, (usize, usize)>,
    pub const_ast: FxHashMap<ConstId, (usize, usize)>,
    pub test_ast: FxHashMap<TestId, (usize, usize)>,
    pub impl_ast: FxHashMap<ImplId, (usize, usize)>,
    pub invariant_asts: Vec<(usize, usize)>,
    pub group_asts: Vec<(usize, usize)>,
    pub axiom_asts: Vec<(usize, usize)>,
    pub init_asts: Vec<(usize, usize)>,
    pub reachable_asts: Vec<(usize, usize)>,
    pub proof_asts: Vec<(usize, usize)>,
    pub machine_asts: FxHashMap<MachineId, (usize, usize)>,
}

/// Points back to the AST body of a function or anonymous handler.
#[derive(Debug, Clone, Copy)]
pub enum FunAstRef {
    GlobalFun {
        file_idx: usize,
        decl_idx: usize,
    },
    MachineFun {
        file_idx: usize,
        decl_idx: usize,
        fun_idx: usize,
    },
    AnonEntry {
        file_idx: usize,
        decl_idx: usize,
        state_idx: usize,
        item_idx: usize,
    },
    AnonExit {
        file_idx: usize,
        decl_idx: usize,
        state_idx: usize,
        item_idx: usize,
    },
    AnonOnDo {
        file_idx: usize,
        decl_idx: usize,
        state_idx: usize,
        item_idx: usize,
    },
    AnonOnGoto {
        file_idx: usize,
        decl_idx: usize,
        state_idx: usize,
        item_idx: usize,
    },
    ActionBody {
        file_idx: usize,
        decl_idx: usize,
        state_idx: usize,
        item_idx: usize,
    },
    /// Its body is an expression, see [`lookup_action_condition`].
    ActionCondition {
        file_idx: usize,
        decl_idx: usize,
        state_idx: usize,
        item_idx: usize,
    },
}

/// Runs Pass 1 (stub collection + signature & type resolution).
pub fn collect_declarations(
    files: &[ProgramFile],
    prog: &mut Program,
    diag: &mut DiagnosticBag,
) -> Result<AstIndex, StrictAbort> {
    let mut ast_index = AstIndex::default();

    // Pre-register built-in events `null` (0) and `halt` (1).
    let null_ev = HirEvent {
        id: EVENT_NULL,
        name: SmolStr::new_static("null"),
        is_ghost: false,
        is_builtin: true,
        payload: PType::Null,
        span: Span::DUMMY,
    };
    let halt_ev = HirEvent {
        id: EVENT_HALT,
        name: SmolStr::new_static("halt"),
        is_ghost: false,
        is_builtin: true,
        payload: PType::Null,
        span: Span::DUMMY,
    };
    prog.events.push(null_ev);
    prog.events.push(halt_ev);
    prog.event_by_name
        .insert(SmolStr::new_static("null"), EVENT_NULL);
    prog.event_by_name
        .insert(SmolStr::new_static("halt"), EVENT_HALT);

    // Track first definition span for duplicate diagnostics across shared namespaces.
    let mut type_ns: FxHashMap<SmolStr, Span> = FxHashMap::default();
    let mut value_ns: FxHashMap<SmolStr, Span> = FxHashMap::default();
    let mut fun_ns: FxHashMap<SmolStr, Span> = FxHashMap::default();
    // Reports and proofs name these declarations, so one name must not stand for two of them.
    let mut property_ns: FxHashMap<SmolStr, Span> = FxHashMap::default();
    value_ns.insert(SmolStr::new_static("null"), Span::DUMMY);
    value_ns.insert(SmolStr::new_static("halt"), Span::DUMMY);

    // ---- Pass 1A: Collect global stubs ----
    for (file_idx, file) in files.iter().enumerate() {
        for (decl_idx, decl) in file.decls.iter().enumerate() {
            match decl {
                TopDecl::TypeDef(td) => {
                    if !check_dup(&mut type_ns, &td.name, "type", diag)? {
                        continue;
                    }
                    if td.ty.is_some() {
                        let id = TypeDefId(prog.typedefs.len() as u32);
                        prog.typedefs.push(HirTypeDef {
                            id,
                            name: td.name.name.clone(),
                            ty: PType::Error,
                            span: td.name.span,
                        });
                        prog.typedef_by_name.insert(td.name.name.clone(), id);
                        prog.index.record_def(SymbolRef::TypeDef(id), td.name.span);
                        ast_index.typedef_ast.insert(id, (file_idx, decl_idx));
                    } else {
                        let id = ForeignTypeId(prog.foreign_types.len() as u32);
                        prog.foreign_types.push(crate::hir::HirForeignType {
                            id,
                            name: td.name.name.clone(),
                            span: td.name.span,
                        });
                        prog.foreign_type_by_name.insert(td.name.name.clone(), id);
                        prog.index
                            .record_def(SymbolRef::ForeignType(id), td.name.span);
                    }
                }
                TopDecl::Enum(en) => {
                    if !check_dup(&mut type_ns, &en.name, "enum", diag)? {
                        continue;
                    }
                    let id = EnumId(prog.enums.len() as u32);
                    let mut elems = Vec::with_capacity(en.variants.len());
                    let mut seen_vals: FxHashSet<i64> = FxHashSet::default();
                    for (idx, v) in en.variants.iter().enumerate() {
                        let val = v.value.unwrap_or(idx as i64);
                        if en.numbered && !seen_vals.insert(val) {
                            diag.report(
                                Diagnostic::error(
                                    v.span,
                                    format!(
                                        "duplicate numeric value {val} in enum '{}'",
                                        en.name.as_str()
                                    ),
                                )
                                .with_code(codes::E_DUP_ENUM_VALUE),
                            )?;
                        }
                        let full = prog.full_name(&v.name);
                        let twice = |e: &HirEnumElem| e.name == v.name.name;
                        // Several enums can have a value with the same name.
                        let is_shared =
                            prog.enum_elem_by_name.contains_key(&full) && !elems.iter().any(twice);
                        if !is_shared
                            && !check_dup(
                                &mut value_ns,
                                &Ident::new(full.clone(), v.name.span),
                                "enum element",
                                diag,
                            )?
                        {
                            continue;
                        }
                        let eid = EnumElemId(elems.len() as u32);
                        elems.push(HirEnumElem {
                            id: eid,
                            name: v.name.name.clone(),
                            value: val,
                            span: v.name.span,
                        });
                        if is_shared {
                            let others = prog.shared_enum_elems.entry(full);
                            others.or_default().push((id, eid));
                        } else {
                            prog.enum_elem_by_name.insert(full, (id, eid));
                        }
                        prog.index
                            .record_def(SymbolRef::EnumElem(id, eid), v.name.span);
                    }
                    prog.enums.push(HirEnum {
                        id,
                        name: en.name.name.clone(),
                        elements: elems,
                        span: en.name.span,
                    });
                    prog.enum_by_name.insert(en.name.name.clone(), id);
                    prog.index.record_def(SymbolRef::Enum(id), en.name.span);
                }
                TopDecl::Event(ev) => {
                    if !check_dup(&mut value_ns, &ev.name, "event", diag)? {
                        continue;
                    }
                    let id = EventId(prog.events.len() as u32);
                    prog.events.push(HirEvent {
                        id,
                        name: ev.name.name.clone(),
                        is_ghost: ev.is_ghost,
                        is_builtin: false,
                        payload: PType::Null,
                        span: ev.name.span,
                    });
                    prog.event_by_name.insert(ev.name.name.clone(), id);
                    prog.index.record_def(SymbolRef::Event(id), ev.name.span);
                }
                TopDecl::EventSet(es) => {
                    if !check_dup(&mut type_ns, &es.name, "eventset", diag)? {
                        continue;
                    }
                    let id = EventSetId(prog.event_sets.len() as u32);
                    prog.event_sets.push(HirEventSet {
                        id,
                        name: es.name.name.clone(),
                        events: BTreeSet::new(),
                        span: es.name.span,
                    });
                    prog.event_set_by_name.insert(es.name.name.clone(), id);
                    prog.index.record_def(SymbolRef::EventSet(id), es.name.span);
                }
                TopDecl::Interface(iface) => {
                    if !check_dup(&mut type_ns, &iface.name, "interface", diag)? {
                        continue;
                    }
                    let id = InterfaceId(prog.interfaces.len() as u32);
                    prog.interfaces.push(HirInterface {
                        id,
                        name: iface.name.name.clone(),
                        payload: PType::Null,
                        receives: BTreeSet::new(),
                        implicit_machine: None,
                        span: iface.name.span,
                    });
                    prog.interface_by_name.insert(iface.name.name.clone(), id);
                    prog.index
                        .record_def(SymbolRef::Interface(id), iface.name.span);
                }
                TopDecl::Machine(m) => {
                    let kind_str = match m.kind {
                        MachineKind::Machine => "machine",
                        MachineKind::Spec => "spec",
                        MachineKind::Scenario => "scenario",
                    };
                    if !check_dup(&mut type_ns, &m.name, kind_str, diag)? {
                        continue;
                    }
                    let mid = MachineId(prog.machines.len() as u32);
                    // Regular `machine` also creates an implicit interface of the same name.
                    let implicit_iface = if m.kind == MachineKind::Machine {
                        let iid = InterfaceId(prog.interfaces.len() as u32);
                        prog.interfaces.push(HirInterface {
                            id: iid,
                            name: m.name.name.clone(),
                            payload: PType::Null,
                            receives: BTreeSet::new(),
                            implicit_machine: Some(mid),
                            span: m.name.span,
                        });
                        prog.interface_by_name.insert(m.name.name.clone(), iid);
                        Some(iid)
                    } else {
                        None
                    };
                    prog.machines.push(HirMachine {
                        id: mid,
                        kind: m.kind,
                        name: m.name.name.clone(),
                        buffer: m.buffer,
                        implicit_interface: implicit_iface,
                        payload: PType::Null,
                        receives: BTreeSet::new(),
                        sends: BTreeSet::new(),
                        can_send: BTreeSet::new(),
                        observes: BTreeSet::new(),
                        creates: BTreeSet::new(),
                        has_explicit_receives: !m.receives.is_empty(),
                        has_explicit_sends: !m.sends.is_empty(),
                        vars: Vec::new(),
                        params: Vec::new(),
                        var_by_name: FxHashMap::default(),
                        funs: Vec::new(),
                        fun_by_name: FxHashMap::default(),
                        states: Vec::new(),
                        state_by_name: FxHashMap::default(),
                        start_state: None,
                        span: m.name.span,
                    });
                    prog.machine_by_name.insert(m.name.name.clone(), mid);
                    prog.index.record_def(SymbolRef::Machine(mid), m.name.span);
                    ast_index.machine_asts.insert(mid, (file_idx, decl_idx));
                }
                TopDecl::Fun(f) => {
                    if !check_dup(&mut fun_ns, &f.name, "function", diag)? {
                        continue;
                    }
                    let id = FunId(prog.funs.len() as u32);
                    prog.funs.push(new_stub_fun(id, f, None, FunRole::Global));
                    prog.global_fun_by_name.insert(f.name.name.clone(), id);
                    prog.index.record_def(SymbolRef::Fun(id), f.name.span);
                    ast_index
                        .fun_ast
                        .insert(id, FunAstRef::GlobalFun { file_idx, decl_idx });
                }
                TopDecl::Pure(p) => {
                    if !check_dup(&mut fun_ns, &p.name, "pure function", diag)? {
                        continue;
                    }
                    let id = PureId(prog.pures.len() as u32);
                    prog.pures.push(HirPure {
                        id,
                        name: p.name.name.clone(),
                        params: Vec::new(),
                        ret: PType::Error,
                        body: None,
                        is_open: p.body.is_none(),
                        is_const: false,
                        span: p.name.span,
                    });
                    prog.pure_by_name.insert(p.name.name.clone(), id);
                    prog.index.record_def(SymbolRef::Pure(id), p.name.span);
                    ast_index.pure_ast.insert(id, (file_idx, decl_idx));
                }
                TopDecl::NamedModule(m) => {
                    if let Some(&prev) = prog.module_by_name.get(&m.name.name) {
                        let prev_span = prog.modules[prev.0 as usize].span;
                        diag.report(
                            Diagnostic::error(
                                m.name.span,
                                format!("duplicate module declaration '{}'", m.name.as_str()),
                            )
                            .with_code(codes::E_DUP_DECL)
                            .with_secondary(prev_span, "previous declaration here"),
                        )?;
                        continue;
                    }
                    let id = ModuleId(prog.modules.len() as u32);
                    prog.modules.push(HirModuleDecl {
                        id,
                        name: m.name.name.clone(),
                        info: None,
                        span: m.name.span,
                    });
                    prog.module_by_name.insert(m.name.name.clone(), id);
                    prog.index.record_def(SymbolRef::Module(id), m.name.span);
                    ast_index.module_ast.insert(id, (file_idx, decl_idx));
                }
                TopDecl::Const(c) => {
                    if !check_dup(&mut value_ns, &c.name, "constant", diag)? {
                        continue;
                    }
                    if c.value.is_none() {
                        let id = PureId(prog.pures.len() as u32);
                        prog.pures.push(HirPure {
                            id,
                            name: c.name.name.clone(),
                            params: Vec::new(),
                            ret: PType::Error,
                            body: None,
                            is_open: true,
                            is_const: true,
                            span: c.name.span,
                        });
                        prog.open_const_by_name.insert(c.name.name.clone(), id);
                        prog.index.record_def(SymbolRef::Pure(id), c.name.span);
                        continue;
                    }
                    let id = ConstId(prog.consts.len() as u32);
                    prog.consts.push(HirConst {
                        id,
                        name: c.name.name.clone(),
                        ty: PType::Error,
                        value: None,
                        span: c.name.span,
                    });
                    prog.const_by_name.insert(c.name.name.clone(), id);
                    prog.index.record_def(SymbolRef::Const(id), c.name.span);
                    ast_index.const_ast.insert(id, (file_idx, decl_idx));
                }
                TopDecl::SpecGroup(g) => {
                    if !check_dup(&mut type_ns, &g.name, "spec group", diag)? {
                        continue;
                    }
                    let id = SpecGroupId(prog.spec_groups.len() as u32);
                    prog.spec_groups.push(HirSpecGroup {
                        id,
                        name: g.name.name.clone(),
                        specs: Vec::new(),
                        span: g.name.span,
                    });
                    prog.spec_group_by_name.insert(g.name.name.clone(), id);
                    prog.index.record_def(SymbolRef::SpecGroup(id), g.name.span);
                    ast_index.spec_group_ast.insert(id, (file_idx, decl_idx));
                }
                TopDecl::Test(t) => {
                    if let Some(&prev) = prog.test_by_name.get(&t.name.name) {
                        let prev_span = prog.tests[prev.0 as usize].span;
                        diag.report(
                            Diagnostic::error(
                                t.name.span,
                                format!("duplicate test declaration '{}'", t.name.as_str()),
                            )
                            .with_code(codes::E_DUP_DECL)
                            .with_secondary(prev_span, "previous declaration here"),
                        )?;
                        continue;
                    }
                    let id = TestId(prog.tests.len() as u32);
                    prog.tests.push(HirTestDecl {
                        id,
                        name: t.name.name.clone(),
                        main: None,
                        main_args: None,
                        defines: Vec::new(),
                        expect: None,
                        checks: Vec::new(),
                        params: Vec::new(),
                        info: None,
                        param_assignments: Vec::new(),
                        twise: t.twise,
                        span: t.name.span,
                    });
                    prog.test_by_name.insert(t.name.name.clone(), id);
                    prog.index.record_def(SymbolRef::Test(id), t.name.span);
                    ast_index.test_ast.insert(id, (file_idx, decl_idx));
                }
                TopDecl::Implementation(imp) => {
                    if let Some(&prev) = prog.impl_by_name.get(&imp.name.name) {
                        let prev_span = prog.impls[prev.0 as usize].span;
                        diag.report(
                            Diagnostic::error(
                                imp.name.span,
                                format!(
                                    "duplicate implementation declaration '{}'",
                                    imp.name.as_str()
                                ),
                            )
                            .with_code(codes::E_DUP_DECL)
                            .with_secondary(prev_span, "previous declaration here"),
                        )?;
                        continue;
                    }
                    let id = ImplId(prog.impls.len() as u32);
                    prog.impls.push(crate::hir::HirImplDecl {
                        id,
                        name: imp.name.name.clone(),
                        main: None,
                        info: None,
                        span: imp.name.span,
                    });
                    prog.impl_by_name.insert(imp.name.name.clone(), id);
                    prog.index.record_def(SymbolRef::Impl(id), imp.name.span);
                    ast_index.impl_ast.insert(id, (file_idx, decl_idx));
                }
                TopDecl::GlobalParam(gp) => {
                    for name in &gp.names {
                        if !check_dup(&mut value_ns, name, "param", diag)? {
                            continue;
                        }
                        let vid = VarId(prog.vars.len() as u32);
                        prog.vars.push(HirVar {
                            id: vid,
                            name: name.name.clone(),
                            ty: PType::Error,
                            is_ghost: false,
                            role: VarRole::GlobalParam,
                            owner_machine: None,
                            init: None,
                            read_only: None,
                            span: name.span,
                        });
                        prog.global_params.push(vid);
                        prog.global_param_by_name.insert(name.name.clone(), vid);
                        prog.index.record_def(SymbolRef::Var(vid), name.span);
                    }
                }
                TopDecl::Invariant(inv) => {
                    check_dup(&mut property_ns, &inv.name, "invariant", diag)?;
                    ast_index.invariant_asts.push((file_idx, decl_idx));
                }
                TopDecl::InvariantGroup(group) => {
                    let kind = match group.kind {
                        InvariantGroupKind::Lemma => "lemma",
                        InvariantGroupKind::Theorem => "theorem",
                    };
                    check_dup(&mut property_ns, &group.name, kind, diag)?;
                    for inv in &group.invariants {
                        check_dup(&mut property_ns, &inv.name, "invariant", diag)?;
                    }
                    ast_index.group_asts.push((file_idx, decl_idx));
                }
                TopDecl::Axiom(axiom) => {
                    if let Some(name) = &axiom.name {
                        check_dup(&mut property_ns, name, "axiom", diag)?;
                    }
                    ast_index.axiom_asts.push((file_idx, decl_idx));
                }
                TopDecl::InitCondition(_) => ast_index.init_asts.push((file_idx, decl_idx)),
                TopDecl::Reachable(r) => {
                    check_dup(&mut property_ns, &r.name, "reachable", diag)?;
                    ast_index.reachable_asts.push((file_idx, decl_idx));
                }
                TopDecl::ProofBlock(_) => ast_index.proof_asts.push((file_idx, decl_idx)),
                TopDecl::Import(_) | TopDecl::Error(_) => {}
            }
        }
    }

    // The names inside a test can be there in another test too, but not at top level.
    for (file, decl) in ast_index
        .test_ast
        .values()
        .copied()
        .collect::<BTreeSet<_>>()
    {
        let TopDecl::Test(test) = &files[file].decls[decl] else {
            continue;
        };
        let reachables = (test.block.iter()).flat_map(|b| &b.reachables);
        let mut names = FxHashMap::default();
        for r in reachables {
            if let Some(&top) = property_ns.get(&r.name.name) {
                names.insert(r.name.name.clone(), top);
            }
            check_dup(&mut names, &r.name, "reachable", diag)?;
        }
    }

    // Build universal event set (all user-declared events plus built-in `halt`, excluding `null`).
    let universal_events: BTreeSet<EventId> = prog
        .events
        .iter()
        .filter(|e| e.id != EVENT_NULL)
        .map(|e| e.id)
        .collect();

    // ---- Pass 1B: Resolve typedefs with cycle detection ----
    let mut td_state: Vec<u8> = vec![0; prog.typedefs.len()]; // 0=unvisited, 1=visiting, 2=done
    for idx in 0..prog.typedefs.len() {
        let tid = TypeDefId(idx as u32);
        resolve_typedef(tid, files, &ast_index, prog, &mut td_state, diag)?;
    }

    // ---- Pass 1C: Resolve event payloads, which a handler with `(x)` for its payload reads ----
    for decl in files.iter().flat_map(|file| &file.decls) {
        if let TopDecl::Event(ev) = decl
            && let Some(ty) = &ev.payload
            && let Some(&eid) = prog.event_by_name.get(&ev.name.name)
            && prog.events[eid.0 as usize].span == ev.name.span
        {
            prog.events[eid.0 as usize].payload = resolve_type_expr(ty, prog, diag)?;
        }
    }

    // ---- Pass 1D: Resolve eventsets, interfaces, global params, global funs, pures, machines ----
    for (file_idx, file) in files.iter().enumerate() {
        for (decl_idx, decl) in file.decls.iter().enumerate() {
            match decl {
                TopDecl::EventSet(es) => {
                    if let Some(&esid) = prog.event_set_by_name.get(&es.name.name)
                        && prog.event_sets[esid.0 as usize].span == es.name.span
                    {
                        let mut set = BTreeSet::new();
                        for er in &es.events {
                            if let Some(eid) = resolve_event_ref_flags(er, prog, false, true, diag)?
                            {
                                set.insert(eid);
                            }
                        }
                        prog.event_sets[esid.0 as usize].events = set;
                    }
                }
                TopDecl::Interface(iface) => {
                    if let Some(&iid) = prog.interface_by_name.get(&iface.name.name)
                        && prog.interfaces[iid.0 as usize].span == iface.name.span
                    {
                        let payload = match &iface.payload {
                            Some(t) => resolve_type_expr(t, prog, diag)?,
                            None => PType::Null,
                        };
                        let receives = match &iface.receives {
                            None => universal_events.clone(),
                            Some(evs) => {
                                let mut set = BTreeSet::new();
                                for er in evs {
                                    if let Some(eid) =
                                        resolve_event_ref_flags(er, prog, false, true, diag)?
                                    {
                                        set.insert(eid);
                                    }
                                }
                                set
                            }
                        };
                        prog.interfaces[iid.0 as usize].payload = payload;
                        prog.interfaces[iid.0 as usize].receives = receives;
                    }
                }
                TopDecl::GlobalParam(gp) => {
                    let ty = resolve_type_expr(&gp.ty, prog, diag)?;
                    if !ty.is_error() && !matches!(ty, PType::Int | PType::Bool) {
                        diag.report(
                            Diagnostic::error(
                                gp.ty.span(),
                                "global param must have type 'int' or 'bool'",
                            )
                            .with_code(codes::E_PARAM_ERROR),
                        )?;
                    }
                    for name in &gp.names {
                        if let Some(&vid) = prog.global_param_by_name.get(&name.name)
                            && prog.vars[vid.0 as usize].span == name.span
                        {
                            prog.vars[vid.0 as usize].ty = ty.clone();
                        }
                    }
                }
                TopDecl::Fun(f) => {
                    if let Some(&fid) = prog.global_fun_by_name.get(&f.name.name)
                        && prog.funs[fid.0 as usize].span == f.name.span
                    {
                        resolve_fun_header(fid, f, None, prog, diag)?;
                    }
                }
                TopDecl::Const(c) => {
                    if let Some(&id) = prog.open_const_by_name.get(&c.name.name)
                        && prog.pures[id.0 as usize].span == c.name.span
                        && let Some(ty) = &c.ty
                    {
                        prog.pures[id.0 as usize].ret = resolve_type_expr(ty, prog, diag)?;
                    }
                }
                TopDecl::Pure(p) => {
                    if let Some(&pid) = prog.pure_by_name.get(&p.name.name)
                        && prog.pures[pid.0 as usize].span == p.name.span
                    {
                        let mut param_ids = Vec::with_capacity(p.params.len());
                        let mut seen = FxHashSet::default();
                        for param in &p.params {
                            if !seen.insert(param.name.name.clone()) {
                                diag.report(
                                    Diagnostic::error(
                                        param.name.span,
                                        format!("duplicate parameter '{}'", param.name.as_str()),
                                    )
                                    .with_code(codes::E_DUP_DECL),
                                )?;
                            } else {
                                check_global_param_collision(&param.name, "parameter", prog, diag)?;
                            }
                            // Calls and definitions still have to fit the number of parameters.
                            let pty = resolve_type_expr(&param.ty, prog, diag)?;
                            let vid = alloc_var(
                                prog,
                                param.name.name.clone(),
                                pty,
                                false,
                                VarRole::Param,
                                None,
                                param.name.span,
                            );
                            param_ids.push(vid);
                        }
                        let ret = resolve_type_expr(&p.ret, prog, diag)?;
                        prog.pures[pid.0 as usize].params = param_ids;
                        prog.pures[pid.0 as usize].ret = ret;
                    }
                }
                TopDecl::Machine(m) => {
                    if let Some(&mid) = prog.machine_by_name.get(&m.name.name)
                        && prog.machines[mid.0 as usize].span == m.name.span
                    {
                        resolve_machine_decl(
                            mid,
                            m,
                            file_idx,
                            decl_idx,
                            &universal_events,
                            prog,
                            &mut ast_index,
                            diag,
                        )?;
                    }
                }
                _ => {}
            }
        }
    }

    Ok(ast_index)
}

fn check_dup(
    map: &mut FxHashMap<SmolStr, Span>,
    ident: &Ident,
    kind: &str,
    diag: &mut DiagnosticBag,
) -> Result<bool, StrictAbort> {
    if let Some(&prev) = map.get(&ident.name) {
        let mut d = Diagnostic::error(
            ident.span,
            format!("duplicate {kind} declaration '{}'", ident.as_str()),
        )
        .with_code(codes::E_DUP_DECL);
        if !prev.is_dummy() {
            d = d.with_secondary(prev, "previous declaration here");
        }
        diag.report(d)?;
        return Ok(false);
    }
    map.insert(ident.name.clone(), ident.span);
    Ok(true)
}

fn new_stub_fun(id: FunId, f: &FunDecl, owner: Option<MachineId>, role: FunRole) -> HirFun {
    HirFun {
        id,
        name: f.name.name.clone(),
        owner,
        role,
        is_anon: false,
        is_foreign: f.body.is_none(),
        params: Vec::new(),
        ret: PType::Null,
        ret_var: None,
        declared_creates: None,
        creates: BTreeSet::new(),
        locals: Vec::new(),
        body: Vec::new(),
        requires: Vec::new(),
        ensures: Vec::new(),
        caps: Default::default(),
        callees: Vec::new(),
        span: f.name.span,
    }
}

pub fn alloc_var(
    prog: &mut Program,
    name: SmolStr,
    ty: PType,
    is_ghost: bool,
    role: VarRole,
    owner_machine: Option<MachineId>,
    span: Span,
) -> VarId {
    let id = VarId(prog.vars.len() as u32);
    let ty_id = prog.types.intern(ty.clone());
    prog.vars.push(HirVar {
        id,
        name,
        ty,
        is_ghost,
        role,
        owner_machine,
        init: None,
        read_only: None,
        span,
    });
    prog.index.record_def(SymbolRef::Var(id), span);
    prog.index.record_type(span, ty_id);
    id
}

fn resolve_typedef(
    tid: TypeDefId,
    files: &[ProgramFile],
    ast_index: &AstIndex,
    prog: &mut Program,
    state: &mut [u8],
    diag: &mut DiagnosticBag,
) -> Result<PType, StrictAbort> {
    let idx = tid.0 as usize;
    if state[idx] == 2 {
        return Ok(prog.typedefs[idx].ty.clone());
    }
    if state[idx] == 1 {
        let span = prog.typedefs[idx].span;
        let name = prog.typedefs[idx].name.clone();
        diag.report(
            Diagnostic::error(span, format!("circular typedef '{name}'"))
                .with_code(codes::E_CYCLIC_TYPEDEF),
        )?;
        return Ok(PType::Error);
    }
    state[idx] = 1;
    let ty = if let Some(&(file_idx, decl_idx)) = ast_index.typedef_ast.get(&tid)
        && let TopDecl::TypeDef(td) = &files[file_idx].decls[decl_idx]
        && let Some(texpr) = &td.ty
    {
        resolve_type_expr_with_td(texpr, files, ast_index, prog, state, diag)?
    } else {
        PType::Error
    };
    state[idx] = 2;
    prog.typedefs[idx].ty = ty.clone();
    let ty_id = prog.types.intern(ty.clone());
    let span = prog.typedefs[idx].span;
    prog.index.record_type(span, ty_id);
    Ok(ty)
}

fn resolve_type_expr_with_td(
    texpr: &TypeExpr,
    files: &[ProgramFile],
    ast_index: &AstIndex,
    prog: &mut Program,
    td_state: &mut [u8],
    diag: &mut DiagnosticBag,
) -> Result<PType, StrictAbort> {
    let ty = match texpr {
        TypeExpr::Bool(_) => PType::Bool,
        TypeExpr::Int(_) => PType::Int,
        TypeExpr::Float(_) => PType::Float,
        TypeExpr::String(_) => PType::String,
        TypeExpr::Event(_) => PType::Event,
        TypeExpr::Machine(_) => PType::Machine,
        TypeExpr::Data(_) => PType::Data,
        TypeExpr::Any(_) => PType::Any,
        TypeExpr::Error(_) => PType::Error,
        TypeExpr::Seq(inner, _) => PType::Seq(Box::new(resolve_type_expr_with_td(
            inner, files, ast_index, prog, td_state, diag,
        )?)),
        TypeExpr::Set(inner, _) => PType::Set(Box::new(resolve_type_expr_with_td(
            inner, files, ast_index, prog, td_state, diag,
        )?)),
        TypeExpr::Option(inner, span) => {
            let inner = resolve_type_expr_with_td(inner, files, ast_index, prog, td_state, diag)?;
            option_of(inner, *span, diag)?
        }
        TypeExpr::Map(k, v, _) => {
            let kt = resolve_type_expr_with_td(k, files, ast_index, prog, td_state, diag)?;
            let vt = resolve_type_expr_with_td(v, files, ast_index, prog, td_state, diag)?;
            PType::Map(Box::new(kt), Box::new(vt))
        }
        TypeExpr::Tuple(elems, _) => {
            let mut out = Vec::with_capacity(elems.len());
            for e in elems {
                out.push(resolve_type_expr_with_td(
                    e, files, ast_index, prog, td_state, diag,
                )?);
            }
            PType::Tuple(out)
        }
        TypeExpr::NamedTuple(fields, _) => {
            let mut out = Vec::with_capacity(fields.len());
            let mut seen = FxHashSet::default();
            for (name, t) in fields {
                if !seen.insert(name.name.clone()) {
                    diag.report(
                        Diagnostic::error(
                            name.span,
                            format!("duplicate named tuple field '{}'", name.as_str()),
                        )
                        .with_code(codes::E_DUP_DECL),
                    )?;
                }
                let ft = resolve_type_expr_with_td(t, files, ast_index, prog, td_state, diag)?;
                out.push((name.name.clone(), ft));
            }
            PType::NamedTuple(out)
        }
        TypeExpr::Named(ident) => {
            if let Some(&tid) = prog.typedef_by_name.get(&prog.full_name(ident)) {
                prog.index.record_ref(SymbolRef::TypeDef(tid), ident.span);
                resolve_typedef(tid, files, ast_index, prog, td_state, diag)?
            } else {
                resolve_named_type_ready(ident, prog, diag)?
            }
        }
    };
    let ty_id = prog.types.intern(ty.clone());
    prog.index.record_type(texpr.span(), ty_id);
    Ok(ty)
}

/// Resolves a `TypeExpr` after Pass 1B (when all `typedef`s are already resolved).
pub fn resolve_type_expr(
    texpr: &TypeExpr,
    prog: &mut Program,
    diag: &mut DiagnosticBag,
) -> Result<PType, StrictAbort> {
    let ty = match texpr {
        TypeExpr::Bool(_) => PType::Bool,
        TypeExpr::Int(_) => PType::Int,
        TypeExpr::Float(_) => PType::Float,
        TypeExpr::String(_) => PType::String,
        TypeExpr::Event(_) => PType::Event,
        TypeExpr::Machine(_) => PType::Machine,
        TypeExpr::Data(_) => PType::Data,
        TypeExpr::Any(_) => PType::Any,
        TypeExpr::Error(_) => PType::Error,
        TypeExpr::Seq(inner, _) => PType::Seq(Box::new(resolve_type_expr(inner, prog, diag)?)),
        TypeExpr::Set(inner, _) => PType::Set(Box::new(resolve_type_expr(inner, prog, diag)?)),
        TypeExpr::Option(inner, span) => {
            let inner = resolve_type_expr(inner, prog, diag)?;
            option_of(inner, *span, diag)?
        }
        TypeExpr::Map(k, v, _) => {
            let kt = resolve_type_expr(k, prog, diag)?;
            let vt = resolve_type_expr(v, prog, diag)?;
            PType::Map(Box::new(kt), Box::new(vt))
        }
        TypeExpr::Tuple(elems, _) => {
            let mut out = Vec::with_capacity(elems.len());
            for e in elems {
                out.push(resolve_type_expr(e, prog, diag)?);
            }
            PType::Tuple(out)
        }
        TypeExpr::NamedTuple(fields, _) => {
            let mut out = Vec::with_capacity(fields.len());
            let mut seen = FxHashSet::default();
            for (name, t) in fields {
                if !seen.insert(name.name.clone()) {
                    diag.report(
                        Diagnostic::error(
                            name.span,
                            format!("duplicate named tuple field '{}'", name.as_str()),
                        )
                        .with_code(codes::E_DUP_DECL),
                    )?;
                }
                let ft = resolve_type_expr(t, prog, diag)?;
                out.push((name.name.clone(), ft));
            }
            PType::NamedTuple(out)
        }
        TypeExpr::Named(ident) => {
            if let Some(&tid) = prog.typedef_by_name.get(&prog.full_name(ident)) {
                prog.index.record_ref(SymbolRef::TypeDef(tid), ident.span);
                prog.typedefs[tid.0 as usize].ty.clone()
            } else {
                resolve_named_type_ready(ident, prog, diag)?
            }
        }
    };
    let ty_id = prog.types.intern(ty.clone());
    prog.index.record_type(texpr.span(), ty_id);
    Ok(ty)
}

fn resolve_named_type_ready(
    ident: &Ident,
    prog: &mut Program,
    diag: &mut DiagnosticBag,
) -> Result<PType, StrictAbort> {
    if let Some(&eid) = prog.enum_by_name.get(&prog.full_name(ident)) {
        prog.index.record_ref(SymbolRef::Enum(eid), ident.span);
        return Ok(PType::Enum(eid));
    }
    if let Some(&ftid) = prog.foreign_type_by_name.get(&prog.full_name(ident)) {
        prog.index
            .record_ref(SymbolRef::ForeignType(ftid), ident.span);
        return Ok(PType::Foreign(ftid));
    }
    if let Some(&esid) = prog.event_set_by_name.get(&prog.full_name(ident)) {
        prog.index.record_ref(SymbolRef::EventSet(esid), ident.span);
        return Ok(PType::EventSet(esid));
    }
    if let Some(&iid) = prog.interface_by_name.get(&prog.full_name(ident)) {
        if let Some(mid) = prog.interfaces[iid.0 as usize].implicit_machine {
            prog.index.record_ref(SymbolRef::Machine(mid), ident.span);
            return Ok(PType::NamedMachine(mid));
        }
        prog.index.record_ref(SymbolRef::Interface(iid), ident.span);
        return Ok(PType::Interface(iid));
    }
    if let Some(&mid) = prog.machine_by_name.get(&prog.full_name(ident)) {
        prog.index.record_ref(SymbolRef::Machine(mid), ident.span);
        return Ok(PType::NamedMachine(mid));
    }
    if let Some(&evid) = prog.event_by_name.get(&prog.full_name(ident)) {
        prog.index.record_ref(SymbolRef::Event(evid), ident.span);
        return Ok(PType::EventInstance(evid));
    }
    let type_cands = prog
        .typedef_by_name
        .keys()
        .chain(prog.enum_by_name.keys())
        .chain(prog.foreign_type_by_name.keys())
        .chain(prog.event_set_by_name.keys())
        .chain(prog.interface_by_name.keys())
        .chain(prog.machine_by_name.keys())
        .chain(prog.event_by_name.keys())
        .map(SmolStr::as_str)
        .chain([
            "int", "bool", "float", "string", "any", "data", "event", "machine", "seq", "set",
            "map", "option",
        ]);
    let error = Diagnostic::error(ident.span, format!("undefined type '{}'", ident.as_str()))
        .with_code(codes::E_UNDEF_TYPE);
    diag.report(match hint_for_type_name(ident.as_str()) {
        Some(hint) => error.with_help(hint),
        None => crate::with_did_you_mean(error, ident.as_str(), type_cands),
    })?;
    Ok(PType::Error)
}

fn option_of(inner: PType, span: Span, diag: &mut DiagnosticBag) -> Result<PType, StrictAbort> {
    if let Some(why) = invalid_option(&inner) {
        diag.report(Diagnostic::error(span, why).with_code(codes::E_TYPE_MISMATCH))?;
        return Ok(PType::Error);
    }
    Ok(match inner {
        PType::Error => PType::Error,
        inner => PType::Option(Box::new(inner)),
    })
}

/// Whether `er` stands for the handler that runs when there is no message to handle: `on idle`, if
/// no event has that name.
fn is_idle(er: &EventRef, prog: &Program) -> bool {
    match er {
        EventRef::Null(_) => true,
        EventRef::Named(id) => {
            id.as_str() == "idle" && !prog.event_by_name.contains_key(&prog.full_name(id))
        }
        EventRef::Halt(_) => false,
    }
}

pub fn resolve_event_ref(
    er: &EventRef,
    prog: &mut Program,
    allow_builtin: bool,
    diag: &mut DiagnosticBag,
) -> Result<Option<EventId>, StrictAbort> {
    resolve_event_ref_flags(er, prog, allow_builtin, allow_builtin, diag)
}

pub fn resolve_event_ref_flags(
    er: &EventRef,
    prog: &mut Program,
    allow_null: bool,
    allow_halt: bool,
    diag: &mut DiagnosticBag,
) -> Result<Option<EventId>, StrictAbort> {
    match er {
        er if is_idle(er, prog) => {
            if allow_null {
                Ok(Some(EVENT_NULL))
            } else {
                let text = match er.name() {
                    "null" => "'null' event is not allowed here",
                    _ => "'idle' is no event; it can only stand after 'on' and 'case'",
                };
                diag.report(Diagnostic::error(er.span(), text).with_code(codes::E_UNDEF_EVENT))?;
                Ok(None)
            }
        }
        EventRef::Null(_) => Ok(None),
        EventRef::Halt(sp) => {
            if allow_halt {
                Ok(Some(EVENT_HALT))
            } else {
                diag.report(
                    Diagnostic::error(*sp, "'halt' event is not allowed here")
                        .with_code(codes::E_UNDEF_EVENT),
                )?;
                Ok(None)
            }
        }
        EventRef::Named(id) => {
            if let Some(&eid) = prog.event_by_name.get(&prog.full_name(id)) {
                prog.index.record_ref(SymbolRef::Event(eid), id.span);
                Ok(Some(eid))
            } else {
                diag.report(crate::with_did_you_mean(
                    Diagnostic::error(id.span, format!("undefined event '{}'", id.as_str()))
                        .with_code(codes::E_UNDEF_EVENT),
                    id.as_str(),
                    prog.event_by_name.keys().map(SmolStr::as_str),
                ))?;
                Ok(None)
            }
        }
    }
}

pub(crate) fn check_constant_collision(
    ident: &Ident,
    kind: &str,
    prog: &Program,
    diag: &mut DiagnosticBag,
) -> Result<bool, StrictAbort> {
    if let Some(declared) = prog.span_of_const(ident) {
        let text = format!(
            "{kind} '{}' has the same name as a constant",
            ident.as_str()
        );
        diag.report(
            Diagnostic::error(ident.span, text)
                .with_code(codes::E_DUP_DECL)
                .with_secondary(declared, "constant declared here"),
        )?;
        return Ok(true);
    }
    Ok(false)
}

pub(crate) fn check_global_param_collision(
    ident: &Ident,
    kind: &str,
    prog: &Program,
    diag: &mut DiagnosticBag,
) -> Result<bool, StrictAbort> {
    if check_constant_collision(ident, kind, prog, diag)? {
        return Ok(true);
    }
    if let Some(&vid) = prog.global_param_by_name.get(&prog.full_name(ident)) {
        let prev = prog.vars[vid.0 as usize].span;
        let mut d = Diagnostic::error(
            ident.span,
            format!(
                "{kind} '{}' conflicts with global param of the same name",
                ident.as_str()
            ),
        )
        .with_code(codes::E_DUP_DECL);
        if !prev.is_dummy() {
            d = d.with_secondary(prev, "global param declared here");
        }
        diag.report(d)?;
        return Ok(true);
    }
    Ok(false)
}

fn resolve_fun_header(
    fid: FunId,
    f: &FunDecl,
    owner: Option<MachineId>,
    prog: &mut Program,
    diag: &mut DiagnosticBag,
) -> Result<(), StrictAbort> {
    let mut param_ids = Vec::with_capacity(f.params.len());
    let mut seen = FxHashSet::default();
    for p in &f.params {
        if !seen.insert(p.name.name.clone()) {
            diag.report(
                Diagnostic::error(
                    p.name.span,
                    format!("duplicate parameter '{}'", p.name.as_str()),
                )
                .with_code(codes::E_DUP_DECL),
            )?;
            continue;
        }
        if check_global_param_collision(&p.name, "parameter", prog, diag)? {
            continue;
        }
        let ty = resolve_type_expr(&p.ty, prog, diag)?;
        let vid = alloc_var(
            prog,
            p.name.name.clone(),
            ty,
            false,
            VarRole::Param,
            owner,
            p.name.span,
        );
        param_ids.push(vid);
    }

    let (ret, ret_var) = if let Some(rp) = &f.ret_param {
        let rty = resolve_type_expr(&rp.ty, prog, diag)?;
        let _ = check_global_param_collision(&rp.name, "return parameter", prog, diag)?;
        let rv = alloc_var(
            prog,
            rp.name.name.clone(),
            rty.clone(),
            false,
            VarRole::Param,
            owner,
            rp.name.span,
        );
        (rty, Some(rv))
    } else if let Some(rt) = &f.ret {
        (resolve_type_expr(rt, prog, diag)?, None)
    } else {
        (PType::Null, None)
    };

    let declared_creates = if let Some(cr) = &f.creates {
        if let Some(&iid) = prog.interface_by_name.get(&prog.full_name(cr)) {
            prog.index.record_ref(SymbolRef::Interface(iid), cr.span);
            Some(iid)
        } else {
            diag.report(crate::with_did_you_mean(
                Diagnostic::error(
                    cr.span,
                    format!("undefined interface '{}' in creates clause", cr.as_str()),
                )
                .with_code(codes::E_UNDEF_INTERFACE),
                cr.as_str(),
                prog.interface_by_name.keys().map(SmolStr::as_str),
            ))?;
            None
        }
    } else {
        None
    };

    let hf = &mut prog.funs[fid.0 as usize];
    hf.params = param_ids;
    hf.ret = ret;
    hf.ret_var = ret_var;
    hf.declared_creates = declared_creates;
    if let Some(iid) = declared_creates {
        hf.creates.insert(iid);
        hf.caps.can_create = true;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn resolve_machine_decl(
    mid: MachineId,
    m: &MachineDecl,
    file_idx: usize,
    decl_idx: usize,
    universal_events: &BTreeSet<EventId>,
    prog: &mut Program,
    ast_index: &mut AstIndex,
    diag: &mut DiagnosticBag,
) -> Result<(), StrictAbort> {
    let is_monitor = matches!(m.kind, MachineKind::Spec | MachineKind::Scenario);

    // 1. Receives / sends / observes
    if is_monitor {
        let mut obs = BTreeSet::new();
        for er in &m.observes {
            if let Some(eid) = resolve_event_ref_flags(er, prog, false, true, diag)? {
                obs.insert(eid);
            }
        }
        prog.machines[mid.0 as usize].observes = obs;
    } else {
        let receives = if m.receives.is_empty() {
            universal_events.clone()
        } else {
            let mut set = BTreeSet::new();
            for list in &m.receives {
                for er in list {
                    if let Some(eid) = resolve_event_ref_flags(er, prog, false, true, diag)? {
                        set.insert(eid);
                    }
                }
            }
            set
        };
        let sends = if m.sends.is_empty() {
            universal_events.clone()
        } else {
            let mut set = BTreeSet::new();
            for list in &m.sends {
                for er in list {
                    if let Some(eid) = resolve_event_ref_flags(er, prog, false, true, diag)? {
                        set.insert(eid);
                    }
                }
            }
            set
        };
        prog.machines[mid.0 as usize].receives = receives.clone();
        prog.machines[mid.0 as usize].sends = sends;
        if let Some(iid) = prog.machines[mid.0 as usize].implicit_interface {
            prog.interfaces[iid.0 as usize].receives = receives;
        }
    }

    // 2. Machine parameters and fields (`var` / `ghost var`)
    let mut field_spans: FxHashMap<SmolStr, Span> = FxHashMap::default();
    let params =
        (m.params.iter()).map(|p| (std::slice::from_ref(&p.name), Some(&p.ty), false, true));
    let vars = (m.vars.iter()).map(|vd| (&vd.names[..], vd.ty.as_ref(), vd.is_ghost, false));
    for (names, ty, is_ghost, is_param) in params.chain(vars) {
        let ty = match ty {
            Some(ty) => resolve_type_expr(ty, prog, diag)?,
            // `check_field_values` finds the type.
            None => PType::Error,
        };
        for name in names {
            if !check_dup(&mut field_spans, name, "machine variable", diag)? {
                continue;
            }
            if check_global_param_collision(name, "machine variable", prog, diag)? {
                continue;
            }
            let vid = alloc_var(
                prog,
                name.name.clone(),
                ty.clone(),
                is_ghost,
                VarRole::Field,
                Some(mid),
                name.span,
            );
            prog.machines[mid.0 as usize].vars.push(vid);
            if is_param {
                prog.machines[mid.0 as usize].params.push(vid);
            }
            prog.machines[mid.0 as usize]
                .var_by_name
                .insert(name.name.clone(), vid);
        }
    }

    // 3. Machine functions
    let mut mfun_spans: FxHashMap<SmolStr, Span> = FxHashMap::default();
    for (fun_idx, f) in m.funs.iter().enumerate() {
        if !check_dup(&mut mfun_spans, &f.name, "machine function", diag)? {
            continue;
        }
        // Check collision with global function? In P, machine methods cannot shadow global funs.
        if let Some(&gfid) = prog.global_fun_by_name.get(&f.name.name) {
            let prev = prog.funs[gfid.0 as usize].span;
            diag.report(
                Diagnostic::error(
                    f.name.span,
                    format!(
                        "function '{}' in '{}' conflicts with global function of the same name",
                        f.name.as_str(),
                        m.name.as_str()
                    ),
                )
                .with_code(codes::E_DUP_DECL)
                .with_secondary(prev, "global function declared here"),
            )?;
            continue;
        }
        let fid = FunId(prog.funs.len() as u32);
        prog.funs
            .push(new_stub_fun(fid, f, Some(mid), FunRole::Method));
        prog.machines[mid.0 as usize].funs.push(fid);
        prog.machines[mid.0 as usize]
            .fun_by_name
            .insert(f.name.name.clone(), fid);
        prog.index.record_def(SymbolRef::Fun(fid), f.name.span);
        ast_index.fun_ast.insert(
            fid,
            FunAstRef::MachineFun {
                file_idx,
                decl_idx,
                fun_idx,
            },
        );
        resolve_fun_header(fid, f, Some(mid), prog, diag)?;
    }

    // 4. Register all state stubs first (so `on e goto Target` can reference forward states).
    let mut state_spans: FxHashMap<SmolStr, Span> = FxHashMap::default();
    let mut ast_state_ids: Vec<Option<StateId>> = Vec::with_capacity(m.states.len());
    for st in &m.states {
        if !check_dup(&mut state_spans, &st.name, "state", diag)? {
            ast_state_ids.push(None);
            continue;
        }
        // Rule: `hot` and `cold` temperatures are only valid in `spec` / `scenario` monitors!
        if !is_monitor && st.temperature != Temperature::Warm {
            diag.report(
                Diagnostic::error(
                    st.span,
                    format!(
                        "state '{}' in regular machine '{}' cannot have hot/cold temperature (only spec/scenario monitors allow hot/cold states)",
                        st.name.as_str(),
                        m.name.as_str()
                    ),
                )
                .with_code(codes::E_INVALID_TEMPERATURE),
            )?;
        }
        let sid = StateId(prog.machines[mid.0 as usize].states.len() as u32);
        prog.machines[mid.0 as usize].states.push(HirState {
            id: sid,
            name: st.name.name.clone(),
            is_start: st.is_start,
            temperature: st.temperature,
            entry: None,
            exit: None,
            handlers: BTreeMap::new(),
            handler_order: Vec::new(),
            actions: Vec::new(),
            span: st.name.span,
        });
        prog.machines[mid.0 as usize]
            .state_by_name
            .insert(st.name.name.clone(), sid);
        // The unnamed state has the place of the machine's name, which is not its own.
        if !st.is_unnamed {
            prog.index
                .record_def(SymbolRef::State(mid, sid), st.name.span);
        }
        ast_state_ids.push(Some(sid));
    }

    // 5. Populate state items (entry/exit/defer/ignore/on-do/on-goto).
    for (state_idx, st) in m.states.iter().enumerate() {
        let Some(sid) = ast_state_ids[state_idx] else {
            continue;
        };
        for (item_idx, item) in st.items.iter().enumerate() {
            match item {
                StateItem::Action(action) => {
                    if is_monitor {
                        diag.report(
                            Diagnostic::error(
                                action.span,
                                "a spec has no actions: it only reacts to the events that it \
                                 observes",
                            )
                            .with_code(codes::E_SPEC_PURITY),
                        )?;
                        continue;
                    }
                    let state = &prog.machines[mid.0 as usize].states[sid.0 as usize];
                    let same_name = |a: &&HirAction| a.name == action.name.name;
                    if let Some(first) = state.actions.iter().find(same_name) {
                        diag.report(
                            Diagnostic::error(
                                action.name.span,
                                format!(
                                    "state '{}' has two actions named '{}'",
                                    st.name.as_str(),
                                    action.name.as_str()
                                ),
                            )
                            .with_code(codes::E_DUP_HANDLER)
                            .with_secondary(first.span, "the first one is here"),
                        )?;
                        continue;
                    }
                    let when = action.when.as_ref().map(|cond| {
                        add_anon_fun(
                            mid,
                            FunRole::ActionCondition,
                            Vec::new(),
                            PType::Bool,
                            cond.span(),
                            FunAstRef::ActionCondition {
                                file_idx,
                                decl_idx,
                                state_idx,
                                item_idx,
                            },
                            prog,
                            ast_index,
                        )
                    });
                    let body = add_anon_fun(
                        mid,
                        FunRole::ActionBody,
                        Vec::new(),
                        PType::Null,
                        action.handler.span,
                        FunAstRef::ActionBody {
                            file_idx,
                            decl_idx,
                            state_idx,
                            item_idx,
                        },
                        prog,
                        ast_index,
                    );
                    let state = &mut prog.machines[mid.0 as usize].states[sid.0 as usize];
                    state.actions.push(HirAction {
                        name: action.name.name.clone(),
                        is_fair: action.is_fair,
                        when,
                        body,
                        span: action.name.span,
                    });
                }
                StateItem::Entry(href, sp) => {
                    if prog.machines[mid.0 as usize].states[sid.0 as usize]
                        .entry
                        .is_some()
                    {
                        diag.report(
                            Diagnostic::error(
                                *sp,
                                format!("duplicate entry handler in state '{}'", st.name.as_str()),
                            )
                            .with_code(codes::E_DUP_HANDLER),
                        )?;
                        continue;
                    }
                    let fid = resolve_handler_ref(
                        mid,
                        href,
                        &[],
                        FunRole::EntryHandler,
                        FunAstRef::AnonEntry {
                            file_idx,
                            decl_idx,
                            state_idx,
                            item_idx,
                        },
                        prog,
                        ast_index,
                        diag,
                    )?;
                    prog.machines[mid.0 as usize].states[sid.0 as usize].entry = fid;
                }
                StateItem::Exit(href, sp) => {
                    if prog.machines[mid.0 as usize].states[sid.0 as usize]
                        .exit
                        .is_some()
                    {
                        diag.report(
                            Diagnostic::error(
                                *sp,
                                format!("duplicate exit handler in state '{}'", st.name.as_str()),
                            )
                            .with_code(codes::E_DUP_HANDLER),
                        )?;
                        continue;
                    }
                    let fid = resolve_handler_ref(
                        mid,
                        href,
                        &[],
                        FunRole::ExitHandler,
                        FunAstRef::AnonExit {
                            file_idx,
                            decl_idx,
                            state_idx,
                            item_idx,
                        },
                        prog,
                        ast_index,
                        diag,
                    )?;
                    // Exit handlers cannot take parameters.
                    if let Some(fid) = fid
                        && !prog.funs[fid.0 as usize].params.is_empty()
                    {
                        diag.report(
                            Diagnostic::error(*sp, "exit handler cannot take parameters")
                                .with_code(codes::E_INVALID_HANDLER_SIG),
                        )?;
                    }
                    prog.machines[mid.0 as usize].states[sid.0 as usize].exit = fid;
                }
                StateItem::Defer(evs, sp) => {
                    if is_monitor {
                        diag.report(
                            Diagnostic::error(
                                *sp,
                                format!(
                                    "defer is not allowed in spec/scenario monitor '{}'",
                                    m.name.as_str()
                                ),
                            )
                            .with_code(codes::E_SPEC_PURITY),
                        )?;
                    }
                    for er in evs {
                        if is_idle(er, prog) {
                            let text = format!("cannot defer '{}' event", er.name());
                            diag.report(
                                Diagnostic::error(er.span(), text)
                                    .with_code(codes::E_INVALID_HANDLER_SIG),
                            )?;
                            continue;
                        }
                        if let Some(eid) = resolve_event_ref(er, prog, true, diag)? {
                            insert_state_action(
                                prog,
                                mid,
                                sid,
                                eid,
                                HirStateAction::Defer(*sp),
                                er.span(),
                                diag,
                            )?;
                        }
                    }
                }
                StateItem::Ignore(evs, sp) => {
                    for er in evs {
                        if is_idle(er, prog) {
                            let text = format!("cannot ignore '{}' event", er.name());
                            diag.report(
                                Diagnostic::error(er.span(), text)
                                    .with_code(codes::E_INVALID_HANDLER_SIG),
                            )?;
                            continue;
                        }
                        if is_monitor && matches!(er, EventRef::Halt(_)) {
                            diag.report(
                                Diagnostic::error(
                                    er.span(),
                                    "spec/scenario monitor cannot ignore 'halt' event",
                                )
                                .with_code(codes::E_SPEC_PURITY),
                            )?;
                            continue;
                        }
                        if let Some(eid) = resolve_event_ref(er, prog, true, diag)? {
                            insert_state_action(
                                prog,
                                mid,
                                sid,
                                eid,
                                HirStateAction::Ignore(*sp),
                                er.span(),
                                diag,
                            )?;
                        }
                    }
                }
                StateItem::OnDo {
                    events,
                    handler,
                    span,
                } => {
                    let fid = resolve_handler_ref(
                        mid,
                        handler,
                        events,
                        FunRole::EventHandler,
                        FunAstRef::AnonOnDo {
                            file_idx,
                            decl_idx,
                            state_idx,
                            item_idx,
                        },
                        prog,
                        ast_index,
                        diag,
                    )?;
                    for er in events {
                        if is_monitor && (is_idle(er, prog) || matches!(er, EventRef::Halt(_))) {
                            diag.report(
                                Diagnostic::error(
                                    er.span(),
                                    "spec/scenario monitor cannot handle 'idle', 'null' or 'halt' event",
                                )
                                .with_code(codes::E_SPEC_PURITY),
                            )?;
                            continue;
                        }
                        if let Some(eid) = resolve_event_ref(er, prog, true, diag)?
                            && let Some(fid) = fid
                        {
                            insert_state_action(
                                prog,
                                mid,
                                sid,
                                eid,
                                HirStateAction::Do {
                                    handler: fid,
                                    span: *span,
                                },
                                er.span(),
                                diag,
                            )?;
                        }
                    }
                }
                StateItem::OnGoto {
                    events,
                    target,
                    handler,
                    span,
                } => {
                    let target_sid = if let Some(&tsid) = prog.machines[mid.0 as usize]
                        .state_by_name
                        .get(&target.name)
                    {
                        prog.index
                            .record_ref(SymbolRef::State(mid, tsid), target.span);
                        Some(tsid)
                    } else {
                        diag.report(crate::with_did_you_mean(
                            Diagnostic::error(
                                target.span,
                                format!(
                                    "undefined target state '{}' in machine '{}'",
                                    target.as_str(),
                                    m.name.as_str()
                                ),
                            )
                            .with_code(codes::E_UNDEF_STATE),
                            target.as_str(),
                            prog.machines[mid.0 as usize]
                                .state_by_name
                                .keys()
                                .map(SmolStr::as_str),
                        ))?;
                        None
                    };
                    let trans_fid = if let Some(href) = handler {
                        resolve_handler_ref(
                            mid,
                            href,
                            events,
                            FunRole::TransitionFunction,
                            FunAstRef::AnonOnGoto {
                                file_idx,
                                decl_idx,
                                state_idx,
                                item_idx,
                            },
                            prog,
                            ast_index,
                            diag,
                        )?
                    } else {
                        None
                    };
                    for er in events {
                        if is_monitor && (is_idle(er, prog) || matches!(er, EventRef::Halt(_))) {
                            diag.report(
                                Diagnostic::error(
                                    er.span(),
                                    "spec/scenario monitor cannot handle 'idle', 'null' or 'halt' event",
                                )
                                .with_code(codes::E_SPEC_PURITY),
                            )?;
                            continue;
                        }
                        if let Some(eid) = resolve_event_ref(er, prog, true, diag)?
                            && let Some(tsid) = target_sid
                        {
                            insert_state_action(
                                prog,
                                mid,
                                sid,
                                eid,
                                HirStateAction::Goto {
                                    target: tsid,
                                    transition_fn: trans_fid,
                                    span: *span,
                                },
                                er.span(),
                                diag,
                            )?;
                        }
                    }
                }
            }
        }
    }

    Ok(())
}

/// The type of `(x: T)` or `(x)` in a handler for `events`. There are no events for `entry`.
pub(crate) fn handler_param_type(
    param: &HandlerParam,
    events: &[EventRef],
    prog: &mut Program,
    diag: &mut DiagnosticBag,
) -> Result<PType, StrictAbort> {
    if let Some(ty) = &param.ty {
        return resolve_type_expr(ty, prog, diag);
    }
    let name = param.name.as_str();
    let mut known: Option<(SmolStr, PType)> = None;
    for event in events {
        let payload = match event {
            event if is_idle(event, prog) => PType::Null,
            EventRef::Named(id) => {
                let Some(&eid) = prog.event_by_name.get(&prog.full_name(id)) else {
                    // Reported with the handler.
                    return Ok(PType::Error);
                };
                prog.events[eid.0 as usize].payload.clone()
            }
            EventRef::Null(_) | EventRef::Halt(_) => PType::Null,
        };
        let problem = match &known {
            _ if payload.is_error() => return Ok(PType::Error),
            _ if payload == PType::Null => format!("'{}' has no payload", event.name()),
            Some((first, ty)) if !is_same_type(ty, &payload, prog) => format!(
                "'{first}' and '{}' have different payloads, so '{name}' needs a type: `({name}: any)`",
                event.name()
            ),
            _ => {
                known.get_or_insert((event.name().into(), payload));
                continue;
            }
        };
        diag.report(
            Diagnostic::error(param.span, problem).with_code(codes::E_INVALID_HANDLER_SIG),
        )?;
        return Ok(PType::Error);
    }
    match known {
        Some((_, ty)) => Ok(ty),
        None => {
            let message = format!("'{name}' needs a type: `entry ({name}: T)`");
            diag.report(
                Diagnostic::error(param.span, message).with_code(codes::E_INVALID_HANDLER_SIG),
            )?;
            Ok(PType::Error)
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn resolve_handler_ref(
    mid: MachineId,
    href: &HandlerRef,
    events: &[EventRef],
    role: FunRole,
    anon_ref: FunAstRef,
    prog: &mut Program,
    ast_index: &mut AstIndex,
    diag: &mut DiagnosticBag,
) -> Result<Option<FunId>, StrictAbort> {
    match href {
        HandlerRef::Named(id) => {
            if let Some(&fid) = prog.machines[mid.0 as usize].fun_by_name.get(&id.name) {
                prog.index.record_ref(SymbolRef::Fun(fid), id.span);
                // Mark transition/exit roles so capability checking applies to named handlers too.
                if matches!(role, FunRole::ExitHandler | FunRole::TransitionFunction) {
                    prog.funs[fid.0 as usize].role = role;
                }
                Ok(Some(fid))
            } else if let Some(&gfid) = prog.global_fun_by_name.get(&prog.full_name(id)) {
                prog.index.record_ref(SymbolRef::Fun(gfid), id.span);
                // Pass 2 MachineChecker validates no static/foreign handlers (or report here).
                Ok(Some(gfid))
            } else {
                let fun_cands = prog.machines[mid.0 as usize]
                    .fun_by_name
                    .keys()
                    .chain(prog.global_fun_by_name.keys())
                    .map(SmolStr::as_str);
                diag.report(crate::with_did_you_mean(
                    Diagnostic::error(
                        id.span,
                        format!("undefined handler function '{}'", id.as_str()),
                    )
                    .with_code(codes::E_UNDEF_FUN),
                    id.as_str(),
                    fun_cands,
                ))?;
                Ok(None)
            }
        }
        HandlerRef::Anon(anon) => {
            let mut params = Vec::new();
            if let Some(p) = &anon.param {
                let _ = check_global_param_collision(&p.name, "parameter", prog, diag)?;
                let ty = handler_param_type(p, events, prog, diag)?;
                let vid = alloc_var(
                    prog,
                    p.name.name.clone(),
                    ty,
                    false,
                    VarRole::Param,
                    Some(mid),
                    p.name.span,
                );
                params.push(vid);
            }
            Ok(Some(add_anon_fun(
                mid,
                role,
                params,
                PType::Null,
                anon.span,
                anon_ref,
                prog,
                ast_index,
            )))
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn add_anon_fun(
    mid: MachineId,
    role: FunRole,
    params: Vec<VarId>,
    ret: PType,
    span: Span,
    ast_ref: FunAstRef,
    prog: &mut Program,
    ast_index: &mut AstIndex,
) -> FunId {
    let fid = FunId(prog.funs.len() as u32);
    prog.funs.push(HirFun {
        id: fid,
        name: SmolStr::new(format!("__anon_{}", fid.0)),
        owner: Some(mid),
        role,
        is_anon: true,
        is_foreign: false,
        params,
        ret,
        ret_var: None,
        declared_creates: None,
        creates: BTreeSet::new(),
        locals: Vec::new(),
        body: Vec::new(),
        requires: Vec::new(),
        ensures: Vec::new(),
        caps: Default::default(),
        callees: Vec::new(),
        span,
    });
    prog.machines[mid.0 as usize].funs.push(fid);
    ast_index.fun_ast.insert(fid, ast_ref);
    fid
}

fn insert_state_action(
    prog: &mut Program,
    mid: MachineId,
    sid: StateId,
    eid: EventId,
    action: HirStateAction,
    span: Span,
    diag: &mut DiagnosticBag,
) -> Result<(), StrictAbort> {
    let st = &mut prog.machines[mid.0 as usize].states[sid.0 as usize];
    if st.handlers.contains_key(&eid) {
        let st_name = st.name.clone();
        let ev_name = prog.handled_name(eid);
        diag.report(
            Diagnostic::error(
                span,
                format!("duplicate handler for event '{ev_name}' in state '{st_name}'"),
            )
            .with_code(codes::E_DUP_HANDLER),
        )?;
        return Ok(());
    }
    st.handlers.insert(eid, action);
    st.handler_order.push(eid);
    Ok(())
}

/// The `when` condition of an action.
pub fn lookup_action_condition(files: &[ProgramFile], r: FunAstRef) -> Option<&ast::Expr> {
    let FunAstRef::ActionCondition {
        file_idx,
        decl_idx,
        state_idx,
        item_idx,
    } = r
    else {
        return None;
    };
    if let TopDecl::Machine(m) = &files[file_idx].decls[decl_idx]
        && let StateItem::Action(action) = &m.states[state_idx].items[item_idx]
    {
        action.when.as_ref()
    } else {
        None
    }
}

/// Utility to look up a `FunBody` from `AstIndex` for Pass 2.
pub fn lookup_fun_body(files: &[ProgramFile], r: FunAstRef) -> Option<&ast::FunBody> {
    match r {
        FunAstRef::ActionCondition { .. } => None,
        FunAstRef::ActionBody {
            file_idx,
            decl_idx,
            state_idx,
            item_idx,
        } => {
            if let TopDecl::Machine(m) = &files[file_idx].decls[decl_idx]
                && let StateItem::Action(action) = &m.states[state_idx].items[item_idx]
            {
                Some(&action.handler.body)
            } else {
                None
            }
        }
        FunAstRef::GlobalFun { file_idx, decl_idx } => {
            if let TopDecl::Fun(f) = &files[file_idx].decls[decl_idx] {
                f.body.as_ref()
            } else {
                None
            }
        }
        FunAstRef::MachineFun {
            file_idx,
            decl_idx,
            fun_idx,
        } => {
            if let TopDecl::Machine(m) = &files[file_idx].decls[decl_idx] {
                m.funs[fun_idx].body.as_ref()
            } else {
                None
            }
        }
        FunAstRef::AnonEntry {
            file_idx,
            decl_idx,
            state_idx,
            item_idx,
        } => {
            if let TopDecl::Machine(m) = &files[file_idx].decls[decl_idx]
                && let StateItem::Entry(HandlerRef::Anon(a), _) =
                    &m.states[state_idx].items[item_idx]
            {
                Some(&a.body)
            } else {
                None
            }
        }
        FunAstRef::AnonExit {
            file_idx,
            decl_idx,
            state_idx,
            item_idx,
        } => {
            if let TopDecl::Machine(m) = &files[file_idx].decls[decl_idx]
                && let StateItem::Exit(HandlerRef::Anon(a), _) =
                    &m.states[state_idx].items[item_idx]
            {
                Some(&a.body)
            } else {
                None
            }
        }
        FunAstRef::AnonOnDo {
            file_idx,
            decl_idx,
            state_idx,
            item_idx,
        } => {
            if let TopDecl::Machine(m) = &files[file_idx].decls[decl_idx]
                && let StateItem::OnDo {
                    handler: HandlerRef::Anon(a),
                    ..
                } = &m.states[state_idx].items[item_idx]
            {
                Some(&a.body)
            } else {
                None
            }
        }
        FunAstRef::AnonOnGoto {
            file_idx,
            decl_idx,
            state_idx,
            item_idx,
        } => {
            if let TopDecl::Machine(m) = &files[file_idx].decls[decl_idx]
                && let StateItem::OnGoto {
                    handler: Some(HandlerRef::Anon(a)),
                    ..
                } = &m.states[state_idx].items[item_idx]
            {
                Some(&a.body)
            } else {
                None
            }
        }
    }
}
