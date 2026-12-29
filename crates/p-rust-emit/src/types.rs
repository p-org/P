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
use smol_str::SmolStr;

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

/// Deterministic type & symbol registry shared across `types.rs`, `machines.rs`, and `monitors.rs`.
pub(crate) struct RustTypeRegistry {
    pub(crate) foreign_names: Vec<String>,
    pub(crate) enum_metas: Vec<EnumMeta>,
    /// Indexed by `EventId.0`; `None` for built-in `null` and stripped `ghost` events.
    pub(crate) event_metas: Vec<Option<EventMeta>>,
    /// Synthesized named-tuple structs in topological order (inner before outer).
    pub(crate) named_tuples: Vec<NamedTupleDef>,
    /// Type aliases for events or machine init payloads that share an identical named-tuple struct.
    pub(crate) payload_aliases: Vec<(String, String)>,
    tuple_to_name: BTreeMap<Vec<(SmolStr, NormType)>, String>,
    pub(crate) machine_names: BTreeMap<MachineId, String>,
    pub(crate) state_names: BTreeMap<(MachineId, StateId), String>,
    pub(crate) global_fun_names: BTreeMap<FunId, String>,
    pub(crate) pure_fun_names: BTreeMap<PureId, String>,
    pub(crate) global_param_names: BTreeMap<VarId, String>,
    pub(crate) global_param_defaults: BTreeMap<VarId, ConstVal>,
    pub(crate) event_is_ord: bool,
    used_type_names: BTreeSet<String>,
    next_record_id: usize,
}

impl RustTypeRegistry {
    pub(crate) fn build(core: &CoreProgram) -> Self {
        let mut used_type_names = BTreeSet::new();
        for reserved in [
            "MachineId",
            "Event",
            "Effect",
            "StepError",
            "PAny",
            "PDisplay",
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
        ] {
            used_type_names.insert(reserved.to_string());
        }

        let mut reg = Self {
            foreign_names: Vec::with_capacity(core.foreign_types.len()),
            enum_metas: Vec::with_capacity(core.enums.len()),
            event_metas: vec![None; core.events.len()],
            named_tuples: Vec::new(),
            payload_aliases: Vec::new(),
            tuple_to_name: BTreeMap::new(),
            machine_names: BTreeMap::new(),
            state_names: BTreeMap::new(),
            global_fun_names: BTreeMap::new(),
            pure_fun_names: BTreeMap::new(),
            global_param_names: BTreeMap::new(),
            global_param_defaults: BTreeMap::new(),
            event_is_ord: true,
            used_type_names,
            next_record_id: 0,
        };

        // 1. Foreign types
        for ft in &core.foreign_types {
            let name = reg.claim_type_name(&to_upper_ident(ft));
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
                rust_name,
                variants,
            });
        }

        // 3. Machine & state names (deterministic order)
        let mut used_machine_names = BTreeSet::new();
        for m in &core.machines {
            let base = to_upper_ident(&m.name);
            let mname = claim_unique(&mut used_machine_names, &base);
            reg.machine_names.insert(m.id, mname);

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

        // 6. Events (skip built-in `null` and all `ghost` events)
        let mut used_event_variants = BTreeSet::new();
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
                }
            }
            for &fid in &m.funs {
                reg.collect_fun(core, fid);
            }
            for st in &m.states {
                if let Some(entry_id) = st.entry {
                    reg.collect_fun(core, entry_id);
                }
                if let Some(exit_id) = st.exit {
                    reg.collect_fun(core, exit_id);
                }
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

        for &fid in &core.global_funs {
            reg.collect_fun(core, fid);
        }

        for p in &core.pures {
            if let Some(body) = &p.body
                && crate::expr::expr_uses_verif_only(body)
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

        // Determine if `Event` can derive `Eq, PartialOrd, Ord, Hash`.
        reg.event_is_ord = reg
            .event_metas
            .iter()
            .flatten()
            .all(|ev| norm_supports_ord_without_event(&ev.payload));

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
            HirStmt::Assert { cond, msg, .. } => {
                self.collect_expr(core, cond);
                if let Some(m) = msg {
                    self.collect_expr(core, m);
                }
            }
            HirStmt::Assume { .. } => {}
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
        let name = self.tuple_to_name.get(&fields)?;
        self.named_tuples.iter().find(|d| d.name == *name)
    }

    pub(crate) fn format_norm_type(&self, norm: &NormType, qualify: bool) -> String {
        let prefix = if qualify { "crate::types::" } else { "" };
        match norm {
            NormType::Unit => "()".to_string(),
            NormType::Bool => "bool".to_string(),
            NormType::Int => "i64".to_string(),
            NormType::Float => "f64".to_string(),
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
                format!("Option<{}>", self.format_norm_type(inner, qualify))
            }
            NormType::Seq(inner) => format!("Vec<{}>", self.format_norm_type(inner, qualify)),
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

    pub(crate) fn is_ord_norm(&self, norm: &NormType) -> bool {
        match norm {
            NormType::Float | NormType::Any => false,
            NormType::EventMsg => self.event_is_ord,
            NormType::Unit
            | NormType::Bool
            | NormType::Int
            | NormType::String
            | NormType::MachineRef
            | NormType::Enum(_)
            | NormType::Foreign(_) => true,
            NormType::Option(inner) | NormType::Seq(inner) | NormType::Set(inner) => {
                self.is_ord_norm(inner)
            }
            NormType::Map(k, v) => self.is_ord_norm(k) && self.is_ord_norm(v),
            NormType::Tuple(ts) => ts.iter().all(|t| self.is_ord_norm(t)),
            NormType::NamedTuple(fs) => fs.iter().all(|(_, t)| self.is_ord_norm(t)),
        }
    }

    pub(crate) fn default_expr_norm(&self, norm: &NormType, qualify: bool) -> String {
        let prefix = if qualify { "crate::types::" } else { "" };
        match norm {
            NormType::Unit => "()".to_string(),
            NormType::Bool => "false".to_string(),
            NormType::Int => "0i64".to_string(),
            NormType::Float => "0.0f64".to_string(),
            NormType::String => "String::new()".to_string(),
            NormType::Any => format!("{prefix}PAny::Null"),
            NormType::MachineRef => format!("{prefix}MachineId(0)"),
            NormType::EventMsg => format!("{prefix}Event::Halt"),
            NormType::Enum(eid) => {
                if let Some(en) = self.enum_metas.get(eid.0 as usize) {
                    format!("{prefix}{}::default()", en.rust_name)
                } else {
                    "0i64".to_string()
                }
            }
            NormType::Foreign(fid) => {
                if let Some(name) = self.foreign_names.get(*fid as usize) {
                    format!("{prefix}{name}::default()")
                } else {
                    "String::new()".to_string()
                }
            }
            NormType::Option(_) => "None".to_string(),
            NormType::Seq(_) => "Vec::new()".to_string(),
            NormType::Set(_) => "std::collections::BTreeSet::new()".to_string(),
            NormType::Map(_, _) => "std::collections::BTreeMap::new()".to_string(),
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
                    format!("{prefix}{name}::default()")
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

fn norm_supports_ord_without_event(norm: &NormType) -> bool {
    match norm {
        NormType::Float | NormType::Any | NormType::EventMsg => false,
        NormType::Unit
        | NormType::Bool
        | NormType::Int
        | NormType::String
        | NormType::MachineRef
        | NormType::Enum(_)
        | NormType::Foreign(_) => true,
        NormType::Option(inner) | NormType::Seq(inner) | NormType::Set(inner) => {
            norm_supports_ord_without_event(inner)
        }
        NormType::Map(k, v) => {
            norm_supports_ord_without_event(k) && norm_supports_ord_without_event(v)
        }
        NormType::Tuple(ts) => ts.iter().all(norm_supports_ord_without_event),
        NormType::NamedTuple(fs) => fs.iter().all(|(_, t)| norm_supports_ord_without_event(t)),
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
    warnings: &mut Vec<p_diag::Diagnostic>,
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
    w.writeln("/// Deterministic machine / actor reference identifier.");
    w.writeln("#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]");
    w.writeln("pub struct MachineId(pub u64);");
    w.blank();
    w.block("impl fmt::Display for MachineId", |w| {
        w.block(
            "fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result",
            |w| {
                w.writeln("write!(f, \"Machine({})\", self.0)");
            },
        );
    });
    w.blank();

    // PAny
    w.writeln("/// Dynamic value representation for P `any` / `data` types.");
    w.writeln("#[derive(Debug, Clone, PartialEq, Default)]");
    w.block("pub enum PAny", |w| {
        w.writeln("#[default]");
        w.writeln("Null,");
        w.writeln("Bool(bool),");
        w.writeln("Int(i64),");
        w.writeln("Float(f64),");
        w.writeln("String(String),");
        w.writeln("Machine(MachineId),");
    });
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
                });
            },
        );
    });
    w.blank();

    // StepError
    w.writeln("/// Error returned by Sans-I/O machine steps and compiled native monitors.");
    w.writeln("#[derive(Debug, Clone, PartialEq, Eq)]");
    w.block("pub enum StepError", |w| {
        w.writeln("AssertionFailed(String),");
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

    // Enums
    for en in &reg.enum_metas {
        if en.variants.is_empty() {
            w.writeln("#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]");
            w.writeln(&format!("pub enum {} {{}}", en.rust_name));
            w.blank();
            continue;
        }
        w.writeln("#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]");
        w.writeln("#[repr(i64)]");
        w.block(&format!("pub enum {}", en.rust_name), |w| {
            for (idx, v) in en.variants.iter().enumerate() {
                if idx == 0 {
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
            w.block("pub fn from_i64(v: i64) -> Option<Self>", |w| {
                w.block("match v", |w| {
                    for v in &en.variants {
                        w.writeln(&format!("{} => Some(Self::{}),", v.value, v.rust_name));
                    }
                    w.writeln("_ => None,");
                });
            });
        });
        w.blank();
        w.block(&format!("impl From<{}> for i64", en.rust_name), |w| {
            w.block(&format!("fn from(v: {}) -> Self", en.rust_name), |w| {
                w.writeln("v as i64");
            });
        });
        w.blank();
        w.block(&format!("impl fmt::Display for {}", en.rust_name), |w| {
            w.block(
                "fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result",
                |w| {
                    w.writeln("write!(f, \"{self:?}\")");
                },
            );
        });
        w.blank();
    }

    // Named-tuple structs (topologically sorted)
    for nt in &reg.named_tuples {
        let all_ord = nt.fields.iter().all(|(_, _, ty)| reg.is_ord_norm(ty));
        if all_ord {
            w.writeln("#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]");
        } else {
            w.writeln("#[derive(Debug, Clone, PartialEq, Default)]");
        }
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

    // Event enum
    if reg.event_is_ord {
        w.writeln("#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]");
    } else {
        w.writeln("#[derive(Debug, Clone, PartialEq)]");
    }
    w.block("pub enum Event", |w| {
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
    w.block("impl Default for Event", |w| {
        w.block("fn default() -> Self", |w| {
            w.writeln("Self::Halt");
        });
    });
    w.blank();
    w.block("impl Event", |w| {
        w.block("pub fn event_name(&self) -> &'static str", |w| {
            w.block("match self", |w| {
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

    // Effect enum
    w.writeln("/// Sans-I/O effect emitted by deterministic state machine transitions.");
    w.writeln("#[derive(Debug, Clone, PartialEq)]");
    w.block("pub enum Effect", |w| {
        w.writeln("Send { target: MachineId, event: Event },");
        w.writeln("Announce { event: Event },");
        w.writeln("Create { machine_type: &'static str, payload: Option<String> },");
        w.writeln("Print(String),");
        w.writeln("Halt,");
    });
    w.blank();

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
                                "if let Ok(idx) = template[start..end].parse::<usize>()",
                                |w| {
                                    w.block("if let Some(arg) = args.get(idx)", |w| {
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

    // Pure functions (skip verification-only pures)
    for p in &core.pures {
        if let Some(body) = &p.body
            && crate::expr::expr_uses_verif_only(body)
        {
            continue;
        }
        crate::stmt::emit_pure_fun(&mut w, core, reg, p, warnings);
        w.blank();
    }

    // Global helper functions
    for &fid in &core.global_funs {
        if let Some(f) = core.funs.get(fid.0 as usize) {
            crate::stmt::emit_global_fun(&mut w, core, reg, f, warnings);
            w.blank();
        }
    }

    // Optional `#[cfg(feature = "p-observe")]` JSON decoding helpers for compiled monitors
    emit_p_observe_decoders(&mut w, reg);

    w.finish()
}

fn emit_p_observe_decoders(w: &mut RustWriter, reg: &RustTypeRegistry) {
    w.writeln("#[cfg(feature = \"p-observe\")]");
    w.block("pub mod p_observe_decode", |w| {
        w.writeln("use super::*;");
        w.blank();
        w.block("pub trait FromJsonVal: Sized", |w| {
            w.writeln("fn from_json_val(v: &serde_json::Value) -> Result<Self, String>;");
        });
        w.blank();
        w.block("impl FromJsonVal for ()", |w| {
            w.block("fn from_json_val(_v: &serde_json::Value) -> Result<Self, String>", |w| {
                w.writeln("Ok(())");
            });
        });
        w.blank();
        w.block("impl FromJsonVal for bool", |w| {
            w.block("fn from_json_val(v: &serde_json::Value) -> Result<Self, String>", |w| {
                w.writeln("v.as_bool().ok_or_else(|| format!(\"expected bool, got {v}\"))");
            });
        });
        w.blank();
        w.block("impl FromJsonVal for i64", |w| {
            w.block("fn from_json_val(v: &serde_json::Value) -> Result<Self, String>", |w| {
                w.block("if let Some(i) = v.as_i64()", |w| {
                    w.writeln("return Ok(i);");
                });
                w.block("if let Some(s) = v.as_str()", |w| {
                    w.block("if let Ok(i) = s.parse::<i64>()", |w| {
                        w.writeln("return Ok(i);");
                    });
                });
                w.writeln("Err(format!(\"expected i64, got {v}\"))");
            });
        });
        w.blank();
        w.block("impl FromJsonVal for f64", |w| {
            w.block("fn from_json_val(v: &serde_json::Value) -> Result<Self, String>", |w| {
                w.writeln("v.as_f64().ok_or_else(|| format!(\"expected f64, got {v}\"))");
            });
        });
        w.blank();
        w.block("impl FromJsonVal for String", |w| {
            w.block("fn from_json_val(v: &serde_json::Value) -> Result<Self, String>", |w| {
                w.writeln("match v {");
                w.indent();
                w.writeln("serde_json::Value::String(s) => Ok(s.clone()),");
                w.writeln("other => Ok(other.to_string()),");
                w.dedent();
                w.writeln("}");
            });
        });
        w.blank();
        w.block("impl FromJsonVal for MachineId", |w| {
            w.block("fn from_json_val(v: &serde_json::Value) -> Result<Self, String>", |w| {
                w.block("if let Some(u) = v.as_u64()", |w| {
                    w.writeln("return Ok(MachineId(u));");
                });
                w.block("if let Some(i) = v.as_i64()", |w| {
                    w.writeln("return Ok(MachineId(i as u64));");
                });
                w.block("if let Some(s) = v.as_str()", |w| {
                    w.block("if let Ok(u) = s.parse::<u64>()", |w| {
                        w.writeln("return Ok(MachineId(u));");
                    });
                    w.writeln("let mut h: u64 = 0xcbf29ce484222325;");
                    w.block("for b in s.as_bytes()", |w| {
                        w.writeln("h ^= *b as u64;");
                        w.writeln("h = h.wrapping_mul(0x100000001b3);");
                    });
                    w.writeln("return Ok(MachineId(h));");
                });
                w.block("if v.is_null()", |w| {
                    w.writeln("return Ok(MachineId(0));");
                });
                w.writeln("Err(format!(\"expected MachineId, got {v}\"))");
            });
        });
        w.blank();
        w.block("impl FromJsonVal for PAny", |w| {
            w.block("fn from_json_val(v: &serde_json::Value) -> Result<Self, String>", |w| {
                w.block("match v", |w| {
                    w.writeln("serde_json::Value::Null => Ok(PAny::Null),");
                    w.writeln("serde_json::Value::Bool(b) => Ok(PAny::Bool(*b)),");
                    w.writeln("serde_json::Value::Number(n) => {");
                    w.indent();
                    w.writeln("if let Some(i) = n.as_i64() { Ok(PAny::Int(i)) }");
                    w.writeln("else { Ok(PAny::Float(n.as_f64().unwrap_or(0.0))) }");
                    w.dedent();
                    w.writeln("}");
                    w.writeln("serde_json::Value::String(s) => Ok(PAny::String(s.clone())),");
                    w.writeln("other => Ok(PAny::String(other.to_string())),");
                });
            });
        });
        w.blank();
        w.block("impl<T: FromJsonVal> FromJsonVal for Option<T>", |w| {
            w.block("fn from_json_val(v: &serde_json::Value) -> Result<Self, String>", |w| {
                w.block("if v.is_null()", |w| {
                    w.writeln("Ok(None)");
                });
                w.block("else", |w| {
                    w.writeln("Ok(Some(T::from_json_val(v)?))");
                });
            });
        });
        w.blank();
        w.block("impl<T: FromJsonVal> FromJsonVal for Vec<T>", |w| {
            w.block("fn from_json_val(v: &serde_json::Value) -> Result<Self, String>", |w| {
                w.writeln("let arr = v.as_array().ok_or_else(|| format!(\"expected array, got {v}\"))?;");
                w.writeln("arr.iter().map(T::from_json_val).collect()");
            });
        });
        w.blank();
        w.block("impl<T: FromJsonVal + Ord> FromJsonVal for BTreeSet<T>", |w| {
            w.block("fn from_json_val(v: &serde_json::Value) -> Result<Self, String>", |w| {
                w.writeln("let arr = v.as_array().ok_or_else(|| format!(\"expected set array, got {v}\"))?;");
                w.writeln("let mut out = BTreeSet::new();");
                w.block("for item in arr", |w| {
                    w.writeln("out.insert(T::from_json_val(item)?);");
                });
                w.writeln("Ok(out)");
            });
        });
        w.blank();
        w.block("impl<K: FromJsonVal + Ord, V: FromJsonVal> FromJsonVal for BTreeMap<K, V>", |w| {
            w.block("fn from_json_val(v: &serde_json::Value) -> Result<Self, String>", |w| {
                w.writeln("let mut out = BTreeMap::new();");
                w.block("if let Some(obj) = v.as_object()", |w| {
                    w.block("for (k, val) in obj", |w| {
                        w.writeln("let k_val = serde_json::Value::String(k.clone());");
                        w.writeln("out.insert(K::from_json_val(&k_val)?, V::from_json_val(val)?);");
                    });
                    w.writeln("return Ok(out);");
                });
                w.block("if let Some(arr) = v.as_array()", |w| {
                    w.block("for entry in arr", |w| {
                        w.writeln("let pair = entry.as_array().ok_or_else(|| format!(\"expected [k, v] pair, got {entry}\"))?;");
                        w.writeln("if pair.len() != 2 { return Err(format!(\"expected 2-element pair, got {entry}\")); }");
                        w.writeln("out.insert(K::from_json_val(&pair[0])?, V::from_json_val(&pair[1])?);");
                    });
                    w.writeln("return Ok(out);");
                });
                w.writeln("Err(format!(\"expected map object or pair array, got {v}\"))");
            });
        });
        w.blank();

        // Tuple impls (1..=6)
        for arity in 1..=6usize {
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
                        "fn from_json_val(v: &serde_json::Value) -> Result<Self, String>",
                        |w| {
                            w.writeln("let arr = v.as_array().ok_or_else(|| format!(\"expected tuple array, got {v}\"))?;");
                            w.writeln(&format!(
                                "if arr.len() != {arity} {{ return Err(format!(\"expected {arity}-tuple, got len {{}}\", arr.len())); }}"
                            ));
                            let elems: Vec<String> = (0..arity)
                                .map(|i| format!("T{i}::from_json_val(&arr[{i}])?"))
                                .collect();
                            if arity == 1 {
                                w.writeln(&format!("Ok(({},))", elems[0]));
                            } else {
                                w.writeln(&format!("Ok(({}))", elems.join(", ")));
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
                w.block("fn from_json_val(v: &serde_json::Value) -> Result<Self, String>", |w| {
                    w.writeln(&format!("Ok({ft}(String::from_json_val(v)?))"));
                });
            });
            w.blank();
        }

        // Enums
        for en in &reg.enum_metas {
            if en.variants.is_empty() {
                continue;
            }
            w.block(&format!("impl FromJsonVal for {}", en.rust_name), |w| {
                w.block("fn from_json_val(v: &serde_json::Value) -> Result<Self, String>", |w| {
                    w.block("if let Some(i) = v.as_i64()", |w| {
                        w.writeln(&format!(
                            "return {}::from_i64(i).ok_or_else(|| format!(\"invalid {} discriminant {{i}}\"));",
                            en.rust_name, en.rust_name
                        ));
                    });
                    w.block("if let Some(s) = v.as_str()", |w| {
                        w.block("match s", |w| {
                            for var in &en.variants {
                                if var.orig_name.as_str() == var.rust_name.as_str() {
                                    w.writeln(&format!(
                                        "{:?} => return Ok({}::{}),",
                                        var.orig_name.as_str(),
                                        en.rust_name,
                                        var.rust_name
                                    ));
                                } else {
                                    w.writeln(&format!(
                                        "{:?} | {:?} => return Ok({}::{}),",
                                        var.orig_name.as_str(),
                                        var.rust_name.as_str(),
                                        en.rust_name,
                                        var.rust_name
                                    ));
                                }
                            }
                            w.writeln("_ => {}");
                        });
                    });
                    w.writeln(&format!(
                        "Err(format!(\"invalid {} value: {{v}}\"))",
                        en.rust_name
                    ));
                });
            });
            w.blank();
        }

        // Named tuples
        for nt in &reg.named_tuples {
            w.block(&format!("impl FromJsonVal for {}", nt.name), |w| {
                w.block("fn from_json_val(v: &serde_json::Value) -> Result<Self, String>", |w| {
                    w.writeln("let obj = v.as_object().ok_or_else(|| format!(\"expected JSON object for record, got {v}\"))?;");
                    w.writeln(&format!("Ok({} {{", nt.name));
                    w.indent();
                    for (orig, rname, fty) in &nt.fields {
                        let ty_str = reg.format_norm_type(fty, false);
                        w.writeln(&format!(
                            "{rname}: <{ty_str} as FromJsonVal>::from_json_val(obj.get({:?}).ok_or_else(|| format!(\"missing field '{}' in {}\"))?)?,",
                            orig.as_str(),
                            orig.as_str(),
                            nt.name
                        ));
                    }
                    w.dedent();
                    w.writeln("})");
                });
            });
            w.blank();
        }

        // Event decoder
        w.block("impl FromJsonVal for Event", |w| {
            w.block("fn from_json_val(v: &serde_json::Value) -> Result<Self, String>", |w| {
                w.block("if let Some(name) = v.as_str()", |w| {
                    w.writeln("return Event::from_json_record(name, &serde_json::Value::Null);");
                });
                w.block("if let Some(obj) = v.as_object()", |w| {
                    w.writeln("let name = obj.get(\"event\").and_then(|e| e.as_str()).ok_or_else(|| format!(\"expected 'event' string field in {v}\"))?;");
                    w.writeln("let payload = obj.get(\"payload\").unwrap_or(&serde_json::Value::Null);");
                    w.writeln("return Event::from_json_record(name, payload);");
                });
                w.writeln("Err(format!(\"expected Event JSON string or object, got {v}\"))");
            });
        });
    });
    w.blank();
    w.writeln("#[cfg(feature = \"p-observe\")]");
    w.block("impl Event", |w| {
        w.block(
            "pub fn from_json_record(event_name: &str, payload: &serde_json::Value) -> Result<Self, String>",
            |w| {
                w.writeln("use p_observe_decode::FromJsonVal;");
                w.block("match event_name", |w| {
                    w.writeln("\"halt\" => Ok(Self::Halt),");
                    for ev in reg.event_metas.iter().flatten() {
                        if ev.is_halt {
                            continue;
                        }
                        if ev.is_unit {
                            w.writeln(&format!(
                                "{:?} => Ok(Self::{}),",
                                ev.orig_name.as_str(),
                                ev.variant_name
                            ));
                        } else if ev.is_boxed {
                            let ty_str = reg.format_norm_type(&ev.payload, false);
                            w.writeln(&format!(
                                "{:?} => Ok(Self::{}(Box::new(<{ty_str} as FromJsonVal>::from_json_val(payload)?))),",
                                ev.orig_name.as_str(),
                                ev.variant_name
                            ));
                        } else {
                            let ty_str = reg.format_norm_type(&ev.payload, false);
                            w.writeln(&format!(
                                "{:?} => Ok(Self::{}(<{ty_str} as FromJsonVal>::from_json_val(payload)?)),",
                                ev.orig_name.as_str(),
                                ev.variant_name
                            ));
                        }
                    }
                    w.writeln("other => Err(format!(\"unknown P event '{other}'\")),");
                });
            },
        );
    });
}

/// Sanitizes any P identifier into a safe Rust identifier (avoiding all Rust keywords).
pub(crate) fn sanitize_ident(raw: &str) -> String {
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
        s.insert_str(0, "p_");
    }
    if is_rust_keyword(&s) {
        s.insert_str(0, "p_");
    }
    s
}

/// Converts a P type/event/state/enum identifier into a Rust UpperCamel/Type identifier.
pub(crate) fn to_upper_ident(raw: &str) -> String {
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
