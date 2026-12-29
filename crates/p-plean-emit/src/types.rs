//! P -> PLean type lowering, identifier sanitization, and deterministic named-tuple synthesis.

use std::collections::{BTreeMap, BTreeSet};

use p_ir::CoreProgram;
use p_ir::p_sema::hir::{HirExpr, HirExprKind, HirLValue, HirLValueKind, HirStmt};
use p_ir::p_sema::ty::PType;
use smol_str::SmolStr;

/// Normalized structural key for PLean types.
///
/// Crucially, `Machine`, `NamedMachine(_)`, `Interface(_)`, and `EventSet(_)` all normalize
/// to `NormType::MachineRef` so structurally identical named-tuple payloads (such as
/// `(proposalId: int, acceptor: Acceptor)` vs. `(proposalId: int, acceptor: machine)` in
/// `4_Paxos`) share a single Lean `structure` declaration and typecheck cleanly together.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum NormType {
    Unit,
    Bool,
    Int,
    Float,
    String,
    MachineRef,
    EventMsg,
    Enum(SmolStr),
    Foreign(SmolStr),
    Option(Box<NormType>),
    Seq(Box<NormType>),
    Set(Box<NormType>),
    Map(Box<NormType>, Box<NormType>),
    Tuple(Vec<NormType>),
    NamedTuple(Vec<(SmolStr, NormType)>),
}

/// A synthesized PLean `type <Name> = (f1 : T1, ...)` named-tuple structure declaration.
#[derive(Debug, Clone)]
pub(crate) struct NamedTupleDef {
    pub(crate) name: String,
    pub(crate) fields: Vec<(SmolStr, NormType)>,
}

/// Deterministic registry of synthesized named-tuple `type` declarations and reserved names.
pub(crate) struct TypeRegistry {
    /// Ordered list of synthesized named-tuple defs (inner structs strictly before outer structs).
    pub(crate) named_tuples: Vec<NamedTupleDef>,
    /// Lookup from normalized field list -> synthesized Lean type name.
    tuple_to_name: BTreeMap<Vec<(SmolStr, NormType)>, String>,
    /// All names already claimed in the pmodule namespace (to guarantee zero collisions).
    used_names: BTreeSet<String>,
    /// Counter for fallback synthesized names.
    next_tuple_id: usize,
}

impl TypeRegistry {
    pub(crate) fn build(core: &CoreProgram) -> Self {
        let mut used_names = BTreeSet::new();
        for ft in &core.foreign_types {
            used_names.insert(sanitize_ident(ft));
        }
        for e in &core.enums {
            used_names.insert(sanitize_ident(&e.name));
        }
        for ev in &core.events {
            if !ev.is_builtin {
                used_names.insert(sanitize_ident(&ev.name));
            }
        }
        for m in &core.machines {
            used_names.insert(sanitize_ident(&m.name));
        }
        for p in &core.pures {
            used_names.insert(sanitize_ident(&p.name));
        }
        for &fid in &core.global_funs {
            if let Some(f) = core.funs.get(fid.0 as usize) {
                used_names.insert(sanitize_ident(&f.name));
            }
        }
        for v in &core.vars {
            if v.role == p_ir::p_sema::hir::VarRole::GlobalParam {
                used_names.insert(sanitize_ident(&v.name));
            }
        }

        let mut reg = Self {
            named_tuples: Vec::new(),
            tuple_to_name: BTreeMap::new(),
            used_names,
            next_tuple_id: 0,
        };

        // 1. Event payloads in deterministic declaration order (gives nice `t_<event>` names).
        for ev in &core.events {
            if ev.is_builtin || matches!(ev.payload, PType::Null) {
                continue;
            }
            let hint = format!("t_{}", sanitize_ident(&ev.name));
            reg.collect_type(core, &ev.payload, Some(&hint));
        }

        // 2. Machine fields & global parameters in deterministic order.
        for m in &core.machines {
            for &vid in &m.fields {
                if let Some(v) = core.vars.get(vid.0 as usize) {
                    reg.collect_type(core, &v.ty, None);
                }
            }
        }
        for v in &core.vars {
            if v.role == p_ir::p_sema::hir::VarRole::GlobalParam {
                reg.collect_type(core, &v.ty, None);
            }
        }

        // 3. Pure functions & foreign global functions.
        for p in &core.pures {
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
        for &fid in &core.global_funs {
            if let Some(f) = core.funs.get(fid.0 as usize) {
                for &vid in &f.params {
                    if let Some(v) = core.vars.get(vid.0 as usize) {
                        reg.collect_type(core, &v.ty, None);
                    }
                }
                reg.collect_type(core, &f.ret, None);
                for e in &f.requires {
                    reg.collect_expr(core, e);
                }
                for e in &f.ensures {
                    reg.collect_expr(core, e);
                }
            }
        }

        // 4. All machine state entries, exits, and handlers in deterministic order.
        for m in &core.machines {
            for st in &m.states {
                if let Some(entry_id) = st.entry {
                    reg.collect_fun(core, entry_id);
                }
                if let Some(exit_id) = st.exit {
                    reg.collect_fun(core, exit_id);
                }
                for (_, act) in &st.handlers {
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

        // 5. Verification declarations.
        for ax in &core.verif.axioms {
            reg.collect_expr(core, &ax.body);
        }
        for ic in &core.verif.inits {
            reg.collect_expr(core, &ic.body);
        }
        for inv in &core.verif.invariants {
            reg.collect_expr(core, &inv.body);
        }

        reg
    }

    fn collect_fun(&mut self, core: &CoreProgram, fid: p_ir::p_sema::FunId) {
        let Some(f) = core.funs.get(fid.0 as usize) else {
            return;
        };
        for &vid in &f.params {
            if let Some(v) = core.vars.get(vid.0 as usize) {
                self.collect_type(core, &v.ty, None);
            }
        }
        for &vid in &f.locals {
            if let Some(v) = core.vars.get(vid.0 as usize) {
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
                self.collect_expr(core, cond);
                if let Some(m) = msg {
                    self.collect_expr(core, m);
                }
            }
            HirStmt::Print { msg, .. } => self.collect_expr(core, msg),
            HirStmt::Return { value: Some(v), .. } => self.collect_expr(core, v),
            HirStmt::Assign { lhs, rhs, .. } => {
                self.collect_lvalue(core, lhs);
                self.collect_expr(core, rhs);
            }
            HirStmt::Insert {
                lhs, index, value, ..
            } => {
                self.collect_lvalue(core, lhs);
                self.collect_expr(core, index);
                self.collect_expr(core, value);
            }
            HirStmt::Add { lhs, value, .. } => {
                self.collect_lvalue(core, lhs);
                self.collect_expr(core, value);
            }
            HirStmt::Remove { lhs, key, .. } => {
                self.collect_lvalue(core, lhs);
                self.collect_expr(core, key);
            }
            HirStmt::While {
                cond,
                invariants,
                done_with,
                decreasing,
                body,
                ..
            } => {
                self.collect_expr(core, cond);
                for inv in invariants {
                    self.collect_expr(core, &inv.body);
                }
                if let Some(d) = done_with {
                    self.collect_expr(core, d);
                }
                if let Some(d) = decreasing {
                    self.collect_expr(core, d);
                }
                self.collect_stmt(core, body);
            }
            HirStmt::Foreach {
                collection,
                invariants,
                body,
                ..
            } => {
                self.collect_expr(core, collection);
                for inv in invariants {
                    self.collect_expr(core, &inv.body);
                }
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
            HirStmt::Raise { event, args, .. } | HirStmt::Announce { event, args, .. } => {
                self.collect_expr(core, event);
                for a in args {
                    self.collect_expr(core, a);
                }
            }
            HirStmt::Send {
                target,
                event,
                args,
                ..
            } => {
                self.collect_expr(core, target);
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
            | HirExprKind::MachineFieldAccess { base: expr, .. }
            | HirExprKind::EventPayloadAccess { base: expr, .. }
            | HirExprKind::TupleAccess { base: expr, .. }
            | HirExprKind::Keys(expr)
            | HirExprKind::Values(expr)
            | HirExprKind::Sizeof(expr)
            | HirExprKind::Inflight(expr)
            | HirExprKind::Sent(expr)
            | HirExprKind::Received(expr)
            | HirExprKind::StateOf(expr)
            | HirExprKind::Is { expr, .. } => self.collect_expr(core, expr),
            HirExprKind::Binary { lhs, rhs, .. }
            | HirExprKind::Index {
                base: lhs,
                index: rhs,
            }
            | HirExprKind::Targets {
                expr: lhs,
                target: rhs,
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
            HirExprKind::NewSends { body, .. } => self.collect_expr(core, body),
            HirExprKind::Quant { binders, body, .. } => {
                for &vid in binders {
                    if let Some(v) = core.vars.get(vid.0 as usize) {
                        self.collect_type(core, &v.ty, None);
                    }
                }
                self.collect_expr(core, body);
            }
            _ => {}
        }
    }

    fn collect_type(&mut self, core: &CoreProgram, ty: &PType, name_hint: Option<&str>) {
        let norm = normalize_type(core, ty);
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
                // Post-order: register inner named tuples first so declarations are topologically sorted.
                for (_, fty) in fields {
                    self.register_norm(fty, None);
                }
                if !self.tuple_to_name.contains_key(fields) {
                    let chosen = self.alloc_tuple_name(name_hint);
                    self.tuple_to_name.insert(fields.clone(), chosen.clone());
                    self.named_tuples.push(NamedTupleDef {
                        name: chosen,
                        fields: fields.clone(),
                    });
                }
            }
            _ => {}
        }
    }

    fn alloc_tuple_name(&mut self, hint: Option<&str>) -> String {
        if let Some(h) = hint {
            let base = sanitize_ident(h);
            if self.used_names.insert(base.clone()) {
                return base;
            }
        }
        loop {
            let candidate = format!("tRecord_{}", self.next_tuple_id);
            self.next_tuple_id += 1;
            if self.used_names.insert(candidate.clone()) {
                return candidate;
            }
        }
    }

    /// Formats a `NormType` as a Lean type expression (with outer parens if `atom` is true and
    /// the type is an application or product).
    pub(crate) fn format_norm_type(&self, norm: &NormType, atom: bool) -> String {
        let (s, compound) = match norm {
            NormType::Unit => ("Unit".to_string(), false),
            NormType::Bool => ("Bool".to_string(), false),
            NormType::Int => ("Int".to_string(), false),
            NormType::Float => ("Float".to_string(), false),
            NormType::String => ("String".to_string(), false),
            NormType::MachineRef => ("PLean.MachineRef".to_string(), false),
            NormType::EventMsg => ("PLean.Msg E".to_string(), true),
            NormType::Enum(name) | NormType::Foreign(name) => (sanitize_ident(name), false),
            NormType::Option(inner) => (
                format!("Option {}", self.format_norm_type(inner, true)),
                true,
            ),
            NormType::Seq(inner) => (format!("List {}", self.format_norm_type(inner, true)), true),
            NormType::Set(inner) => (format!("PSet {}", self.format_norm_type(inner, true)), true),
            NormType::Map(k, v) => (
                format!(
                    "PMap {} {}",
                    self.format_norm_type(k, true),
                    self.format_norm_type(v, true)
                ),
                true,
            ),
            NormType::Tuple(elems) => {
                if elems.is_empty() {
                    ("Unit".to_string(), false)
                } else if elems.len() == 1 {
                    return self.format_norm_type(&elems[0], atom);
                } else {
                    let parts: Vec<String> = elems
                        .iter()
                        .map(|t| self.format_norm_type(t, true))
                        .collect();
                    (parts.join(" × "), true)
                }
            }
            NormType::NamedTuple(fields) => {
                if let Some(name) = self.tuple_to_name.get(fields) {
                    (name.clone(), false)
                } else {
                    // Fallback (should not happen after `build`).
                    let parts: Vec<String> = fields
                        .iter()
                        .map(|(n, t)| {
                            format!(
                                "{} : {}",
                                sanitize_ident(n),
                                self.format_norm_type(t, false)
                            )
                        })
                        .collect();
                    (format!("({})", parts.join(", ")), false)
                }
            }
        };
        if atom && compound {
            format!("({s})")
        } else {
            s
        }
    }

    pub(crate) fn format_ptype(&self, core: &CoreProgram, ty: &PType, atom: bool) -> String {
        let norm = normalize_type(core, ty);
        self.format_norm_type(&norm, atom)
    }

    /// Formats a quantifier binder's type in specifications (preserving machine & event kind names
    /// so PLean auto-injects `is_<M>` / `is_<ev>` guards and enables field-projection sugar).
    pub(crate) fn format_quant_binder_type(&self, core: &CoreProgram, ty: &PType) -> String {
        match ty {
            PType::NamedMachine(mid) => core
                .machines
                .get(mid.0 as usize)
                .map(|m| sanitize_ident(&m.name))
                .unwrap_or_else(|| "PLean.MachineRef".to_string()),
            PType::EventInstance(eid) => core
                .events
                .get(eid.0 as usize)
                .map(|e| sanitize_ident(&e.name))
                .unwrap_or_else(|| "PLean.Msg E".to_string()),
            PType::Event => "PLean.Msg E".to_string(),
            other => self.format_ptype(core, other, false),
        }
    }

    /// Looks up the synthesized structure name for a `PType::NamedTuple`.
    pub(crate) fn named_tuple_name(&self, core: &CoreProgram, ty: &PType) -> Option<&str> {
        let norm = normalize_type(core, ty);
        if let NormType::NamedTuple(fields) = norm {
            self.tuple_to_name.get(&fields).map(String::as_str)
        } else {
            None
        }
    }

    /// Returns the canonical PLean default value expression for a given `PType`.
    pub(crate) fn default_expr(&self, core: &CoreProgram, ty: &PType) -> String {
        match ty {
            PType::Bool => "false".to_string(),
            PType::Int => "(0 : Int)".to_string(),
            PType::Float => "(0.0 : Float)".to_string(),
            PType::String => "\"\"".to_string(),
            PType::Null => "()".to_string(),
            PType::Set(_) => "PSet.empty".to_string(),
            PType::Map(_, _) => "PMap.empty".to_string(),
            PType::Seq(_) => "[]".to_string(),
            PType::Option(_) => "none".to_string(),
            PType::Machine | PType::NamedMachine(_) | PType::Interface(_) | PType::EventSet(_) => {
                "PLean.MachineRef.null".to_string()
            }
            PType::Enum(eid) => {
                if let Some(en) = core.enums.get(eid.0 as usize) {
                    if let Some((min_name, _)) = en.elements.iter().min_by_key(|(_, val)| *val) {
                        return format!(
                            "{}.{}",
                            sanitize_ident(&en.name),
                            sanitize_ident(min_name)
                        );
                    }
                    return format!("(default : {})", sanitize_ident(&en.name));
                }
                "default".to_string()
            }
            PType::Foreign(fid) => {
                if let Some(name) = core.foreign_types.get(fid.0 as usize) {
                    format!("(default : {})", sanitize_ident(name))
                } else {
                    "default".to_string()
                }
            }
            PType::NamedTuple(_) => {
                if let Some(name) = self.named_tuple_name(core, ty) {
                    format!("(default : {name})")
                } else {
                    "default".to_string()
                }
            }
            PType::Tuple(ts) => {
                if ts.is_empty() {
                    "()".to_string()
                } else if ts.len() == 1 {
                    self.default_expr(core, &ts[0])
                } else {
                    let parts: Vec<String> =
                        ts.iter().map(|t| self.default_expr(core, t)).collect();
                    format!("({})", parts.join(", "))
                }
            }
            _ => "default".to_string(),
        }
    }

    pub(crate) fn claim_unique_name(&mut self, base: &str) -> String {
        let clean = sanitize_ident(base);
        if self.used_names.insert(clean.clone()) {
            return clean;
        }
        let mut i = 1usize;
        loop {
            let cand = format!("{clean}_{i}");
            if self.used_names.insert(cand.clone()) {
                return cand;
            }
            i += 1;
        }
    }
}

pub(crate) fn normalize_type(core: &CoreProgram, ty: &PType) -> NormType {
    match ty {
        PType::Null | PType::Error | PType::Any | PType::Data => NormType::Unit,
        PType::Bool => NormType::Bool,
        PType::Int => NormType::Int,
        PType::Float => NormType::Float,
        PType::String => NormType::String,
        PType::Machine | PType::NamedMachine(_) | PType::Interface(_) | PType::EventSet(_) => {
            NormType::MachineRef
        }
        PType::Event | PType::EventInstance(_) => NormType::EventMsg,
        PType::Enum(eid) => {
            let name = core
                .enums
                .get(eid.0 as usize)
                .map(|e| e.name.clone())
                .unwrap_or_else(|| SmolStr::new_static("UnknownEnum"));
            NormType::Enum(name)
        }
        PType::Foreign(fid) => {
            let name = core
                .foreign_types
                .get(fid.0 as usize)
                .cloned()
                .unwrap_or_else(|| SmolStr::new_static("UnknownForeign"));
            NormType::Foreign(name)
        }
        PType::Option(inner) => NormType::Option(Box::new(normalize_type(core, inner))),
        PType::Seq(inner) => NormType::Seq(Box::new(normalize_type(core, inner))),
        PType::Set(inner) => NormType::Set(Box::new(normalize_type(core, inner))),
        PType::Map(k, v) => NormType::Map(
            Box::new(normalize_type(core, k)),
            Box::new(normalize_type(core, v)),
        ),
        PType::Tuple(elems) => {
            NormType::Tuple(elems.iter().map(|t| normalize_type(core, t)).collect())
        }
        PType::NamedTuple(fields) => NormType::NamedTuple(
            fields
                .iter()
                .map(|(n, t)| (n.clone(), normalize_type(core, t)))
                .collect(),
        ),
    }
}

/// Returns `true` if `ty` is a P container whose equality in handlers must use `==` (not `=`).
pub(crate) fn is_extensional_container(ty: &PType) -> bool {
    matches!(ty, PType::Set(_) | PType::Map(_, _))
}

/// Returns `true` if `ty` is or transitively contains a `PSet` or `PMap`.
pub(crate) fn contains_extensional_container(ty: &PType) -> bool {
    match ty {
        PType::Set(_) | PType::Map(_, _) => true,
        PType::Option(inner) | PType::Seq(inner) => contains_extensional_container(inner),
        PType::Tuple(elems) => elems.iter().any(contains_extensional_container),
        PType::NamedTuple(fields) => fields
            .iter()
            .any(|(_, fty)| contains_extensional_container(fty)),
        _ => false,
    }
}

/// Returns `true` if structural equality on `ty` would compare a nested `PSet` or `PMap` by
/// update history rather than extensionally (`(set[T], U)`, `seq[set[T]]`, `option[map[K, V]]`,
/// `set[set[T]]`, `map[K, set[V]]`, `map[set[K], V]`, etc.).
pub(crate) fn has_nested_extensional_container(ty: &PType) -> bool {
    match ty {
        PType::Set(elem) => contains_extensional_container(elem),
        PType::Map(k, v) => contains_extensional_container(k) || contains_extensional_container(v),
        PType::Option(inner) | PType::Seq(inner) => contains_extensional_container(inner),
        PType::Tuple(elems) => elems.iter().any(contains_extensional_container),
        PType::NamedTuple(fields) => fields
            .iter()
            .any(|(_, fty)| contains_extensional_container(fty)),
        _ => false,
    }
}

/// Sanitizes a P identifier into a valid Lean 4 identifier that does not collide with
/// Lean 4 / PLean reserved keywords.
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
        s.insert(0, '_');
    }
    if is_lean_keyword(&s) {
        s.push('_');
    }
    s
}

/// Sanitizes a Lean `pmodule` name (must start with an ASCII letter).
pub fn sanitize_module_name(raw: &str) -> String {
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
    if s.is_empty() || !s.as_bytes()[0].is_ascii_alphabetic() {
        s.insert(0, 'M');
    }
    if is_lean_keyword(&s) {
        s.push('_');
    }
    s
}

fn is_lean_keyword(s: &str) -> bool {
    matches!(
        s,
        // Lean 4 language keywords & core syntax
        "abbrev"
            | "attribute"
            | "axiom"
            | "break"
            | "by"
            | "calc"
            | "catch"
            | "class"
            | "continue"
            | "decide"
            | "def"
            | "deriving"
            | "do"
            | "elab"
            | "else"
            | "end"
            | "example"
            | "exists"
            | "export"
            | "finally"
            | "for"
            | "forall"
            | "from"
            | "fun"
            | "have"
            | "if"
            | "import"
            | "in"
            | "inductive"
            | "instance"
            | "lemma"
            | "let"
            | "local"
            | "macro"
            | "match"
            | "mut"
            | "mutual"
            | "namespace"
            | "nomatch"
            | "noncomputable"
            | "opaque"
            | "open"
            | "partial"
            | "private"
            | "protected"
            | "pure"
            | "return"
            | "scoped"
            | "section"
            | "set_option"
            | "show"
            | "sorry"
            | "structure"
            | "syntax"
            | "then"
            | "theorem"
            | "throw"
            | "try"
            | "universe"
            | "unsafe"
            | "variable"
            | "where"
            | "while"
            | "with"
            // Lean core sorts & PLean built-in type/module constants
            | "Prop"
            | "Type"
            | "Sort"
            | "PLean"
            | "PSet"
            | "PMap"
            // PLean DSL keywords & `#gen_module`-reserved identifiers
            | "pmodule"
            | "paxiom"
            | "pinstance"
            | "pnew"
            | "function"
            | "system"
            | "observes"
            | "done_with"
            | "decreasing"
            | "new_sends"
            | "ref"
            | "GW"
            | "HM"
            | "prog"
            | "InitConditions"
            | "AllInv"
            | "NoHalt"
            | "Transient"
            | "Waiting"
            | "safe"
            | "safe_fifo"
            | "hs"
            | "pref"
            | "suff"
            | "exit"
    )
}
