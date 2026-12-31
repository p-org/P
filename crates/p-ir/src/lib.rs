#![forbid(unsafe_code)]
//! Desugared Core P IR — the hourglass waist between `p-sema` and all downstream backends
//! (`p-plean-emit`, `p-vm`, `p-checker`, `p-lint`, `p-observe-core`).
//!
//! Invariants:
//! 1. Every lowered statement, expression, handler, and declaration retains its original `.p` [`Span`].
//! 2. `ghost` declarations, fields, events, and sends are retained with `is_ghost: true`
//!    (`p-plean-emit` lowers them to standard PLean constructs; `p-vm` strips them completely).
//! 3. Retired P 2.0 `refines` and `float(b, e)` constructs have zero representation here.
//! 4. Machine states and handlers preserve deterministic source-span order (`PLean` `recv<k>` stability).

use std::collections::{BTreeMap, BTreeSet};

mod entry_loops;

pub use entry_loops::looping_entry_states;
pub use p_sema;

use p_diag::{Diagnostic, DiagnosticBag, StrictAbort, codes};
pub use p_sema::BufferKind;
use p_sema::effects::params_read;
use p_sema::hir::{
    self, ConstVal, EnumId, EventId, EventSetId, FunId, FunRole, HirExpr, HirExprKind, HirFun,
    HirLValue, HirLValueKind, HirLoopInvariant, HirStmt, InterfaceId, MachineId, ModuleInfo,
    Program, PureId, StateId, VarId, VarRole,
};
use p_sema::ty::PType;
use p_sema::{MachineKind, Temperature};
use p_span::Span;
use rustc_hash::{FxHashMap, FxHashSet};
use smol_str::SmolStr;

/// Options controlling `p-sema -> p-ir` lowering.
#[derive(Debug, Clone, Default)]
pub struct LowerOptions {
    /// When true (used by `p-plean-emit`), inlines non-recursive machine-local helper functions
    /// into their callers while preserving original `.p` source spans.
    pub inline_machine_helpers: bool,
    /// Multi-error collecting mode (`true` by default).
    pub continue_on_error: bool,
}

/// Flattened, desugared Core P program frozen at the end of Wave 1.
#[derive(Debug, Clone, Default)]
pub struct CoreProgram {
    pub file_count: usize,
    pub foreign_types: Vec<SmolStr>,
    pub enums: Vec<IrEnum>,
    pub events: Vec<IrEvent>,
    pub event_sets: Vec<IrEventSet>,
    pub interfaces: Vec<IrInterface>,
    pub vars: Vec<IrVar>,
    pub machines: Vec<IrMachine>,
    pub funs: Vec<IrFun>,
    pub global_funs: Vec<FunId>,
    pub pures: Vec<IrPure>,
    pub plans: Vec<SystemPlan>,
    pub impls: Vec<SystemPlan>,
    pub verif: VerifMeta,
    pub unhashed: UnhashedMask,
}

#[derive(Debug, Clone)]
pub struct IrEnum {
    pub id: EnumId,
    pub name: SmolStr,
    pub elements: Vec<(SmolStr, i64)>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct IrEvent {
    pub id: EventId,
    pub name: SmolStr,
    pub is_ghost: bool,
    pub is_builtin: bool,
    pub payload: PType,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct IrEventSet {
    pub id: EventSetId,
    pub name: SmolStr,
    pub events: BTreeSet<EventId>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct IrInterface {
    pub id: InterfaceId,
    pub name: SmolStr,
    pub payload: PType,
    pub receives: BTreeSet<EventId>,
    pub implicit_machine: Option<MachineId>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct IrVar {
    pub id: VarId,
    pub name: SmolStr,
    pub ty: PType,
    pub is_ghost: bool,
    pub role: VarRole,
    pub owner_machine: Option<MachineId>,
    /// The constant a field starts with, if not the default of its type.
    pub init: Option<HirExpr>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct IrMachine {
    pub id: MachineId,
    pub kind: MachineKind,
    pub name: SmolStr,
    /// The declared buffer kind; without one, the run decides.
    pub buffer: Option<BufferKind>,
    pub implicit_interface: Option<InterfaceId>,
    pub payload: PType,
    pub receives: BTreeSet<EventId>,
    pub sends: BTreeSet<EventId>,
    pub observes: BTreeSet<EventId>,
    pub creates: BTreeSet<InterfaceId>,
    /// Machine fields in deterministic declaration order (retains `is_ghost` via `vars[vid]`).
    pub fields: Vec<VarId>,
    /// How many of the first `fields` are parameters: read-only, and set by `new` from the fields
    /// of its one argument, a named tuple.
    pub param_count: usize,
    pub funs: Vec<FunId>,
    pub states: Vec<IrState>,
    pub start_state: Option<StateId>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct IrState {
    pub id: StateId,
    pub name: SmolStr,
    pub is_start: bool,
    pub temperature: Temperature,
    pub entry: Option<FunId>,
    pub exit: Option<FunId>,
    /// Handlers in deterministic source-span order (never hash-map iteration order!).
    pub handlers: Vec<(EventId, hir::HirStateAction)>,
    /// In the order of the source.
    pub actions: Vec<hir::HirAction>,
    pub span: Span,
}

impl IrState {
    /// All functions that run because of this state: its entry and exit code, its handlers, and
    /// its actions with their conditions.
    pub fn code(&self) -> impl Iterator<Item = FunId> + '_ {
        let handlers = self.handlers.iter().filter_map(|(_, action)| action.code());
        (self.entry.into_iter())
            .chain(self.exit)
            .chain(handlers)
            .chain(self.actions.iter().flat_map(hir::HirAction::code))
    }
}

#[derive(Debug, Clone)]
pub struct IrFun {
    pub id: FunId,
    pub name: SmolStr,
    pub owner: Option<MachineId>,
    pub role: FunRole,
    pub is_anon: bool,
    pub is_foreign: bool,
    pub params: Vec<VarId>,
    pub ret: PType,
    pub ret_var: Option<VarId>,
    pub locals: Vec<VarId>,
    pub body: Vec<HirStmt>,
    pub requires: Vec<HirExpr>,
    pub ensures: Vec<HirExpr>,
    pub caps: hir::FunCapabilities,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct IrPure {
    pub id: PureId,
    pub name: SmolStr,
    pub params: Vec<VarId>,
    pub ret: PType,
    pub body: Option<HirExpr>,
    pub span: Span,
}

/// A spec or scenario that a [`SystemPlan`] runs. The same one can be there several times, with
/// other arguments.
#[derive(Debug, Clone)]
pub struct PlanMonitor {
    pub machine: MachineId,
    /// Computes the arguments, if it has parameters.
    pub args: Option<FunId>,
    /// It watches what the machines behind these interfaces send.
    pub interfaces: Vec<InterfaceId>,
    /// The name of the module with these machines, if the test says `check S in M`.
    pub within: Option<SmolStr>,
}

/// Concrete, module-flattened execution plan for a single test case (or parametric instance).
#[derive(Debug, Clone)]
pub struct SystemPlan {
    pub name: SmolStr,
    pub base_test: Option<SmolStr>,
    pub main: Option<MachineId>,
    pub main_interface: Option<InterfaceId>,
    pub interface_def: BTreeMap<InterfaceId, MachineId>,
    pub link_map: BTreeMap<InterfaceId, BTreeMap<InterfaceId, InterfaceId>>,
    /// Computes the arguments of `main`, if it has parameters.
    pub main_args: Option<FunId>,
    /// In the order in which they see an event.
    pub monitors: Vec<PlanMonitor>,
    pub private_events: BTreeSet<EventId>,
    pub private_interfaces: BTreeSet<InterfaceId>,
    pub param_values: BTreeMap<VarId, ConstVal>,
    pub span: Span,
}

/// Verification metadata carried unchanged from `p-sema` into `p-plean-emit` and `p-lint`.
#[derive(Debug, Clone, Default)]
pub struct VerifMeta {
    pub invariants: Vec<hir::HirInvariant>,
    pub groups: Vec<hir::HirInvariantGroup>,
    pub axioms: Vec<hir::HirAxiom>,
    pub inits: Vec<hir::HirInitCondition>,
    pub reachables: Vec<hir::HirReachable>,
    pub proofs: Vec<hir::HirProofBlock>,
    /// Verifiable-subset `foreach` spans with loop invariants (consumed by Wave 2B `p-lint` `W0101`).
    pub verifiable_foreach_spans: Vec<Span>,
}

/// Per-machine write-only / dead-field bitsets shared by Wave 3 `PEx` (`--unhashed`) and `PLean`.
#[derive(Debug, Clone, Default)]
pub struct UnhashedMask {
    /// Indexed by `MachineId.0`; each inner `Vec<bool>` is indexed by field slot in
    /// `IrMachine::fields`. `true` means the field is write-only / never read (safe to exclude
    /// from state hashing in safety-only explicit exploration).
    pub machine_fields_unhashed: Vec<Vec<bool>>,
}

impl UnhashedMask {
    pub fn is_field_unhashed(&self, mid: MachineId, field_slot: usize) -> bool {
        self.machine_fields_unhashed
            .get(mid.0 as usize)
            .and_then(|v| v.get(field_slot))
            .copied()
            .unwrap_or(false)
    }
}

/// Lowers a type-checked [`Program`] into a desugared [`CoreProgram`].
pub fn lower(program: &Program, opts: &LowerOptions) -> (CoreProgram, DiagnosticBag) {
    let mut diag = DiagnosticBag::new(opts.continue_on_error);
    let mut core = CoreProgram {
        file_count: program.files,
        foreign_types: program
            .foreign_types
            .iter()
            .map(|ft| ft.name.clone())
            .collect(),
        enums: program
            .enums
            .iter()
            .map(|e| IrEnum {
                id: e.id,
                name: e.name.clone(),
                elements: e
                    .elements
                    .iter()
                    .map(|el| (el.name.clone(), el.value))
                    .collect(),
                span: e.span,
            })
            .collect(),
        events: program
            .events
            .iter()
            .map(|e| IrEvent {
                id: e.id,
                name: e.name.clone(),
                is_ghost: e.is_ghost,
                is_builtin: e.is_builtin,
                payload: e.payload.clone(),
                span: e.span,
            })
            .collect(),
        event_sets: program
            .event_sets
            .iter()
            .map(|es| IrEventSet {
                id: es.id,
                name: es.name.clone(),
                events: es.events.clone(),
                span: es.span,
            })
            .collect(),
        interfaces: program
            .interfaces
            .iter()
            .map(|i| IrInterface {
                id: i.id,
                name: i.name.clone(),
                payload: i.payload.clone(),
                receives: i.receives.clone(),
                implicit_machine: i.implicit_machine,
                span: i.span,
            })
            .collect(),
        vars: program
            .vars
            .iter()
            .map(|v| IrVar {
                id: v.id,
                name: v.name.clone(),
                ty: v.ty.clone(),
                is_ghost: v.is_ghost,
                role: v.role,
                owner_machine: v.owner_machine,
                init: v.init.clone(),
                span: v.span,
            })
            .collect(),
        machines: program
            .machines
            .iter()
            .map(|m| IrMachine {
                id: m.id,
                kind: m.kind,
                name: m.name.clone(),
                buffer: m.buffer,
                implicit_interface: m.implicit_interface,
                payload: m.payload.clone(),
                receives: m.receives.clone(),
                sends: m.sends.clone(),
                observes: m.observes.clone(),
                creates: m.creates.clone(),
                fields: m.vars.clone(),
                param_count: m.params.len(),
                funs: m.funs.clone(),
                states: m
                    .states
                    .iter()
                    .map(|s| IrState {
                        id: s.id,
                        name: s.name.clone(),
                        is_start: s.is_start,
                        temperature: s.temperature,
                        entry: s.entry,
                        exit: s.exit,
                        handlers: s
                            .handler_order
                            .iter()
                            .filter_map(|eid| s.handlers.get(eid).map(|act| (*eid, act.clone())))
                            .collect(),
                        actions: s.actions.clone(),
                        span: s.span,
                    })
                    .collect(),
                start_state: m.start_state,
                span: m.span,
            })
            .collect(),
        funs: program.funs.iter().map(lower_fun).collect(),
        global_funs: program
            .funs
            .iter()
            .filter(|f| f.owner.is_none() && f.role != FunRole::TestArguments)
            .map(|f| f.id)
            .collect(),
        pures: program
            .pures
            .iter()
            .map(|p| IrPure {
                id: p.id,
                name: p.name.clone(),
                params: p.params.clone(),
                ret: p.ret.clone(),
                body: p.body.clone(),
                span: p.span,
            })
            .collect(),
        plans: build_system_plans(program),
        impls: build_impl_plans(program),
        verif: VerifMeta {
            invariants: program.verif.invariants.clone(),
            groups: program.verif.groups.clone(),
            axioms: program.verif.axioms.clone(),
            inits: program.verif.inits.clone(),
            reachables: program.verif.reachables.clone(),
            proofs: program.verif.proofs.clone(),
            verifiable_foreach_spans: program.verif.verifiable_foreach_spans.clone(),
        },
        unhashed: UnhashedMask::default(),
    };

    if opts.inline_machine_helpers {
        let _ = inline_machine_local_helpers(&mut core, &mut diag);
    }

    core.unhashed = compute_unhashed_mask(&core);
    (core, diag)
}

fn lower_fun(f: &HirFun) -> IrFun {
    IrFun {
        id: f.id,
        name: f.name.clone(),
        owner: f.owner,
        role: f.role,
        is_anon: f.is_anon,
        is_foreign: f.is_foreign,
        params: f.params.clone(),
        ret: f.ret.clone(),
        ret_var: f.ret_var,
        locals: f.locals.clone(),
        body: f.body.clone(),
        requires: f.requires.clone(),
        ensures: f.ensures.clone(),
        caps: f.caps.clone(),
        span: f.span,
    }
}

fn resolve_main_interface(
    prog: &Program,
    main: Option<MachineId>,
    interface_def: &BTreeMap<InterfaceId, MachineId>,
) -> Option<InterfaceId> {
    let main_mid = main?;
    let implicit = prog
        .machines
        .get(main_mid.0 as usize)
        .and_then(|m| m.implicit_interface);
    if let Some(iid) = implicit
        && interface_def.get(&iid) == Some(&main_mid)
    {
        return Some(iid);
    }
    interface_def
        .iter()
        .find_map(|(&iid, &mid)| (mid == main_mid).then_some(iid))
        .or(implicit)
}

/// The machine that starts a system which does not name its main machine: the one called `Main`.
/// There is no other default, because a check from an arbitrary machine would say nothing. As in a
/// `test`, the main machine cannot take a parameter.
fn default_main(
    prog: &Program,
    interface_def: &BTreeMap<InterfaceId, MachineId>,
) -> Option<MachineId> {
    let mid = *prog.machine_by_name.get("Main")?;
    let startable = matches!(prog.machines[mid.0 as usize].payload, PType::Null)
        && interface_def.values().any(|&m| m == mid);
    startable.then_some(mid)
}

fn build_impl_plans(prog: &Program) -> Vec<SystemPlan> {
    let mut impls = Vec::new();
    for imp in &prog.impls {
        let Some(info) = &imp.info else {
            continue;
        };
        impls.push(plan_from_module_info(
            prog,
            imp.name.clone(),
            None,
            imp.main,
            info,
            BTreeMap::new(),
            imp.span,
        ));
    }
    impls
}

fn build_system_plans(prog: &Program) -> Vec<SystemPlan> {
    let mut plans = Vec::new();
    for t in &prog.tests {
        let Some(info) = &t.info else {
            continue;
        };
        let first_plan = plans.len();
        if t.param_assignments.is_empty() {
            plans.push(plan_from_module_info(
                prog,
                t.name.clone(),
                Some(t.name.clone()),
                t.main,
                info,
                BTreeMap::new(),
                t.span,
            ));
        } else {
            for assign in &t.param_assignments {
                let suffix: Vec<String> = assign
                    .iter()
                    .map(|(vid, val)| {
                        let vn = &prog.vars[vid.0 as usize].name;
                        match val {
                            ConstVal::Int(i) => format!("{vn}_{i}"),
                            ConstVal::Bool(b) => format!("{vn}_{b}"),
                        }
                    })
                    .collect();
                let inst_name = SmolStr::new(format!("{}_{}", t.name, suffix.join("_")));
                plans.push(plan_from_module_info(
                    prog,
                    inst_name,
                    Some(t.name.clone()),
                    t.main,
                    info,
                    assign.clone(),
                    t.span,
                ));
            }
        }
        // The specs of a test with a block, in the same order as those of the other form.
        let mut checks: Vec<PlanMonitor> = (t.checks.iter())
            .map(|used| PlanMonitor {
                machine: used.spec,
                args: used.args,
                interfaces: used.interfaces.clone(),
                within: used.within.clone(),
            })
            .collect();
        checks.sort_by_key(|m| m.machine);
        for plan in &mut plans[first_plan..] {
            plan.main_args = t.main_args;
            plan.monitors.extend(checks.iter().cloned());
        }
    }

    // If no explicit `test` declarations exist, lower `implementation` declarations first so
    // module bindings (`link_map` / `interface_def`) are preserved for `p check`.
    // An `implementation` without `[main=...]` starts with the machine `Main`, if there is one.
    // Only a test can give a global `param` a value, so a system that reads one gets no plan here.
    if plans.is_empty() {
        let infos = prog.impls.iter().filter_map(|imp| imp.info.as_ref());
        for (mut plan, info) in build_impl_plans(prog).into_iter().zip(infos) {
            if plan.main.is_none() {
                plan.main = default_main(prog, &plan.interface_def);
                plan.main_interface = resolve_main_interface(prog, plan.main, &plan.interface_def);
            }
            if params_read(prog, plan.main, info, &[]).is_empty() {
                plans.push(plan);
            }
        }
    }

    // If neither `test` nor `implementation` declarations exist, make a plan with all machines. It
    // can be run only if there is a machine `Main` to start with.
    if prog.tests.is_empty() && prog.impls.is_empty() && !prog.machines.is_empty() {
        let mut info = ModuleInfo::default();
        let mut bound_ifaces = Vec::new();
        for m in &prog.machines {
            if !m.is_monitor()
                && let Some(iid) = m.implicit_interface
            {
                info.interface_def.insert(iid, m.id);
                bound_ifaces.push(iid);
                let mut links = BTreeMap::new();
                for &cr in &m.creates {
                    links.insert(cr, cr);
                }
                info.link_map.insert(iid, links);
            }
        }
        for m in &prog.machines {
            // Nothing gives a spec with parameters its arguments here.
            if m.is_monitor() && m.params.is_empty() {
                info.monitor_map.insert(m.id, bound_ifaces.clone());
            }
        }
        let main = default_main(prog, &info.interface_def);
        if params_read(prog, main, &info, &[]).is_empty() {
            plans.push(plan_from_module_info(
                prog,
                SmolStr::new_static("Default"),
                None,
                main,
                &info,
                BTreeMap::new(),
                Span::DUMMY,
            ));
        }
    }

    plans
}

fn plan_from_module_info(
    prog: &Program,
    name: SmolStr,
    base_test: Option<SmolStr>,
    main: Option<MachineId>,
    info: &ModuleInfo,
    param_values: BTreeMap<VarId, ConstVal>,
    span: Span,
) -> SystemPlan {
    let main_interface = resolve_main_interface(prog, main, &info.interface_def);
    SystemPlan {
        name,
        base_test,
        main,
        main_interface,
        interface_def: info.interface_def.clone(),
        link_map: info.link_map.clone(),
        main_args: None,
        monitors: (info.monitor_map.iter())
            .map(|(&machine, interfaces)| PlanMonitor {
                machine,
                args: None,
                interfaces: interfaces.clone(),
                within: None,
            })
            .collect(),
        private_events: info.private_events.clone(),
        private_interfaces: info.private_interfaces.clone(),
        param_values,
        span,
    }
}

/// Inlines non-recursive void machine-local helper calls (`Stmt::FunCall`) into state handlers
/// while preserving original `.p` spans. Emits `E0502` if a machine helper cycle is encountered.
fn inline_machine_local_helpers(
    core: &mut CoreProgram,
    diag: &mut DiagnosticBag,
) -> Result<(), StrictAbort> {
    // Inlining adds copies of `receive` cases, whose helper calls need inlining too.
    let mut f_idx = 0;
    while f_idx < core.funs.len() {
        let role = core.funs[f_idx].role;
        if matches!(
            role,
            FunRole::EntryHandler
                | FunRole::ExitHandler
                | FunRole::EventHandler
                | FunRole::TransitionFunction
                | FunRole::ReceiveHandler
                | FunRole::ActionBody
        ) {
            let mut stack = vec![FunId(f_idx as u32)];
            let orig_body = core.funs[f_idx].body.clone();
            let mut new_locals = Vec::new();
            let inlined = inline_stmts(&orig_body, core, &mut stack, &mut new_locals, false, diag)?;
            core.funs[f_idx].body = inlined;
            core.funs[f_idx].locals.extend(new_locals);
        }
        f_idx += 1;
    }
    Ok(())
}

fn strip_trailing_void_return(stmts: &[HirStmt]) -> (Vec<HirStmt>, bool) {
    let mut out = stmts.to_vec();
    while matches!(out.last(), Some(HirStmt::Empty(_))) {
        out.pop();
    }
    if matches!(out.last(), Some(HirStmt::Return { value: None, .. })) {
        out.pop();
        return (out, true);
    }
    if let Some(HirStmt::Block(inner, sp)) = out.last().cloned() {
        let (stripped, changed) = strip_trailing_void_return(&inner);
        if changed {
            *out.last_mut().unwrap() = HirStmt::Block(stripped, sp);
            return (out, true);
        }
    }
    (out, false)
}

fn contains_return_or_receive(stmt: &HirStmt) -> bool {
    match stmt {
        HirStmt::Return { .. } | HirStmt::Receive { .. } => true,
        HirStmt::Block(ss, _) => ss.iter().any(contains_return_or_receive),
        HirStmt::If {
            then_branch,
            else_branch,
            ..
        } => {
            contains_return_or_receive(then_branch)
                || else_branch
                    .as_ref()
                    .is_some_and(|e| contains_return_or_receive(e))
        }
        HirStmt::While { body, .. } | HirStmt::Foreach { body, .. } => {
            contains_return_or_receive(body)
        }
        _ => false,
    }
}

#[cfg(test)]
fn contains_return(stmt: &HirStmt) -> bool {
    match stmt {
        HirStmt::Return { .. } => true,
        HirStmt::Block(ss, _) => ss.iter().any(contains_return),
        HirStmt::If {
            then_branch,
            else_branch,
            ..
        } => {
            contains_return(then_branch) || else_branch.as_ref().is_some_and(|e| contains_return(e))
        }
        HirStmt::While { body, .. } | HirStmt::Foreach { body, .. } => contains_return(body),
        _ => false,
    }
}

fn inline_stmts(
    stmts: &[HirStmt],
    core: &mut CoreProgram,
    stack: &mut Vec<FunId>,
    new_locals: &mut Vec<VarId>,
    in_loop: bool,
    diag: &mut DiagnosticBag,
) -> Result<Vec<HirStmt>, StrictAbort> {
    let mut out = Vec::with_capacity(stmts.len());
    for s in stmts {
        match s {
            HirStmt::FunCall { fun, args, span } => {
                let callee = core.funs[fun.0 as usize].clone();
                if callee.owner.is_some()
                    && callee.role == FunRole::Method
                    && !callee.is_foreign
                    && matches!(callee.ret, PType::Null)
                    && callee.requires.is_empty()
                    && callee.ensures.is_empty()
                {
                    if stack.contains(fun) {
                        diag.report(
                            Diagnostic::error(
                                *span,
                                format!(
                                    "recursive machine helper '{}' cannot be inlined",
                                    callee.name
                                ),
                            )
                            .with_code(codes::E_IR_RECURSION),
                        )?;
                        out.push(s.clone());
                        continue;
                    }
                    // Strip a single trailing `return;`; if any early (non-tail) `return` or
                    // `receive` remains, skip inlining so we never return out of the caller early
                    // or leave `ReceiveHandler` bodies un-rewritten.
                    let (inlinable_body, _) = strip_trailing_void_return(&callee.body);
                    if inlinable_body.iter().any(contains_return_or_receive) {
                        out.push(s.clone());
                        continue;
                    }
                    // Clone parameters & locals to fresh VarIds with disambiguated names to avoid
                    // duplicate `var x : T` declarations when a helper is inlined multiple times.
                    let mut subst: FxHashMap<VarId, VarId> = FxHashMap::default();
                    let mut block_stmts = Vec::new();
                    for (&pvid, arg) in callee.params.iter().zip(args.iter()) {
                        let pv = core.vars[pvid.0 as usize].clone();
                        let fresh = VarId(core.vars.len() as u32);
                        let fresh_name = SmolStr::new(format!("{}_{}", pv.name, fresh.0));
                        let pv_ty = pv.ty.clone();
                        core.vars.push(IrVar {
                            id: fresh,
                            name: fresh_name,
                            role: VarRole::Local,
                            ..pv
                        });
                        subst.insert(pvid, fresh);
                        new_locals.push(fresh);
                        block_stmts.push(HirStmt::Assign {
                            lhs: HirLValue {
                                kind: HirLValueKind::Var(fresh),
                                ty: pv_ty,
                                span: *span,
                            },
                            rhs: arg.clone(),
                            span: *span,
                        });
                    }
                    for &lvid in &callee.locals {
                        let lv = core.vars[lvid.0 as usize].clone();
                        let fresh = VarId(core.vars.len() as u32);
                        let fresh_name = SmolStr::new(format!("{}_{}", lv.name, fresh.0));
                        let is_ghost = lv.is_ghost;
                        let lv_ty = lv.ty.clone();
                        core.vars.push(IrVar {
                            id: fresh,
                            name: fresh_name,
                            role: VarRole::Local,
                            ..lv
                        });
                        subst.insert(lvid, fresh);
                        new_locals.push(fresh);
                        if !is_ghost {
                            block_stmts.push(HirStmt::Assign {
                                lhs: HirLValue {
                                    kind: HirLValueKind::Var(fresh),
                                    ty: lv_ty.clone(),
                                    span: *span,
                                },
                                rhs: HirExpr {
                                    kind: HirExprKind::Default(lv_ty.clone()),
                                    ty: lv_ty,
                                    span: *span,
                                },
                                span: *span,
                            });
                        }
                    }
                    // The caller declares the locals once, but each call starts with fresh ones.
                    if in_loop {
                        for lvid in &callee.locals {
                            let ty = core.vars[lvid.0 as usize].ty.clone();
                            block_stmts.push(HirStmt::Assign {
                                lhs: HirLValue {
                                    kind: HirLValueKind::Var(subst[lvid]),
                                    ty: ty.clone(),
                                    span: *span,
                                },
                                rhs: HirExpr {
                                    kind: HirExprKind::Default(ty.clone()),
                                    ty,
                                    span: *span,
                                },
                                span: *span,
                            });
                        }
                    }
                    stack.push(*fun);
                    let mut rewritten: Vec<HirStmt> = inlinable_body
                        .iter()
                        .map(|st| subst_vars_stmt(st, &subst))
                        .collect();
                    for st in &mut rewritten {
                        rename_in_receive_cases(st, core, &subst);
                    }
                    let expanded =
                        inline_stmts(&rewritten, core, stack, new_locals, in_loop, diag)?;
                    stack.pop();
                    block_stmts.extend(expanded);
                    out.push(HirStmt::Block(block_stmts, *span));
                } else {
                    out.push(s.clone());
                }
            }
            HirStmt::Block(inner, sp) => {
                out.push(HirStmt::Block(
                    inline_stmts(inner, core, stack, new_locals, in_loop, diag)?,
                    *sp,
                ));
            }
            HirStmt::If {
                cond,
                then_branch,
                else_branch,
                span,
            } => {
                let tb = inline_stmts(
                    std::slice::from_ref(then_branch.as_ref()),
                    core,
                    stack,
                    new_locals,
                    in_loop,
                    diag,
                )?
                .pop()
                .unwrap();
                let eb = match else_branch {
                    Some(e) => Some(Box::new(
                        inline_stmts(
                            std::slice::from_ref(e.as_ref()),
                            core,
                            stack,
                            new_locals,
                            in_loop,
                            diag,
                        )?
                        .pop()
                        .unwrap(),
                    )),
                    None => None,
                };
                out.push(HirStmt::If {
                    cond: cond.clone(),
                    then_branch: Box::new(tb),
                    else_branch: eb,
                    span: *span,
                });
            }
            HirStmt::While {
                cond,
                invariants,
                done_with,
                decreasing,
                body,
                span,
            } => {
                let b = inline_stmts(
                    std::slice::from_ref(body.as_ref()),
                    core,
                    stack,
                    new_locals,
                    true,
                    diag,
                )?
                .pop()
                .unwrap();
                out.push(HirStmt::While {
                    cond: cond.clone(),
                    invariants: invariants.clone(),
                    done_with: done_with.clone(),
                    decreasing: decreasing.clone(),
                    body: Box::new(b),
                    span: *span,
                });
            }
            HirStmt::Foreach {
                item,
                collection,
                is_send_all,
                invariants,
                body,
                span,
            } => {
                let b = inline_stmts(
                    std::slice::from_ref(body.as_ref()),
                    core,
                    stack,
                    new_locals,
                    true,
                    diag,
                )?
                .pop()
                .unwrap();
                out.push(HirStmt::Foreach {
                    item: *item,
                    collection: collection.clone(),
                    is_send_all: *is_send_all,
                    invariants: invariants.clone(),
                    body: Box::new(b),
                    span: *span,
                });
            }
            other => out.push(other.clone()),
        }
    }
    Ok(out)
}

/// The body of a `receive` case is a function of its own, which reads and writes the locals of the
/// function around it. When that function is inlined and its locals renamed, each case needs a
/// copy that uses the new ones.
fn rename_in_receive_cases(
    stmt: &mut HirStmt,
    core: &mut CoreProgram,
    map: &FxHashMap<VarId, VarId>,
) {
    match stmt {
        HirStmt::Block(ss, _) => {
            for s in ss {
                rename_in_receive_cases(s, core, map);
            }
        }
        HirStmt::If {
            then_branch,
            else_branch,
            ..
        } => {
            rename_in_receive_cases(then_branch, core, map);
            if let Some(e) = else_branch {
                rename_in_receive_cases(e, core, map);
            }
        }
        HirStmt::While { body, .. } | HirStmt::Foreach { body, .. } => {
            rename_in_receive_cases(body, core, map);
        }
        HirStmt::Receive { cases, .. } => {
            for case in cases {
                let mut fun = core.funs[case.handler.0 as usize].clone();
                fun.body = fun.body.iter().map(|s| subst_vars_stmt(s, map)).collect();
                for s in &mut fun.body {
                    rename_in_receive_cases(s, core, map);
                }
                // An inner copy may have taken the next id.
                fun.id = FunId(core.funs.len() as u32);
                case.handler = fun.id;
                core.funs.push(fun);
            }
        }
        _ => {}
    }
}

fn subst_vars_stmt(stmt: &HirStmt, map: &FxHashMap<VarId, VarId>) -> HirStmt {
    match stmt {
        HirStmt::Block(ss, sp) => {
            HirStmt::Block(ss.iter().map(|s| subst_vars_stmt(s, map)).collect(), *sp)
        }
        HirStmt::Assert { cond, msg, span } => HirStmt::Assert {
            cond: subst_vars_expr(cond, map),
            msg: msg.as_ref().map(|m| subst_vars_expr(m, map)),
            span: *span,
        },
        HirStmt::Assume { cond, msg, span } => HirStmt::Assume {
            cond: subst_vars_expr(cond, map),
            msg: msg.as_ref().map(|m| subst_vars_expr(m, map)),
            span: *span,
        },
        HirStmt::Print { msg, span } => HirStmt::Print {
            msg: subst_vars_expr(msg, map),
            span: *span,
        },
        HirStmt::Return { value, span } => HirStmt::Return {
            value: value.as_ref().map(|v| subst_vars_expr(v, map)),
            span: *span,
        },
        HirStmt::Assign { lhs, rhs, span } => HirStmt::Assign {
            lhs: subst_vars_lv(lhs, map),
            rhs: subst_vars_expr(rhs, map),
            span: *span,
        },
        HirStmt::Insert {
            lhs,
            index,
            value,
            span,
        } => HirStmt::Insert {
            lhs: subst_vars_lv(lhs, map),
            index: subst_vars_expr(index, map),
            value: subst_vars_expr(value, map),
            span: *span,
        },
        HirStmt::Add { lhs, value, span } => HirStmt::Add {
            lhs: subst_vars_lv(lhs, map),
            value: subst_vars_expr(value, map),
            span: *span,
        },
        HirStmt::Remove { lhs, key, span } => HirStmt::Remove {
            lhs: subst_vars_lv(lhs, map),
            key: subst_vars_expr(key, map),
            span: *span,
        },
        HirStmt::While {
            cond,
            invariants,
            done_with,
            decreasing,
            body,
            span,
        } => HirStmt::While {
            cond: subst_vars_expr(cond, map),
            invariants: invariants
                .iter()
                .map(|inv| HirLoopInvariant {
                    name: inv.name.clone(),
                    body: subst_vars_expr(&inv.body, map),
                    span: inv.span,
                })
                .collect(),
            done_with: done_with.as_ref().map(|e| subst_vars_expr(e, map)),
            decreasing: decreasing.as_ref().map(|e| subst_vars_expr(e, map)),
            body: Box::new(subst_vars_stmt(body, map)),
            span: *span,
        },
        HirStmt::Foreach {
            item,
            collection,
            is_send_all,
            invariants,
            body,
            span,
        } => HirStmt::Foreach {
            item: map.get(item).copied().unwrap_or(*item),
            collection: subst_vars_expr(collection, map),
            is_send_all: *is_send_all,
            invariants: invariants
                .iter()
                .map(|inv| HirLoopInvariant {
                    name: inv.name.clone(),
                    body: subst_vars_expr(&inv.body, map),
                    span: inv.span,
                })
                .collect(),
            body: Box::new(subst_vars_stmt(body, map)),
            span: *span,
        },
        HirStmt::If {
            cond,
            then_branch,
            else_branch,
            span,
        } => HirStmt::If {
            cond: subst_vars_expr(cond, map),
            then_branch: Box::new(subst_vars_stmt(then_branch, map)),
            else_branch: else_branch
                .as_ref()
                .map(|e| Box::new(subst_vars_stmt(e, map))),
            span: *span,
        },
        HirStmt::Ctor {
            interface,
            args,
            span,
        } => HirStmt::Ctor {
            interface: *interface,
            args: args.iter().map(|a| subst_vars_expr(a, map)).collect(),
            span: *span,
        },
        HirStmt::FunCall { fun, args, span } => HirStmt::FunCall {
            fun: *fun,
            args: args.iter().map(|a| subst_vars_expr(a, map)).collect(),
            span: *span,
        },
        HirStmt::Raise { event, args, span } => HirStmt::Raise {
            event: subst_vars_expr(event, map),
            args: args.iter().map(|a| subst_vars_expr(a, map)).collect(),
            span: *span,
        },
        HirStmt::Send {
            is_ghost,
            target,
            event,
            args,
            span,
        } => HirStmt::Send {
            is_ghost: *is_ghost,
            target: subst_vars_expr(target, map),
            event: subst_vars_expr(event, map),
            args: args.iter().map(|a| subst_vars_expr(a, map)).collect(),
            span: *span,
        },
        HirStmt::Announce {
            is_ghost,
            event,
            args,
            span,
        } => HirStmt::Announce {
            is_ghost: *is_ghost,
            event: subst_vars_expr(event, map),
            args: args.iter().map(|a| subst_vars_expr(a, map)).collect(),
            span: *span,
        },
        HirStmt::Goto { target, args, span } => HirStmt::Goto {
            target: *target,
            args: args.iter().map(|a| subst_vars_expr(a, map)).collect(),
            span: *span,
        },
        HirStmt::Break(_)
        | HirStmt::Continue(_)
        | HirStmt::Receive { .. }
        | HirStmt::Empty(_)
        | HirStmt::Error(_) => stmt.clone(),
    }
}

fn subst_vars_lv(lv: &HirLValue, map: &FxHashMap<VarId, VarId>) -> HirLValue {
    let kind = match &lv.kind {
        HirLValueKind::Var(v) => HirLValueKind::Var(map.get(v).copied().unwrap_or(*v)),
        HirLValueKind::NamedField(b, n, i) => {
            HirLValueKind::NamedField(Box::new(subst_vars_lv(b, map)), n.clone(), *i)
        }
        HirLValueKind::TupleIndex(b, i) => {
            HirLValueKind::TupleIndex(Box::new(subst_vars_lv(b, map)), *i)
        }
        HirLValueKind::Index(b, e) => HirLValueKind::Index(
            Box::new(subst_vars_lv(b, map)),
            Box::new(subst_vars_expr(e, map)),
        ),
        HirLValueKind::Error => HirLValueKind::Error,
    };
    HirLValue {
        kind,
        ty: lv.ty.clone(),
        span: lv.span,
    }
}

fn subst_vars_expr(e: &HirExpr, map: &FxHashMap<VarId, VarId>) -> HirExpr {
    let kind = match &e.kind {
        HirExprKind::Var(v) => HirExprKind::Var(map.get(v).copied().unwrap_or(*v)),
        HirExprKind::Unary { op, expr } => HirExprKind::Unary {
            op: *op,
            expr: Box::new(subst_vars_expr(expr, map)),
        },
        HirExprKind::Binary { op, lhs, rhs } => HirExprKind::Binary {
            op: *op,
            lhs: Box::new(subst_vars_expr(lhs, map)),
            rhs: Box::new(subst_vars_expr(rhs, map)),
        },
        HirExprKind::FieldAccess { base, field, index } => HirExprKind::FieldAccess {
            base: Box::new(subst_vars_expr(base, map)),
            field: field.clone(),
            index: *index,
        },
        HirExprKind::MachineFieldAccess { base, machine, var } => HirExprKind::MachineFieldAccess {
            base: Box::new(subst_vars_expr(base, map)),
            machine: *machine,
            var: map.get(var).copied().unwrap_or(*var),
        },
        HirExprKind::EventPayloadAccess { base, field } => HirExprKind::EventPayloadAccess {
            base: Box::new(subst_vars_expr(base, map)),
            field: field.clone(),
        },
        HirExprKind::TupleAccess { base, index } => HirExprKind::TupleAccess {
            base: Box::new(subst_vars_expr(base, map)),
            index: *index,
        },
        HirExprKind::Index { base, index } => HirExprKind::Index {
            base: Box::new(subst_vars_expr(base, map)),
            index: Box::new(subst_vars_expr(index, map)),
        },
        HirExprKind::Keys(x) => HirExprKind::Keys(Box::new(subst_vars_expr(x, map))),
        HirExprKind::Values(x) => HirExprKind::Values(Box::new(subst_vars_expr(x, map))),
        HirExprKind::Sizeof(x) => HirExprKind::Sizeof(Box::new(subst_vars_expr(x, map))),
        HirExprKind::Cast { expr, kind, target } => HirExprKind::Cast {
            expr: Box::new(subst_vars_expr(expr, map)),
            kind: *kind,
            target: target.clone(),
        },
        HirExprKind::Choose(x) => HirExprKind::Choose(
            x.as_ref()
                .map(|inner| Box::new(subst_vars_expr(inner, map))),
        ),
        HirExprKind::Tuple(es) => {
            HirExprKind::Tuple(es.iter().map(|x| subst_vars_expr(x, map)).collect())
        }
        HirExprKind::If(es) => {
            HirExprKind::If(es.iter().map(|x| subst_vars_expr(x, map)).collect())
        }
        HirExprKind::Collection { op, args } => HirExprKind::Collection {
            op: *op,
            args: args.iter().map(|x| subst_vars_expr(x, map)).collect(),
        },
        HirExprKind::NamedTuple(fs) => HirExprKind::NamedTuple(
            fs.iter()
                .map(|(n, x)| (n.clone(), subst_vars_expr(x, map)))
                .collect(),
        ),
        HirExprKind::Format { template, args } => HirExprKind::Format {
            template: template.clone(),
            args: args.iter().map(|x| subst_vars_expr(x, map)).collect(),
        },
        HirExprKind::New { interface, args } => HirExprKind::New {
            interface: *interface,
            args: args.iter().map(|x| subst_vars_expr(x, map)).collect(),
        },
        HirExprKind::Call { fun, args } => HirExprKind::Call {
            fun: *fun,
            args: args.iter().map(|x| subst_vars_expr(x, map)).collect(),
        },
        HirExprKind::PureCall { pure, args } => HirExprKind::PureCall {
            pure: *pure,
            args: args.iter().map(|x| subst_vars_expr(x, map)).collect(),
        },
        HirExprKind::Is { expr, target } => HirExprKind::Is {
            expr: Box::new(subst_vars_expr(expr, map)),
            target: target.clone(),
        },
        HirExprKind::Targets { expr, target } => HirExprKind::Targets {
            expr: Box::new(subst_vars_expr(expr, map)),
            target: Box::new(subst_vars_expr(target, map)),
        },
        HirExprKind::Inflight(x) => HirExprKind::Inflight(Box::new(subst_vars_expr(x, map))),
        HirExprKind::Unsent(x) => HirExprKind::Unsent(Box::new(subst_vars_expr(x, map))),
        HirExprKind::Sent(x) => HirExprKind::Sent(Box::new(subst_vars_expr(x, map))),
        HirExprKind::Received(x) => HirExprKind::Received(Box::new(subst_vars_expr(x, map))),
        HirExprKind::StateOf(x) => HirExprKind::StateOf(Box::new(subst_vars_expr(x, map))),
        HirExprKind::NewSends { binder, body } => HirExprKind::NewSends {
            binder: *binder,
            body: Box::new(subst_vars_expr(body, map)),
        },
        HirExprKind::Quant {
            kind,
            diff,
            binders,
            body,
        } => HirExprKind::Quant {
            kind: *kind,
            diff: *diff,
            binders: binders.clone(),
            body: Box::new(subst_vars_expr(body, map)),
        },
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
        | HirExprKind::Error => e.kind.clone(),
    };
    HirExpr {
        kind,
        ty: e.ty.clone(),
        span: e.span,
    }
}

/// Computes per-machine write-only / dead-field masks across all function bodies, pure
/// predicates, and invariants.
fn compute_unhashed_mask(core: &CoreProgram) -> UnhashedMask {
    let mut read_vars: FxHashSet<VarId> = FxHashSet::default();
    for f in &core.funs {
        for s in &f.body {
            collect_reads_stmt(s, &mut read_vars);
        }
        for r in &f.requires {
            collect_reads_expr(r, &mut read_vars);
        }
        for e in &f.ensures {
            collect_reads_expr(e, &mut read_vars);
        }
    }
    for p in &core.pures {
        if let Some(body) = &p.body {
            collect_reads_expr(body, &mut read_vars);
        }
    }
    for inv in &core.verif.invariants {
        collect_reads_expr(&inv.body, &mut read_vars);
    }
    for ax in &core.verif.axioms {
        collect_reads_expr(&ax.body, &mut read_vars);
    }
    for ic in &core.verif.inits {
        collect_reads_expr(&ic.body, &mut read_vars);
    }
    for r in &core.verif.reachables {
        collect_reads_expr(&r.body, &mut read_vars);
    }

    let machine_fields_unhashed = core
        .machines
        .iter()
        .map(|m| {
            m.fields
                .iter()
                .map(|vid| !read_vars.contains(vid))
                .collect()
        })
        .collect();

    UnhashedMask {
        machine_fields_unhashed,
    }
}

fn collect_reads_stmt(stmt: &HirStmt, reads: &mut FxHashSet<VarId>) {
    match stmt {
        HirStmt::Block(ss, _) => {
            for s in ss {
                collect_reads_stmt(s, reads);
            }
        }
        HirStmt::Assert { cond, msg, .. } | HirStmt::Assume { cond, msg, .. } => {
            collect_reads_expr(cond, reads);
            if let Some(m) = msg {
                collect_reads_expr(m, reads);
            }
        }
        HirStmt::Print { msg, .. } => collect_reads_expr(msg, reads),
        HirStmt::Return { value: Some(v), .. } => collect_reads_expr(v, reads),
        HirStmt::Assign { lhs, rhs, .. } => {
            // Whole-variable overwrite (`x = rhs`) does not observe the previous value of `x`;
            // any partial/container mutation (`x[i] = rhs`, `x.f = rhs`, `x.0 = rhs`) observes
            // the existing container/struct and can fault or depend on prior contents.
            if !matches!(lhs.kind, HirLValueKind::Var(_)) {
                collect_reads_lv_full(lhs, reads);
            }
            collect_reads_expr(rhs, reads);
        }
        HirStmt::Insert {
            lhs, index, value, ..
        } => {
            collect_reads_lv_full(lhs, reads);
            collect_reads_expr(index, reads);
            collect_reads_expr(value, reads);
        }
        HirStmt::Add { lhs, value, .. } => {
            collect_reads_lv_full(lhs, reads);
            collect_reads_expr(value, reads);
        }
        HirStmt::Remove { lhs, key, .. } => {
            collect_reads_lv_full(lhs, reads);
            collect_reads_expr(key, reads);
        }
        HirStmt::While {
            cond,
            invariants,
            done_with,
            decreasing,
            body,
            ..
        } => {
            collect_reads_expr(cond, reads);
            for inv in invariants {
                collect_reads_expr(&inv.body, reads);
            }
            if let Some(d) = done_with {
                collect_reads_expr(d, reads);
            }
            if let Some(d) = decreasing {
                collect_reads_expr(d, reads);
            }
            collect_reads_stmt(body, reads);
        }
        HirStmt::Foreach {
            collection,
            invariants,
            body,
            ..
        } => {
            collect_reads_expr(collection, reads);
            for inv in invariants {
                collect_reads_expr(&inv.body, reads);
            }
            collect_reads_stmt(body, reads);
        }
        HirStmt::If {
            cond,
            then_branch,
            else_branch,
            ..
        } => {
            collect_reads_expr(cond, reads);
            collect_reads_stmt(then_branch, reads);
            if let Some(e) = else_branch {
                collect_reads_stmt(e, reads);
            }
        }
        HirStmt::Ctor { args, .. } | HirStmt::FunCall { args, .. } | HirStmt::Goto { args, .. } => {
            for a in args {
                collect_reads_expr(a, reads);
            }
        }
        HirStmt::Raise { event, args, .. } | HirStmt::Announce { event, args, .. } => {
            collect_reads_expr(event, reads);
            for a in args {
                collect_reads_expr(a, reads);
            }
        }
        HirStmt::Send {
            target,
            event,
            args,
            ..
        } => {
            collect_reads_expr(target, reads);
            collect_reads_expr(event, reads);
            for a in args {
                collect_reads_expr(a, reads);
            }
        }
        HirStmt::Return { value: None, .. }
        | HirStmt::Break(_)
        | HirStmt::Continue(_)
        | HirStmt::Receive { .. }
        | HirStmt::Empty(_)
        | HirStmt::Error(_) => {}
    }
}

fn collect_reads_lv_full(lv: &HirLValue, reads: &mut FxHashSet<VarId>) {
    match &lv.kind {
        HirLValueKind::Var(v) => {
            reads.insert(*v);
        }
        HirLValueKind::Index(base, idx) => {
            collect_reads_lv_full(base, reads);
            collect_reads_expr(idx, reads);
        }
        HirLValueKind::NamedField(base, _, _) | HirLValueKind::TupleIndex(base, _) => {
            collect_reads_lv_full(base, reads);
        }
        HirLValueKind::Error => {}
    }
}

fn collect_reads_expr(e: &HirExpr, reads: &mut FxHashSet<VarId>) {
    match &e.kind {
        HirExprKind::Var(v) => {
            reads.insert(*v);
        }
        HirExprKind::MachineFieldAccess { base, var, .. } => {
            collect_reads_expr(base, reads);
            reads.insert(*var);
        }
        HirExprKind::Unary { expr, .. }
        | HirExprKind::FieldAccess { base: expr, .. }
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
        | HirExprKind::Is { expr, .. } => collect_reads_expr(expr, reads),
        HirExprKind::Binary { lhs, rhs, .. }
        | HirExprKind::Index {
            base: lhs,
            index: rhs,
        }
        | HirExprKind::Targets {
            expr: lhs,
            target: rhs,
        } => {
            collect_reads_expr(lhs, reads);
            collect_reads_expr(rhs, reads);
        }
        HirExprKind::Tuple(es)
        | HirExprKind::Format { args: es, .. }
        | HirExprKind::Collection { args: es, .. }
        | HirExprKind::If(es)
        | HirExprKind::New { args: es, .. }
        | HirExprKind::Call { args: es, .. }
        | HirExprKind::PureCall { args: es, .. } => {
            for x in es {
                collect_reads_expr(x, reads);
            }
        }
        HirExprKind::NamedTuple(fs) => {
            for (_, x) in fs {
                collect_reads_expr(x, reads);
            }
        }
        HirExprKind::Choose(Some(x)) => collect_reads_expr(x, reads),
        HirExprKind::NewSends { body, .. } | HirExprKind::Quant { body, .. } => {
            collect_reads_expr(body, reads);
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use p_span::SourceMap;

    #[test]
    fn the_arguments_of_a_test_are_no_global_function() {
        let src = "fun Two(): int { return 2; }
            machine Driver(n: int) { entry {} }
            test tcA { system { Driver }; main Driver(Two()); }";
        let mut sm = SourceMap::new();
        let fid = sm.add_file("ir_test.p", src);
        let parsed = p_syntax::parse(fid, src);
        assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
        let (prog, diag) = p_sema::analyze(&sm, &[parsed.file], true);
        assert!(!diag.has_errors(), "{:?}", diag.diagnostics);
        let options = LowerOptions {
            inline_machine_helpers: true,
            continue_on_error: true,
        };
        let (core, _) = lower(&prog, &options);
        let names: Vec<&str> = (core.global_funs.iter())
            .map(|id| core.funs[id.0 as usize].name.as_str())
            .collect();
        assert_eq!(names, ["Two"]);
        let args = core.plans[0].main_args.unwrap();
        assert_eq!(core.funs[args.0 as usize].role, FunRole::TestArguments);
    }

    #[test]
    fn lowers_ghost_unhashed_and_inlines_machine_helpers() {
        let src = r#"
ghost event eAudit: int;
machine Worker {
    var used: int;
    var writeOnlyLog: int;
    ghost var gCount: int;

    fun bump(delta: int) {
        used = used + delta;
        writeOnlyLog = 42;
    }

    start state S {
        entry {
            bump(1);
            assert used == 1;
            ghost send this, eAudit, gCount;
        }
    }
}
"#;
        let mut sm = SourceMap::new();
        let fid = sm.add_file("ir_test.p", src);
        let parsed = p_syntax::parse(fid, src);
        assert!(parsed.errors.is_empty());
        let (prog, sdiag) = p_sema::analyze(&sm, &[parsed.file], true);
        assert!(!sdiag.has_errors(), "{:?}", sdiag.diagnostics);

        let (core, irdiag) = lower(
            &prog,
            &LowerOptions {
                inline_machine_helpers: true,
                continue_on_error: true,
            },
        );
        assert!(!irdiag.has_errors(), "{:?}", irdiag.diagnostics);
        assert_eq!(core.plans.len(), 1);
        assert!(core.events.iter().any(|e| e.name == "eAudit" && e.is_ghost));
        // Field 0 (`used`) is read; field 1 (`writeOnlyLog`) is write-only -> unhashed!
        let m0 = MachineId(0);
        assert!(!core.unhashed.is_field_unhashed(m0, 0));
        assert!(core.unhashed.is_field_unhashed(m0, 1));
    }

    #[test]
    fn unhashed_mask_treats_container_mutations_and_pure_reads_as_read() {
        let src = r#"
type tRec = (a: int, b: int);
machine M {
    var s: seq[int];
    var mp: map[int, int];
    var rec: tRec;
    var pureRead: int;
    var writeOnlyScalar: int;

    start state S {
        entry {
            s += (0, 1);
            mp += (1, 2);
            mp -= 1;
            rec.a = 5;
            writeOnlyScalar = 1;
            writeOnlyScalar = 2;
        }
    }
}
pure readsPure(m: M): bool = m.pureRead >= 0;
"#;
        let mut sm = SourceMap::new();
        let fid = sm.add_file("unhashed_sound.p", src);
        let parsed = p_syntax::parse(fid, src);
        assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
        let (prog, sdiag) = p_sema::analyze(&sm, &[parsed.file], true);
        assert!(!sdiag.has_errors(), "{:?}", sdiag.diagnostics);

        let (core, irdiag) = lower(&prog, &LowerOptions::default());
        assert!(!irdiag.has_errors(), "{:?}", irdiag.diagnostics);

        let m0 = MachineId(0);
        // 0: s (Insert), 1: mp (Insert/Remove), 2: rec (NamedField Assign), 3: pureRead (pure)
        assert!(
            !core.unhashed.is_field_unhashed(m0, 0),
            "seq += (0, 1) must NOT be unhashed"
        );
        assert!(
            !core.unhashed.is_field_unhashed(m0, 1),
            "map += / -= must NOT be unhashed"
        );
        assert!(
            !core.unhashed.is_field_unhashed(m0, 2),
            "rec.a = 5 must NOT be unhashed"
        );
        assert!(
            !core.unhashed.is_field_unhashed(m0, 3),
            "pure-read field must NOT be unhashed"
        );
        // 4: writeOnlyScalar IS write-only
        assert!(
            core.unhashed.is_field_unhashed(m0, 4),
            "write-only scalar MUST be unhashed"
        );
    }

    #[test]
    fn helper_inlining_guards_early_returns_and_disambiguates_locals() {
        let src = r#"
machine M {
    var x: int;

    fun withEarlyReturn(flag: bool) {
        if (flag) {
            return;
        }
        x = 1;
    }

    fun withTailReturn(delta: int) {
        var tmp: int;
        tmp = delta;
        x = x + tmp;
        return;
    }

    start state S {
        entry {
            withEarlyReturn(true);
            withTailReturn(1);
            withTailReturn(2);
        }
    }
}
"#;
        let mut sm = SourceMap::new();
        let fid = sm.add_file("inline_test.p", src);
        let parsed = p_syntax::parse(fid, src);
        assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
        let (prog, sdiag) = p_sema::analyze(&sm, &[parsed.file], true);
        assert!(!sdiag.has_errors(), "{:?}", sdiag.diagnostics);

        let (core, irdiag) = lower(
            &prog,
            &LowerOptions {
                inline_machine_helpers: true,
                continue_on_error: true,
            },
        );
        assert!(!irdiag.has_errors(), "{:?}", irdiag.diagnostics);

        let entry_fid = core.machines[0].states[0].entry.unwrap();
        let entry_fn = &core.funs[entry_fid.0 as usize];
        // First statement must remain an un-inlined FunCall (early return guarded).
        assert!(
            matches!(entry_fn.body.first(), Some(HirStmt::FunCall { .. })),
            "helper with early return should not be inlined: {:?}",
            entry_fn.body
        );
        // No leaked `HirStmt::Return` inside entry_fn body after stripping tail returns.
        assert!(
            !entry_fn.body.iter().any(contains_return),
            "inlined tail returns must be stripped: {:?}",
            entry_fn.body
        );
        // Two inlined calls to `withTailReturn` must have distinct local variable names.
        let local_names: BTreeSet<&str> = entry_fn
            .locals
            .iter()
            .map(|vid| core.vars[vid.0 as usize].name.as_str())
            .collect();
        assert_eq!(
            local_names.len(),
            entry_fn.locals.len(),
            "inlined locals must have unique disambiguated names: {local_names:?}"
        );
        assert_eq!(entry_fn.locals.len(), 4); // 2x (delta, tmp)
    }

    #[test]
    fn core_program_retains_impls_and_default_main_skips_monitors() {
        let src = r#"
event ePing;
spec Main observes ePing {
    start state S {
        ignore ePing;
    }
}
machine Worker {
    start state Ready {
        entry { announce ePing; }
        ignore ePing;
    }
}
implementation ProdImpl: { Worker };
test tCheck [main=Worker]: assert Main in { Worker };
"#;
        let mut sm = SourceMap::new();
        let fid = sm.add_file("impls_test.p", src);
        let parsed = p_syntax::parse(fid, src);
        assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
        let (prog, sdiag) = p_sema::analyze(&sm, &[parsed.file], true);
        assert!(!sdiag.has_errors(), "{:?}", sdiag.diagnostics);

        let (core, _) = lower(&prog, &LowerOptions::default());
        assert_eq!(core.plans.len(), 1);
        assert_eq!(core.plans[0].name, "tCheck");
        assert_eq!(core.impls.len(), 1);
        assert_eq!(core.impls[0].name, "ProdImpl");

        // Without test and implementation, neither `spec Main` nor another machine is the main one.
        let fallback_src = r#"
event ePing;
spec Main observes ePing {
    start state S {
        ignore ePing;
    }
}
machine Worker {
    start state Ready {
        ignore ePing;
    }
}
"#;
        let fid2 = sm.add_file("fallback_main.p", fallback_src);
        let parsed2 = p_syntax::parse(fid2, fallback_src);
        assert!(parsed2.errors.is_empty(), "{:?}", parsed2.errors);
        let (prog2, sdiag2) = p_sema::analyze(&sm, &[parsed2.file], true);
        assert!(!sdiag2.has_errors(), "{:?}", sdiag2.diagnostics);
        let (core2, _) = lower(&prog2, &LowerOptions::default());
        assert_eq!(core2.plans.len(), 1);
        assert_eq!(core2.plans[0].main, None);
    }

    #[test]
    fn helper_inlining_resets_locals_skips_receive_and_contracts_and_strips_nested_return() {
        let src = r#"
event ePing;
machine M {
    var total: int;

    fun accum(delta: int) {
        var acc: int;
        acc = acc + delta;
        total = total + acc;
    }

    fun waitPing() {
        receive {
            case ePing: {
                return;
            }
        }
    }

    fun guarded(n: int) {
        total = total + n;
    }

    fun nestedTail() {
        {
            total = total + 1;
            return;
        }
    }

    start state S {
        entry {
            var i: int;
            while (i < 3) {
                accum(i);
                i = i + 1;
            }
            waitPing();
            guarded(2);
            nestedTail();
        }
    }
}
"#;
        let mut sm = SourceMap::new();
        let fid = sm.add_file("df2_inline.p", src);
        let parsed = p_syntax::parse(fid, src);
        assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
        let (mut prog, sdiag) = p_sema::analyze(&sm, &[parsed.file], true);
        assert!(!sdiag.has_errors(), "{:?}", sdiag.diagnostics);
        // Attach a non-empty `requires` contract to `guarded` to verify M2 skips inlining it.
        let guarded_fun = prog
            .funs
            .iter_mut()
            .find(|f| f.name == "guarded")
            .expect("guarded fun");
        guarded_fun.requires.push(HirExpr {
            kind: HirExprKind::Bool(true),
            ty: PType::Bool,
            span: Span::DUMMY,
        });

        let (core, irdiag) = lower(
            &prog,
            &LowerOptions {
                inline_machine_helpers: true,
                continue_on_error: true,
            },
        );
        assert!(!irdiag.has_errors(), "{:?}", irdiag.diagnostics);

        let entry_fid = core.machines[0].states[0].entry.unwrap();
        let entry_fn = &core.funs[entry_fid.0 as usize];

        // C5: Inside the while loop, inlined `accum` must emit an explicit `Default(Int)` reset
        // for the cloned `acc` local so repeated loop iterations do not retain stale values.
        let mut saw_default_reset = false;
        let mut remaining_calls: Vec<&str> = Vec::new();
        fn inspect_stmt<'a>(
            stmt: &'a HirStmt,
            core: &'a CoreProgram,
            saw_default_reset: &mut bool,
            calls: &mut Vec<&'a str>,
        ) {
            match stmt {
                HirStmt::Block(ss, _) => {
                    for s in ss {
                        inspect_stmt(s, core, saw_default_reset, calls);
                    }
                }
                HirStmt::While { body, .. } | HirStmt::Foreach { body, .. } => {
                    inspect_stmt(body, core, saw_default_reset, calls);
                }
                HirStmt::If {
                    then_branch,
                    else_branch,
                    ..
                } => {
                    inspect_stmt(then_branch, core, saw_default_reset, calls);
                    if let Some(e) = else_branch {
                        inspect_stmt(e, core, saw_default_reset, calls);
                    }
                }
                HirStmt::Assign { lhs, rhs, .. } => {
                    if let HirLValueKind::Var(vid) = lhs.kind
                        && core.vars[vid.0 as usize].name.contains("acc")
                        && matches!(rhs.kind, HirExprKind::Default(PType::Int))
                    {
                        *saw_default_reset = true;
                    }
                }
                HirStmt::FunCall { fun, .. } => {
                    calls.push(core.funs[fun.0 as usize].name.as_str());
                }
                _ => {}
            }
        }
        for s in &entry_fn.body {
            inspect_stmt(s, &core, &mut saw_default_reset, &mut remaining_calls);
        }
        assert!(
            saw_default_reset,
            "C5: inlined helper local `acc` must be reset with `default(int)` on every call"
        );

        // C6 & M2: `waitPing` (contains `receive`) and `guarded` (has `requires`) must NOT be inlined,
        // while `accum` and `nestedTail` (depth-2 nested `{ { return; } }`) MUST be inlined cleanly.
        assert!(
            remaining_calls.contains(&"waitPing"),
            "C6: helper containing `receive` must not be inlined: {remaining_calls:?}"
        );
        assert!(
            remaining_calls.contains(&"guarded"),
            "M2: helper with `requires` must not be inlined: {remaining_calls:?}"
        );
        assert!(
            !remaining_calls.contains(&"accum") && !remaining_calls.contains(&"nestedTail"),
            "M2: `accum` and `nestedTail` should have been inlined: {remaining_calls:?}"
        );
        assert!(
            !entry_fn.body.iter().any(contains_return),
            "M2: depth-2 nested tail return must be stripped during inlining"
        );

        // M2: Every inlined variable in `entry_fn.locals` (including parameter copies) must have `VarRole::Local`.
        for &vid in &entry_fn.locals {
            assert_eq!(
                core.vars[vid.0 as usize].role,
                VarRole::Local,
                "M2: inlined local/param '{}' must have VarRole::Local",
                core.vars[vid.0 as usize].name
            );
        }
    }

    #[test]
    fn system_plan_main_interface_and_default_main() {
        // H1: Multi-interface binding to Main prefers Main's implicit interface over alias IAlias.
        let src_multi = r#"
event ePing;
interface IAlias() receives ePing;
machine Main receives ePing; {
    start state S {
        ignore ePing;
    }
}
test tcMulti [main=Main]:
    union (rename Main to IAlias in { Main }), { Main };
"#;
        let mut sm = SourceMap::new();
        let fid = sm.add_file("h1_multi.p", src_multi);
        let parsed = p_syntax::parse(fid, src_multi);
        assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
        let (prog, sdiag) = p_sema::analyze(&sm, &[parsed.file], true);
        assert!(!sdiag.has_errors(), "{:?}", sdiag.diagnostics);
        let (core, irdiag) = lower(&prog, &LowerOptions::default());
        assert!(!irdiag.has_errors(), "{:?}", irdiag.diagnostics);

        let plan = &core.plans[0];
        let main_mid = plan.main.expect("main machine");
        let main_iid = plan.main_interface.expect("main_interface");
        assert_eq!(
            core.interfaces[main_iid.0 as usize].implicit_machine,
            Some(main_mid),
            "H1: must prefer Main's implicit interface when bound alongside an alias"
        );

        // H1 fallback: when Main's implicit interface is renamed away to IMain, use IMain.
        let src_ren = r#"
event ePing;
interface IMain() receives ePing;
machine Main receives ePing; {
    start state S {
        ignore ePing;
    }
}
test tcRenamed [main=Main]:
    rename Main to IMain in { Main };
"#;
        let fid_r = sm.add_file("h1_ren.p", src_ren);
        let parsed_r = p_syntax::parse(fid_r, src_ren);
        assert!(parsed_r.errors.is_empty(), "{:?}", parsed_r.errors);
        let (prog_r, sdiag_r) = p_sema::analyze(&sm, &[parsed_r.file], true);
        assert!(!sdiag_r.has_errors(), "{:?}", sdiag_r.diagnostics);
        let (core_r, irdiag_r) = lower(&prog_r, &LowerOptions::default());
        assert!(!irdiag_r.has_errors(), "{:?}", irdiag_r.diagnostics);
        let plan_r = &core_r.plans[0];
        let ren_iid = plan_r.main_interface.expect("renamed main_interface");
        assert_eq!(core_r.interfaces[ren_iid.0 as usize].name, "IMain");

        // Without a named main machine, only a machine `Main` starts the system.
        for decl in ["", "implementation ProdImpl: { %, Worker };"] {
            for (name, has_main) in [("Main", true), ("Other", false)] {
                let machine = |m| format!("machine {m} {{ start state S {{}} }}\n");
                let src = machine("Worker") + &machine(name) + &decl.replace('%', name);
                let fid = sm.add_file("no_test.p", &src);
                let parsed = p_syntax::parse(fid, &src);
                assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
                let (prog, sdiag) = p_sema::analyze(&sm, &[parsed.file], true);
                assert!(!sdiag.has_errors(), "{:?}", sdiag.diagnostics);
                let (core, irdiag) = lower(&prog, &LowerOptions::default());
                assert!(!irdiag.has_errors(), "{:?}", irdiag.diagnostics);
                let main = core.plans[0]
                    .main
                    .map(|m| &core.machines[m.0 as usize].name);
                assert_eq!(
                    main.map(|m| m.as_str()),
                    has_main.then_some("Main"),
                    "{src}"
                );
                assert_eq!(core.plans[0].main_interface.is_some(), has_main, "{src}");
            }
        }
    }
}
