//! Core P IR -> 3-address register bytecode compiler (strips `ghost`, Wave 2B `W2B-1`).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use p_diag::{Diagnostic, codes};
use p_ir::p_sema::hir::{
    CollectionOp, ConstVal, EVENT_HALT, EVENT_NULL, EventId, FunId, FunRole, HirExpr, HirExprKind,
    HirLValue, HirLValueKind, HirQuery, HirStateAction, HirStmt, PureId, QueryOp, QueryOver, VarId,
    VarRole,
};
use p_ir::p_sema::ty::PType;
use p_ir::p_sema::{BinOp, CastKind, EnumElemId, EnumId, MachineKind, UnaryOp};
use p_ir::{CoreProgram, IrFun, IrPure};
use p_span::Span;
use rustc_hash::{FxHashMap, FxHashSet};
use smol_str::SmolStr;

use crate::builtins::is_built_in;
use crate::code::{
    CODE_EVENT_HALT, CODE_EVENT_NULL, Code, CodeAction, CodeConst, CodeEnum, CodeEvent, CodeField,
    CodeFun, CodeGlobalParam, CodeInterface, CodeMachine, CodePlan, CodePlanMonitor, CodeState,
    ConstIdx, FieldInit, FuncId, Instr, Pc, RecvCaseCode, Reg, StateActionCode, TypeIdx,
};
use crate::value::{EMPTY_STR_ID, StrId, StringInterner, Value};

/// Compiles a desugared [`CoreProgram`] into an immutable, thread-safe [`Arc<Code>`].
///
/// All `ghost` declarations (fields, events, locals, sends, announces, and assignments to
/// ghost variables) are stripped 100% from the emitted bytecode and machine field tables.
pub fn compile_program(core: &CoreProgram) -> Result<Arc<Code>, Vec<Diagnostic>> {
    let mut b = CodeBuilder::new(core);
    b.build()?;
    Ok(Arc::new(b.finish()))
}

struct CodeBuilder<'a> {
    core: &'a CoreProgram,
    strings: StringInterner,
    consts: Vec<CodeConst>,
    const_index: FxHashMap<CodeConst, ConstIdx>,
    types: Vec<PType>,
    type_index: FxHashMap<PType, TypeIdx>,
    named_tuple_schemas: Vec<Vec<StrId>>,
    named_tuple_schema_index: FxHashMap<Vec<StrId>, u32>,

    enums: Vec<CodeEnum>,
    events: Vec<CodeEvent>,
    event_id_map: FxHashMap<EventId, u32>,
    hir_event_map: Vec<Option<u32>>,
    event_sets: Vec<BTreeSet<u32>>,
    interfaces: Vec<CodeInterface>,
    global_params: Vec<CodeGlobalParam>,
    global_param_slot: FxHashMap<VarId, u16>,
    field_slot: FxHashMap<VarId, u16>,
    pure_fn_map: FxHashMap<PureId, FuncId>,
    verif_only_pures: FxHashSet<PureId>,

    machines: Vec<CodeMachine>,
    funs: Vec<CodeFun>,
    plans: Vec<CodePlan>,
    unhashed: Vec<Vec<bool>>,
    errors: Vec<Diagnostic>,
}

impl<'a> CodeBuilder<'a> {
    fn new(core: &'a CoreProgram) -> Self {
        Self {
            core,
            strings: StringInterner::new(),
            consts: Vec::new(),
            const_index: FxHashMap::default(),
            types: Vec::new(),
            type_index: FxHashMap::default(),
            named_tuple_schemas: Vec::new(),
            named_tuple_schema_index: FxHashMap::default(),
            enums: Vec::new(),
            events: Vec::new(),
            event_id_map: FxHashMap::default(),
            hir_event_map: Vec::new(),
            event_sets: Vec::new(),
            interfaces: Vec::new(),
            global_params: Vec::new(),
            global_param_slot: FxHashMap::default(),
            field_slot: FxHashMap::default(),
            pure_fn_map: FxHashMap::default(),
            verif_only_pures: FxHashSet::default(),
            machines: Vec::new(),
            funs: Vec::new(),
            plans: Vec::new(),
            unhashed: Vec::new(),
            errors: Vec::new(),
        }
    }

    fn intern_str(&mut self, s: &str) -> StrId {
        self.strings.intern(s)
    }

    fn intern_const(&mut self, c: CodeConst) -> ConstIdx {
        if let Some(&idx) = self.const_index.get(&c) {
            return idx;
        }
        let idx = self.consts.len() as ConstIdx;
        self.consts.push(c);
        self.const_index.insert(c, idx);
        idx
    }

    fn intern_named_tuple_schema(&mut self, names: &[SmolStr]) -> u32 {
        let key: Vec<StrId> = names.iter().map(|n| self.intern_str(n.as_str())).collect();
        if let Some(&id) = self.named_tuple_schema_index.get(&key) {
            return id;
        }
        let id = self.named_tuple_schemas.len() as u32;
        self.named_tuple_schemas.push(key.clone());
        self.named_tuple_schema_index.insert(key, id);
        id
    }

    fn intern_nested_schemas(&mut self, ty: &PType) {
        match ty {
            PType::NamedTuple(fields) => {
                let names: Vec<SmolStr> = fields.iter().map(|(n, _)| n.clone()).collect();
                self.intern_named_tuple_schema(&names);
                for (_, fty) in fields {
                    self.intern_nested_schemas(fty);
                }
            }
            PType::Tuple(elems) => {
                for t in elems {
                    self.intern_nested_schemas(t);
                }
            }
            PType::Seq(inner) | PType::Set(inner) | PType::Option(inner) => {
                self.intern_nested_schemas(inner);
            }
            PType::Map(k, v) => {
                self.intern_nested_schemas(k);
                self.intern_nested_schemas(v);
            }
            _ => {}
        }
    }

    fn intern_type(&mut self, ty: &PType) -> TypeIdx {
        if let Some(&idx) = self.type_index.get(ty) {
            return idx;
        }
        self.intern_nested_schemas(ty);
        let idx = self.types.len() as TypeIdx;
        self.types.push(ty.clone());
        self.type_index.insert(ty.clone(), idx);
        idx
    }

    fn map_event_id(&self, eid: EventId) -> Option<u32> {
        self.event_id_map.get(&eid).copied()
    }

    fn build(&mut self) -> Result<(), Vec<Diagnostic>> {
        self.build_enums();
        self.build_events();
        self.build_event_sets();
        self.build_interfaces();
        self.build_global_params();
        self.build_machines_and_unhashed();
        self.build_pure_map();
        self.build_verif_only_pures();
        self.compile_all_funs();
        self.compile_all_pures();
        self.mark_null_pollers();
        self.build_plans();

        if self.errors.is_empty() {
            Ok(())
        } else {
            Err(std::mem::take(&mut self.errors))
        }
    }

    /// Sets [`CodeMachine::polls_null`] from state handlers and from every `receive` that code of
    /// the machine, including the global functions it calls, may execute.
    fn mark_null_pollers(&mut self) {
        let mut callers: Vec<Vec<FuncId>> = vec![Vec::new(); self.funs.len()];
        let mut work: Vec<FuncId> = Vec::new();
        for fun in &self.funs {
            for instr in &fun.instructions {
                match instr {
                    Instr::Call(_, callee, _, _) => callers[*callee as usize].push(fun.id),
                    Instr::Receive(cases)
                        if cases.iter().any(|c| c.events.contains(&CODE_EVENT_NULL)) =>
                    {
                        work.push(fun.id);
                    }
                    _ => {}
                }
            }
        }
        let mut seen: BTreeSet<FuncId> = work.iter().copied().collect();
        while let Some(fid) = work.pop() {
            if let Some(owner) = self.funs[fid as usize].owner {
                self.machines[owner as usize].polls_null = true;
            }
            for &caller in &callers[fid as usize] {
                if seen.insert(caller) {
                    work.push(caller);
                }
            }
        }
        for m in &mut self.machines {
            m.polls_null |= m.states.iter().any(|s| {
                matches!(
                    s.handlers.get(&CODE_EVENT_NULL),
                    Some(StateActionCode::Do { .. } | StateActionCode::Goto { .. })
                )
            });
        }
    }

    fn build_enums(&mut self) {
        self.enums.reserve(self.core.enums.len());
        for e in &self.core.enums {
            let mut elements = Vec::with_capacity(e.elements.len());
            for (n, v) in &e.elements {
                match i32::try_from(*v) {
                    Ok(iv) => elements.push((n.clone(), iv)),
                    Err(_) => {
                        self.errors.push(
                            Diagnostic::error(
                                e.span,
                                format!(
                                    "enum '{}' element '{}' value {} overflows 32-bit signed integer",
                                    e.name, n, v
                                ),
                            )
                            .with_code(codes::E_IR_LOWERING),
                        );
                        elements.push((n.clone(), 0));
                    }
                }
            }
            let default_value = elements.iter().map(|(_, v)| *v).min().unwrap_or(0);
            self.enums.push(CodeEnum {
                id: e.id.0,
                name: e.name.clone(),
                elements,
                default_value,
            });
        }
    }

    fn build_events(&mut self) {
        let null_ty = self.intern_type(&PType::Null);

        if self.core.events.is_empty() {
            self.events.push(CodeEvent {
                id: CODE_EVENT_NULL,
                name: SmolStr::new_static("null"),
                is_builtin: true,
                payload_ty: null_ty,
            });
            self.events.push(CodeEvent {
                id: CODE_EVENT_HALT,
                name: SmolStr::new_static("halt"),
                is_builtin: true,
                payload_ty: null_ty,
            });
            self.event_id_map.insert(EVENT_NULL, CODE_EVENT_NULL);
            self.event_id_map.insert(EVENT_HALT, CODE_EVENT_HALT);
            self.hir_event_map = vec![Some(CODE_EVENT_NULL), Some(CODE_EVENT_HALT)];
            return;
        }

        // Strip all `is_ghost` events while preserving dense IDs (`0 = null`, `1 = halt`, `2..`).
        self.hir_event_map = vec![None; self.core.events.len()];
        for ev in &self.core.events {
            if ev.is_ghost {
                continue;
            }
            let code_id = self.events.len() as u32;
            let payload_ty = self.intern_type(&ev.payload);
            self.event_id_map.insert(ev.id, code_id);
            let slot = ev.id.0 as usize;
            if slot >= self.hir_event_map.len() {
                self.hir_event_map.resize(slot + 1, None);
            }
            self.hir_event_map[slot] = Some(code_id);
            self.events.push(CodeEvent {
                id: code_id,
                name: ev.name.clone(),
                is_builtin: ev.is_builtin,
                payload_ty,
            });
        }
    }

    fn build_event_sets(&mut self) {
        self.event_sets.reserve(self.core.event_sets.len());
        for es in &self.core.event_sets {
            let mapped = es
                .events
                .iter()
                .filter_map(|&eid| self.map_event_id(eid))
                .collect();
            self.event_sets.push(mapped);
        }
    }

    fn build_interfaces(&mut self) {
        self.interfaces.reserve(self.core.interfaces.len());
        for iface in &self.core.interfaces {
            let payload_ty = self.intern_type(&iface.payload);
            let receives = iface
                .receives
                .iter()
                .filter_map(|&eid| self.map_event_id(eid))
                .collect();
            self.interfaces.push(CodeInterface {
                id: iface.id.0,
                name: iface.name.clone(),
                payload_ty,
                receives,
                implicit_machine: iface.implicit_machine.map(|m| m.0),
            });
        }
    }

    fn build_global_params(&mut self) {
        for v in &self.core.vars {
            if !matches!(v.role, VarRole::GlobalParam | VarRole::TestParam) {
                continue;
            }
            let slot = self.global_params.len() as u16;
            let ty_idx = self.intern_type(&v.ty);
            let default_val = match &v.ty {
                PType::Bool => CodeConst::Bool(false),
                PType::Int => CodeConst::Int(0),
                PType::Float => CodeConst::Float(Value::canonical_f64_bits(0.0)),
                PType::String => CodeConst::Str(EMPTY_STR_ID),
                PType::Enum(eid) => {
                    let dv = self
                        .enums
                        .get(eid.0 as usize)
                        .map(|e| e.default_value)
                        .unwrap_or(0);
                    CodeConst::Enum(eid.0, dv)
                }
                _ => CodeConst::Null,
            };
            self.global_param_slot.insert(v.id, slot);
            self.global_params.push(CodeGlobalParam {
                slot,
                var_id: v.id.0,
                name: v.name.clone(),
                ty: ty_idx,
                default_val,
            });
        }
    }

    fn enum_const(&mut self, eid: EnumId, elem: EnumElemId, span: Span) -> Option<CodeConst> {
        let value = self.core.enums[eid.0 as usize].elements[elem.0 as usize].1;
        let Ok(value) = i32::try_from(value) else {
            self.errors.push(
                Diagnostic::error(
                    span,
                    format!("enum element value {value} overflows 32-bit signed integer"),
                )
                .with_code(codes::E_IR_LOWERING),
            );
            return None;
        };
        Some(CodeConst::Enum(eid.0, value))
    }

    fn field_init(&mut self, e: &HirExpr) -> Option<FieldInit> {
        let scalar = match &e.kind {
            HirExprKind::Bool(b) => CodeConst::Bool(*b),
            HirExprKind::Int(n) => CodeConst::Int(*n),
            HirExprKind::Float(x) => CodeConst::Float(Value::canonical_f64_bits(*x)),
            HirExprKind::String(s) => CodeConst::Str(self.intern_str(s)),
            HirExprKind::EventRef(eid) => CodeConst::Event(self.map_event_id(*eid)?),
            HirExprKind::EnumElem(eid, elem) => self.enum_const(*eid, *elem, e.span)?,
            HirExprKind::Default(PType::Option(_)) => CodeConst::Null,
            // An empty collection.
            HirExprKind::Default(ty) => {
                return Some(FieldInit::Parts(self.intern_type(ty), Vec::new()));
            }
            HirExprKind::Collection {
                op: CollectionOp::Some,
                args,
            } => return self.field_init(args.first()?),
            HirExprKind::Tuple(es)
            | HirExprKind::Collection {
                op: CollectionOp::Literal,
                args: es,
            } => {
                let elems = es
                    .iter()
                    .map(|x| self.field_init(x))
                    .collect::<Option<_>>()?;
                return Some(FieldInit::Parts(self.intern_type(&e.ty), elems));
            }
            HirExprKind::NamedTuple(fs) => {
                let elems = fs.iter().map(|(_, x)| self.field_init(x));
                let elems = elems.collect::<Option<_>>()?;
                return Some(FieldInit::Parts(self.intern_type(&e.ty), elems));
            }
            _ => {
                self.errors.push(
                    Diagnostic::error(
                        e.span,
                        "internal error: the value of a field is not constant",
                    )
                    .with_code(codes::E_IR_LOWERING),
                );
                return None;
            }
        };
        Some(FieldInit::Scalar(scalar))
    }

    fn build_machines_and_unhashed(&mut self) {
        self.machines.reserve(self.core.machines.len());
        self.unhashed.reserve(self.core.machines.len());

        for m in &self.core.machines {
            let payload_ty = self.intern_type(&m.payload);
            let mut fields = Vec::new();
            let mut mask = Vec::new();

            // Strip `is_ghost` fields and project `core.unhashed` to non-ghost slots.
            for (orig_slot, &vid) in m.fields.iter().enumerate() {
                let var = &self.core.vars[vid.0 as usize];
                if var.is_ghost {
                    continue;
                }
                let dense_slot = fields.len() as u16;
                let ty_idx = self.intern_type(&var.ty);
                self.field_slot.insert(vid, dense_slot);
                let init = var.init.as_ref().and_then(|e| self.field_init(e));
                fields.push(CodeField {
                    name: var.name.clone(),
                    ty: ty_idx,
                    init,
                });
                mask.push(self.core.unhashed.is_field_unhashed(m.id, orig_slot));
            }

            let own_steps = match m.kind {
                MachineKind::Machine => p_ir::looping_entry_states(self.core, m),
                MachineKind::Spec | MachineKind::Scenario => BTreeSet::new(),
            };
            let mut states = Vec::with_capacity(m.states.len());
            for s in &m.states {
                let mut handlers = BTreeMap::new();
                for (eid, action) in &s.handlers {
                    // Strip handlers attached to ghost events.
                    let Some(code_eid) = self.map_event_id(*eid) else {
                        continue;
                    };
                    let act = match action {
                        HirStateAction::Defer(_) => StateActionCode::Defer,
                        HirStateAction::Ignore(_) => StateActionCode::Ignore,
                        HirStateAction::Do { handler, .. } => {
                            StateActionCode::Do { handler: handler.0 }
                        }
                        HirStateAction::Goto {
                            target,
                            transition_fn,
                            ..
                        } => StateActionCode::Goto {
                            target: target.0,
                            transition_fn: transition_fn.map(|f| f.0),
                        },
                    };
                    handlers.insert(code_eid, act);
                }

                states.push(CodeState {
                    id: s.id.0,
                    name: s.name.clone(),
                    is_start: s.is_start,
                    temperature: s.temperature,
                    entry: s.entry.map(|f| f.0),
                    exit: s.exit.map(|f| f.0),
                    entry_is_own_step: own_steps.contains(&s.id),
                    handlers,
                    actions: (s.actions.iter())
                        .map(|a| CodeAction {
                            name: a.name.clone(),
                            is_fair: a.is_fair,
                            when: a.when.map(|f| f.0),
                            body: a.body.0,
                            span: a.span,
                        })
                        .collect(),
                    span: s.span,
                });
            }

            let observes: BTreeSet<u32> = m
                .observes
                .iter()
                .filter_map(|&eid| self.map_event_id(eid))
                .collect();
            let receives: BTreeSet<u32> = m
                .receives
                .iter()
                .filter_map(|&eid| self.map_event_id(eid))
                .collect();

            self.machines.push(CodeMachine {
                id: m.id.0,
                kind: m.kind,
                name: m.name.clone(),
                buffer: m.buffer,
                implicit_interface: m.implicit_interface.map(|i| i.0),
                payload_ty,
                fields,
                param_count: m.param_count,
                states,
                start_state: m.start_state.map(|s| s.0).unwrap_or(0),
                observes,
                receives,
                sends: m
                    .sends
                    .iter()
                    .filter_map(|&eid| self.map_event_id(eid))
                    .collect(),
                polls_null: false,
                span: m.span,
            });
            self.unhashed.push(mask);
        }
    }

    fn build_pure_map(&mut self) {
        let base = self.core.funs.len() as FuncId;
        for (i, p) in self.core.pures.iter().enumerate() {
            self.pure_fn_map.insert(p.id, base + i as FuncId);
        }
    }

    fn build_verif_only_pures(&mut self) {
        // Compute transitive fixed point of verification-only `pure` functions BEFORE compiling
        // executable functions so `assume verifPure(...)` is cleanly skipped.
        loop {
            let mut changed = false;
            for p in &self.core.pures {
                if self.verif_only_pures.contains(&p.id) {
                    continue;
                }
                let is_verif = match &p.body {
                    None => false,
                    Some(body) => contains_verif_only_expr(body, &self.verif_only_pures),
                };
                if is_verif {
                    self.verif_only_pures.insert(p.id);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
    }

    fn compile_all_funs(&mut self) {
        self.funs
            .reserve(self.core.funs.len() + self.core.pures.len());
        for f in &self.core.funs {
            let compiled = self.compile_fun(f);
            self.funs.push(compiled);
        }
    }

    fn compile_all_pures(&mut self) {
        let base = self.core.funs.len() as FuncId;
        for (i, p) in self.core.pures.iter().enumerate() {
            let fid = base + i as FuncId;
            let compiled = self.compile_pure(p, fid);
            self.funs.push(compiled);
        }
    }

    fn compile_fun(&mut self, fun: &IrFun) -> CodeFun {
        let ret_ty = self.intern_type(&fun.ret);

        // Foreign functions and ReceiveHandlers (which are compiled inline into their enclosing
        // function's `Instr::Receive` frame) emit minimal stubs preserving 1:1 `FunId -> FuncId`.
        if fun.is_foreign {
            return CodeFun {
                id: fun.id.0,
                name: fun.name.clone(),
                owner: fun.owner.map(|m| m.0),
                role: fun.role,
                is_foreign: true,
                is_open: false,
                num_params: fun.params.len() as u16,
                num_regs: fun.params.len() as u16,
                ret_ty,
                instructions: Vec::new(),
                spans: Vec::new(),
                span: fun.span,
            };
        }

        if fun.role == FunRole::ReceiveHandler {
            return CodeFun {
                id: fun.id.0,
                name: fun.name.clone(),
                owner: fun.owner.map(|m| m.0),
                role: fun.role,
                is_foreign: false,
                is_open: false,
                num_params: fun.params.len() as u16,
                num_regs: fun.params.len() as u16,
                ret_ty,
                instructions: vec![Instr::Return(None)],
                spans: vec![fun.span],
                span: fun.span,
            };
        }

        let mut fc = FnCompiler::new(self, fun.span);
        // Bind parameters to registers 0..num_params.
        for &pvid in &fun.params {
            if let Ok(r) = fc.alloc_reg(fun.span) {
                fc.var_regs.insert(pvid, r);
            }
        }
        let num_params = fun.params.len() as u16;

        // Allocate optional named return variable (`fun foo() -> (res: int)`).
        if let Some(rv) = fun.ret_var {
            let rv_var = &fc.builder.core.vars[rv.0 as usize];
            if !rv_var.is_ghost {
                let rv_ty = rv_var.ty.clone();
                let rv_span = rv_var.span;
                if let Ok(r) = fc.alloc_reg(rv_span) {
                    let ty_idx = fc.builder.intern_type(&rv_ty);
                    fc.var_regs.insert(rv, r);
                    fc.ret_var_reg = Some(r);
                    fc.emit(Instr::LoadDefault(r, ty_idx), rv_span);
                }
            }
        }

        // Allocate and default-initialize all non-ghost local variables.
        for &lvid in &fun.locals {
            let lv = &fc.builder.core.vars[lvid.0 as usize];
            if lv.is_ghost {
                continue;
            }
            let lv_ty = lv.ty.clone();
            let lv_span = lv.span;
            if let Ok(r) = fc.alloc_reg(lv_span) {
                let ty_idx = fc.builder.intern_type(&lv_ty);
                fc.var_regs.insert(lvid, r);
                fc.emit(Instr::LoadDefault(r, ty_idx), lv_span);
            }
        }

        // Compile body statements.
        for stmt in &fun.body {
            let saved = fc.next_reg;
            let _ = fc.compile_stmt(stmt);
            fc.next_reg = saved;
        }

        // Guarantee every reachable path (including branches targeting `end_pc`) ends with a
        // terminating instruction so every jump target is strictly `< instructions.len()`.
        let end_pc = fc.current_pc();
        let targeted_end = fc.instructions.iter().any(|instr| match instr {
            Instr::Jump(t) | Instr::JumpIfFalse(_, t) | Instr::JumpIfTrue(_, t) => *t == end_pc,
            _ => false,
        });
        let needs_epilogue = targeted_end
            || !matches!(
                fc.instructions.last(),
                Some(Instr::Return(_) | Instr::Goto(_, _) | Instr::Raise(_, _))
            );
        if needs_epilogue {
            if let Some(rv_reg) = fc.ret_var_reg {
                fc.emit(Instr::Return(Some(rv_reg)), fun.span);
            } else if !matches!(fun.ret, PType::Null | PType::Error) {
                if let Ok(tmp) = fc.alloc_reg(fun.span) {
                    fc.emit(Instr::LoadDefault(tmp, ret_ty), fun.span);
                    fc.emit(Instr::Return(Some(tmp)), fun.span);
                }
            } else {
                fc.emit(Instr::Return(None), fun.span);
            }
        }

        let (instructions, spans, num_regs) = fc.finish();
        debug_assert_eq!(instructions.len(), spans.len());

        CodeFun {
            id: fun.id.0,
            name: fun.name.clone(),
            owner: fun.owner.map(|m| m.0),
            role: fun.role,
            is_foreign: false,
            is_open: false,
            num_params,
            num_regs,
            ret_ty,
            instructions,
            spans,
            span: fun.span,
        }
    }

    fn compile_pure(&mut self, pure: &IrPure, fid: FuncId) -> CodeFun {
        let ret_ty = self.intern_type(&pure.ret);
        let Some(body) = &pure.body else {
            return CodeFun {
                id: fid,
                name: pure.name.clone(),
                owner: None,
                role: FunRole::Global,
                is_foreign: false,
                is_open: true,
                num_params: pure.params.len() as u16,
                num_regs: pure.params.len() as u16,
                ret_ty,
                instructions: Vec::new(),
                spans: Vec::new(),
                span: pure.span,
            };
        };

        // Spec-only `pure` functions (used solely inside `invariant`/`axiom` blocks) may use
        // verification-only expressions (`forall`, `n.field`, `stateOf`, etc.). If lowering
        // `body` fails for that reason, emit a `is_foreign: true` stub without failing compilation.
        if self.verif_only_pures.contains(&pure.id) {
            return CodeFun {
                id: fid,
                name: pure.name.clone(),
                owner: None,
                role: FunRole::Global,
                is_foreign: true,
                is_open: false,
                num_params: pure.params.len() as u16,
                num_regs: pure.params.len() as u16,
                ret_ty,
                instructions: Vec::new(),
                spans: Vec::new(),
                span: pure.span,
            };
        }
        let err_mark = self.errors.len();
        let mut fc = FnCompiler::new(self, pure.span);
        for &pvid in &pure.params {
            if let Ok(r) = fc.alloc_reg(pure.span) {
                fc.var_regs.insert(pvid, r);
            }
        }
        let num_params = pure.params.len() as u16;
        match fc.compile_expr(body) {
            Ok(res_reg) => {
                fc.emit(Instr::Return(Some(res_reg)), body.span);
                let (instructions, spans, num_regs) = fc.finish();
                CodeFun {
                    id: fid,
                    name: pure.name.clone(),
                    owner: None,
                    role: FunRole::Global,
                    is_foreign: false,
                    is_open: false,
                    num_params,
                    num_regs,
                    ret_ty,
                    instructions,
                    spans,
                    span: pure.span,
                }
            }
            Err(()) => {
                self.errors.truncate(err_mark);
                CodeFun {
                    id: fid,
                    name: pure.name.clone(),
                    owner: None,
                    role: FunRole::Global,
                    is_foreign: true,
                    is_open: false,
                    num_params,
                    num_regs: num_params,
                    ret_ty,
                    instructions: Vec::new(),
                    spans: Vec::new(),
                    span: pure.span,
                }
            }
        }
    }

    fn build_plans(&mut self) {
        self.plans.reserve(self.core.plans.len());
        for p in &self.core.plans {
            let interface_def = p.interface_def.iter().map(|(k, v)| (k.0, v.0)).collect();
            let link_map = p
                .link_map
                .iter()
                .map(|(creator, inner)| {
                    (creator.0, inner.iter().map(|(k, v)| (k.0, v.0)).collect())
                })
                .collect();
            let monitors = (p.monitors.iter())
                .map(|m| CodePlanMonitor {
                    machine_id: m.machine.0,
                    args: m.args.map(|f| f.0),
                    interfaces: m.interfaces.iter().map(|i| i.0).collect(),
                    within: m.within.clone(),
                })
                .collect();
            let private_events = p
                .private_events
                .iter()
                .filter_map(|&eid| self.map_event_id(eid))
                .collect();
            let private_interfaces = p.private_interfaces.iter().map(|i| i.0).collect();

            let param_values: Vec<CodeConst> = self
                .global_params
                .iter()
                .map(|gp| match p.param_values.get(&VarId(gp.var_id)) {
                    Some(ConstVal::Bool(b)) => CodeConst::Bool(*b),
                    Some(ConstVal::Int(i)) => CodeConst::Int(*i),
                    None => gp.default_val,
                })
                .collect();

            self.plans.push(CodePlan {
                name: p.name.clone(),
                base_test: p.base_test.clone(),
                main: p.main.map(|m| m.0),
                main_interface: p.main_interface.map(|i| i.0),
                interface_def,
                link_map,
                main_args: p.main_args.map(|f| f.0),
                defines: (p.defines.iter())
                    .map(|&(open, fun)| (self.pure_fn_map[&open], fun.0))
                    .collect(),
                expect: p.expect.clone(),
                monitors,
                private_events,
                private_interfaces,
                param_values,
                span: p.span,
            });
        }
    }

    /// Numbers the named tuple types by their field names. Values of different types inside `any`
    /// are ordered by these numbers, so they must not depend on where a type is first used.
    fn sort_named_tuple_schemas(&mut self) {
        let mut order: Vec<u32> = (0..self.named_tuple_schemas.len() as u32).collect();
        order.sort_by_key(|&old| {
            let schema = &self.named_tuple_schemas[old as usize];
            schema
                .iter()
                .map(|&name| self.strings.get(name))
                .collect::<Vec<_>>()
        });
        let mut new_ids = vec![0u32; order.len()];
        for (new, &old) in order.iter().enumerate() {
            new_ids[old as usize] = new as u32;
        }
        for instr in self.funs.iter_mut().flat_map(|f| &mut f.instructions) {
            if let Instr::MakeNamedTuple { schema, .. } = instr {
                *schema = new_ids[*schema as usize];
            }
        }
        self.named_tuple_schemas = order
            .iter()
            .map(|&old| std::mem::take(&mut self.named_tuple_schemas[old as usize]))
            .collect();
    }

    fn finish(mut self) -> Code {
        self.sort_named_tuple_schemas();
        Code {
            strings: self.strings.into_vec(),
            consts: self.consts,
            types: self.types,
            named_tuple_schemas: self.named_tuple_schemas,
            foreign_types: self.core.foreign_types.clone(),
            enums: self.enums,
            events: self.events,
            hir_event_map: self.hir_event_map,
            event_sets: self.event_sets,
            interfaces: self.interfaces,
            global_params: self.global_params,
            machines: self.machines,
            funs: self.funs,
            plans: self.plans,
            unhashed: self.unhashed,
            files_of_others: self.core.files_of_others.clone(),
        }
    }
}

struct LoopContext {
    break_jumps: Vec<Pc>,
    continue_jumps: Vec<Pc>,
}

enum LValueStep<'a> {
    TupleField(usize, Span),
    Index(&'a HirExpr, Span),
}

enum EvalLValueStep {
    TupleField(usize, Span),
    Index(Reg, Span),
}

enum ContainerMutation {
    SeqInsert { idx: Reg, val: Reg },
    MapInsert { key: Reg, val: Reg },
    SetAdd { val: Reg },
    Remove { key: Reg },
}

struct FnCompiler<'a, 'b> {
    builder: &'b mut CodeBuilder<'a>,
    instructions: Vec<Instr>,
    spans: Vec<Span>,
    var_regs: FxHashMap<VarId, Reg>,
    ret_var_reg: Option<Reg>,
    next_reg: Reg,
    max_reg: Reg,
    loops: Vec<LoopContext>,
    _fun_span: Span,
}

impl<'a, 'b> FnCompiler<'a, 'b> {
    fn new(builder: &'b mut CodeBuilder<'a>, fun_span: Span) -> Self {
        Self {
            builder,
            instructions: Vec::new(),
            spans: Vec::new(),
            var_regs: FxHashMap::default(),
            ret_var_reg: None,
            next_reg: 0,
            max_reg: 0,
            loops: Vec::new(),
            _fun_span: fun_span,
        }
    }

    fn finish(self) -> (Vec<Instr>, Vec<Span>, u16) {
        (self.instructions, self.spans, self.max_reg)
    }

    #[inline]
    fn current_pc(&self) -> Pc {
        self.instructions.len() as Pc
    }

    #[inline]
    fn emit(&mut self, instr: Instr, span: Span) -> Pc {
        let pc = self.instructions.len() as Pc;
        self.instructions.push(instr);
        self.spans.push(span);
        pc
    }

    fn patch_jump(&mut self, jump_pc: Pc, target: Pc) {
        match &mut self.instructions[jump_pc as usize] {
            Instr::Jump(t) | Instr::JumpIfFalse(_, t) | Instr::JumpIfTrue(_, t) => *t = target,
            other => panic!("attempted to patch non-jump instruction: {other:?}"),
        }
    }

    fn alloc_reg(&mut self, span: Span) -> Result<Reg, ()> {
        let r = self.next_reg;
        let Some(next) = r.checked_add(1) else {
            self.builder.errors.push(
                Diagnostic::error(
                    span,
                    "function exceeded maximum register limit (65535 registers)",
                )
                .with_code(codes::E_IR_LOWERING),
            );
            return Err(());
        };
        self.next_reg = next;
        if self.next_reg > self.max_reg {
            self.max_reg = self.next_reg;
        }
        Ok(r)
    }

    fn alloc_contig(&mut self, count: u16, span: Span) -> Result<Reg, ()> {
        let base = self.next_reg;
        let Some(next) = base.checked_add(count) else {
            self.builder.errors.push(
                Diagnostic::error(
                    span,
                    "function exceeded maximum register limit (65535 registers)",
                )
                .with_code(codes::E_IR_LOWERING),
            );
            return Err(());
        };
        self.next_reg = next;
        if self.next_reg > self.max_reg {
            self.max_reg = self.next_reg;
        }
        Ok(base)
    }

    fn is_ghost_var(&self, vid: VarId) -> bool {
        self.builder
            .core
            .vars
            .get(vid.0 as usize)
            .is_some_and(|v| v.is_ghost)
    }

    fn is_ghost_event_expr(&self, expr: &HirExpr) -> bool {
        matches!(expr.kind, HirExprKind::EventRef(eid) if self.builder.core.events.get(eid.0 as usize).is_some_and(|e| e.is_ghost))
    }

    /// `rest = set; while (sizeof(rest) > 0) { item = PickTarget(rest); rest -= item; send }`
    fn compile_send_all(
        &mut self,
        item: VarId,
        targets: &HirExpr,
        send: &HirStmt,
        span: Span,
    ) -> Result<(), ()> {
        let HirStmt::Send { event, .. } = send else {
            unreachable!("the body of a `send all` is one `send`");
        };
        let all = self.compile_expr(targets)?;
        let rest = self.alloc_reg(span)?;
        self.emit(Instr::Move(rest, all), targets.span);
        let zero = self.alloc_reg(span)?;
        let c0 = self.builder.intern_const(CodeConst::Int(0));
        self.emit(Instr::LoadConst(zero, c0), span);
        let (len, more) = (self.alloc_reg(span)?, self.alloc_reg(span)?);
        let target = self.alloc_reg(span)?;

        let start = self.current_pc();
        self.emit(Instr::Sizeof(len, rest), span);
        self.emit(Instr::Lt(more, zero, len), span);
        let to_end = self.emit(Instr::JumpIfFalse(more, 0), span);
        let saved = self.next_reg;
        let event = self.compile_expr(event)?;
        self.emit(Instr::PickTarget(target, rest, event), targets.span);
        self.emit(Instr::Remove(rest, target), span);
        self.store_var(item, target, span)?;
        self.compile_stmt(send)?;
        self.next_reg = saved;
        self.emit(Instr::Jump(start), span);

        // Which target was the last one must not tell two states apart.
        let end = self.current_pc();
        self.patch_jump(to_end, end);
        let null = self.builder.intern_const(CodeConst::Null);
        self.emit(Instr::LoadConst(target, null), span);
        self.store_var(item, target, span)
    }

    fn load_var_to_fresh_reg(&mut self, vid: VarId, span: Span) -> Result<Reg, ()> {
        let var = &self.builder.core.vars[vid.0 as usize];
        match var.role {
            VarRole::Field => {
                let Some(&slot) = self.builder.field_slot.get(&vid) else {
                    self.builder.errors.push(
                        Diagnostic::error(
                            span,
                            format!("internal error: missing field slot for '{}'", var.name),
                        )
                        .with_code(codes::E_IR_LOWERING),
                    );
                    return Err(());
                };
                let dst = self.alloc_reg(span)?;
                self.emit(Instr::LoadField(dst, slot), span);
                Ok(dst)
            }
            VarRole::GlobalParam | VarRole::TestParam => {
                let Some(&slot) = self.builder.global_param_slot.get(&vid) else {
                    self.builder.errors.push(
                        Diagnostic::error(
                            span,
                            format!(
                                "internal error: missing global param slot for '{}'",
                                var.name
                            ),
                        )
                        .with_code(codes::E_IR_LOWERING),
                    );
                    return Err(());
                };
                let dst = self.alloc_reg(span)?;
                self.emit(Instr::LoadParam(dst, slot), span);
                Ok(dst)
            }
            VarRole::Param | VarRole::Local | VarRole::QuantBinder => {
                let Some(&r) = self.var_regs.get(&vid) else {
                    self.builder.errors.push(
                        Diagnostic::error(
                            span,
                            format!("internal error: unbound local variable '{}'", var.name),
                        )
                        .with_code(codes::E_IR_LOWERING),
                    );
                    return Err(());
                };
                let dst = self.alloc_reg(span)?;
                self.emit(Instr::Move(dst, r), span);
                Ok(dst)
            }
        }
    }

    fn store_var(&mut self, vid: VarId, val_reg: Reg, span: Span) -> Result<(), ()> {
        let var = &self.builder.core.vars[vid.0 as usize];
        if var.is_ghost {
            return Ok(());
        }
        match var.role {
            VarRole::Field => {
                let Some(&slot) = self.builder.field_slot.get(&vid) else {
                    self.builder.errors.push(
                        Diagnostic::error(
                            span,
                            format!("internal error: missing field slot for '{}'", var.name),
                        )
                        .with_code(codes::E_IR_LOWERING),
                    );
                    return Err(());
                };
                self.emit(Instr::StoreField(slot, val_reg), span);
                Ok(())
            }
            VarRole::Param | VarRole::Local => {
                let Some(&dst) = self.var_regs.get(&vid) else {
                    self.builder.errors.push(
                        Diagnostic::error(
                            span,
                            format!("internal error: unbound local variable '{}'", var.name),
                        )
                        .with_code(codes::E_IR_LOWERING),
                    );
                    return Err(());
                };
                if dst != val_reg {
                    self.emit(Instr::Move(dst, val_reg), span);
                }
                Ok(())
            }
            VarRole::GlobalParam | VarRole::TestParam | VarRole::QuantBinder => {
                self.builder.errors.push(
                    Diagnostic::error(
                        span,
                        format!("cannot assign to immutable variable '{}'", var.name),
                    )
                    .with_code(codes::E_IR_LOWERING),
                );
                Err(())
            }
        }
    }

    /// Flattens an `HirLValue` into `(root_var, steps_from_root_to_leaf)`.
    fn flatten_lvalue<'c>(
        &mut self,
        lv: &'c HirLValue,
    ) -> Result<(VarId, Vec<LValueStep<'c>>), ()> {
        let mut steps = Vec::new();
        let mut cur = lv;
        loop {
            match &cur.kind {
                HirLValueKind::Var(vid) => {
                    steps.reverse();
                    return Ok((*vid, steps));
                }
                HirLValueKind::NamedField(base, _, idx) | HirLValueKind::TupleIndex(base, idx) => {
                    steps.push(LValueStep::TupleField(*idx, cur.span));
                    cur = base;
                }
                HirLValueKind::Index(base, idx_expr) => {
                    steps.push(LValueStep::Index(idx_expr, cur.span));
                    cur = base;
                }
                HirLValueKind::Error => {
                    self.builder.errors.push(
                        Diagnostic::error(cur.span, "cannot compile invalid lvalue")
                            .with_code(codes::E_IR_LOWERING),
                    );
                    return Err(());
                }
            }
        }
    }

    fn eval_lvalue_steps(&mut self, steps: &[LValueStep<'_>]) -> Result<Vec<EvalLValueStep>, ()> {
        let mut out = Vec::with_capacity(steps.len());
        for s in steps {
            match s {
                LValueStep::TupleField(idx, sp) => out.push(EvalLValueStep::TupleField(*idx, *sp)),
                LValueStep::Index(expr, sp) => {
                    let r = self.compile_expr(expr)?;
                    out.push(EvalLValueStep::Index(r, *sp));
                }
            }
        }
        Ok(out)
    }

    fn compile_stmt(&mut self, stmt: &HirStmt) -> Result<(), ()> {
        match stmt {
            HirStmt::Block(stmts, _) => {
                for s in stmts {
                    let saved = self.next_reg;
                    self.compile_stmt(s)?;
                    self.next_reg = saved;
                }
                Ok(())
            }
            HirStmt::Assert { cond, msg, span } => {
                let c_reg = self.compile_expr(cond)?;
                if let Some(msg_expr) = msg {
                    // Short-circuit message evaluation (e.g. `format(...)`) when assertion passes!
                    let j_ok = self.emit(Instr::JumpIfTrue(c_reg, 0), *span);
                    let m_reg = self.compile_expr(msg_expr)?;
                    self.emit(Instr::Assert(c_reg, Some(m_reg)), *span);
                    let after = self.current_pc();
                    self.patch_jump(j_ok, after);
                } else {
                    self.emit(Instr::Assert(c_reg, None), *span);
                }
                Ok(())
            }
            HirStmt::Assume { cond, msg, span } => {
                // Skip deductive verification-only `assume` hints (e.g., `assume forall (m: M) :: ...`)
                // while compiling all executable runtime `assume` statements normally.
                if contains_verif_only_expr(cond, &self.builder.verif_only_pures) {
                    return Ok(());
                }
                let c_reg = self.compile_expr(cond)?;
                if let Some(msg_expr) = msg {
                    let j_ok = self.emit(Instr::JumpIfTrue(c_reg, 0), *span);
                    let m_reg = self.compile_expr(msg_expr)?;
                    self.emit(Instr::Assume(c_reg, Some(m_reg)), *span);
                    let after = self.current_pc();
                    self.patch_jump(j_ok, after);
                } else {
                    self.emit(Instr::Assume(c_reg, None), *span);
                }
                Ok(())
            }
            HirStmt::Print { msg, span } => {
                let m_reg = self.compile_expr(msg)?;
                self.emit(Instr::Print(m_reg), *span);
                Ok(())
            }
            HirStmt::Define(d) => {
                let open = self.builder.pure_fn_map[&d.pure];
                let (base, count) = self.compile_args_contig(&d.captured, d.span)?;
                self.emit(Instr::Define(open, d.fun.0, base, count), d.span);
                Ok(())
            }
            HirStmt::Return { value, span } => {
                if let Some(expr) = value {
                    let v = self.compile_expr(expr)?;
                    self.emit(Instr::Return(Some(v)), *span);
                } else if let Some(rv) = self.ret_var_reg {
                    self.emit(Instr::Return(Some(rv)), *span);
                } else {
                    self.emit(Instr::Return(None), *span);
                }
                Ok(())
            }
            HirStmt::Break(span) => {
                if self.loops.is_empty() {
                    self.builder.errors.push(
                        Diagnostic::error(*span, "'break' outside of loop")
                            .with_code(codes::E_INVALID_LOOP_CTRL),
                    );
                    return Err(());
                }
                let j = self.emit(Instr::Jump(0), *span);
                self.loops.last_mut().unwrap().break_jumps.push(j);
                Ok(())
            }
            HirStmt::Continue(span) => {
                if self.loops.is_empty() {
                    self.builder.errors.push(
                        Diagnostic::error(*span, "'continue' outside of loop")
                            .with_code(codes::E_INVALID_LOOP_CTRL),
                    );
                    return Err(());
                }
                let j = self.emit(Instr::Jump(0), *span);
                self.loops.last_mut().unwrap().continue_jumps.push(j);
                Ok(())
            }
            HirStmt::Assign { lhs, rhs, span } => {
                let (root_vid, steps) = self.flatten_lvalue(lhs)?;
                // 100% strip assignments to ghost variables/fields!
                if self.is_ghost_var(root_vid) {
                    return Ok(());
                }
                if steps.is_empty() {
                    let val_reg = self.compile_expr(rhs)?;
                    return self.store_var(root_vid, val_reg, *span);
                }

                // Nested CoW lvalue update (`a[i].b = v`):
                // 1. Evaluate index expressions left-to-right, then `rhs`.
                let eval_steps = self.eval_lvalue_steps(&steps)?;
                let val_reg = self.compile_expr(rhs)?;

                // 2. Write into the containers as they are now.
                self.store_nested(root_vid, &eval_steps, val_reg, *span)
            }
            HirStmt::Insert {
                lhs,
                index,
                value,
                span,
            } => {
                let (root_vid, steps) = self.flatten_lvalue(lhs)?;
                if self.is_ghost_var(root_vid) {
                    return Ok(());
                }
                self.compile_container_mutation(root_vid, &steps, *span, |cx| {
                    let idx = cx.compile_expr(index)?;
                    let val = cx.compile_expr(value)?;
                    Ok(match &lhs.ty {
                        PType::Map(_, _) => ContainerMutation::MapInsert { key: idx, val },
                        _ => ContainerMutation::SeqInsert { idx, val },
                    })
                })
            }
            HirStmt::Add { lhs, value, span } => {
                let (root_vid, steps) = self.flatten_lvalue(lhs)?;
                if self.is_ghost_var(root_vid) {
                    return Ok(());
                }
                self.compile_container_mutation(root_vid, &steps, *span, |cx| {
                    let val = cx.compile_expr(value)?;
                    Ok(ContainerMutation::SetAdd { val })
                })
            }
            HirStmt::Remove { lhs, key, span } => {
                let (root_vid, steps) = self.flatten_lvalue(lhs)?;
                if self.is_ghost_var(root_vid) {
                    return Ok(());
                }
                self.compile_container_mutation(root_vid, &steps, *span, |cx| {
                    let key = cx.compile_expr(key)?;
                    Ok(ContainerMutation::Remove { key })
                })
            }
            HirStmt::If {
                cond,
                then_branch,
                else_branch,
                span,
            } => {
                let c_reg = self.compile_expr(cond)?;
                let j_false = self.emit(Instr::JumpIfFalse(c_reg, 0), *span);

                let saved = self.next_reg;
                self.compile_stmt(then_branch)?;
                self.next_reg = saved;

                if let Some(eb) = else_branch {
                    let j_end = self.emit(Instr::Jump(0), *span);
                    let else_pc = self.current_pc();
                    self.patch_jump(j_false, else_pc);

                    let saved_e = self.next_reg;
                    self.compile_stmt(eb)?;
                    self.next_reg = saved_e;

                    let end_pc = self.current_pc();
                    self.patch_jump(j_end, end_pc);
                } else {
                    let end_pc = self.current_pc();
                    self.patch_jump(j_false, end_pc);
                }
                Ok(())
            }
            HirStmt::While {
                cond, body, span, ..
            } => {
                let header_pc = self.current_pc();
                let saved_cond = self.next_reg;
                let c_reg = self.compile_expr(cond)?;
                let j_exit = self.emit(Instr::JumpIfFalse(c_reg, 0), *span);
                self.next_reg = saved_cond;

                self.loops.push(LoopContext {
                    break_jumps: Vec::new(),
                    continue_jumps: Vec::new(),
                });
                let saved_body = self.next_reg;
                self.compile_stmt(body)?;
                self.next_reg = saved_body;
                let ctx = self.loops.pop().unwrap();

                self.emit(Instr::Jump(header_pc), *span);
                let exit_pc = self.current_pc();

                self.patch_jump(j_exit, exit_pc);
                for cj in ctx.continue_jumps {
                    self.patch_jump(cj, header_pc);
                }
                for bj in ctx.break_jumps {
                    self.patch_jump(bj, exit_pc);
                }
                Ok(())
            }
            HirStmt::Foreach {
                item,
                collection,
                is_send_all: true,
                body,
                span,
                ..
            } if matches!(collection.ty, PType::Set(_)) => {
                self.compile_send_all(*item, collection, body, *span)
            }
            HirStmt::Foreach {
                item,
                collection,
                body,
                span,
                ..
            } => {
                if self.is_ghost_var(*item) {
                    return Ok(());
                }

                // Evaluate & snapshot collection into a dedicated persistent temp register.
                let raw_coll = self.compile_expr(collection)?;
                let iter_coll = self.alloc_reg(*span)?;
                if matches!(collection.ty, PType::Map(_, _)) {
                    self.emit(Instr::Keys(iter_coll, raw_coll), collection.span);
                } else {
                    self.emit(Instr::Move(iter_coll, raw_coll), collection.span);
                }

                let len_reg = self.alloc_reg(*span)?;
                self.emit(Instr::Sizeof(len_reg, iter_coll), *span);

                let idx_reg = self.alloc_reg(*span)?;
                let c0 = self.builder.intern_const(CodeConst::Int(0));
                self.emit(Instr::LoadConst(idx_reg, c0), *span);

                let one_reg = self.alloc_reg(*span)?;
                let c1 = self.builder.intern_const(CodeConst::Int(1));
                self.emit(Instr::LoadConst(one_reg, c1), *span);

                let cond_reg = self.alloc_reg(*span)?;
                let elem_reg = self.alloc_reg(*span)?;

                // Loop header
                let header_pc = self.current_pc();
                self.emit(Instr::Lt(cond_reg, idx_reg, len_reg), *span);
                let j_exit = self.emit(Instr::JumpIfFalse(cond_reg, 0), *span);

                // Fetch item = iter_coll[idx]
                self.emit(Instr::IndexGet(elem_reg, iter_coll, idx_reg), *span);
                self.store_var(*item, elem_reg, *span)?;

                self.loops.push(LoopContext {
                    break_jumps: Vec::new(),
                    continue_jumps: Vec::new(),
                });
                let saved_body = self.next_reg;
                self.compile_stmt(body)?;
                self.next_reg = saved_body;
                let ctx = self.loops.pop().unwrap();

                // Step (`continue` target increments `idx_reg` before jumping to header)
                let step_pc = self.current_pc();
                self.emit(Instr::Add(idx_reg, idx_reg, one_reg), *span);
                self.emit(Instr::Jump(header_pc), *span);

                let exit_pc = self.current_pc();
                self.patch_jump(j_exit, exit_pc);
                for cj in ctx.continue_jumps {
                    self.patch_jump(cj, step_pc);
                }
                for bj in ctx.break_jumps {
                    self.patch_jump(bj, exit_pc);
                }
                Ok(())
            }
            HirStmt::Ctor {
                interface,
                args,
                span,
            } => {
                let payload = self.compile_payload(args, *span)?;
                let dst = self.alloc_reg(*span)?;
                self.emit(Instr::Create(dst, interface.0, payload), *span);
                Ok(())
            }
            HirStmt::FunCall { fun, args, span } => {
                let (base, count) = self.compile_args_contig(args, *span)?;
                let dst = self.alloc_reg(*span)?;
                self.emit(Instr::Call(dst, fun.0, base, count), *span);
                Ok(())
            }
            HirStmt::Raise { event, args, span } => {
                let ev_reg = self.compile_expr(event)?;
                let payload = self.compile_payload(args, *span)?;
                self.emit_payload_check(event, ev_reg, payload, *span);
                self.emit(Instr::Raise(ev_reg, payload), *span);
                Ok(())
            }
            HirStmt::Send {
                is_ghost,
                target,
                event,
                args,
                span,
            } => {
                // 100% strip ghost sends!
                if *is_ghost || self.is_ghost_event_expr(event) {
                    return Ok(());
                }
                let t_reg = self.compile_expr(target)?;
                let ev_reg = self.compile_expr(event)?;
                let payload = self.compile_payload(args, *span)?;
                self.emit_payload_check(event, ev_reg, payload, *span);
                self.emit(Instr::Send(t_reg, ev_reg, payload), *span);
                Ok(())
            }
            HirStmt::Announce {
                is_ghost,
                event,
                args,
                span,
            } => {
                // 100% strip ghost announces!
                if *is_ghost || self.is_ghost_event_expr(event) {
                    return Ok(());
                }
                let ev_reg = self.compile_expr(event)?;
                let payload = self.compile_payload(args, *span)?;
                self.emit_payload_check(event, ev_reg, payload, *span);
                self.emit(Instr::Announce(ev_reg, payload), *span);
                Ok(())
            }
            HirStmt::Goto { target, args, span } => {
                let payload = self.compile_payload(args, *span)?;
                self.emit(Instr::Goto(target.0, payload), *span);
                Ok(())
            }
            HirStmt::Receive { cases, span } => {
                // Emit placeholder `Receive`; case bodies are compiled inline in the enclosing
                // register frame so enclosing locals, `return`, `break`, and `continue` work directly.
                let recv_pc = self.emit(Instr::Receive(Vec::new()), *span);
                let mut compiled_cases = Vec::with_capacity(cases.len());
                let mut end_jumps = Vec::with_capacity(cases.len());

                for c in cases {
                    let code_events: Vec<u32> = c
                        .events
                        .iter()
                        .filter_map(|&eid| self.builder.map_event_id(eid))
                        .collect();
                    if code_events.is_empty() {
                        continue;
                    }

                    let rfun_id: FunId = c.handler;
                    let r_params = self.builder.core.funs[rfun_id.0 as usize].params.clone();
                    let r_locals = self.builder.core.funs[rfun_id.0 as usize].locals.clone();
                    let r_body = self.builder.core.funs[rfun_id.0 as usize].body.clone();
                    let r_span = self.builder.core.funs[rfun_id.0 as usize].span;

                    let case_saved = self.next_reg;
                    let mut bound_vars = Vec::new();

                    let payload_reg = if let Some(&pvid) = r_params.first() {
                        let p_reg = self.alloc_reg(r_span)?;
                        self.var_regs.insert(pvid, p_reg);
                        bound_vars.push(pvid);
                        Some(p_reg)
                    } else {
                        None
                    };

                    let target_pc = self.current_pc();

                    // Initialize non-ghost case-local variables upon entering the case.
                    for &lvid in &r_locals {
                        let lv = &self.builder.core.vars[lvid.0 as usize];
                        if lv.is_ghost {
                            continue;
                        }
                        let lv_ty = lv.ty.clone();
                        let lv_span = lv.span;
                        let l_reg = self.alloc_reg(lv_span)?;
                        let ty_idx = self.builder.intern_type(&lv_ty);
                        self.var_regs.insert(lvid, l_reg);
                        bound_vars.push(lvid);
                        self.emit(Instr::LoadDefault(l_reg, ty_idx), lv_span);
                    }

                    for s in &r_body {
                        let stmt_saved = self.next_reg;
                        self.compile_stmt(s)?;
                        self.next_reg = stmt_saved;
                    }

                    let j_end = self.emit(Instr::Jump(0), r_span);
                    end_jumps.push(j_end);

                    for vid in bound_vars {
                        self.var_regs.remove(&vid);
                    }
                    self.next_reg = case_saved;

                    compiled_cases.push(RecvCaseCode {
                        events: code_events,
                        payload_reg,
                        target_pc,
                    });
                }

                if compiled_cases.is_empty() {
                    // Ghost-only `receive` (every case arm matched only stripped ghost events):
                    // drop the placeholder `Receive` instruction rather than emitting a deadlocking
                    // empty receive.
                    debug_assert_eq!(self.instructions.len(), recv_pc as usize + 1);
                    self.instructions.truncate(recv_pc as usize);
                    self.spans.truncate(recv_pc as usize);
                    return Ok(());
                }

                let after_pc = self.current_pc();
                for j in end_jumps {
                    self.patch_jump(j, after_pc);
                }
                self.instructions[recv_pc as usize] = Instr::Receive(compiled_cases);
                Ok(())
            }
            HirStmt::Empty(_) => Ok(()),
            HirStmt::Error(span) => {
                self.builder.errors.push(
                    Diagnostic::error(*span, "cannot compile error statement")
                        .with_code(codes::E_IR_LOWERING),
                );
                Err(())
            }
        }
    }

    /// Compiles `x += e` and `x -= e`: reads the container, then evaluates `e`, then writes.
    ///
    /// `operands` compiles `e`. What a call in `e` does to the container is overwritten, but
    /// below the top level (`a[i] += e`) the write goes into `a` as the call left it.
    fn compile_container_mutation(
        &mut self,
        root_vid: VarId,
        steps: &[LValueStep<'_>],
        span: Span,
        operands: impl FnOnce(&mut Self) -> Result<ContainerMutation, ()>,
    ) -> Result<(), ()> {
        // Fast path: direct mutation of a local/param container with no nesting. Nothing that
        // `e` does can change it.
        let is_local = matches!(
            self.builder.core.vars[root_vid.0 as usize].role,
            VarRole::Local | VarRole::Param
        );
        if steps.is_empty() && is_local {
            let mutation = operands(self)?;
            let Some(&target) = self.var_regs.get(&root_vid) else {
                let name = &self.builder.core.vars[root_vid.0 as usize].name;
                self.builder.errors.push(
                    Diagnostic::error(
                        span,
                        format!("internal error: unbound local variable '{name}'"),
                    )
                    .with_code(codes::E_IR_LOWERING),
                );
                return Err(());
            };
            self.emit_container_mutation(target, mutation, span);
            return Ok(());
        }

        let eval_steps = self.eval_lvalue_steps(steps)?;
        let chain = self.load_chain(root_vid, &eval_steps, span)?;
        let operands_start = self.instructions.len();
        let mutation = operands(self)?;
        let may_change_fields = self.instructions[operands_start..]
            .iter()
            .any(|i| matches!(i, Instr::Call(..)));

        let container = chain[eval_steps.len()];
        self.emit_container_mutation(container, mutation, span);
        if may_change_fields && !is_local {
            self.store_nested(root_vid, &eval_steps, container, span)
        } else {
            self.write_back_chain(root_vid, &eval_steps, &chain, span)
        }
    }

    /// Loads a variable and the containers inside it that `steps` leads through, from the root to
    /// the last one.
    fn load_chain(
        &mut self,
        root_vid: VarId,
        steps: &[EvalLValueStep],
        span: Span,
    ) -> Result<Vec<Reg>, ()> {
        let mut chain = Vec::with_capacity(steps.len() + 1);
        chain.push(self.load_var_to_fresh_reg(root_vid, span)?);
        for step in steps {
            let parent = *chain.last().unwrap();
            let child = self.alloc_reg(span)?;
            match step {
                EvalLValueStep::TupleField(idx, sp) => {
                    self.emit(Instr::TupleGet(child, parent, *idx as u16), *sp);
                }
                EvalLValueStep::Index(idx_reg, sp) => {
                    self.emit(Instr::IndexGet(child, parent, *idx_reg), *sp);
                }
            }
            chain.push(child);
        }
        Ok(chain)
    }

    /// Writes the last value of `chain` into its container, and so on up to the variable.
    fn write_back_chain(
        &mut self,
        root_vid: VarId,
        steps: &[EvalLValueStep],
        chain: &[Reg],
        span: Span,
    ) -> Result<(), ()> {
        for d in (0..steps.len()).rev() {
            let parent = chain[d];
            let updated_child = chain[d + 1];
            match &steps[d] {
                EvalLValueStep::TupleField(idx, sp) => {
                    self.emit(Instr::TupleSet(parent, *idx as u16, updated_child), *sp);
                }
                EvalLValueStep::Index(idx_reg, sp) => {
                    self.emit(Instr::IndexSet(parent, *idx_reg, updated_child), *sp);
                }
            }
        }
        self.store_var(root_vid, chain[0], span)
    }

    /// Writes `val` to the place that `steps` leads to in the variable as it is now.
    fn store_nested(
        &mut self,
        root_vid: VarId,
        steps: &[EvalLValueStep],
        val: Reg,
        span: Span,
    ) -> Result<(), ()> {
        let Some((_, parents)) = steps.split_last() else {
            return self.store_var(root_vid, val, span);
        };
        let mut chain = self.load_chain(root_vid, parents, span)?;
        chain.push(val);
        self.write_back_chain(root_vid, steps, &chain, span)
    }

    fn emit_container_mutation(&mut self, target: Reg, mutation: ContainerMutation, span: Span) {
        match mutation {
            ContainerMutation::SeqInsert { idx, val } => {
                self.emit(Instr::SeqInsert(target, idx, val), span);
            }
            ContainerMutation::MapInsert { key, val } => {
                self.emit(Instr::MapInsert(target, key, val), span);
            }
            ContainerMutation::SetAdd { val } => {
                self.emit(Instr::SetAdd(target, val), span);
            }
            ContainerMutation::Remove { key } => {
                self.emit(Instr::Remove(target, key), span);
            }
        }
    }

    /// Evaluates `args` into a contiguous register window `(base, count)`.
    ///
    /// If the evaluated registers are already strictly consecutive, emits zero extra `Move`s.
    fn compile_collection(
        &mut self,
        op: CollectionOp,
        args: &[HirExpr],
        expr: &HirExpr,
    ) -> Result<Reg, ()> {
        let span = expr.span;
        if op == CollectionOp::Sum {
            let zero = HirExpr {
                kind: HirExprKind::Default(expr.ty.clone()),
                ty: expr.ty.clone(),
                span,
            };
            let args = [args[0].clone(), zero];
            return self.compile_built_in(op, &args, span);
        }
        if is_built_in(op) {
            return self.compile_built_in(op, args, span);
        }
        let mut regs = Vec::with_capacity(args.len());
        for arg in args {
            regs.push(self.compile_expr(arg)?);
        }
        let dst = self.alloc_reg(span)?;
        match (op, regs.as_slice()) {
            (CollectionOp::Get, &[map, key, other]) => {
                let found = self.alloc_reg(span)?;
                self.emit(Instr::Move(dst, other), span);
                self.emit(Instr::In(found, key, map), span);
                let missing = self.emit(Instr::JumpIfFalse(found, 0), span);
                self.emit(Instr::IndexGet(dst, map, key), span);
                let end = self.current_pc();
                self.patch_jump(missing, end);
            }
            // An option is stored as the value in it, or as `null`.
            (CollectionOp::Some, &[value]) => {
                self.emit(Instr::Move(dst, value), span);
            }
            (CollectionOp::Value, &[option]) => {
                self.emit(Instr::OptionValue(dst, option), span);
            }
            (CollectionOp::ValueOr, &[option, other]) => {
                let is_empty = self.alloc_reg(span)?;
                let null = self.builder.intern_const(CodeConst::Null);
                self.emit(Instr::LoadConst(is_empty, null), span);
                self.emit(Instr::Eq(is_empty, option, is_empty), span);
                self.emit(Instr::Move(dst, option), span);
                let full = self.emit(Instr::JumpIfFalse(is_empty, 0), span);
                self.emit(Instr::Move(dst, other), span);
                let end = self.current_pc();
                self.patch_jump(full, end);
            }
            (CollectionOp::Find, &[map, key]) => {
                let found = self.alloc_reg(span)?;
                let null = self.builder.intern_const(CodeConst::Null);
                self.emit(Instr::LoadConst(dst, null), span);
                self.emit(Instr::In(found, key, map), span);
                let missing = self.emit(Instr::JumpIfFalse(found, 0), span);
                self.emit(Instr::IndexGet(dst, map, key), span);
                let end = self.current_pc();
                self.patch_jump(missing, end);
            }
            (CollectionOp::With(place), &[record, value]) => {
                self.emit(Instr::Move(dst, record), span);
                self.emit(Instr::TupleSet(dst, place as u16, value), span);
            }
            (CollectionOp::Contains, &[all, x]) => {
                self.emit(Instr::In(dst, x, all), span);
            }
            (CollectionOp::Last, &[seq]) => {
                let (index, one) = (self.alloc_reg(span)?, self.alloc_reg(span)?);
                let c1 = self.builder.intern_const(CodeConst::Int(1));
                self.emit(Instr::Sizeof(index, seq), span);
                self.emit(Instr::LoadConst(one, c1), span);
                self.emit(Instr::Sub(index, index, one), span);
                self.emit(Instr::IndexGet(dst, seq, index), span);
            }
            (CollectionOp::KeySet, &[map]) => {
                let ty = self.builder.intern_type(&expr.ty);
                let c0 = self.builder.intern_const(CodeConst::Int(0));
                let c1 = self.builder.intern_const(CodeConst::Int(1));
                let [keys, size, i, one, more, key] = {
                    let base = self.alloc_contig(6, span)?;
                    std::array::from_fn(|n| base + n as u16)
                };
                self.emit(Instr::LoadDefault(dst, ty), span);
                let nested = matches!(&expr.ty, PType::Set(k) if holds_unordered(k));
                self.emit(Instr::Elements(keys, map, nested), span);
                self.emit(Instr::Sizeof(size, keys), span);
                self.emit(Instr::LoadConst(i, c0), span);
                self.emit(Instr::LoadConst(one, c1), span);
                let start = self.current_pc();
                self.emit(Instr::Lt(more, i, size), span);
                let done = self.emit(Instr::JumpIfFalse(more, 0), span);
                self.emit(Instr::ElementAt(key, keys, i), span);
                self.emit(Instr::SetAdd(dst, key), span);
                self.emit(Instr::Add(i, i, one), span);
                self.emit(Instr::Jump(start), span);
                let end = self.current_pc();
                self.patch_jump(done, end);
            }
            (CollectionOp::Literal, parts) => {
                let ty = self.builder.intern_type(&expr.ty);
                self.emit(Instr::LoadDefault(dst, ty), span);
                match &expr.ty {
                    PType::Map(..) => {
                        for &[key, value] in parts.as_chunks::<2>().0 {
                            self.emit(Instr::MapInsert(dst, key, value), span);
                        }
                    }
                    PType::Set(_) => {
                        for &x in parts {
                            self.emit(Instr::SetAdd(dst, x), span);
                        }
                    }
                    _ => {
                        let index = self.alloc_reg(span)?;
                        for (i, &x) in parts.iter().enumerate() {
                            let i = self.builder.intern_const(CodeConst::Int(i as i64));
                            self.emit(Instr::LoadConst(index, i), span);
                            self.emit(Instr::SeqInsert(dst, index, x), span);
                        }
                    }
                }
            }
            _ => {
                self.builder.errors.push(
                    Diagnostic::error(span, "wrong number of arguments for a collection operation")
                        .with_code(codes::E_IR_LOWERING),
                );
                return Err(());
            }
        }
        Ok(dst)
    }

    fn compile_built_in(
        &mut self,
        op: CollectionOp,
        args: &[HirExpr],
        span: Span,
    ) -> Result<Reg, ()> {
        let (base, count) = self.compile_args_contig(args, span)?;
        let dst = self.alloc_reg(span)?;
        self.emit(Instr::BuiltIn(dst, op, base, count), span);
        Ok(dst)
    }

    fn compile_args_contig(&mut self, args: &[HirExpr], span: Span) -> Result<(Reg, u16), ()> {
        if args.is_empty() {
            return Ok((0, 0));
        }
        if args.len() == 1 {
            let r = self.compile_expr(&args[0])?;
            return Ok((r, 1));
        }
        let mut regs = Vec::with_capacity(args.len());
        for a in args {
            regs.push(self.compile_expr(a)?);
        }
        let contiguous = regs.windows(2).all(|w| w[0].checked_add(1) == Some(w[1]));
        if contiguous {
            return Ok((regs[0], regs.len() as u16));
        }
        let base = self.alloc_contig(regs.len() as u16, span)?;
        for (i, &src) in regs.iter().enumerate() {
            self.emit(Instr::Move(base + i as u16, src), span);
        }
        Ok((base, regs.len() as u16))
    }

    /// Checks the payload at run time unless the event is a constant, for which semantic
    /// analysis has done so.
    fn emit_payload_check(
        &mut self,
        event: &HirExpr,
        ev_reg: Reg,
        payload: Option<Reg>,
        span: Span,
    ) {
        if !matches!(event.kind, HirExprKind::EventRef(_)) {
            self.emit(Instr::CheckPayload(ev_reg, payload), span);
        }
    }

    /// Compiles event/ctor/goto payload arguments:
    /// - 0 args -> `None`
    /// - 1 arg  -> `Some(arg_reg)`
    /// - >1 args -> packs into a positional `Tuple` via `MakeTuple` and returns `Some(tuple_reg)`
    fn compile_payload(&mut self, args: &[HirExpr], span: Span) -> Result<Option<Reg>, ()> {
        match args.len() {
            0 => Ok(None),
            1 => Ok(Some(self.compile_expr(&args[0])?)),
            _ => {
                let (base, count) = self.compile_args_contig(args, span)?;
                let dst = self.alloc_reg(span)?;
                self.emit(Instr::MakeTuple(dst, base, count), span);
                Ok(Some(dst))
            }
        }
    }

    /// Compiles `expr` and returns a register holding its value (read-only: callers MUST NOT
    /// mutate the returned register in-place because it may alias a local variable's register).
    /// A loop over all elements, which goes on when the result is known: an error for one of them
    /// must not depend on the order. `forall` and `exists` collect the results in a set. A jump
    /// would count as a branch that no test covers if the result is always the same.
    #[inline(never)]
    fn compile_query(&mut self, q: &HirQuery, ty: &PType, span: Span) -> Result<Reg, ()> {
        let dst = self.alloc_reg(span)?;
        let [next, end, one, more, item, value] = {
            let base = self.alloc_contig(6, span)?;
            std::array::from_fn(|n| base + n as u16)
        };
        // The elements, and the map that has the values for them.
        let mut elements = None;
        match &q.over {
            QueryOver::Collection(all) => {
                let source = self.compile_expr(all)?;
                let nested = match &all.ty {
                    PType::Seq(t) | PType::Set(t) | PType::Map(t, _) => holds_unordered(t),
                    _ => true,
                };
                let items = self.alloc_reg(span)?;
                self.emit(Instr::Elements(items, source, nested), all.span);
                let zero = self.builder.intern_const(CodeConst::Int(0));
                self.emit(Instr::LoadConst(next, zero), span);
                self.emit(Instr::Sizeof(end, items), span);
                elements = Some((items, source));
            }
            QueryOver::Range(lo, hi) => {
                let first = self.compile_expr(lo)?;
                self.emit(Instr::Move(next, first), span);
                let last = self.compile_expr(hi)?;
                self.emit(Instr::Move(end, last), span);
            }
        }
        let c1 = self.builder.intern_const(CodeConst::Int(1));
        self.emit(Instr::LoadConst(one, c1), span);
        let results = PType::Set(Box::new(PType::Bool));
        let built = match q.op {
            QueryOp::Build => ty,
            QueryOp::All | QueryOp::Any => &results,
        };
        let empty = self.builder.intern_type(built);
        self.emit(Instr::LoadDefault(dst, empty), span);

        let round = self.current_pc();
        self.emit(Instr::Lt(more, next, end), span);
        let done = self.emit(Instr::JumpIfFalse(more, 0), span);
        match elements {
            Some((items, source)) => {
                self.emit(Instr::ElementAt(item, items, next), span);
                if q.value.is_some() {
                    self.emit(Instr::IndexGet(value, source, item), span);
                }
            }
            None => {
                self.emit(Instr::Move(item, next), span);
            }
        }
        self.var_regs.insert(q.item, item);
        if let Some(var) = q.value {
            self.var_regs.insert(var, value);
        }
        let saved = self.next_reg;
        let skipped = match &q.cond {
            Some(cond) => {
                let cond = self.compile_expr(cond)?;
                Some(self.emit(Instr::JumpIfFalse(cond, 0), span))
            }
            None => None,
        };
        let body = self.compile_expr(&q.body)?;
        if matches!(built, PType::Seq(_)) {
            let last = self.alloc_reg(span)?;
            self.emit(Instr::Sizeof(last, dst), span);
            self.emit(Instr::SeqInsert(dst, last, body), q.body.span);
        } else {
            self.emit(Instr::SetAdd(dst, body), q.body.span);
        }
        self.next_reg = saved;
        let step = self.current_pc();
        if let Some(jump) = skipped {
            self.patch_jump(jump, step);
        }
        self.emit(Instr::Add(next, next, one), span);
        self.emit(Instr::Jump(round), span);
        let after = self.current_pc();
        self.patch_jump(done, after);
        if q.op != QueryOp::Build {
            let decides = q.op == QueryOp::Any;
            let decides = self.builder.intern_const(CodeConst::Bool(decides));
            self.emit(Instr::LoadConst(more, decides), span);
            self.emit(Instr::In(dst, more, dst), span);
            if q.op == QueryOp::All {
                self.emit(Instr::Not(dst, dst), span);
            }
        }
        Ok(dst)
    }

    fn compile_expr(&mut self, expr: &HirExpr) -> Result<Reg, ()> {
        let span = expr.span;
        match &expr.kind {
            HirExprKind::Var(vid) => {
                let var = &self.builder.core.vars[vid.0 as usize];
                if var.is_ghost {
                    let dst = self.alloc_reg(span)?;
                    let c = self.builder.intern_const(CodeConst::Null);
                    self.emit(Instr::LoadConst(dst, c), span);
                    return Ok(dst);
                }
                match var.role {
                    VarRole::Param | VarRole::Local => {
                        if let Some(&r) = self.var_regs.get(vid) {
                            Ok(r)
                        } else {
                            self.builder.errors.push(
                                Diagnostic::error(
                                    span,
                                    format!("internal error: unbound variable '{}'", var.name),
                                )
                                .with_code(codes::E_IR_LOWERING),
                            );
                            Err(())
                        }
                    }
                    VarRole::Field
                    | VarRole::GlobalParam
                    | VarRole::TestParam
                    | VarRole::QuantBinder => self.load_var_to_fresh_reg(*vid, span),
                }
            }
            HirExprKind::EnumElem(eid, elem_id) => {
                let Some(c) = self.builder.enum_const(*eid, *elem_id, span) else {
                    return Err(());
                };
                let c = self.builder.intern_const(c);
                let dst = self.alloc_reg(span)?;
                self.emit(Instr::LoadConst(dst, c), span);
                Ok(dst)
            }
            HirExprKind::EventRef(eid) => {
                let c = if *eid == EVENT_NULL {
                    self.builder.intern_const(CodeConst::Null)
                } else if let Some(code_eid) = self.builder.map_event_id(*eid) {
                    self.builder.intern_const(CodeConst::Event(code_eid))
                } else {
                    self.builder.intern_const(CodeConst::Null)
                };
                let dst = self.alloc_reg(span)?;
                self.emit(Instr::LoadConst(dst, c), span);
                Ok(dst)
            }
            HirExprKind::Bool(b) => {
                let c = self.builder.intern_const(CodeConst::Bool(*b));
                let dst = self.alloc_reg(span)?;
                self.emit(Instr::LoadConst(dst, c), span);
                Ok(dst)
            }
            HirExprKind::Int(i) => {
                let c = self.builder.intern_const(CodeConst::Int(*i));
                let dst = self.alloc_reg(span)?;
                self.emit(Instr::LoadConst(dst, c), span);
                Ok(dst)
            }
            HirExprKind::Float(f) => {
                let c = self
                    .builder
                    .intern_const(CodeConst::Float(Value::canonical_f64_bits(*f)));
                let dst = self.alloc_reg(span)?;
                self.emit(Instr::LoadConst(dst, c), span);
                Ok(dst)
            }
            HirExprKind::Null => {
                let c = self.builder.intern_const(CodeConst::Null);
                let dst = self.alloc_reg(span)?;
                self.emit(Instr::LoadConst(dst, c), span);
                Ok(dst)
            }
            HirExprKind::String(s) => {
                let sid = self.builder.intern_str(s);
                let c = self.builder.intern_const(CodeConst::Str(sid));
                let dst = self.alloc_reg(span)?;
                self.emit(Instr::LoadConst(dst, c), span);
                Ok(dst)
            }
            HirExprKind::Format { template, args } => {
                let tmpl_id = self.builder.intern_str(template);
                let (base, count) = self.compile_args_contig(args, span)?;
                let dst = self.alloc_reg(span)?;
                self.emit(Instr::Format(dst, tmpl_id, base, count), span);
                Ok(dst)
            }
            HirExprKind::This(_) => {
                let dst = self.alloc_reg(span)?;
                self.emit(Instr::LoadThis(dst), span);
                Ok(dst)
            }
            HirExprKind::Nondet => {
                let dst = self.alloc_reg(span)?;
                self.emit(Instr::Nondet(dst, false), span);
                Ok(dst)
            }
            HirExprKind::FairNondet => {
                let dst = self.alloc_reg(span)?;
                self.emit(Instr::Nondet(dst, true), span);
                Ok(dst)
            }
            HirExprKind::Tuple(elems) => {
                let (base, count) = self.compile_args_contig(elems, span)?;
                let dst = self.alloc_reg(span)?;
                self.emit(Instr::MakeTuple(dst, base, count), span);
                Ok(dst)
            }
            HirExprKind::NamedTuple(fields) => {
                let names: Vec<SmolStr> = fields.iter().map(|(n, _)| n.clone()).collect();
                let schema = self.builder.intern_named_tuple_schema(&names);
                let exprs: Vec<HirExpr> = fields.iter().map(|(_, e)| e.clone()).collect();
                let (base, count) = self.compile_args_contig(&exprs, span)?;
                let dst = self.alloc_reg(span)?;
                self.emit(
                    Instr::MakeNamedTuple {
                        dst,
                        schema,
                        base,
                        count,
                    },
                    span,
                );
                Ok(dst)
            }
            HirExprKind::FieldAccess { base, index, .. }
            | HirExprKind::TupleAccess { base, index } => {
                let b_reg = self.compile_expr(base)?;
                let dst = self.alloc_reg(span)?;
                self.emit(Instr::TupleGet(dst, b_reg, *index as u16), span);
                Ok(dst)
            }
            HirExprKind::Index { base, index } => {
                let b_reg = self.compile_expr(base)?;
                let i_reg = self.compile_expr(index)?;
                let dst = self.alloc_reg(span)?;
                self.emit(Instr::IndexGet(dst, b_reg, i_reg), span);
                Ok(dst)
            }
            HirExprKind::Keys(inner) => {
                let m_reg = self.compile_expr(inner)?;
                let dst = self.alloc_reg(span)?;
                self.emit(Instr::Keys(dst, m_reg), span);
                Ok(dst)
            }
            HirExprKind::Values(inner) => {
                let m_reg = self.compile_expr(inner)?;
                let dst = self.alloc_reg(span)?;
                self.emit(Instr::Values(dst, m_reg), span);
                Ok(dst)
            }
            HirExprKind::Sizeof(inner) => {
                let c_reg = self.compile_expr(inner)?;
                let dst = self.alloc_reg(span)?;
                self.emit(Instr::Sizeof(dst, c_reg), span);
                Ok(dst)
            }
            HirExprKind::Collection { op, args } => self.compile_collection(*op, args, expr),
            HirExprKind::Default(ty) => {
                let ty_idx = self.builder.intern_type(ty);
                let dst = self.alloc_reg(span)?;
                self.emit(Instr::LoadDefault(dst, ty_idx), span);
                Ok(dst)
            }
            HirExprKind::New { interface, args } => {
                let payload = self.compile_payload(args, span)?;
                let dst = self.alloc_reg(span)?;
                self.emit(Instr::Create(dst, interface.0, payload), span);
                Ok(dst)
            }
            HirExprKind::Call { fun, args } => {
                let (base, count) = self.compile_args_contig(args, span)?;
                let dst = self.alloc_reg(span)?;
                self.emit(Instr::Call(dst, fun.0, base, count), span);
                Ok(dst)
            }
            HirExprKind::PureCall { pure, args } => {
                let Some(&func_id) = self.builder.pure_fn_map.get(pure) else {
                    self.builder.errors.push(
                        Diagnostic::error(span, "internal error: unresolved pure function")
                            .with_code(codes::E_IR_LOWERING),
                    );
                    return Err(());
                };
                let (base, count) = self.compile_args_contig(args, span)?;
                let dst = self.alloc_reg(span)?;
                self.emit(Instr::Call(dst, func_id, base, count), span);
                Ok(dst)
            }
            HirExprKind::Unary { op, expr: inner } => {
                let src = self.compile_expr(inner)?;
                let dst = self.alloc_reg(span)?;
                match op {
                    UnaryOp::Neg => self.emit(Instr::Neg(dst, src), span),
                    UnaryOp::Not => self.emit(Instr::Not(dst, src), span),
                };
                Ok(dst)
            }
            HirExprKind::If(parts) => {
                let [cond, then, other] = &parts[..] else {
                    unreachable!("an `if` has three parts");
                };
                let dst = self.alloc_reg(span)?;
                let c_reg = self.compile_expr(cond)?;
                let to_other = self.emit(Instr::JumpIfFalse(c_reg, 0), span);
                let t_reg = self.compile_expr(then)?;
                self.emit(Instr::Move(dst, t_reg), span);
                let to_end = self.emit(Instr::Jump(0), span);
                let start = self.current_pc();
                self.patch_jump(to_other, start);
                let o_reg = self.compile_expr(other)?;
                self.emit(Instr::Move(dst, o_reg), span);
                let end = self.current_pc();
                self.patch_jump(to_end, end);
                Ok(dst)
            }
            HirExprKind::Binary { op, lhs, rhs } => match op {
                // Short-circuit `&&`
                BinOp::And => {
                    let dst = self.alloc_reg(span)?;
                    let l_reg = self.compile_expr(lhs)?;
                    self.emit(Instr::Move(dst, l_reg), span);
                    let j_short = self.emit(Instr::JumpIfFalse(dst, 0), span);
                    let r_reg = self.compile_expr(rhs)?;
                    self.emit(Instr::Move(dst, r_reg), span);
                    let after = self.current_pc();
                    self.patch_jump(j_short, after);
                    Ok(dst)
                }
                // Short-circuit `||`
                BinOp::Or => {
                    let dst = self.alloc_reg(span)?;
                    let l_reg = self.compile_expr(lhs)?;
                    self.emit(Instr::Move(dst, l_reg), span);
                    let j_short = self.emit(Instr::JumpIfTrue(dst, 0), span);
                    let r_reg = self.compile_expr(rhs)?;
                    self.emit(Instr::Move(dst, r_reg), span);
                    let after = self.current_pc();
                    self.patch_jump(j_short, after);
                    Ok(dst)
                }
                // Short-circuit `==>` (`!lhs || rhs`)
                BinOp::Implies => {
                    let dst = self.alloc_reg(span)?;
                    let l_reg = self.compile_expr(lhs)?;
                    self.emit(Instr::Not(dst, l_reg), span);
                    let j_short = self.emit(Instr::JumpIfTrue(dst, 0), span);
                    let r_reg = self.compile_expr(rhs)?;
                    self.emit(Instr::Move(dst, r_reg), span);
                    let after = self.current_pc();
                    self.patch_jump(j_short, after);
                    Ok(dst)
                }
                BinOp::Iff => {
                    let l_reg = self.compile_expr(lhs)?;
                    let r_reg = self.compile_expr(rhs)?;
                    let dst = self.alloc_reg(span)?;
                    self.emit(Instr::Eq(dst, l_reg, r_reg), span);
                    Ok(dst)
                }
                BinOp::Precedes => {
                    self.builder.errors.push(
                        Diagnostic::error(
                            span,
                            "verification-only causal precedence operator '≺' cannot execute in p-vm",
                        )
                        .with_code(codes::E_IR_LOWERING),
                    );
                    Err(())
                }
                _ => {
                    let l_reg = self.compile_expr(lhs)?;
                    let r_reg = self.compile_expr(rhs)?;
                    let dst = self.alloc_reg(span)?;
                    let instr = match op {
                        BinOp::Add => Instr::Add(dst, l_reg, r_reg),
                        BinOp::Sub => Instr::Sub(dst, l_reg, r_reg),
                        BinOp::Mul => Instr::Mul(dst, l_reg, r_reg),
                        BinOp::Div => Instr::Div(dst, l_reg, r_reg),
                        BinOp::Mod => Instr::Mod(dst, l_reg, r_reg),
                        BinOp::Lt => Instr::Lt(dst, l_reg, r_reg),
                        BinOp::Le => Instr::Le(dst, l_reg, r_reg),
                        BinOp::Gt => Instr::Gt(dst, l_reg, r_reg),
                        BinOp::Ge => Instr::Ge(dst, l_reg, r_reg),
                        BinOp::Eq => Instr::Eq(dst, l_reg, r_reg),
                        BinOp::Ne => Instr::Ne(dst, l_reg, r_reg),
                        BinOp::In => Instr::In(dst, l_reg, r_reg),
                        BinOp::And | BinOp::Or | BinOp::Implies | BinOp::Iff | BinOp::Precedes => {
                            unreachable!()
                        }
                    };
                    self.emit(instr, span);
                    Ok(dst)
                }
            },
            HirExprKind::Cast {
                expr: inner,
                kind,
                target,
            } => {
                let src = self.compile_expr(inner)?;
                let ty_idx = self.builder.intern_type(target);
                let dst = self.alloc_reg(span)?;
                match kind {
                    CastKind::As => self.emit(Instr::CastAs(dst, src, ty_idx), span),
                    CastKind::To => self.emit(Instr::CoerceTo(dst, src, ty_idx), span),
                };
                Ok(dst)
            }
            HirExprKind::Choose(opt_arg) => {
                let arg_reg = match opt_arg {
                    Some(e) => Some(self.compile_expr(e)?),
                    None => None,
                };
                let dst = self.alloc_reg(span)?;
                self.emit(Instr::Choose(dst, arg_reg), span);
                Ok(dst)
            }
            HirExprKind::Query(q) => self.compile_query(q, &expr.ty, span),
            HirExprKind::SpecRef(_)
            | HirExprKind::MachineFieldAccess { .. }
            | HirExprKind::EventPayloadAccess { .. }
            | HirExprKind::Is { .. }
            | HirExprKind::Targets { .. }
            | HirExprKind::SentBy { .. }
            | HirExprKind::Inflight(_)
            | HirExprKind::Unsent(_)
            | HirExprKind::Sent(_)
            | HirExprKind::Received(_)
            | HirExprKind::StateOf(_)
            | HirExprKind::NewSends { .. }
            | HirExprKind::Quant { .. } => {
                self.builder.errors.push(
                    Diagnostic::error(
                        span,
                        "verification-only expression cannot be compiled to executable p-vm bytecode",
                    )
                    .with_code(codes::E_IR_LOWERING),
                );
                Err(())
            }
            HirExprKind::Error => {
                self.builder.errors.push(
                    Diagnostic::error(span, "cannot compile error expression")
                        .with_code(codes::E_IR_LOWERING),
                );
                Err(())
            }
        }
    }
}

/// Whether a value of this type is or holds a set or a map.
fn holds_unordered(ty: &PType) -> bool {
    match ty {
        PType::Set(_) | PType::Map(..) | PType::Any | PType::Data | PType::Foreign(_) => true,
        PType::Seq(t) | PType::Option(t) => holds_unordered(t),
        PType::Tuple(ts) => ts.iter().any(holds_unordered),
        PType::NamedTuple(fs) => fs.iter().any(|(_, t)| holds_unordered(t)),
        _ => false,
    }
}

fn contains_verif_only_expr(expr: &HirExpr, verif_only_pures: &FxHashSet<PureId>) -> bool {
    let here = match &expr.kind {
        HirExprKind::SpecRef(_)
        | HirExprKind::MachineFieldAccess { .. }
        | HirExprKind::EventPayloadAccess { .. }
        | HirExprKind::Is { .. }
        | HirExprKind::Targets { .. }
        | HirExprKind::SentBy { .. }
        | HirExprKind::Inflight(_)
        | HirExprKind::Unsent(_)
        | HirExprKind::Sent(_)
        | HirExprKind::Received(_)
        | HirExprKind::StateOf(_)
        | HirExprKind::NewSends { .. }
        | HirExprKind::Quant { .. } => true,
        HirExprKind::PureCall { pure, .. } => verif_only_pures.contains(pure),
        HirExprKind::Binary { op, .. } => *op == BinOp::Precedes,
        _ => false,
    };
    here || (expr.children().into_iter()).any(|e| contains_verif_only_expr(e, verif_only_pures))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    use p_ir::{LowerOptions, lower};
    use p_span::SourceMap;

    fn compile_p_sources(files: &[(&str, &str)]) -> Arc<Code> {
        let mut sm = SourceMap::new();
        let mut parsed_files = Vec::new();
        for &(name, src) in files {
            let fid = sm.add_file(name, src);
            let parsed = p_syntax::parse(fid, src);
            assert!(
                parsed.errors.is_empty(),
                "parse errors in {name}: {:?}",
                parsed.errors
            );
            parsed_files.push(parsed.file);
        }
        let (prog, sdiag) = p_sema::analyze(&sm, &parsed_files, true);
        assert!(
            !sdiag.has_errors(),
            "sema errors: {:?}",
            sdiag
                .diagnostics
                .iter()
                .map(|d| d.render_short(&sm))
                .collect::<Vec<_>>()
        );
        let (core, irdiag) = lower(&prog, &LowerOptions::default());
        assert!(!irdiag.has_errors(), "ir errors: {:?}", irdiag.diagnostics);
        compile_program(&core).expect("compile_program should succeed")
    }

    fn collect_p_files(dir: &Path) -> Vec<PathBuf> {
        let mut out = Vec::new();
        fn walk(p: &Path, out: &mut Vec<PathBuf>) {
            let Ok(entries) = std::fs::read_dir(p) else {
                return;
            };
            let mut entries: Vec<_> = entries.filter_map(Result::ok).collect();
            entries.sort_by_key(|e| e.file_name());
            for entry in entries {
                let path = entry.path();
                if path.is_dir() {
                    if !path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.starts_with('.'))
                    {
                        walk(&path, out);
                    }
                } else if path.extension().and_then(|e| e.to_str()) == Some("p") {
                    out.push(path);
                }
            }
        }
        walk(dir, &mut out);
        out
    }

    fn compile_tutorial_dir(rel_dir: &str) -> Arc<Code> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap();
        let dir = root.join(rel_dir);
        let paths = collect_p_files(&dir);
        assert!(!paths.is_empty(), "no .p files found in {}", dir.display());
        let owned: Vec<(String, String)> = paths
            .iter()
            .map(|p| {
                (
                    p.display().to_string(),
                    std::fs::read_to_string(p).expect("read .p file"),
                )
            })
            .collect();
        let refs: Vec<(&str, &str)> = owned
            .iter()
            .map(|(n, s)| (n.as_str(), s.as_str()))
            .collect();
        compile_p_sources(&refs)
    }

    #[test]
    fn strips_ghost_fields_events_sends_and_projects_unhashed() {
        let src = r#"
event eReal: int;
ghost event eGhostAudit: int;

machine Worker {
    var active: int;
    ghost var gHistory: seq[int];
    var writeOnly: int;
    ghost var gCounter: int;

    start state S {
        entry {
            active = 1;
            writeOnly = 99;
            gCounter = gCounter + 1;
            gHistory.insert(0, 42);
            assert active == 1;
            send this, eReal, active;
            ghost send this, eGhostAudit, gCounter;
        }
        on eReal do (x: int) {
            assert x >= 0;
        }
    }
}
"#;
        let code = compile_p_sources(&[("ghost.p", src)]);
        // Only built-ins (null, halt) + eReal remain; eGhostAudit is completely stripped.
        assert_eq!(code.events.len(), 3);
        assert!(code.events.iter().all(|e| e.name != "eGhostAudit"));

        let worker = code.machine_by_name("Worker").expect("Worker machine");
        // Only non-ghost fields `active` (slot 0) and `writeOnly` (slot 1) remain!
        assert_eq!(worker.fields.len(), 2);
        assert_eq!(worker.fields[0].name, "active");
        assert_eq!(worker.fields[1].name, "writeOnly");

        // Unhashed mask projected cleanly to non-ghost slots: active=false, writeOnly=true.
        assert!(!code.is_field_unhashed(worker.id, 0));
        assert!(code.is_field_unhashed(worker.id, 1));

        // Entry function should have exactly 1 `Send` (the non-ghost eReal send) and 0 ghost sends,
        // and zero `SeqInsert` (since `gHistory += (0, 42)` was stripped!).
        let entry_fid = worker.states[0].entry.expect("entry fun");
        let entry = &code.funs[entry_fid as usize];
        assert_eq!(entry.instructions.len(), entry.spans.len());
        let send_count = entry
            .instructions
            .iter()
            .filter(|i| matches!(i, Instr::Send(_, _, _)))
            .count();
        assert_eq!(send_count, 1);
        assert!(
            !entry
                .instructions
                .iter()
                .any(|i| matches!(i, Instr::SeqInsert(_, _, _)))
        );
    }

    #[test]
    fn compiles_control_flow_loops_short_circuit_and_nested_lvalues() {
        let src = r#"
event ePing: int;
event ePong: (id: int, ok: bool);

machine Node {
    var table: map[int, (items: seq[int], tags: set[int])];
    var total: int;

    fun process(limit: int): int {
        var i: int;
        var rec: (items: seq[int], tags: set[int]);
        var ok: bool;

        rec = default((items: seq[int], tags: set[int]));
        table[0] = rec;
        table[0].items.insert(0, 10);
        table[0].items.insert(1, 20);
        table[0].items[1] = 25;
        table[0].tags.add(7);
        table[0].tags.remove(7);

        ok = (limit > 0) && (table[0].items.size() == 2) || false;
        assert ok, f"unexpected limit {limit}";

        i = 0;
        while (i < limit) {
            i = i + 1;
            if (i == 2) {
                continue;
            }
            if (i == 5) {
                break;
            }
            total = total + i;
        }

        for (k in table) {
            for (item in table[k].items) {
                if (item == 10) {
                    continue;
                }
                total = total + item;
            }
        }
        return total;
    }

    start state Init {
        entry {
            var res: int;
            var picked: int;
            res = process(6);
            picked = choose(5);
            if ($) {
                send this, ePing, res + picked;
            }
            receive {
                case ePing (v: int) {
                    res = v;
                    goto Done, res;
                }
            }
        }
    }

    state Done {
        entry (finalVal: int) {
            assert finalVal >= 0;
        }
    }
}
"#;
        let code = compile_p_sources(&[("complex.p", src)]);
        let node = code.machine_by_name("Node").unwrap();
        assert_eq!(node.states.len(), 2);

        // Verify all functions have valid jump targets & 1:1 instruction/span mapping.
        for f in &code.funs {
            assert_eq!(f.instructions.len(), f.spans.len());
            for instr in &f.instructions {
                match instr {
                    Instr::Jump(pc) | Instr::JumpIfFalse(_, pc) | Instr::JumpIfTrue(_, pc) => {
                        assert!(
                            (*pc as usize) < f.instructions.len(),
                            "invalid jump target {pc} in {} (len={})",
                            f.name,
                            f.instructions.len()
                        );
                    }
                    Instr::Receive(cases) => {
                        assert!(!cases.is_empty());
                        for c in cases {
                            assert!(
                                (c.target_pc as usize) < f.instructions.len(),
                                "invalid receive target {} in {}",
                                c.target_pc,
                                f.name
                            );
                        }
                    }
                    _ => {}
                }
            }
        }

        // Check `process` contains nested writeback instructions (`TupleSet`, `IndexSet`, `SeqInsert`, `SetAdd`, `Remove`, `Keys`).
        let proc_fn = code
            .funs
            .iter()
            .find(|f| f.name == "process")
            .expect("process fn");
        assert!(
            proc_fn
                .instructions
                .iter()
                .any(|i| matches!(i, Instr::TupleSet(_, _, _)))
        );
        assert!(
            proc_fn
                .instructions
                .iter()
                .any(|i| matches!(i, Instr::IndexSet(_, _, _)))
        );
        assert!(
            proc_fn
                .instructions
                .iter()
                .any(|i| matches!(i, Instr::SeqInsert(_, _, _)))
        );
        assert!(
            proc_fn
                .instructions
                .iter()
                .any(|i| matches!(i, Instr::SetAdd(_, _)))
        );
        assert!(
            proc_fn
                .instructions
                .iter()
                .any(|i| matches!(i, Instr::Remove(_, _)))
        );
        assert!(
            proc_fn
                .instructions
                .iter()
                .any(|i| matches!(i, Instr::Keys(_, _)))
        );
        assert!(
            proc_fn
                .instructions
                .iter()
                .any(|i| matches!(i, Instr::Format(_, _, _, _)))
        );

        // Check `Init` entry contains `Choose`, `Nondet`, `Send`, `Receive`, and `Goto`.
        let init_entry = &code.funs[node.states[0].entry.unwrap() as usize];
        assert!(
            init_entry
                .instructions
                .iter()
                .any(|i| matches!(i, Instr::Choose(_, Some(_))))
        );
        assert!(
            init_entry
                .instructions
                .iter()
                .any(|i| matches!(i, Instr::Nondet(_, false)))
        );
        assert!(
            init_entry
                .instructions
                .iter()
                .any(|i| matches!(i, Instr::Receive(_)))
        );
        assert!(
            init_entry
                .instructions
                .iter()
                .any(|i| matches!(i, Instr::Goto(_, Some(_))))
        );
    }

    #[test]
    fn compiles_params_enums_casts_foreigns_and_monitors() {
        let src = r#"
type tExt;
fun ForeignOp(x: tExt): int;
enum Color { Red = 2, Blue = 0, Green = 1 }
const N: int;
event eNote: (int, Color);

spec S observes eNote {
    start state Watch {
        on eNote do (p: (int, Color)) {
            assert p.0 >= 0;
        }
    }
}

machine Main {
    var ext: tExt;
    start state S0 {
        entry {
            var a: any;
            var n: int;
            var c: Color;
            var f: float;
            c = default(Color);
            n = (c to int) + N;
            f = n to float;
            a = n;
            n = a as int;
            announce eNote, (n, c);
            n = ForeignOp(ext);
            assume n >= 0;
            print f"n={n}, f={f}";
            raise halt;
        }
    }
}

test tc(N_value: int in [1, 3]) {
  system { Main };
  main Main;
  check S;
  define N = N_value;
}
"#;
        let code = compile_p_sources(&[("features.p", src)]);
        // Enum default value is the minimum numeric value (`Blue = 0`), not the first declared (`Red = 2`).
        assert_eq!(code.enums.len(), 1);
        assert_eq!(code.enums[0].default_value, 0);
        assert_eq!(
            Value::default_for_type(&PType::Enum(p_ir::p_sema::EnumId(0)), &code),
            Value::Enum(0, 0)
        );

        // Two parametric plans (`N = 1` and `N = 3`).
        assert_eq!(code.global_params.len(), 1);
        assert_eq!(code.plans.len(), 2);
        assert_eq!(code.plans[0].param_values, vec![CodeConst::Int(1)]);
        assert_eq!(code.plans[1].param_values, vec![CodeConst::Int(3)]);

        // Foreign function stub preserved.
        let foreign_fn = code
            .funs
            .iter()
            .find(|f| f.name == "ForeignOp")
            .expect("ForeignOp");
        assert!(foreign_fn.is_foreign);

        // Each place that reads the constant `N` uses the definition that the test gives.
        let reads =
            |f: &CodeFun| (f.instructions.iter()).any(|i| matches!(i, Instr::LoadParam(_, 0)));
        assert_eq!(code.funs.iter().filter(|f| reads(f)).count(), 1);

        // Entry emits CoerceTo, CastAs, Announce, Assume, Print, Raise, and MakeTuple (2-arg announce).
        let main = code.machine_by_name("Main").unwrap();
        let entry = &code.funs[main.states[0].entry.unwrap() as usize];
        assert!(
            entry
                .instructions
                .iter()
                .any(|i| matches!(i, Instr::CoerceTo(_, _, _)))
        );
        assert!(
            entry
                .instructions
                .iter()
                .any(|i| matches!(i, Instr::CastAs(_, _, _)))
        );
        assert!(
            entry
                .instructions
                .iter()
                .any(|i| matches!(i, Instr::Announce(_, Some(_))))
        );
        assert!(
            entry
                .instructions
                .iter()
                .any(|i| matches!(i, Instr::Assume(_, _)))
        );
        assert!(
            entry
                .instructions
                .iter()
                .any(|i| matches!(i, Instr::Print(_)))
        );
        assert!(
            entry
                .instructions
                .iter()
                .any(|i| matches!(i, Instr::Raise(_, None)))
        );
        assert!(
            entry
                .instructions
                .iter()
                .any(|i| matches!(i, Instr::MakeTuple(_, _, 2)))
        );
    }

    #[test]
    fn compiles_tutorial_client_server() {
        let code = compile_tutorial_dir("Tutorial/1_ClientServer");
        assert!(!code.machines.is_empty());
        assert!(!code.plans.is_empty());
        assert!(code.machine_by_name("BankServer").is_some());
        assert!(code.machine_by_name("Client").is_some());
        assert!(code.machine_by_name("Database").is_some());
        for f in &code.funs {
            assert_eq!(f.instructions.len(), f.spans.len());
            for instr in &f.instructions {
                if let Instr::Jump(pc) | Instr::JumpIfFalse(_, pc) | Instr::JumpIfTrue(_, pc) =
                    instr
                {
                    assert!((*pc as usize) < f.instructions.len());
                }
            }
        }
    }

    #[test]
    fn compiles_tutorial_raft() {
        let code = compile_tutorial_dir("Tutorial/6_Raft");
        assert!(!code.machines.is_empty());
        assert!(!code.plans.is_empty());
        for f in &code.funs {
            assert_eq!(f.instructions.len(), f.spans.len());
            for instr in &f.instructions {
                if let Instr::Jump(pc) | Instr::JumpIfFalse(_, pc) | Instr::JumpIfTrue(_, pc) =
                    instr
                {
                    assert!((*pc as usize) < f.instructions.len());
                }
            }
        }
    }

    #[test]
    fn compiles_tutorial_verification_models() {
        for dir in [
            "Tutorial/Advanced/6_DistributedLock",
            "Tutorial/Advanced/7_ShardedKV",
            "Tutorial/Advanced/4_Paxos",
        ] {
            let code = compile_tutorial_dir(dir);
            assert!(!code.machines.is_empty(), "{dir} should have machines");
            for f in &code.funs {
                assert_eq!(f.instructions.len(), f.spans.len());
                for instr in &f.instructions {
                    if let Instr::Jump(pc) | Instr::JumpIfFalse(_, pc) | Instr::JumpIfTrue(_, pc) =
                        instr
                    {
                        assert!((*pc as usize) < f.instructions.len());
                    }
                }
            }
        }
    }
}
