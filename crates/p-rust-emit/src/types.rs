//! P -> Rust type lowering, keyword sanitization, deterministic named-tuple synthesis,
//! and `types.rs` emission (domain structs, enums, `Event`, `Effect`, `MachineId`, `StepError`,
//! `PDisplay`/`p_format`, and optional `#[cfg(feature = "p-observe")]` JSON decoders).

use std::collections::{BTreeMap, BTreeSet};

use p_ir::CoreProgram;
use p_ir::p_sema::hir::{
    ConstVal, EVENT_HALT, EVENT_NULL, EnumId, EventId, FunId, HirExpr, HirExprKind, HirLValue,
    HirLValueKind, HirStmt, MachineId, PureId, StateId, VarId, VarRole,
};
use p_ir::p_sema::ty::PType;
use p_span::Span;
use smol_str::SmolStr;

use crate::expr::EmitLog;
use crate::writer::RustWriter;

/// Normalized structural key for Rust types.
///
/// `Machine`, `NamedMachine(_)`, `Interface(_)`, and `EventSet(_)` all normalize to
/// `NormType::MachineRef` (`MachineId`), so structurally identical named tuples share a
/// single Rust `struct` definition.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum NormType {
    Unit,
    Bool,
    Int,
    Float,
    String,
    Any,
    MachineRef,
    EventMsg,
    Enum(EnumId),
    Foreign(u32),
    Option(Box<NormType>),
    Seq(Box<NormType>),
    Set(Box<NormType>),
    Map(Box<NormType>, Box<NormType>),
    Tuple(Vec<NormType>),
    NamedTuple(Vec<(SmolStr, NormType)>),
}

#[derive(Debug, Clone)]
pub(crate) struct NamedTupleDef {
    pub(crate) name: String,
    /// `(original_p_name, rust_field_name, field_type)`
    pub(crate) fields: Vec<(SmolStr, String, NormType)>,
}

#[derive(Debug, Clone)]
pub(crate) struct EnumVariantMeta {
    pub(crate) orig_name: SmolStr,
    pub(crate) rust_name: String,
    pub(crate) value: i64,
}

#[derive(Debug, Clone)]
pub(crate) struct EnumMeta {
    pub(crate) orig_name: SmolStr,
    pub(crate) rust_name: String,
    pub(crate) variants: Vec<EnumVariantMeta>,
}

#[derive(Debug, Clone)]
pub(crate) struct EventMeta {
    pub(crate) orig_name: SmolStr,
    pub(crate) variant_name: String,
    pub(crate) payload: NormType,
    pub(crate) payload_ptype: PType,
    pub(crate) is_unit: bool,
    pub(crate) is_halt: bool,
    pub(crate) is_boxed: bool,
}

/// How `new I(...)` appears in the `NewMachine` enum.
#[derive(Debug, Clone)]
pub(crate) struct NewMachineMeta {
    pub(crate) orig_name: SmolStr,
    pub(crate) variant_name: String,
    pub(crate) payload_ptype: PType,
}

impl NewMachineMeta {
    pub(crate) fn is_unit(&self) -> bool {
        matches!(self.payload_ptype, PType::Null)
    }
}

const RESERVED_TYPE_NAMES: &[&str] = &[
    "MachineId",
    "Event",
    "Effect",
    "StepError",
    "StepFailure",
    "NewMachine",
    "Outbox",
    "BufferKind",
    "PFloat",
    "PAny",
    "PEnum",
    "PDisplay",
    "Default",
    "From",
    "Into",
    "TryFrom",
    "TryInto",
    "Clone",
    "Copy",
    "Debug",
    "Display",
    "PartialEq",
    "Eq",
    "PartialOrd",
    "Ord",
    "Hash",
    "Send",
    "Sync",
    "Sized",
    "Drop",
    "Fn",
    "FnMut",
    "FnOnce",
    "Iterator",
    "IntoIterator",
    "Ok",
    "Err",
    "Some",
    "None",
    "Option",
    "Result",
    "Vec",
    "String",
    "BTreeMap",
    "BTreeSet",
    "VecDeque",
    "Box",
    "p_format",
    "p_observe_decode",
];

/// Deterministic type & symbol registry shared across `types.rs`, `machines.rs`, and `monitors.rs`.
pub(crate) struct RustTypeRegistry {
    pub(crate) foreign_orig_names: Vec<SmolStr>,
    pub(crate) foreign_names: Vec<String>,
    pub(crate) enum_metas: Vec<EnumMeta>,
    /// Indexed by `EventId.0`; `None` for built-in `null` and stripped `ghost` events.
    pub(crate) event_metas: Vec<Option<EventMeta>>,
    /// Synthesized named-tuple structs in topological order (inner before outer).
    pub(crate) named_tuples: Vec<NamedTupleDef>,
    /// Type aliases for events or machine init payloads that share an identical named-tuple struct.
    pub(crate) payload_aliases: Vec<(String, String)>,
    tuple_to_name: BTreeMap<Vec<(SmolStr, NormType)>, String>,
    /// All positional tuple arities (`>= 1`) referenced in the program (minimum `1..=6`).
    pub(crate) tuple_arities: BTreeSet<usize>,
    pub(crate) machine_names: BTreeMap<MachineId, String>,
    /// `NewMachine` variant and constructor argument of every interface, by `InterfaceId.0`.
    pub(crate) new_machines: Vec<NewMachineMeta>,
    pub(crate) state_names: BTreeMap<(MachineId, StateId), String>,
    pub(crate) global_fun_names: BTreeMap<FunId, String>,
    pub(crate) pure_fun_names: BTreeMap<PureId, String>,
    pub(crate) global_param_names: BTreeMap<VarId, String>,
    pub(crate) global_param_defaults: BTreeMap<VarId, ConstVal>,
    used_type_names: BTreeSet<String>,
    next_record_id: usize,
}

impl RustTypeRegistry {
    pub(crate) fn build(core: &CoreProgram) -> Self {
        let mut used_type_names = BTreeSet::new();
        for &reserved in RESERVED_TYPE_NAMES {
            used_type_names.insert(reserved.to_string());
        }

        let mut tuple_arities = BTreeSet::new();
        for arity in 1..=6usize {
            tuple_arities.insert(arity);
        }

        let mut reg = Self {
            foreign_orig_names: Vec::with_capacity(core.foreign_types.len()),
            foreign_names: Vec::with_capacity(core.foreign_types.len()),
            enum_metas: Vec::with_capacity(core.enums.len()),
            event_metas: vec![None; core.events.len()],
            named_tuples: Vec::new(),
            payload_aliases: Vec::new(),
            tuple_to_name: BTreeMap::new(),
            tuple_arities,
            machine_names: BTreeMap::new(),
            new_machines: Vec::with_capacity(core.interfaces.len()),
            state_names: BTreeMap::new(),
            global_fun_names: BTreeMap::new(),
            pure_fun_names: BTreeMap::new(),
            global_param_names: BTreeMap::new(),
            global_param_defaults: BTreeMap::new(),
            used_type_names,
            next_record_id: 0,
        };

        // 1. Foreign types
        for ft in &core.foreign_types {
            let name = reg.claim_type_name(&to_upper_ident(ft));
            reg.foreign_orig_names.push(ft.clone());
            reg.foreign_names.push(name);
        }

        // 2. Enums
        for en in &core.enums {
            let rust_name = reg.claim_type_name(&to_upper_ident(&en.name));
            let mut used_variants = BTreeSet::new();
            let mut variants = Vec::with_capacity(en.elements.len());
            for (vname, val) in &en.elements {
                let mut rv = to_upper_ident(vname);
                if !used_variants.insert(rv.clone()) {
                    let mut i = 1usize;
                    loop {
                        let cand = format!("{rv}_{i}");
                        if used_variants.insert(cand.clone()) {
                            rv = cand;
                            break;
                        }
                        i += 1;
                    }
                }
                variants.push(EnumVariantMeta {
                    orig_name: vname.clone(),
                    rust_name: rv,
                    value: *val,
                });
            }
            reg.enum_metas.push(EnumMeta {
                orig_name: en.name.clone(),
                rust_name,
                variants,
            });
        }

        // 3. Machine & state names (deterministic order; reserve prelude + derived enum names)
        let mut used_machine_names = BTreeSet::new();
        for &reserved in RESERVED_TYPE_NAMES {
            used_machine_names.insert(reserved.to_string());
        }
        for m in &core.machines {
            let base = to_upper_ident(&m.name);
            let mut cand = base.clone();
            let mut idx = 1usize;
            let derived_names = |n: &str| -> Vec<String> {
                match m.kind {
                    p_ir::p_sema::MachineKind::Machine => {
                        let mut names = vec![
                            n.to_string(),
                            format!("{n}State"),
                            format!("{n}Goto"),
                            format!("{n}Flow"),
                        ];
                        if m.states.iter().any(|st| !st.actions.is_empty()) {
                            names.push(format!("{n}Action"));
                        }
                        names
                    }
                    _ => vec![
                        format!("{n}Monitor"),
                        format!("{n}State"),
                        format!("{n}MonitorGoto"),
                        format!("{n}MonitorFlow"),
                    ],
                }
            };
            while derived_names(&cand)
                .iter()
                .any(|d| used_machine_names.contains(d))
            {
                cand = format!("{base}_{idx}");
                idx += 1;
            }
            for d in derived_names(&cand) {
                used_machine_names.insert(d);
            }
            reg.machine_names.insert(m.id, cand);

            let mut used_state_names = BTreeSet::new();
            for st in &m.states {
                let sbase = to_upper_ident(&st.name);
                let sname = claim_unique(&mut used_state_names, &sbase);
                reg.state_names.insert((m.id, st.id), sname);
            }
        }

        // 4. Global params (collect default values from first plan if available)
        if let Some(plan) = core.plans.first() {
            for (vid, val) in &plan.param_values {
                reg.global_param_defaults.insert(*vid, val.clone());
            }
        }
        let mut used_value_names = BTreeSet::new();
        for reserved in ["p_format", "p_observe_decode"] {
            used_value_names.insert(reserved.to_string());
        }
        for v in &core.vars {
            if v.role == VarRole::GlobalParam && !v.is_ghost {
                let base = format!("PARAM_{}", sanitize_ident(&v.name).to_ascii_uppercase());
                let gname = claim_unique(&mut used_value_names, &base);
                reg.global_param_names.insert(v.id, gname);
            }
        }

        // 5. Global & pure function names
        for &fid in &core.global_funs {
            if let Some(f) = core.funs.get(fid.0 as usize) {
                let base = format!("p_fn_{}", sanitize_ident(&f.name));
                let fname = claim_unique(&mut used_value_names, &base);
                reg.global_fun_names.insert(fid, fname);
            }
        }
        for p in &core.pures {
            let base = format!("p_pure_{}", sanitize_ident(&p.name));
            let pname = claim_unique(&mut used_value_names, &base);
            reg.pure_fun_names.insert(p.id, pname);
        }

        // 6. Events (skip built-in `null` and all `ghost` events; reserve `Null` and `Halt`)
        let mut used_event_variants = BTreeSet::new();
        used_event_variants.insert("Null".to_string());
        used_event_variants.insert("Halt".to_string());
        for ev in &core.events {
            if ev.id == EVENT_HALT {
                reg.event_metas[ev.id.0 as usize] = Some(EventMeta {
                    orig_name: ev.name.clone(),
                    variant_name: "Halt".to_string(),
                    payload: NormType::Unit,
                    payload_ptype: PType::Null,
                    is_unit: true,
                    is_halt: true,
                    is_boxed: false,
                });
                continue;
            }
            if ev.is_builtin || ev.is_ghost || ev.id == EVENT_NULL {
                continue;
            }
            let base_variant = to_upper_ident(&ev.name);
            let variant_name = claim_unique(&mut used_event_variants, &base_variant);
            let is_unit = matches!(ev.payload, PType::Null);
            let payload_norm = if is_unit {
                NormType::Unit
            } else {
                let hint = format!("{variant_name}Payload");
                reg.collect_type(core, &ev.payload, Some(&hint));
                normalize_type(&ev.payload)
            };
            let is_boxed = !is_unit && norm_directly_contains_event(&payload_norm);
            reg.event_metas[ev.id.0 as usize] = Some(EventMeta {
                orig_name: ev.name.clone(),
                variant_name,
                payload: payload_norm,
                payload_ptype: ev.payload.clone(),
                is_unit,
                is_halt: false,
                is_boxed,
            });
        }

        // 7. Collect named tuples from machine start-state init payloads, fields, functions, handlers, pures.
        for m in &core.machines {
            if let Some(start_sid) = m.start_state.or_else(|| m.states.first().map(|s| s.id))
                && let Some(st) = m.states.iter().find(|s| s.id == start_sid)
                && let Some(entry_fid) = st.entry
                && let Some(efun) = core.funs.get(entry_fid.0 as usize)
                && let Some(&pvid) = efun.params.first()
                && let Some(pv) = core.vars.get(pvid.0 as usize)
                && !pv.is_ghost
                && !matches!(pv.ty, PType::Null)
            {
                let hint = format!("{}InitPayload", reg.machine_names[&m.id]);
                reg.collect_type(core, &pv.ty, Some(&hint));
            }
            if m.param_count > 0 {
                let hint = format!("{}InitPayload", reg.machine_names[&m.id]);
                reg.collect_type(core, &m.payload, Some(&hint));
            }
            for &vid in &m.fields {
                if let Some(v) = core.vars.get(vid.0 as usize)
                    && !v.is_ghost
                {
                    let hint = format!(
                        "{}{}Record",
                        reg.machine_names[&m.id],
                        to_upper_ident(&v.name)
                    );
                    reg.collect_type(core, &v.ty, Some(&hint));
                    if let Some(init) = &v.init {
                        reg.collect_expr(core, init);
                    }
                }
            }
            for &fid in &m.funs {
                reg.collect_fun(core, fid);
            }
            for st in &m.states {
                (st.entry.into_iter())
                    .chain(st.exit)
                    .chain(st.actions.iter().flat_map(|a| a.code()))
                    .for_each(|f| reg.collect_fun(core, f));
                for (eid, act) in &st.handlers {
                    if core.events.get(eid.0 as usize).is_some_and(|e| e.is_ghost) {
                        continue;
                    }
                    match act {
                        p_ir::p_sema::hir::HirStateAction::Do { handler, .. } => {
                            reg.collect_fun(core, *handler);
                        }
                        p_ir::p_sema::hir::HirStateAction::Goto {
                            transition_fn: Some(tf),
                            ..
                        } => {
                            reg.collect_fun(core, *tf);
                        }
                        _ => {}
                    }
                }
            }
        }

        let mut used_new_variants = BTreeSet::new();
        for iface in &core.interfaces {
            reg.collect_type(core, &iface.payload, None);
            reg.new_machines.push(NewMachineMeta {
                orig_name: iface.name.clone(),
                variant_name: claim_unique(&mut used_new_variants, &to_upper_ident(&iface.name)),
                payload_ptype: iface.payload.clone(),
            });
        }

        for &fid in &core.global_funs {
            reg.collect_fun(core, fid);
        }

        for p in &core.pures {
            if let Some(body) = &p.body
                && crate::expr::expr_uses_ghost_or_verif(core, body)
            {
                continue;
            }
            for &vid in &p.params {
                if let Some(v) = core.vars.get(vid.0 as usize) {
                    reg.collect_type(core, &v.ty, None);
                }
            }
            reg.collect_type(core, &p.ret, None);
            if let Some(body) = &p.body {
                reg.collect_expr(core, body);
            }
        }

        reg
    }

    fn collect_fun(&mut self, core: &CoreProgram, fid: FunId) {
        let Some(f) = core.funs.get(fid.0 as usize) else {
            return;
        };
        for &vid in &f.params {
            if let Some(v) = core.vars.get(vid.0 as usize)
                && !v.is_ghost
            {
                self.collect_type(core, &v.ty, None);
            }
        }
        if let Some(rv) = f.ret_var
            && let Some(v) = core.vars.get(rv.0 as usize)
            && !v.is_ghost
        {
            self.collect_type(core, &v.ty, None);
        }
        for &vid in &f.locals {
            if let Some(v) = core.vars.get(vid.0 as usize)
                && !v.is_ghost
            {
                self.collect_type(core, &v.ty, None);
            }
        }
        self.collect_type(core, &f.ret, None);
        for stmt in &f.body {
            self.collect_stmt(core, stmt);
        }
    }

    fn collect_stmt(&mut self, core: &CoreProgram, stmt: &HirStmt) {
        match stmt {
            HirStmt::Block(ss, _) => {
                for s in ss {
                    self.collect_stmt(core, s);
                }
            }
            HirStmt::Assert { cond, msg, .. } | HirStmt::Assume { cond, msg, .. } => {
                if crate::expr::expr_uses_ghost_or_verif(core, cond) {
                    return;
                }
                self.collect_expr(core, cond);
                if let Some(m) = msg
                    && !crate::expr::expr_uses_ghost_or_verif(core, m)
                {
                    self.collect_expr(core, m);
                }
            }
            HirStmt::Print { msg, .. } => self.collect_expr(core, msg),
            HirStmt::Return { value: Some(v), .. } => self.collect_expr(core, v),
            HirStmt::Assign { lhs, rhs, .. } => {
                if !lvalue_is_ghost(core, lhs) {
                    self.collect_lvalue(core, lhs);
                    self.collect_expr(core, rhs);
                }
            }
            HirStmt::Insert {
                lhs, index, value, ..
            } => {
                if !lvalue_is_ghost(core, lhs) {
                    self.collect_lvalue(core, lhs);
                    self.collect_expr(core, index);
                    self.collect_expr(core, value);
                }
            }
            HirStmt::Add { lhs, value, .. } => {
                if !lvalue_is_ghost(core, lhs) {
                    self.collect_lvalue(core, lhs);
                    self.collect_expr(core, value);
                }
            }
            HirStmt::Remove { lhs, key, .. } => {
                if !lvalue_is_ghost(core, lhs) {
                    self.collect_lvalue(core, lhs);
                    self.collect_expr(core, key);
                }
            }
            HirStmt::While { cond, body, .. } => {
                self.collect_expr(core, cond);
                self.collect_stmt(core, body);
            }
            HirStmt::Foreach {
                item,
                collection,
                body,
                ..
            } => {
                if core.vars.get(item.0 as usize).is_some_and(|v| v.is_ghost) {
                    return;
                }
                self.collect_expr(core, collection);
                self.collect_stmt(core, body);
            }
            HirStmt::If {
                cond,
                then_branch,
                else_branch,
                ..
            } => {
                self.collect_expr(core, cond);
                self.collect_stmt(core, then_branch);
                if let Some(eb) = else_branch {
                    self.collect_stmt(core, eb);
                }
            }
            HirStmt::Ctor { args, .. }
            | HirStmt::FunCall { args, .. }
            | HirStmt::Goto { args, .. } => {
                for a in args {
                    self.collect_expr(core, a);
                }
            }
            HirStmt::Raise { event, args, .. } => {
                self.collect_expr(core, event);
                for a in args {
                    self.collect_expr(core, a);
                }
            }
            HirStmt::Send {
                is_ghost,
                target,
                event,
                args,
                ..
            } => {
                if *is_ghost || event_expr_is_ghost(core, event) {
                    return;
                }
                self.collect_expr(core, target);
                self.collect_expr(core, event);
                for a in args {
                    self.collect_expr(core, a);
                }
            }
            HirStmt::Announce {
                is_ghost,
                event,
                args,
                ..
            } => {
                if *is_ghost || event_expr_is_ghost(core, event) {
                    return;
                }
                self.collect_expr(core, event);
                for a in args {
                    self.collect_expr(core, a);
                }
            }
            HirStmt::Receive { cases, .. } => {
                for c in cases {
                    self.collect_fun(core, c.handler);
                }
            }
            HirStmt::Return { value: None, .. }
            | HirStmt::Break(_)
            | HirStmt::Continue(_)
            | HirStmt::Empty(_)
            | HirStmt::Error(_) => {}
        }
    }

    fn collect_lvalue(&mut self, core: &CoreProgram, lv: &HirLValue) {
        self.collect_type(core, &lv.ty, None);
        match &lv.kind {
            HirLValueKind::Index(base, idx) => {
                self.collect_lvalue(core, base);
                self.collect_expr(core, idx);
            }
            HirLValueKind::NamedField(base, _, _) | HirLValueKind::TupleIndex(base, _) => {
                self.collect_lvalue(core, base);
            }
            HirLValueKind::Var(_) | HirLValueKind::Error => {}
        }
    }

    fn collect_expr(&mut self, core: &CoreProgram, e: &HirExpr) {
        self.collect_type(core, &e.ty, None);
        match &e.kind {
            HirExprKind::Default(ty) => self.collect_type(core, ty, None),
            HirExprKind::Cast { expr, target, .. } => {
                self.collect_expr(core, expr);
                self.collect_type(core, target, None);
            }
            HirExprKind::Unary { expr, .. }
            | HirExprKind::FieldAccess { base: expr, .. }
            | HirExprKind::TupleAccess { base: expr, .. }
            | HirExprKind::Keys(expr)
            | HirExprKind::Values(expr)
            | HirExprKind::Sizeof(expr) => self.collect_expr(core, expr),
            HirExprKind::Binary { lhs, rhs, .. }
            | HirExprKind::Index {
                base: lhs,
                index: rhs,
            } => {
                self.collect_expr(core, lhs);
                self.collect_expr(core, rhs);
            }
            HirExprKind::Tuple(es)
            | HirExprKind::Format { args: es, .. }
            | HirExprKind::Collection { args: es, .. }
            | HirExprKind::If(es)
            | HirExprKind::New { args: es, .. }
            | HirExprKind::Call { args: es, .. }
            | HirExprKind::PureCall { args: es, .. } => {
                for x in es {
                    self.collect_expr(core, x);
                }
            }
            HirExprKind::NamedTuple(fs) => {
                for (_, x) in fs {
                    self.collect_expr(core, x);
                }
            }
            HirExprKind::Choose(Some(x)) => self.collect_expr(core, x),
            _ => {}
        }
    }

    fn collect_type(&mut self, _core: &CoreProgram, ty: &PType, name_hint: Option<&str>) {
        let norm = normalize_type(ty);
        self.register_norm(&norm, name_hint);
    }

    fn register_norm(&mut self, norm: &NormType, name_hint: Option<&str>) {
        match norm {
            NormType::Option(inner) | NormType::Seq(inner) | NormType::Set(inner) => {
                self.register_norm(inner, None);
            }
            NormType::Map(k, v) => {
                self.register_norm(k, None);
                self.register_norm(v, None);
            }
            NormType::Tuple(ts) => {
                if !ts.is_empty() {
                    self.tuple_arities.insert(ts.len());
                }
                for t in ts {
                    self.register_norm(t, None);
                }
            }
            NormType::NamedTuple(fields) => {
                // Post-order: register inner named tuples first.
                for (_, fty) in fields {
                    self.register_norm(fty, None);
                }
                if let Some(existing) = self.tuple_to_name.get(fields).cloned() {
                    if let Some(hint) = name_hint {
                        let clean = to_upper_ident(hint);
                        if clean != existing && self.used_type_names.insert(clean.clone()) {
                            self.payload_aliases.push((clean, existing));
                        }
                    }
                } else {
                    let chosen = self.alloc_record_name(name_hint);
                    let mut used_fnames = BTreeSet::new();
                    let rust_fields = fields
                        .iter()
                        .map(|(orig, fty)| {
                            let rf = claim_unique(&mut used_fnames, &sanitize_ident(orig));
                            (orig.clone(), rf, fty.clone())
                        })
                        .collect();
                    self.tuple_to_name.insert(fields.clone(), chosen.clone());
                    self.named_tuples.push(NamedTupleDef {
                        name: chosen,
                        fields: rust_fields,
                    });
                }
            }
            _ => {}
        }
    }

    fn claim_type_name(&mut self, base: &str) -> String {
        claim_unique(&mut self.used_type_names, base)
    }

    fn alloc_record_name(&mut self, hint: Option<&str>) -> String {
        if let Some(h) = hint {
            let clean = to_upper_ident(h);
            if self.used_type_names.insert(clean.clone()) {
                return clean;
            }
        }
        loop {
            let cand = format!("PRecord{}", self.next_record_id);
            self.next_record_id += 1;
            if self.used_type_names.insert(cand.clone()) {
                return cand;
            }
        }
    }

    pub(crate) fn named_tuple_def(&self, ty: &PType) -> Option<&NamedTupleDef> {
        let NormType::NamedTuple(fields) = normalize_type(ty) else {
            return None;
        };
        self.named_tuple_def_norm(&fields)
    }

    pub(crate) fn named_tuple_def_norm(
        &self,
        fields: &[(SmolStr, NormType)],
    ) -> Option<&NamedTupleDef> {
        let name = self.tuple_to_name.get(fields)?;
        self.named_tuples.iter().find(|d| d.name == *name)
    }

    pub(crate) fn format_norm_type(&self, norm: &NormType, qualify: bool) -> String {
        let prefix = if qualify { "crate::types::" } else { "" };
        match norm {
            NormType::Unit => "()".to_string(),
            NormType::Bool => "bool".to_string(),
            NormType::Int => "i64".to_string(),
            NormType::Float => format!("{prefix}PFloat"),
            NormType::String => "String".to_string(),
            NormType::Any => format!("{prefix}PAny"),
            NormType::MachineRef => format!("{prefix}MachineId"),
            NormType::EventMsg => format!("{prefix}Event"),
            NormType::Enum(eid) => {
                let name = self
                    .enum_metas
                    .get(eid.0 as usize)
                    .map(|e| e.rust_name.as_str())
                    .unwrap_or("i64");
                format!("{prefix}{name}")
            }
            NormType::Foreign(fid) => {
                let name = self
                    .foreign_names
                    .get(*fid as usize)
                    .map(String::as_str)
                    .unwrap_or("String");
                format!("{prefix}{name}")
            }
            NormType::Option(inner) => {
                format!(
                    "std::option::Option<{}>",
                    self.format_norm_type(inner, qualify)
                )
            }
            NormType::Seq(inner) => {
                format!("std::vec::Vec<{}>", self.format_norm_type(inner, qualify))
            }
            NormType::Set(inner) => format!(
                "std::collections::BTreeSet<{}>",
                self.format_norm_type(inner, qualify)
            ),
            NormType::Map(k, v) => format!(
                "std::collections::BTreeMap<{}, {}>",
                self.format_norm_type(k, qualify),
                self.format_norm_type(v, qualify)
            ),
            NormType::Tuple(elems) => {
                if elems.is_empty() {
                    "()".to_string()
                } else if elems.len() == 1 {
                    format!("({},)", self.format_norm_type(&elems[0], qualify))
                } else {
                    let parts: Vec<String> = elems
                        .iter()
                        .map(|t| self.format_norm_type(t, qualify))
                        .collect();
                    format!("({})", parts.join(", "))
                }
            }
            NormType::NamedTuple(fields) => {
                if let Some(name) = self.tuple_to_name.get(fields) {
                    format!("{prefix}{name}")
                } else {
                    "()".to_string()
                }
            }
        }
    }

    pub(crate) fn format_ptype(&self, ty: &PType, qualify: bool) -> String {
        self.format_norm_type(&normalize_type(ty), qualify)
    }

    pub(crate) fn is_copy_norm(&self, norm: &NormType) -> bool {
        match norm {
            NormType::Unit
            | NormType::Bool
            | NormType::Int
            | NormType::Float
            | NormType::MachineRef
            | NormType::Enum(_) => true,
            NormType::Option(inner) => self.is_copy_norm(inner),
            NormType::Tuple(ts) => ts.iter().all(|t| self.is_copy_norm(t)),
            _ => false,
        }
    }

    pub(crate) fn is_copy_ptype(&self, ty: &PType) -> bool {
        self.is_copy_norm(&normalize_type(ty))
    }

    pub(crate) fn default_expr_norm(&self, norm: &NormType, qualify: bool) -> String {
        let prefix = if qualify { "crate::types::" } else { "" };
        match norm {
            NormType::Unit => "()".to_string(),
            NormType::Bool => "false".to_string(),
            NormType::Int => "0i64".to_string(),
            NormType::Float => format!("{prefix}PFloat(0.0_f64)"),
            NormType::String => "String::new()".to_string(),
            NormType::Any => format!("{prefix}PAny::Null"),
            NormType::MachineRef => format!("{prefix}MachineId(0)"),
            NormType::EventMsg => format!("{prefix}Event::Null"),
            NormType::Enum(eid) => {
                if let Some(en) = self.enum_metas.get(eid.0 as usize) {
                    format!(
                        "<{prefix}{} as std::default::Default>::default()",
                        en.rust_name
                    )
                } else {
                    "0i64".to_string()
                }
            }
            NormType::Foreign(fid) => {
                if let Some(name) = self.foreign_names.get(*fid as usize) {
                    format!("<{prefix}{name} as std::default::Default>::default()")
                } else {
                    "String::new()".to_string()
                }
            }
            // With their element types, as `sizeof(default(seq[int]))` has nothing else to infer
            // them from.
            NormType::Option(t) => format!(
                "std::option::Option::<{}>::None",
                self.format_norm_type(t, qualify)
            ),
            NormType::Seq(t) => {
                format!(
                    "std::vec::Vec::<{}>::new()",
                    self.format_norm_type(t, qualify)
                )
            }
            NormType::Set(t) => format!(
                "std::collections::BTreeSet::<{}>::new()",
                self.format_norm_type(t, qualify)
            ),
            NormType::Map(k, v) => format!(
                "std::collections::BTreeMap::<{}, {}>::new()",
                self.format_norm_type(k, qualify),
                self.format_norm_type(v, qualify)
            ),
            NormType::Tuple(ts) => {
                if ts.is_empty() {
                    "()".to_string()
                } else if ts.len() == 1 {
                    format!("({},)", self.default_expr_norm(&ts[0], qualify))
                } else {
                    let parts: Vec<String> = ts
                        .iter()
                        .map(|t| self.default_expr_norm(t, qualify))
                        .collect();
                    format!("({})", parts.join(", "))
                }
            }
            NormType::NamedTuple(fs) => {
                if let Some(name) = self.tuple_to_name.get(fs) {
                    format!("<{prefix}{name} as std::default::Default>::default()")
                } else {
                    "()".to_string()
                }
            }
        }
    }

    pub(crate) fn default_expr(&self, ty: &PType, qualify: bool) -> String {
        self.default_expr_norm(&normalize_type(ty), qualify)
    }

    pub(crate) fn event_meta(&self, eid: EventId) -> Option<&EventMeta> {
        self.event_metas
            .get(eid.0 as usize)
            .and_then(|o| o.as_ref())
    }
}

pub(crate) fn normalize_type(ty: &PType) -> NormType {
    match ty {
        PType::Null | PType::Error => NormType::Unit,
        PType::Bool => NormType::Bool,
        PType::Int => NormType::Int,
        PType::Float => NormType::Float,
        PType::String => NormType::String,
        PType::Any | PType::Data => NormType::Any,
        PType::Machine | PType::NamedMachine(_) | PType::Interface(_) | PType::EventSet(_) => {
            NormType::MachineRef
        }
        PType::Event | PType::EventInstance(_) => NormType::EventMsg,
        PType::Enum(eid) => NormType::Enum(*eid),
        PType::Foreign(fid) => NormType::Foreign(fid.0),
        PType::Option(inner) => NormType::Option(Box::new(normalize_type(inner))),
        PType::Seq(inner) => NormType::Seq(Box::new(normalize_type(inner))),
        PType::Set(inner) => NormType::Set(Box::new(normalize_type(inner))),
        PType::Map(k, v) => NormType::Map(Box::new(normalize_type(k)), Box::new(normalize_type(v))),
        PType::Tuple(elems) => NormType::Tuple(elems.iter().map(normalize_type).collect()),
        PType::NamedTuple(fields) => NormType::NamedTuple(
            fields
                .iter()
                .map(|(n, t)| (n.clone(), normalize_type(t)))
                .collect(),
        ),
    }
}

fn norm_directly_contains_event(norm: &NormType) -> bool {
    match norm {
        NormType::EventMsg => true,
        NormType::Option(inner) => norm_directly_contains_event(inner),
        NormType::Tuple(ts) => ts.iter().any(norm_directly_contains_event),
        NormType::NamedTuple(fs) => fs.iter().any(|(_, t)| norm_directly_contains_event(t)),
        // Heap-allocated containers already break the recursive size cycle.
        NormType::Seq(_) | NormType::Set(_) | NormType::Map(_, _) => false,
        NormType::Unit
        | NormType::Bool
        | NormType::Int
        | NormType::Float
        | NormType::String
        | NormType::Any
        | NormType::MachineRef
        | NormType::Enum(_)
        | NormType::Foreign(_) => false,
    }
}

pub(crate) fn lvalue_is_ghost(core: &CoreProgram, lv: &HirLValue) -> bool {
    match &lv.kind {
        HirLValueKind::Var(vid) => core.vars.get(vid.0 as usize).is_some_and(|v| v.is_ghost),
        HirLValueKind::NamedField(base, _, _)
        | HirLValueKind::TupleIndex(base, _)
        | HirLValueKind::Index(base, _) => lvalue_is_ghost(core, base),
        HirLValueKind::Error => true,
    }
}

pub(crate) fn event_expr_is_ghost(core: &CoreProgram, expr: &HirExpr) -> bool {
    match &expr.kind {
        HirExprKind::EventRef(eid) => core.events.get(eid.0 as usize).is_some_and(|e| e.is_ghost),
        _ => false,
    }
}

pub(crate) fn emit_types_rs(
    core: &CoreProgram,
    reg: &RustTypeRegistry,
    log: &mut EmitLog,
) -> String {
    let mut w = RustWriter::new();
    w.writeln(
        "//! Shared P domain types, enums, `Event`, Sans-I/O `Effect`, `StepError`, and helpers.",
    );
    w.blank();
    w.writeln("use std::collections::{BTreeMap, BTreeSet};");
    w.writeln("use std::fmt;");
    w.blank();

    // MachineId
    w.writeln("/// A machine reference. The host chooses the ids; 0 is `null`.");
    w.writeln("#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]");
    w.writeln("pub struct MachineId(pub u64);");
    w.blank();
    w.block("impl fmt::Display for MachineId", |w| {
        w.block(
            "fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result",
            |w| {
                w.writeln("if self.0 == 0 { write!(f, \"null\") } else { write!(f, \"machine({})\", self.0) }");
            },
        );
    });
    w.blank();

    // PFloat (canonicalized IEEE-754 f64 with total Eq + Ord + Hash matching p-vm)
    emit_pfloat(&mut w);

    // PAny (full structural dynamic value with Eq + Ord + Hash)
    emit_pany(&mut w, reg);

    // StepError
    w.writeln("/// Error returned by Sans-I/O machine steps and compiled native monitors.");
    w.writeln("#[derive(Debug, Clone, PartialEq, Eq)]");
    w.block("pub enum StepError", |w| {
        w.writeln("AssertionFailed(String),");
        w.writeln("/// An `assume` was false: the environment did what the model rules out.");
        w.writeln("AssumptionFailed(String),");
        w.writeln("/// A message was sent to `null`.");
        w.writeln("NullTarget,");
        w.writeln("UnhandledEvent {");
        w.indent();
        w.writeln("machine: &'static str,");
        w.writeln("state: &'static str,");
        w.writeln("event: &'static str,");
        w.dedent();
        w.writeln("},");
        w.writeln("InvalidOperation(String),");
    });
    w.blank();
    w.block("impl fmt::Display for StepError", |w| {
        w.block(
            "fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result",
            |w| {
                w.block("match self", |w| {
                    w.writeln(
                        "Self::AssertionFailed(msg) => write!(f, \"assertion failed: {msg}\"),",
                    );
                    w.writeln(
                        "Self::AssumptionFailed(msg) => write!(f, \"assumption failed: {msg}\"),",
                    );
                    w.writeln("Self::NullTarget => write!(f, \"send to a null target\"),");
                    w.writeln("Self::UnhandledEvent { machine, state, event } => {");
                    w.indent();
                    w.writeln("write!(f, \"unhandled event '{event}' in {machine}::{state}\")");
                    w.dedent();
                    w.writeln("}");
                    w.writeln(
                        "Self::InvalidOperation(msg) => write!(f, \"invalid operation: {msg}\"),",
                    );
                });
            },
        );
    });
    w.blank();
    w.writeln("impl std::error::Error for StepError {}");
    w.blank();

    // Foreign types
    for ft_name in &reg.foreign_names {
        w.writeln("#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]");
        w.writeln(&format!("pub struct {ft_name}(pub String);"));
        w.blank();
        w.block(&format!("impl fmt::Display for {ft_name}"), |w| {
            w.block(
                "fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result",
                |w| {
                    w.writeln("write!(f, \"{}\", self.0)");
                },
            );
        });
        w.blank();
    }

    // Enums (`#[default]` on minimum numeric value, matching p-vm)
    for en in &reg.enum_metas {
        if en.variants.is_empty() {
            w.writeln("#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]");
            w.writeln(&format!("pub enum {} {{}}", en.rust_name));
            w.blank();
            continue;
        }
        let default_idx = en
            .variants
            .iter()
            .enumerate()
            .min_by_key(|(_, v)| v.value)
            .map(|(i, _)| i)
            .unwrap_or(0);
        w.writeln("#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]");
        w.writeln("#[repr(i64)]");
        w.block(&format!("pub enum {}", en.rust_name), |w| {
            for (idx, v) in en.variants.iter().enumerate() {
                if idx == default_idx {
                    w.writeln("#[default]");
                }
                w.writeln(&format!("{} = {},", v.rust_name, v.value));
            }
        });
        w.blank();
        w.block(&format!("impl {}", en.rust_name), |w| {
            w.block("pub fn as_i64(self) -> i64", |w| {
                w.writeln("self as i64");
            });
            w.blank();
            w.block(
                "pub fn from_i64(v: i64) -> std::option::Option<Self>",
                |w| {
                    w.block("match v", |w| {
                        for v in &en.variants {
                            w.writeln(&format!(
                                "{} => std::option::Option::Some(Self::{}),",
                                v.value, v.rust_name
                            ));
                        }
                        w.writeln("_ => std::option::Option::None,");
                    });
                },
            );
        });
        w.blank();
        w.block(
            &format!("impl std::convert::From<{}> for i64", en.rust_name),
            |w| {
                w.block(&format!("fn from(v: {}) -> Self", en.rust_name), |w| {
                    w.writeln("v as i64");
                });
            },
        );
        w.blank();
        w.block(&format!("impl fmt::Display for {}", en.rust_name), |w| {
            w.block(
                "fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result",
                |w| {
                    w.block("f.write_str(match self", |w| {
                        for v in &en.variants {
                            w.writeln(&format!(
                                "Self::{} => {:?},",
                                v.rust_name,
                                v.orig_name.as_str()
                            ));
                        }
                    });
                    w.writeln(")");
                },
            );
        });
        w.blank();
    }

    // Named-tuple structs (topologically sorted; all types are Eq + Ord + Hash)
    for nt in &reg.named_tuples {
        w.writeln("#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]");
        w.block(&format!("pub struct {}", nt.name), |w| {
            for (_, rname, fty) in &nt.fields {
                w.writeln(&format!(
                    "pub {rname}: {},",
                    reg.format_norm_type(fty, false)
                ));
            }
        });
        w.blank();
    }
    for (alias, target) in &reg.payload_aliases {
        w.writeln(&format!("pub type {alias} = {target};"));
    }
    if !reg.payload_aliases.is_empty() {
        w.blank();
    }

    // Event enum (`Null` is `#[default]`, never `Halt`)
    w.writeln("#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]");
    w.block("pub enum Event", |w| {
        w.writeln("#[default]");
        w.writeln("Null,");
        w.writeln("Halt,");
        for ev in reg.event_metas.iter().flatten() {
            if ev.is_halt {
                continue;
            }
            if ev.is_unit {
                w.writeln(&format!("{},", ev.variant_name));
            } else if ev.is_boxed {
                w.writeln(&format!(
                    "{}(Box<{}>),",
                    ev.variant_name,
                    reg.format_norm_type(&ev.payload, false)
                ));
            } else {
                w.writeln(&format!(
                    "{}({}),",
                    ev.variant_name,
                    reg.format_norm_type(&ev.payload, false)
                ));
            }
        }
    });
    w.blank();
    w.block("impl Event", |w| {
        w.block("pub fn event_name(&self) -> &'static str", |w| {
            w.block("match self", |w| {
                w.writeln("Self::Null => \"null\",");
                w.writeln("Self::Halt => \"halt\",");
                for ev in reg.event_metas.iter().flatten() {
                    if ev.is_halt {
                        continue;
                    }
                    let pat = if ev.is_unit {
                        format!("Self::{}", ev.variant_name)
                    } else {
                        format!("Self::{}(_)", ev.variant_name)
                    };
                    w.writeln(&format!("{pat} => {:?},", ev.orig_name.as_str()));
                }
            });
        });
        w.blank();
        w.writeln("/// Gives an event held in a variable its payload, which must have the declared type.");
        w.writeln("/// `PAny::Null` stands for no payload. A null event stays null.");
        w.block(
            "pub fn with_payload(self, __p_tmp_payload: PAny) -> std::result::Result<Self, StepError>",
            |w| {
                w.block("match self", |w| {
                    w.writeln("Self::Null => std::result::Result::Ok(Self::Null),");
                    w.block("Self::Halt =>", |w| {
                        w.block("if matches!(__p_tmp_payload, PAny::Null)", |w| {
                            w.writeln("std::result::Result::Ok(Self::Halt)");
                        });
                        w.block("else", |w| {
                            w.writeln("std::result::Result::Err(StepError::InvalidOperation(\"event 'halt' does not accept a payload\".to_string()))");
                        });
                    });
                    let mut tmp_counter = 0usize;
                    for ev in reg.event_metas.iter().flatten() {
                        if ev.is_halt {
                            continue;
                        }
                        if ev.is_unit {
                            w.block(&format!("Self::{} =>", ev.variant_name), |w| {
                                w.block("if matches!(__p_tmp_payload, PAny::Null)", |w| {
                                    w.writeln(&format!(
                                        "std::result::Result::Ok(Self::{})",
                                        ev.variant_name
                                    ));
                                });
                                w.block("else", |w| {
                                    w.writeln(&format!(
                                        "std::result::Result::Err(StepError::InvalidOperation(\"event '{}' does not accept a payload\".to_string()))",
                                        ev.orig_name.as_str()
                                    ));
                                });
                            });
                        } else {
                            let converted = crate::expr::emit_checked_from_any(
                                reg,
                                false,
                                "__p_tmp_payload".to_string(),
                                &ev.payload_ptype,
                                &mut tmp_counter,
                            );
                            w.block(&format!("Self::{}(_) =>", ev.variant_name), |w| {
                                w.writeln(&format!("let __p_tmp_v = {converted};"));
                                if ev.is_boxed {
                                    w.writeln(&format!(
                                        "std::result::Result::Ok(Self::{}(Box::new(__p_tmp_v)))",
                                        ev.variant_name
                                    ));
                                } else {
                                    w.writeln(&format!(
                                        "std::result::Result::Ok(Self::{}(__p_tmp_v))",
                                        ev.variant_name
                                    ));
                                }
                            });
                        }
                    }
                });
            },
        );
    });
    w.blank();
    w.block("impl fmt::Display for Event", |w| {
        w.block(
            "fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result",
            |w| {
                w.writeln("write!(f, \"{}\", self.event_name())");
            },
        );
    });
    w.blank();

    emit_effects(&mut w, reg);

    // PDisplay + p_format
    w.writeln("/// Uniform string formatting helper for P `format(...)` expressions.");
    w.block("pub trait PDisplay", |w| {
        w.writeln("fn p_display(&self) -> String;");
    });
    w.blank();
    w.block("impl<T: fmt::Debug> PDisplay for T", |w| {
        w.block("fn p_display(&self) -> String", |w| {
            w.writeln("format!(\"{self:?}\")");
        });
    });
    w.blank();
    w.writeln("/// Formats a P format template (`\"{0}\", \"{1}\", ...`) safely at runtime.");
    w.block(
        "pub fn p_format(template: &str, args: &[String]) -> String",
        |w| {
            w.writeln("let mut out = String::with_capacity(template.len());");
            w.writeln("let bytes = template.as_bytes();");
            w.writeln("let mut i = 0usize;");
            w.block("while i < bytes.len()", |w| {
                w.block("if bytes[i] == b'{'", |w| {
                    w.block("if i + 1 < bytes.len() && bytes[i + 1] == b'{'", |w| {
                        w.writeln("out.push('{');");
                        w.writeln("i += 2;");
                        w.writeln("continue;");
                    });
                    w.writeln("let start = i + 1;");
                    w.writeln("let mut end = start;");
                    w.block(
                        "while end < bytes.len() && bytes[end].is_ascii_digit()",
                        |w| {
                            w.writeln("end += 1;");
                        },
                    );
                    w.block(
                        "if end > start && end < bytes.len() && bytes[end] == b'}'",
                        |w| {
                            w.block(
                                "if let std::result::Result::Ok(idx) = template[start..end].parse::<usize>()",
                                |w| {
                                    w.block("if let std::option::Option::Some(arg) = args.get(idx)", |w| {
                                        w.writeln("out.push_str(arg);");
                                        w.writeln("i = end + 1;");
                                        w.writeln("continue;");
                                    });
                                },
                            );
                        },
                    );
                });
                w.block(
                    "if bytes[i] == b'}' && i + 1 < bytes.len() && bytes[i + 1] == b'}'",
                    |w| {
                        w.writeln("out.push('}');");
                        w.writeln("i += 2;");
                        w.writeln("continue;");
                    },
                );
                w.writeln("let ch = template[i..].chars().next().unwrap();");
                w.writeln("out.push(ch);");
                w.writeln("i += ch.len_utf8();");
            });
            w.writeln("out");
        },
    );
    w.blank();

    // Global params
    for v in &core.vars {
        if v.role == VarRole::GlobalParam
            && !v.is_ghost
            && let Some(cname) = reg.global_param_names.get(&v.id)
        {
            let ty_str = reg.format_ptype(&v.ty, false);
            let val_str = match reg.global_param_defaults.get(&v.id) {
                Some(ConstVal::Int(i)) => format!("{i}i64"),
                Some(ConstVal::Bool(b)) => format!("{b}"),
                None => reg.default_expr(&v.ty, false),
            };
            w.writeln(&format!("pub const {cname}: {ty_str} = {val_str};"));
        }
    }
    if !reg.global_param_names.is_empty() {
        w.blank();
    }

    emit_called_functions(&mut w, core, reg, log);

    // Optional `#[cfg(feature = "p-observe")]` JSON decoding helpers for compiled monitors
    emit_p_observe_decoders(&mut w, reg);

    w.finish()
}

/// Emits the pure and global functions that the machines and monitors call, and the ones that those
/// call in turn, in the order of their declaration.
fn emit_called_functions(
    w: &mut RustWriter,
    core: &CoreProgram,
    reg: &RustTypeRegistry,
    log: &mut EmitLog,
) {
    let mut funs: BTreeMap<FunId, String> = BTreeMap::new();
    let mut pures: BTreeMap<PureId, String> = BTreeMap::new();
    // What each function calls, and where it has an `assume`.
    let mut inside: BTreeMap<FunId, (BTreeSet<FunId>, Vec<Span>)> = BTreeMap::new();
    loop {
        let next_fun = log.called_funs.iter().find(|f| !funs.contains_key(f));
        let next_pure = log.called_pures.iter().find(|p| !pures.contains_key(p));
        let mut out = RustWriter::new();
        if let Some(&fid) = next_fun {
            let called_before = std::mem::take(&mut log.called_funs);
            log.assumes.clear();
            crate::stmt::emit_global_fun(&mut out, core, reg, &core.funs[fid.0 as usize], log);
            funs.insert(fid, out.finish());
            let calls = log.called_funs.clone();
            log.called_funs.extend(called_before);
            inside.insert(fid, (calls, std::mem::take(&mut log.assumes)));
        } else if let Some(&pid) = next_pure {
            crate::stmt::emit_pure_fun(&mut out, core, reg, &core.pures[pid.0 as usize], log);
            pures.insert(pid, out.finish());
        } else {
            break;
        }
    }
    let mut reached = BTreeSet::new();
    let mut todo: Vec<FunId> = log.called_by_specs.iter().copied().collect();
    while let Some(fid) = todo.pop() {
        if reached.insert(fid) {
            let (calls, assumes) = &inside[&fid];
            todo.extend(calls);
            for &span in assumes {
                log.assume_in_spec(span);
            }
        }
    }
    for text in pures.values().chain(funs.values()) {
        w.raw(text);
        w.blank();
    }
}

fn emit_effects(w: &mut RustWriter, reg: &RustTypeRegistry) {
    w.writeln("/// A machine to create, with its constructor argument. Pass the argument to `start` of the");
    w.writeln("/// machine that implements the interface.");
    w.writeln("#[derive(Debug, Clone, PartialEq, Eq)]");
    w.block("pub enum NewMachine", |w| {
        for m in &reg.new_machines {
            if m.is_unit() {
                w.writeln(&format!("{},", m.variant_name));
            } else {
                w.writeln(&format!(
                    "{}({}),",
                    m.variant_name,
                    reg.format_ptype(&m.payload_ptype, false)
                ));
            }
        }
    });
    w.blank();
    w.block("impl NewMachine", |w| {
        w.writeln("/// The name of the interface, as in the P program.");
        w.block("pub fn name(&self) -> &'static str", |w| {
            w.block("match *self", |w| {
                for m in &reg.new_machines {
                    let args = if m.is_unit() { "" } else { "(..)" };
                    w.writeln(&format!(
                        "Self::{}{args} => {:?},",
                        m.variant_name,
                        m.orig_name.as_str()
                    ));
                }
            });
        });
    });
    w.blank();

    w.writeln(
        "/// Which message a machine can take next. The host that delivers the messages has to",
    );
    w.writeln("/// keep the order that the model relies on; see `BUFFER` of each machine.");
    w.writeln("#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]");
    w.block("pub enum BufferKind", |w| {
        w.writeln("/// The oldest message.");
        w.writeln("Queue,");
        w.writeln("/// The oldest message of any one sender.");
        w.writeln("PerSender,");
        w.writeln("/// Any message.");
        w.writeln("Bag,");
    });
    w.blank();

    w.writeln("/// Sans-I/O effect emitted by deterministic state machine transitions.");
    w.writeln("#[derive(Debug, Clone, PartialEq, Eq)]");
    w.block("pub enum Effect", |w| {
        w.writeln("Send { target: MachineId, event: Event },");
        w.writeln("Announce { event: Event },");
        w.writeln("/// `id` is the one that the host gave out for this machine.");
        w.writeln("Create { id: MachineId, machine: NewMachine },");
        w.writeln("Print(String),");
        w.writeln("Halt,");
    });
    w.blank();

    w.writeln(
        "/// A step that failed. `effects` are those from before the failure, in order: they have",
    );
    w.writeln("/// happened as far as the model is concerned.");
    w.writeln("#[derive(Debug, Clone, PartialEq, Eq)]");
    w.block("pub struct StepFailure", |w| {
        w.writeln("pub error: StepError,");
        w.writeln("pub effects: std::vec::Vec<Effect>,");
    });
    w.blank();
    w.block("impl fmt::Display for StepFailure", |w| {
        w.block(
            "fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result",
            |w| {
                w.writeln("write!(f, \"{}\", self.error)");
            },
        );
    });
    w.blank();
    w.writeln("impl std::error::Error for StepFailure {}");
    w.blank();

    w.writeln(
        "/// Collects the effects of one step, and asks the host for the ids of new machines.",
    );
    w.block("pub struct Outbox<'a>", |w| {
        w.writeln("effects: std::vec::Vec<Effect>,");
        w.writeln("new_id: std::option::Option<&'a mut dyn FnMut() -> MachineId>,");
    });
    w.blank();
    w.block("impl<'a> Outbox<'a>", |w| {
        w.block("pub fn new() -> Self", |w| {
            w.writeln("Self { effects: std::vec::Vec::new(), new_id: std::option::Option::None }");
        });
        w.blank();
        w.block(
            "pub fn with_ids(new_id: &'a mut dyn FnMut() -> MachineId) -> Self",
            |w| {
                w.writeln("Self { effects: std::vec::Vec::new(), new_id: std::option::Option::Some(new_id) }");
            },
        );
        w.blank();
        w.block("pub fn push(&mut self, effect: Effect)", |w| {
            w.writeln("self.effects.push(effect);");
        });
        w.blank();
        w.block(
            "pub fn create(&mut self, machine: NewMachine) -> std::result::Result<MachineId, StepError>",
            |w| {
                w.writeln("let id = self.new_id.as_mut().map_or(MachineId(0), |new_id| new_id());");
                w.block("if id.0 == 0", |w| {
                    w.writeln("return std::result::Result::Err(StepError::InvalidOperation(\"the host gave no id, or 0, to a new machine\".to_string()));");
                });
                w.writeln("self.effects.push(Effect::Create { id, machine });");
                w.writeln("std::result::Result::Ok(id)");
            },
        );
        w.blank();
        w.writeln("/// The result of the step: its effects, also when it failed.");
        w.block(
            "pub fn finish(self, result: std::result::Result<(), StepError>) -> std::result::Result<std::vec::Vec<Effect>, StepFailure>",
            |w| {
                w.block("match result", |w| {
                    w.writeln("std::result::Result::Ok(()) => std::result::Result::Ok(self.effects),");
                    w.writeln("std::result::Result::Err(error) => std::result::Result::Err(StepFailure { error, effects: self.effects }),");
                });
            },
        );
    });
    w.blank();
}

fn emit_pfloat(w: &mut RustWriter) {
    w.writeln(
        "/// Canonicalized IEEE-754 floating-point wrapper implementing total `Eq + Ord + Hash`",
    );
    w.writeln(
        "/// (`-0.0 == +0.0`, `NaN == NaN`) while preserving IEEE `<`/`<=`/`>`/`>=` helpers.",
    );
    w.writeln("#[derive(Debug, Clone, Copy, Default)]");
    w.writeln("pub struct PFloat(pub f64);");
    w.blank();
    w.block("impl PFloat", |w| {
        w.writeln("pub const CANONICAL_NAN_BITS: u64 = 0x7ff8_0000_0000_0000;");
        w.blank();
        w.block("pub fn new(v: f64) -> Self", |w| {
            w.writeln("if v.is_nan() { Self(f64::from_bits(Self::CANONICAL_NAN_BITS)) } else if v == 0.0 { Self(0.0) } else { Self(v) }");
        });
        w.blank();
        w.block("pub fn canonical_bits(self) -> u64", |w| {
            w.writeln("if self.0.is_nan() { Self::CANONICAL_NAN_BITS } else if self.0 == 0.0 { 0 } else { self.0.to_bits() }");
        });
        w.blank();
        w.block("pub fn canonical_f64(self) -> f64", |w| {
            w.writeln("f64::from_bits(self.canonical_bits())");
        });
        w.blank();
        w.writeln("pub fn ieee_lt(self, other: Self) -> bool { self.0 < other.0 }");
        w.writeln("pub fn ieee_le(self, other: Self) -> bool { self.0 <= other.0 }");
        w.writeln("pub fn ieee_gt(self, other: Self) -> bool { self.0 > other.0 }");
        w.writeln("pub fn ieee_ge(self, other: Self) -> bool { self.0 >= other.0 }");
        w.writeln("pub fn abs(self) -> f64 { self.0.abs() }");
    });
    w.blank();
    w.block("impl PartialEq for PFloat", |w| {
        w.writeln("fn eq(&self, other: &Self) -> bool { self.canonical_bits() == other.canonical_bits() }");
    });
    w.writeln("impl Eq for PFloat {}");
    w.block("impl PartialEq<f64> for PFloat", |w| {
        w.writeln("fn eq(&self, other: &f64) -> bool { self.canonical_bits() == Self::new(*other).canonical_bits() }");
    });
    w.block("impl Ord for PFloat", |w| {
        w.writeln("fn cmp(&self, other: &Self) -> std::cmp::Ordering { self.canonical_f64().total_cmp(&other.canonical_f64()) }");
    });
    w.block("impl PartialOrd for PFloat", |w| {
        w.writeln("fn partial_cmp(&self, other: &Self) -> std::option::Option<std::cmp::Ordering> { std::option::Option::Some(self.cmp(other)) }");
    });
    w.block("impl std::hash::Hash for PFloat", |w| {
        w.writeln("fn hash<H: std::hash::Hasher>(&self, state: &mut H) { self.canonical_bits().hash(state); }");
    });
    w.block("impl fmt::Display for PFloat", |w| {
        w.writeln("fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { write!(f, \"{}\", self.canonical_f64()) }");
    });
    w.block("impl std::convert::From<f64> for PFloat", |w| {
        w.writeln("fn from(v: f64) -> Self { Self::new(v) }");
    });
    w.block("impl std::convert::From<PFloat> for f64", |w| {
        w.writeln("fn from(v: PFloat) -> Self { v.0 }");
    });
    w.block("impl std::ops::Neg for PFloat", |w| {
        w.writeln("type Output = Self;");
        w.writeln("fn neg(self) -> Self { Self::new(-self.0) }");
    });
    for (trait_name, method, op) in [
        ("Add", "add", "+"),
        ("Sub", "sub", "-"),
        ("Mul", "mul", "*"),
        ("Div", "div", "/"),
        ("Rem", "rem", "%"),
    ] {
        w.block(&format!("impl std::ops::{trait_name} for PFloat"), |w| {
            w.writeln("type Output = Self;");
            w.writeln(&format!(
                "fn {method}(self, rhs: Self) -> Self {{ Self::new(self.0 {op} rhs.0) }}"
            ));
        });
        w.block(
            &format!("impl std::ops::{trait_name}<f64> for PFloat"),
            |w| {
                w.writeln("type Output = f64;");
                w.writeln(&format!(
                    "fn {method}(self, rhs: f64) -> f64 {{ self.0 {op} rhs }}"
                ));
            },
        );
    }
    w.blank();
}

fn emit_pany(w: &mut RustWriter, reg: &RustTypeRegistry) {
    w.writeln("/// A value of one of the program's enums.");
    w.writeln("#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]");
    w.block("pub enum PEnum", |w| {
        for en in reg.enum_metas.iter().filter(|e| !e.variants.is_empty()) {
            w.writeln(&format!("{}({}),", en.rust_name, en.rust_name));
        }
    });
    w.blank();
    w.block("impl fmt::Display for PEnum", |w| {
        w.block(
            "fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result",
            |w| {
                w.block("match *self", |w| {
                    for en in reg.enum_metas.iter().filter(|e| !e.variants.is_empty()) {
                        w.writeln(&format!(
                            "Self::{}(v) => write!(f, \"{{v}}\"),",
                            en.rust_name
                        ));
                    }
                });
            },
        );
    });
    w.blank();
    w.writeln("/// Dynamic value representation for P `any` / `data` types. Values of different types are");
    w.writeln("/// ordered by the order of the variants. A null machine or event is `Null`.");
    w.writeln("#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]");
    w.block("pub enum PAny", |w| {
        w.writeln("#[default]");
        w.writeln("Null,");
        w.writeln("Bool(bool),");
        w.writeln("Int(i64),");
        w.writeln("Float(PFloat),");
        w.writeln("String(String),");
        w.writeln("Event(Box<Event>),");
        w.writeln("Enum(PEnum),");
        w.writeln("Machine(MachineId),");
        w.writeln("Seq(std::vec::Vec<PAny>),");
        w.writeln("Set(BTreeSet<PAny>),");
        w.writeln("Map(BTreeMap<PAny, PAny>),");
        w.writeln("Tuple(std::vec::Vec<PAny>),");
        w.writeln("Foreign(&'static str, String),");
        w.writeln("/// Field names, then the values of these fields.");
        w.writeln("NamedTuple(&'static [&'static str], std::vec::Vec<PAny>),");
    });
    w.blank();
    w.block("impl PAny", |w| {
        w.block("pub fn contains_machine(&self) -> bool", |w| {
            w.block("match self", |w| {
                w.writeln("Self::Machine(_) | Self::Foreign(_, _) => true,");
                w.writeln("Self::Seq(xs) | Self::Tuple(xs) => xs.iter().any(Self::contains_machine),");
                w.writeln("Self::Set(xs) => xs.iter().any(Self::contains_machine),");
                w.writeln("Self::Map(m) => m.iter().any(|(k, v)| k.contains_machine() || v.contains_machine()),");
                w.writeln("Self::NamedTuple(_, xs) => xs.iter().any(PAny::contains_machine),");
                w.writeln("_ => false,");
            });
        });
        w.blank();
        w.block("pub fn from_machine(id: MachineId) -> Self", |w| {
            w.writeln("if id.0 == 0 { Self::Null } else { Self::Machine(id) }");
        });
        w.blank();
        w.block("pub fn from_event(event: Event) -> Self", |w| {
            w.writeln("if matches!(event, Event::Null) { Self::Null } else { Self::Event(Box::new(event)) }");
        });
    });
    w.blank();
    w.block(
        "fn p_join<T>(items: impl Iterator<Item = T>, show: impl Fn(T) -> String) -> String",
        |w| {
            w.writeln("items.map(show).collect::<std::vec::Vec<_>>().join(\", \")");
        },
    );
    w.blank();
    w.block("impl fmt::Display for PAny", |w| {
        w.block(
            "fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result",
            |w| {
                w.block("match self", |w| {
                    w.writeln("Self::Null => write!(f, \"null\"),");
                    w.writeln("Self::Bool(b) => write!(f, \"{b}\"),");
                    w.writeln("Self::Int(i) => write!(f, \"{i}\"),");
                    w.writeln("Self::Float(v) => write!(f, \"{v}\"),");
                    w.writeln("Self::String(s) => write!(f, \"{s}\"),");
                    w.writeln("Self::Machine(m) => write!(f, \"{m}\"),");
                    w.writeln("Self::Enum(v) => write!(f, \"{v}\"),");
                    w.writeln("Self::Event(ev) => write!(f, \"{ev}\"),");
                    w.writeln("Self::Foreign(_, s) => write!(f, \"{s}\"),");
                    w.writeln("Self::Seq(xs) => write!(f, \"[{}]\", p_join(xs.iter(), PAny::to_string)),");
                    w.writeln("Self::Set(xs) => write!(f, \"{{{}}}\", p_join(xs.iter(), PAny::to_string)),");
                    w.writeln("Self::Map(m) => write!(f, \"{{{}}}\", p_join(m.iter(), |(k, v)| format!(\"{k}: {v}\"))),");
                    w.writeln("Self::Tuple(xs) => write!(f, \"({})\", p_join(xs.iter(), PAny::to_string)),");
                    w.writeln("Self::NamedTuple(ns, xs) => write!(f, \"({})\", p_join(ns.iter().zip(xs), |(n, v)| format!(\"{n} = {v}\"))),");
                });
            },
        );
    });
    w.blank();
}

/// Emits the decoders of logged events. They accept exactly what the decoder in
/// `p-observe-core/src/vm_monitor.rs` accepts, so that both kinds of monitors give one verdict.
fn emit_p_observe_decoders(w: &mut RustWriter, reg: &RustTypeRegistry) {
    w.writeln("#[cfg(feature = \"p-observe\")]");
    w.block("pub mod p_observe_decode", |w| {
        w.writeln("use super::*;");
        w.blank();
        w.block("pub trait FromJsonVal: Sized", |w| {
            w.writeln("fn from_json_val(v: &serde_json::Value) -> std::result::Result<Self, String>;");
            w.block(
                "fn from_map_key_str(k: &str) -> std::result::Result<Self, String>",
                |w| {
                    w.writeln("let parsed: serde_json::Value = serde_json::from_str(k).map_err(|e| format!(\"failed to parse structured map key '{k}': {e}\"))?;");
                    w.writeln("Self::from_json_val(&parsed)");
                },
            );
        });
        w.blank();
        w.writeln("// Numbers in the log keep their value and stay below the high bit, names are hashed");
        w.writeln("// above it, and 0 is the null machine. So neither can be mistaken for the other.");
        w.block("fn machine_from_name(s: &str) -> MachineId", |w| {
            w.writeln("let mut h: u64 = 0xcbf29ce484222325;");
            w.block("for b in s.as_bytes()", |w| {
                w.writeln("h ^= *b as u64;");
                w.writeln("h = h.wrapping_mul(0x100000001b3);");
            });
            w.writeln("MachineId(h | (1u64 << 63))");
        });
        w.block("fn machine_from_number(n: u64) -> MachineId", |w| {
            w.writeln("if n == 0 || n >= 1u64 << 63 { machine_from_name(&n.to_string()) } else { MachineId(n) }");
        });
        w.block("fn machine_from_str(s: &str) -> MachineId", |w| {
            w.block("match s.parse::<u64>()", |w| {
                w.writeln("std::result::Result::Ok(n) if n.to_string() == s => machine_from_number(n),");
                w.writeln("_ => machine_from_name(s),");
            });
        });
        w.blank();
        w.block("impl FromJsonVal for ()", |w| {
            w.block(
                "fn from_json_val(v: &serde_json::Value) -> std::result::Result<Self, String>",
                |w| {
                    w.writeln("if v.is_null() { std::result::Result::Ok(()) } else { std::result::Result::Err(format!(\"expected no payload, found {v}\")) }");
                },
            );
        });
        w.blank();
        w.block("impl FromJsonVal for bool", |w| {
            w.block(
                "fn from_json_val(v: &serde_json::Value) -> std::result::Result<Self, String>",
                |w| {
                    w.writeln("v.as_bool().ok_or_else(|| format!(\"expected bool, got {v}\"))");
                },
            );
            w.block(
                "fn from_map_key_str(k: &str) -> std::result::Result<Self, String>",
                |w| {
                    w.block("match k.trim()", |w| {
                        w.writeln("\"true\" => std::result::Result::Ok(true),");
                        w.writeln("\"false\" => std::result::Result::Ok(false),");
                        w.writeln("_ => std::result::Result::Err(format!(\"invalid bool map key '{k}'\")),");
                    });
                },
            );
        });
        w.blank();
        w.block("impl FromJsonVal for i64", |w| {
            w.block(
                "fn from_json_val(v: &serde_json::Value) -> std::result::Result<Self, String>",
                |w| {
                    w.block("if let std::option::Option::Some(i) = v.as_i64()", |w| {
                        w.writeln("return std::result::Result::Ok(i);");
                    });
                    w.block("if let std::option::Option::Some(u) = v.as_u64()", |w| {
                        w.writeln("return i64::try_from(u).map_err(|_| format!(\"integer {u} overflows i64\"));");
                    });
                    w.block(
                        "if let std::option::Option::Some(f) = v.as_f64() && f.is_finite() && f.fract() == 0.0 && f >= (i64::MIN as f64) && f < 9223372036854775808.0",
                        |w| {
                            w.writeln("return std::result::Result::Ok(f as i64);");
                        },
                    );
                    w.writeln("std::result::Result::Err(format!(\"expected i64, got {v}\"))");
                },
            );
            w.block(
                "fn from_map_key_str(k: &str) -> std::result::Result<Self, String>",
                |w| {
                    w.writeln("k.trim().parse::<i64>().map_err(|_| format!(\"invalid int map key '{k}'\"))");
                },
            );
        });
        w.blank();
        w.block("impl FromJsonVal for PFloat", |w| {
            w.block(
                "fn from_json_val(v: &serde_json::Value) -> std::result::Result<Self, String>",
                |w| {
                    w.block("if let std::option::Option::Some(f) = v.as_f64()", |w| {
                        w.writeln("return std::result::Result::Ok(PFloat::new(f));");
                    });
                    w.block("if let std::option::Option::Some(i) = v.as_i64()", |w| {
                        w.writeln("return std::result::Result::Ok(PFloat::new(i as f64));");
                    });
                    w.block("if let std::option::Option::Some(u) = v.as_u64()", |w| {
                        w.writeln("return std::result::Result::Ok(PFloat::new(u as f64));");
                    });
                    w.writeln("std::result::Result::Err(format!(\"expected float, got {v}\"))");
                },
            );
            w.block(
                "fn from_map_key_str(k: &str) -> std::result::Result<Self, String>",
                |w| {
                    w.writeln("k.trim().parse::<f64>().map(PFloat::new).map_err(|_| format!(\"invalid float map key '{k}'\"))");
                },
            );
        });
        w.blank();
        w.block("impl FromJsonVal for String", |w| {
            w.block(
                "fn from_json_val(v: &serde_json::Value) -> std::result::Result<Self, String>",
                |w| {
                    w.block("match v", |w| {
                        w.writeln("serde_json::Value::String(s) => std::result::Result::Ok(s.clone()),");
                        w.writeln("_ => std::result::Result::Err(format!(\"expected JSON string, got {v}\")),");
                    });
                },
            );
            w.block(
                "fn from_map_key_str(k: &str) -> std::result::Result<Self, String>",
                |w| {
                    w.writeln("std::result::Result::Ok(k.to_string())");
                },
            );
        });
        w.blank();
        w.block("impl FromJsonVal for MachineId", |w| {
            w.block(
                "fn from_json_val(v: &serde_json::Value) -> std::result::Result<Self, String>",
                |w| {
                    w.block("if v.is_null()", |w| {
                        w.writeln("return std::result::Result::Ok(MachineId(0));");
                    });
                    w.block("if let std::option::Option::Some(u) = v.as_u64()", |w| {
                        w.writeln("return std::result::Result::Ok(machine_from_number(u));");
                    });
                    w.block("if let std::option::Option::Some(s) = v.as_str()", |w| {
                        w.writeln("return std::result::Result::Ok(machine_from_str(s));");
                    });
                    w.writeln("std::result::Result::Err(format!(\"expected MachineId, got {v}\"))");
                },
            );
            w.block(
                "fn from_map_key_str(k: &str) -> std::result::Result<Self, String>",
                |w| {
                    w.writeln("std::result::Result::Ok(machine_from_str(k))");
                },
            );
        });
        w.blank();
        w.block("impl FromJsonVal for PAny", |w| {
            w.block(
                "fn from_json_val(v: &serde_json::Value) -> std::result::Result<Self, String>",
                |w| {
                    w.block("match v", |w| {
                        w.writeln("serde_json::Value::Null => std::result::Result::Ok(PAny::Null),");
                        w.writeln("serde_json::Value::Bool(b) => std::result::Result::Ok(PAny::Bool(*b)),");
                        w.writeln("serde_json::Value::Number(n) => {");
                        w.indent();
                        w.writeln("if let std::option::Option::Some(i) = n.as_i64() { std::result::Result::Ok(PAny::Int(i)) }");
                        w.writeln("else if let std::option::Option::Some(u) = n.as_u64() && let std::result::Result::Ok(i) = i64::try_from(u) { std::result::Result::Ok(PAny::Int(i)) }");
                        w.writeln("else { std::result::Result::Ok(PAny::Float(PFloat::new(n.as_f64().unwrap_or(0.0)))) }");
                        w.dedent();
                        w.writeln("}");
                        w.writeln("serde_json::Value::String(s) => std::result::Result::Ok(PAny::String(s.clone())),");
                        w.writeln("serde_json::Value::Array(arr) => {");
                        w.indent();
                        w.writeln("let mut out = std::vec::Vec::with_capacity(arr.len());");
                        w.writeln("for item in arr { out.push(PAny::from_json_val(item)?); }");
                        w.writeln("std::result::Result::Ok(PAny::Seq(out))");
                        w.dedent();
                        w.writeln("}");
                        w.writeln("serde_json::Value::Object(obj) => {");
                        w.indent();
                        w.writeln("let mut out = BTreeMap::new();");
                        w.writeln("for (k, val) in obj { out.insert(PAny::String(k.clone()), PAny::from_json_val(val)?); }");
                        w.writeln("std::result::Result::Ok(PAny::Map(out))");
                        w.dedent();
                        w.writeln("}");
                    });
                },
            );
            w.block(
                "fn from_map_key_str(k: &str) -> std::result::Result<Self, String>",
                |w| {
                    w.writeln("std::result::Result::Ok(PAny::String(k.to_string()))");
                },
            );
        });
        w.blank();
        w.block("impl<T: FromJsonVal> FromJsonVal for std::option::Option<T>", |w| {
            w.block(
                "fn from_json_val(v: &serde_json::Value) -> std::result::Result<Self, String>",
                |w| {
                    w.block("if v.is_null()", |w| {
                        w.writeln("std::result::Result::Ok(std::option::Option::None)");
                    });
                    w.block("else", |w| {
                        w.writeln("std::result::Result::Ok(std::option::Option::Some(T::from_json_val(v)?))");
                    });
                },
            );
        });
        w.blank();
        w.block("impl<T: FromJsonVal> FromJsonVal for std::vec::Vec<T>", |w| {
            w.block(
                "fn from_json_val(v: &serde_json::Value) -> std::result::Result<Self, String>",
                |w| {
                    w.writeln("let arr = v.as_array().ok_or_else(|| format!(\"expected array, got {v}\"))?;");
                    w.writeln("arr.iter().map(T::from_json_val).collect()");
                },
            );
        });
        w.blank();
        w.block("impl<T: FromJsonVal + Ord> FromJsonVal for BTreeSet<T>", |w| {
            w.block(
                "fn from_json_val(v: &serde_json::Value) -> std::result::Result<Self, String>",
                |w| {
                    w.writeln("let arr = v.as_array().ok_or_else(|| format!(\"expected set array, got {v}\"))?;");
                    w.writeln("let mut out = BTreeSet::new();");
                    w.block("for item in arr", |w| {
                        w.writeln("out.insert(T::from_json_val(item)?);");
                    });
                    w.writeln("std::result::Result::Ok(out)");
                },
            );
        });
        w.blank();
        w.block(
            "impl<K: FromJsonVal + Ord, V: FromJsonVal> FromJsonVal for BTreeMap<K, V>",
            |w| {
                w.block(
                    "fn from_json_val(v: &serde_json::Value) -> std::result::Result<Self, String>",
                    |w| {
                        w.writeln("let mut out = BTreeMap::new();");
                        w.block("let mut add = |k: K, val: V|", |w| {
                            w.block("match out.insert(k, val)", |w| {
                                w.writeln("std::option::Option::None => std::result::Result::Ok(()),");
                                w.writeln("std::option::Option::Some(_) => std::result::Result::Err(\"the same map key appears twice\".to_string()),");
                            });
                        });
                        w.writeln(";");
                        w.block("if let std::option::Option::Some(obj) = v.as_object()", |w| {
                            w.block("for (k, val) in obj", |w| {
                                w.writeln("add(K::from_map_key_str(k)?, V::from_json_val(val)?)?;");
                            });
                            w.writeln("return std::result::Result::Ok(out);");
                        });
                        w.block("if let std::option::Option::Some(arr) = v.as_array()", |w| {
                            w.block("for entry in arr", |w| {
                                w.block("if let std::option::Option::Some(pair) = entry.as_array() && pair.len() == 2", |w| {
                                    w.writeln("add(K::from_json_val(&pair[0])?, V::from_json_val(&pair[1])?)?;");
                                });
                                w.block("else if let std::option::Option::Some(obj) = entry.as_object() && obj.contains_key(\"key\") && obj.contains_key(\"value\")", |w| {
                                    w.writeln("add(K::from_json_val(&obj[\"key\"])?, V::from_json_val(&obj[\"value\"])?)?;");
                                });
                                w.block("else", |w| {
                                    w.writeln("return std::result::Result::Err(format!(\"expected [k, v] pair or {{\\\"key\\\", \\\"value\\\"}} object, got {entry}\"));");
                                });
                            });
                            w.writeln("return std::result::Result::Ok(out);");
                        });
                        w.writeln("std::result::Result::Err(format!(\"expected map object or pair array, got {v}\"))");
                    },
                );
            },
        );
        w.blank();

        // Tuple impls for all arities used in `core` (minimum 1..=6)
        for &arity in &reg.tuple_arities {
            let generics: Vec<String> = (0..arity).map(|i| format!("T{i}: FromJsonVal")).collect();
            let types: Vec<String> = (0..arity).map(|i| format!("T{i}")).collect();
            let ty_sig = if arity == 1 {
                "(T0,)".to_string()
            } else {
                format!("({})", types.join(", "))
            };
            w.block(
                &format!("impl<{}> FromJsonVal for {ty_sig}", generics.join(", ")),
                |w| {
                    w.block(
                        "fn from_json_val(v: &serde_json::Value) -> std::result::Result<Self, String>",
                        |w| {
                            w.writeln("let arr = v.as_array().ok_or_else(|| format!(\"expected tuple array, got {v}\"))?;");
                            w.writeln(&format!(
                                "if arr.len() != {arity} {{ return std::result::Result::Err(format!(\"expected {arity}-tuple, got len {{}}\", arr.len())); }}"
                            ));
                            let elems: Vec<String> = (0..arity)
                                .map(|i| format!("T{i}::from_json_val(&arr[{i}])?"))
                                .collect();
                            if arity == 1 {
                                w.writeln(&format!("std::result::Result::Ok(({},))", elems[0]));
                            } else {
                                w.writeln(&format!(
                                    "std::result::Result::Ok(({}))",
                                    elems.join(", ")
                                ));
                            }
                        },
                    );
                },
            );
            w.blank();
        }

        // Foreign types
        for ft in &reg.foreign_names {
            w.block(&format!("impl FromJsonVal for {ft}"), |w| {
                w.block(
                    "fn from_json_val(v: &serde_json::Value) -> std::result::Result<Self, String>",
                    |w| {
                        w.block("match v", |w| {
                            w.writeln("serde_json::Value::Null => std::result::Result::Err(\"expected a value of a foreign type, found null\".to_string()),");
                            w.writeln(&format!("serde_json::Value::String(s) => std::result::Result::Ok({ft}(s.clone())),"));
                            w.writeln(&format!("other => std::result::Result::Ok({ft}(other.to_string())),"));
                        });
                    },
                );
                w.block(
                    "fn from_map_key_str(k: &str) -> std::result::Result<Self, String>",
                    |w| {
                        w.writeln(&format!("std::result::Result::Ok({ft}(k.to_string()))"));
                    },
                );
            });
            w.blank();
        }

        // Enums, by their P name or their value
        for en in &reg.enum_metas {
            if en.variants.is_empty() {
                continue;
            }
            w.block(&format!("impl FromJsonVal for {}", en.rust_name), |w| {
                w.block(
                    "fn from_json_val(v: &serde_json::Value) -> std::result::Result<Self, String>",
                    |w| {
                        w.block("if let std::option::Option::Some(i) = v.as_i64()", |w| {
                            w.writeln(&format!(
                                "return {}::from_i64(i).ok_or_else(|| format!(\"invalid {} discriminant {{i}}\"));",
                                en.rust_name, en.rust_name
                            ));
                        });
                        w.block("if let std::option::Option::Some(s) = v.as_str()", |w| {
                            w.block("match s", |w| {
                                for var in &en.variants {
                                    w.writeln(&format!(
                                        "{:?} => return std::result::Result::Ok({}::{}),",
                                        var.orig_name.as_str(),
                                        en.rust_name,
                                        var.rust_name
                                    ));
                                }
                                w.writeln("_ => {}");
                            });
                            w.block("if let std::result::Result::Ok(i) = s.parse::<i32>().map(i64::from)", |w| {
                                w.block(&format!("if let std::option::Option::Some(ev) = {}::from_i64(i)", en.rust_name), |w| {
                                    w.writeln("return std::result::Result::Ok(ev);");
                                });
                            });
                        });
                        w.writeln(&format!(
                            "std::result::Result::Err(format!(\"invalid {} value: {{v}}\"))",
                            en.rust_name
                        ));
                    },
                );
                w.block(
                    "fn from_map_key_str(k: &str) -> std::result::Result<Self, String>",
                    |w| {
                        w.writeln("Self::from_json_val(&serde_json::Value::String(k.to_string()))");
                    },
                );
            });
            w.blank();
        }

        // Named tuples (every field must be there; accept positional array form)
        for nt in &reg.named_tuples {
            w.block(&format!("impl FromJsonVal for {}", nt.name), |w| {
                w.block(
                    "fn from_json_val(v: &serde_json::Value) -> std::result::Result<Self, String>",
                    |w| {
                        w.block("if let std::option::Option::Some(obj) = v.as_object()", |w| {
                            w.writeln(&format!("return std::result::Result::Ok({} {{", nt.name));
                            w.indent();
                            for (orig, rname, fty) in &nt.fields {
                                let ty_str = reg.format_norm_type(fty, false);
                                w.writeln(&format!(
                                    "{rname}: <{ty_str} as FromJsonVal>::from_json_val(obj.get({:?}).ok_or(\"missing field '{orig}'\")?)?,",
                                    orig.as_str(),
                                ));
                            }
                            w.dedent();
                            w.writeln("});");
                        });
                        w.block("if let std::option::Option::Some(arr) = v.as_array()", |w| {
                            w.writeln(&format!(
                                "if arr.len() != {} {{ return std::result::Result::Err(format!(\"named tuple {} arity mismatch: expected {}, got {{}}\", arr.len())); }}",
                                nt.fields.len(),
                                nt.name,
                                nt.fields.len()
                            ));
                            w.writeln(&format!("return std::result::Result::Ok({} {{", nt.name));
                            w.indent();
                            for (idx, (_, rname, fty)) in nt.fields.iter().enumerate() {
                                let ty_str = reg.format_norm_type(fty, false);
                                w.writeln(&format!(
                                    "{rname}: <{ty_str} as FromJsonVal>::from_json_val(&arr[{idx}])?,",
                                ));
                            }
                            w.dedent();
                            w.writeln("});");
                        });
                        w.writeln("std::result::Result::Err(format!(\"expected JSON object or array for record, got {v}\"))");
                    },
                );
            });
            w.blank();
        }

        // Event decoder
        w.block("impl FromJsonVal for Event", |w| {
            w.block(
                "fn from_json_val(v: &serde_json::Value) -> std::result::Result<Self, String>",
                |w| {
                    w.block("if v.is_null()", |w| {
                        w.writeln("return std::result::Result::Ok(Event::Null);");
                    });
                    w.block("if let std::option::Option::Some(name) = v.as_str()", |w| {
                        w.writeln("return Event::from_name(name).ok_or_else(|| format!(\"unknown P event '{name}'\"));");
                    });
                    w.writeln("std::result::Result::Err(format!(\"expected event name or null, got {v}\"))");
                },
            );
            w.block(
                "fn from_map_key_str(k: &str) -> std::result::Result<Self, String>",
                |w| {
                    w.writeln("Event::from_name(k).ok_or_else(|| format!(\"unknown P event '{k}'\"))");
                },
            );
        });
    });
    w.blank();
    w.writeln("#[cfg(feature = \"p-observe\")]");
    w.block("impl Event", |w| {
        let events = || reg.event_metas.iter().flatten().filter(|ev| !ev.is_halt);
        w.writeln("/// Decodes a logged event, whose payload must have the declared type.");
        w.block(
            "pub fn from_json_record(event_name: &str, payload: &serde_json::Value) -> std::result::Result<Self, String>",
            |w| {
                w.writeln("use p_observe_decode::FromJsonVal;");
                w.block("match event_name", |w| {
                    w.writeln("\"null\" => <()>::from_json_val(payload).map(|()| Self::Null),");
                    w.writeln("\"halt\" => <()>::from_json_val(payload).map(|()| Self::Halt),");
                    for ev in events() {
                        let name = ev.orig_name.as_str();
                        let variant = &ev.variant_name;
                        if ev.is_unit {
                            w.writeln(&format!(
                                "{name:?} => <()>::from_json_val(payload).map(|()| Self::{variant}),"
                            ));
                            continue;
                        }
                        let ty_str = reg.format_norm_type(&ev.payload, false);
                        let decoded = format!("<{ty_str} as FromJsonVal>::from_json_val(payload)?");
                        let value = if ev.is_boxed {
                            format!("Box::new({decoded})")
                        } else {
                            decoded
                        };
                        w.writeln(&format!(
                            "{name:?} => std::result::Result::Ok(Self::{variant}({value})),"
                        ));
                    }
                    w.writeln("other => std::result::Result::Err(format!(\"unknown P event '{other}'\")),");
                });
            },
        );
        w.blank();
        w.writeln("/// The event as a value, which has no payload of its own.");
        w.block("pub fn from_name(name: &str) -> std::option::Option<Self>", |w| {
            w.block("std::option::Option::Some(match name", |w| {
                w.writeln("\"null\" => Self::Null,");
                w.writeln("\"halt\" => Self::Halt,");
                for ev in events() {
                    let name = ev.orig_name.as_str();
                    let variant = &ev.variant_name;
                    let value = if ev.is_unit {
                        String::new()
                    } else {
                        let default = reg.default_expr_norm(&ev.payload, false);
                        if ev.is_boxed {
                            format!("(Box::new({default}))")
                        } else {
                            format!("({default})")
                        }
                    };
                    w.writeln(&format!("{name:?} => Self::{variant}{value},"));
                }
                w.writeln("_ => return std::option::Option::None,");
            });
            w.writeln(")");
        });
    });
}

/// Sanitizes any P identifier into a safe Rust identifier (avoiding all Rust keywords and
/// reserved codegen prefixes `__p_*`).
pub fn sanitize_ident(raw: &str) -> String {
    let mut s: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    // `p_type` becomes `p_p_type`, so that it differs from the new name of `type`.
    let word = s.trim_start_matches("p_");
    if s.is_empty()
        || s.as_bytes()[0].is_ascii_digit()
        || word.starts_with("__p_")
        || is_rust_keyword(word)
    {
        s.insert_str(0, "p_");
    }
    s
}

/// Converts a P type/event/state/enum identifier into a Rust UpperCamel/Type identifier.
pub fn to_upper_ident(raw: &str) -> String {
    let mut s: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if s.is_empty() || s.as_bytes()[0].is_ascii_digit() {
        s.insert(0, 'P');
    } else if s.as_bytes()[0].is_ascii_lowercase() {
        let upper = (s.as_bytes()[0] as char).to_ascii_uppercase();
        s.replace_range(0..1, &upper.to_string());
    }
    if is_rust_keyword(&s) {
        s.insert(0, 'P');
    }
    s
}

/// Sanitizes a target crate name into a valid Rust snake_case crate identifier.
pub(crate) fn sanitize_crate_name(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_underscore = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_underscore = false;
        } else if !prev_underscore && !out.is_empty() {
            out.push('_');
            prev_underscore = true;
        }
    }
    while out.ends_with('_') {
        out.pop();
    }
    if out.is_empty() {
        return "p_generated".to_string();
    }
    if out.as_bytes()[0].is_ascii_digit() || is_rust_keyword(&out) {
        out.insert_str(0, "p_");
    }
    out
}

pub(crate) fn claim_unique(used: &mut BTreeSet<String>, base: &str) -> String {
    if used.insert(base.to_string()) {
        return base.to_string();
    }
    let mut i = 1usize;
    loop {
        let cand = format!("{base}_{i}");
        if used.insert(cand.clone()) {
            return cand;
        }
        i += 1;
    }
}

pub(crate) fn is_rust_keyword(s: &str) -> bool {
    matches!(
        s,
        "as" | "async"
            | "await"
            | "break"
            | "const"
            | "continue"
            | "crate"
            | "dyn"
            | "else"
            | "enum"
            | "extern"
            | "false"
            | "fn"
            | "for"
            | "gen"
            | "if"
            | "impl"
            | "in"
            | "let"
            | "loop"
            | "match"
            | "mod"
            | "move"
            | "mut"
            | "pub"
            | "ref"
            | "return"
            | "self"
            | "Self"
            | "static"
            | "struct"
            | "super"
            | "trait"
            | "true"
            | "type"
            | "unsafe"
            | "use"
            | "where"
            | "while"
            | "abstract"
            | "become"
            | "box"
            | "do"
            | "final"
            | "macro"
            | "override"
            | "priv"
            | "try"
            | "typeof"
            | "unsized"
            | "virtual"
            | "yield"
            | "_"
    )
}
