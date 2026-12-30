use std::collections::VecDeque;

use p_diag::{Diagnostic, codes};
use p_ir::p_sema::MachineKind;
use p_ir::p_sema::hir::{
    EVENT_HALT, EVENT_NULL, EventId, FunId, HirExpr, HirExprKind, HirLValue, HirLValueKind,
    HirStateAction, HirStmt, MachineId, StateId,
};
use p_ir::p_sema::ty::PType;
use p_ir::{CoreProgram, IrMachine};
use p_span::Span;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::util::{action_span, machine_kind_label, stmt_span};

/// Runs `L0101` (dead states) and `L0103` (unreachable handlers & post-terminator dead code).
pub(crate) fn check(core: &CoreProgram, diags: &mut Vec<Diagnostic>) {
    let emissions = collect_event_emissions(core);
    let closed_machines = compute_closed_machines(core, &emissions);

    for machine in &core.machines {
        let (reachable_states, reachable_funs) = compute_reachable(machine, core);

        // L0101: Dead states unreachable from start_state.
        if let Some(start_id) = machine.start_state {
            let start_state = machine.states.iter().find(|s| s.id == start_id);
            let start_name = start_state.map_or("<start>", |s| s.name.as_str());
            let start_span = start_state.map_or(Span::DUMMY, |s| s.span);
            let kind_lbl = machine_kind_label(machine.kind);

            for st in &machine.states {
                if !reachable_states.contains(&st.id) {
                    let mut d = Diagnostic::warning(
                        st.span,
                        format!(
                            "state '{}' in {kind_lbl} '{}' is unreachable from start state '{start_name}'",
                            st.name, machine.name
                        ),
                    )
                    .with_code(codes::L_DEAD_STATE)
                    .with_help(format!(
                        "add a transition to '{}' or remove the dead state",
                        st.name
                    ));
                    if !start_span.is_dummy() {
                        d = d.with_secondary(start_span, "start state declared here");
                    }
                    diags.push(d);
                }
            }
        }

        // L0103: Unreachable event handlers on reachable states.
        check_machine_handlers(
            machine,
            core,
            &reachable_states,
            &reachable_funs,
            &emissions,
            closed_machines.contains(&machine.id),
            diags,
        );
    }

    // L0103: Unreachable statements following unconditional goto / raise / return / break /
    // continue / assert false / assume false / all-terminating receive.
    let mut reported_dead_stmts: FxHashSet<Span> = FxHashSet::default();
    for fun in &core.funs {
        if fun.is_foreign {
            continue;
        }
        check_block_unreachable(&fun.body, core, &mut reported_dead_stmts, diags);
    }
}

/// Determines which machines participate in a closed test system where never-emitted events are
/// provably dead. `implementation` modules, interface-based libraries, verification-only models,
/// and passive machines merely named `Main` without an active closed driver are treated as open.
fn compute_closed_machines(
    core: &CoreProgram,
    emissions: &EventEmissionSummary,
) -> FxHashSet<MachineId> {
    let mut closed = FxHashSet::default();

    let has_explicit_test = core.plans.iter().any(|p| p.base_test.is_some());
    if has_explicit_test {
        for plan in &core.plans {
            if plan.base_test.is_none() {
                continue;
            }
            if let Some(main_id) = plan.main {
                closed.insert(main_id);
            }
            for &mid in plan.interface_def.values() {
                closed.insert(mid);
            }
        }
        return closed;
    }

    // Open `implementation` modules, explicit interface libraries, and verification-only modules
    // receive external events from their host/environment and are never closed test programs.
    if !core.impls.is_empty() {
        return closed;
    }
    if core.interfaces.iter().any(|i| i.implicit_machine.is_none()) {
        return closed;
    }
    let has_verif_decls = !core.verif.invariants.is_empty()
        || !core.verif.groups.is_empty()
        || !core.verif.inits.is_empty()
        || !core.verif.axioms.is_empty()
        || !core.verif.proofs.is_empty()
        || !core.pures.is_empty();
    if has_verif_decls {
        return closed;
    }

    // Fallback for standalone single-file test scripts with a self-contained zero-arg `Main`
    // driver that actively creates machines or emits events.
    let has_active_main_driver = core.machines.iter().any(|m| {
        m.kind == MachineKind::Machine
            && m.name == "Main"
            && m.payload == PType::Null
            && (!m.creates.is_empty() || emissions.machine_initiates(m.id))
    });
    if has_active_main_driver {
        for m in &core.machines {
            closed.insert(m.id);
        }
    }

    closed
}

/// Computes reachable states and reachable functions for `machine` via BFS from `start_state`,
/// following static `on e goto`, dynamic `goto` inside entry/exit/do/transition/receive handlers,
/// and transitively called methods of the same machine.
fn compute_reachable(
    machine: &IrMachine,
    core: &CoreProgram,
) -> (FxHashSet<StateId>, FxHashSet<FunId>) {
    let mut reachable_states: FxHashSet<StateId> = FxHashSet::default();
    let mut reachable_funs: FxHashSet<FunId> = FxHashSet::default();

    let Some(start_id) = machine.start_state else {
        // Without a valid start state (already reported by p-sema E0302), avoid cascading dead-state noise.
        for st in &machine.states {
            reachable_states.insert(st.id);
        }
        return (reachable_states, reachable_funs);
    };

    let state_by_id: FxHashMap<StateId, usize> = machine
        .states
        .iter()
        .enumerate()
        .map(|(i, s)| (s.id, i))
        .collect();

    let mut state_queue: VecDeque<StateId> = VecDeque::new();
    let mut fun_queue: VecDeque<FunId> = VecDeque::new();

    if reachable_states.insert(start_id) {
        state_queue.push_back(start_id);
    }

    while let Some(sid) = state_queue.pop_front() {
        let Some(&idx) = state_by_id.get(&sid) else {
            continue;
        };
        let state = &machine.states[idx];

        if let Some(entry) = state.entry {
            fun_queue.push_back(entry);
        }
        if let Some(exit) = state.exit {
            fun_queue.push_back(exit);
        }

        for (_, action) in &state.handlers {
            match action {
                HirStateAction::Do { handler, .. } => {
                    fun_queue.push_back(*handler);
                }
                HirStateAction::Goto {
                    target,
                    transition_fn,
                    ..
                } => {
                    if reachable_states.insert(*target) {
                        state_queue.push_back(*target);
                    }
                    if let Some(tf) = transition_fn {
                        fun_queue.push_back(*tf);
                    }
                }
                HirStateAction::Defer(_) | HirStateAction::Ignore(_) => {}
            }
        }

        while let Some(fid) = fun_queue.pop_front() {
            if !reachable_funs.insert(fid) {
                continue;
            }
            let Some(fun) = core.funs.get(fid.0 as usize) else {
                continue;
            };
            for stmt in &fun.body {
                collect_transitions_in_stmt(
                    stmt,
                    machine.id,
                    core,
                    &mut reachable_states,
                    &mut state_queue,
                    &mut fun_queue,
                );
            }
        }
    }

    (reachable_states, reachable_funs)
}

fn collect_transitions_in_stmt(
    stmt: &HirStmt,
    machine_id: MachineId,
    core: &CoreProgram,
    reachable_states: &mut FxHashSet<StateId>,
    state_queue: &mut VecDeque<StateId>,
    fun_queue: &mut VecDeque<FunId>,
) {
    match stmt {
        HirStmt::Goto { target, args, .. } => {
            if reachable_states.insert(*target) {
                state_queue.push_back(*target);
            }
            for a in args {
                collect_calls_in_expr(a, machine_id, core, fun_queue);
            }
        }
        HirStmt::FunCall { fun, args, .. } => {
            if core
                .funs
                .get(fun.0 as usize)
                .is_some_and(|f| f.owner == Some(machine_id))
            {
                fun_queue.push_back(*fun);
            }
            for a in args {
                collect_calls_in_expr(a, machine_id, core, fun_queue);
            }
        }
        HirStmt::Receive { cases, .. } => {
            for case in cases {
                fun_queue.push_back(case.handler);
            }
        }
        HirStmt::Block(stmts, _) => {
            for s in stmts {
                collect_transitions_in_stmt(
                    s,
                    machine_id,
                    core,
                    reachable_states,
                    state_queue,
                    fun_queue,
                );
            }
        }
        HirStmt::If {
            cond,
            then_branch,
            else_branch,
            ..
        } => {
            collect_calls_in_expr(cond, machine_id, core, fun_queue);
            collect_transitions_in_stmt(
                then_branch,
                machine_id,
                core,
                reachable_states,
                state_queue,
                fun_queue,
            );
            if let Some(eb) = else_branch {
                collect_transitions_in_stmt(
                    eb,
                    machine_id,
                    core,
                    reachable_states,
                    state_queue,
                    fun_queue,
                );
            }
        }
        HirStmt::While { cond, body, .. } => {
            collect_calls_in_expr(cond, machine_id, core, fun_queue);
            collect_transitions_in_stmt(
                body,
                machine_id,
                core,
                reachable_states,
                state_queue,
                fun_queue,
            );
        }
        HirStmt::Foreach {
            collection, body, ..
        } => {
            collect_calls_in_expr(collection, machine_id, core, fun_queue);
            collect_transitions_in_stmt(
                body,
                machine_id,
                core,
                reachable_states,
                state_queue,
                fun_queue,
            );
        }
        HirStmt::Assign { lhs, rhs, .. } => {
            collect_calls_in_lvalue(lhs, machine_id, core, fun_queue);
            collect_calls_in_expr(rhs, machine_id, core, fun_queue);
        }
        HirStmt::Insert {
            lhs, index, value, ..
        } => {
            collect_calls_in_lvalue(lhs, machine_id, core, fun_queue);
            collect_calls_in_expr(index, machine_id, core, fun_queue);
            collect_calls_in_expr(value, machine_id, core, fun_queue);
        }
        HirStmt::Add { lhs, value, .. } => {
            collect_calls_in_lvalue(lhs, machine_id, core, fun_queue);
            collect_calls_in_expr(value, machine_id, core, fun_queue);
        }
        HirStmt::Remove { lhs, key, .. } => {
            collect_calls_in_lvalue(lhs, machine_id, core, fun_queue);
            collect_calls_in_expr(key, machine_id, core, fun_queue);
        }
        HirStmt::Assert { cond, msg, .. } | HirStmt::Assume { cond, msg, .. } => {
            collect_calls_in_expr(cond, machine_id, core, fun_queue);
            if let Some(m) = msg {
                collect_calls_in_expr(m, machine_id, core, fun_queue);
            }
        }
        HirStmt::Print { msg, .. } => {
            collect_calls_in_expr(msg, machine_id, core, fun_queue);
        }
        HirStmt::Return { value: Some(v), .. } => {
            collect_calls_in_expr(v, machine_id, core, fun_queue);
        }
        HirStmt::Ctor { args, .. } => {
            for a in args {
                collect_calls_in_expr(a, machine_id, core, fun_queue);
            }
        }
        HirStmt::Raise { event, args, .. } | HirStmt::Announce { event, args, .. } => {
            collect_calls_in_expr(event, machine_id, core, fun_queue);
            for a in args {
                collect_calls_in_expr(a, machine_id, core, fun_queue);
            }
        }
        HirStmt::Send {
            target,
            event,
            args,
            ..
        } => {
            collect_calls_in_expr(target, machine_id, core, fun_queue);
            collect_calls_in_expr(event, machine_id, core, fun_queue);
            for a in args {
                collect_calls_in_expr(a, machine_id, core, fun_queue);
            }
        }
        HirStmt::Return { value: None, .. }
        | HirStmt::Break(_)
        | HirStmt::Continue(_)
        | HirStmt::Empty(_)
        | HirStmt::Error(_) => {}
    }
}

fn collect_calls_in_lvalue(
    lv: &HirLValue,
    machine_id: MachineId,
    core: &CoreProgram,
    fun_queue: &mut VecDeque<FunId>,
) {
    match &lv.kind {
        HirLValueKind::Index(base, idx) => {
            collect_calls_in_lvalue(base, machine_id, core, fun_queue);
            collect_calls_in_expr(idx, machine_id, core, fun_queue);
        }
        HirLValueKind::NamedField(base, _, _) | HirLValueKind::TupleIndex(base, _) => {
            collect_calls_in_lvalue(base, machine_id, core, fun_queue);
        }
        HirLValueKind::Var(_) | HirLValueKind::Error => {}
    }
}

fn collect_calls_in_expr(
    expr: &HirExpr,
    machine_id: MachineId,
    core: &CoreProgram,
    fun_queue: &mut VecDeque<FunId>,
) {
    match &expr.kind {
        HirExprKind::Call { fun, args } => {
            if core
                .funs
                .get(fun.0 as usize)
                .is_some_and(|f| f.owner == Some(machine_id))
            {
                fun_queue.push_back(*fun);
            }
            for a in args {
                collect_calls_in_expr(a, machine_id, core, fun_queue);
            }
        }
        HirExprKind::Unary { expr: inner, .. }
        | HirExprKind::FieldAccess { base: inner, .. }
        | HirExprKind::MachineFieldAccess { base: inner, .. }
        | HirExprKind::EventPayloadAccess { base: inner, .. }
        | HirExprKind::TupleAccess { base: inner, .. }
        | HirExprKind::Keys(inner)
        | HirExprKind::Values(inner)
        | HirExprKind::Sizeof(inner)
        | HirExprKind::Cast { expr: inner, .. }
        | HirExprKind::Inflight(inner)
        | HirExprKind::Unsent(inner)
        | HirExprKind::Sent(inner)
        | HirExprKind::Received(inner)
        | HirExprKind::StateOf(inner)
        | HirExprKind::Is { expr: inner, .. }
        | HirExprKind::NewSends { body: inner, .. }
        | HirExprKind::Quant { body: inner, .. } => {
            collect_calls_in_expr(inner, machine_id, core, fun_queue);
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
            collect_calls_in_expr(lhs, machine_id, core, fun_queue);
            collect_calls_in_expr(rhs, machine_id, core, fun_queue);
        }
        HirExprKind::Tuple(es)
        | HirExprKind::Format { args: es, .. }
        | HirExprKind::New { args: es, .. }
        | HirExprKind::PureCall { args: es, .. } => {
            for e in es {
                collect_calls_in_expr(e, machine_id, core, fun_queue);
            }
        }
        HirExprKind::NamedTuple(fs) => {
            for (_, e) in fs {
                collect_calls_in_expr(e, machine_id, core, fun_queue);
            }
        }
        HirExprKind::Choose(Some(inner)) => {
            collect_calls_in_expr(inner, machine_id, core, fun_queue);
        }
        _ => {}
    }
}

#[derive(Default)]
struct EventEmissionSummary {
    directly_emitted: FxHashSet<EventId>,
    expr_referenced: FxHashSet<EventId>,
    has_dynamic_emission: bool,
    raised_by_machine: FxHashMap<MachineId, FxHashSet<EventId>>,
    machine_has_dynamic_raise: FxHashSet<MachineId>,
    initiating_machines: FxHashSet<MachineId>,
}

impl EventEmissionSummary {
    fn is_emitted(&self, ev: EventId) -> bool {
        self.directly_emitted.contains(&ev)
            || (self.has_dynamic_emission && self.expr_referenced.contains(&ev))
    }

    fn is_raised_in(&self, mid: MachineId, ev: EventId) -> bool {
        self.raised_by_machine
            .get(&mid)
            .is_some_and(|s| s.contains(&ev))
            || (self.machine_has_dynamic_raise.contains(&mid) && self.expr_referenced.contains(&ev))
    }

    fn machine_initiates(&self, mid: MachineId) -> bool {
        self.initiating_machines.contains(&mid)
    }
}

#[derive(Default)]
struct PerFunEmission {
    raised: FxHashSet<EventId>,
    dynamic_raise: bool,
    initiates: bool,
    callees: FxHashSet<FunId>,
}

fn collect_event_emissions(core: &CoreProgram) -> EventEmissionSummary {
    let mut summary = EventEmissionSummary::default();
    let n = core.funs.len();
    let mut per_fun: Vec<PerFunEmission> = (0..n).map(|_| PerFunEmission::default()).collect();

    for fun in &core.funs {
        let f_idx = fun.id.0 as usize;
        if f_idx >= n {
            continue;
        }
        for stmt in &fun.body {
            collect_emissions_in_stmt(stmt, &mut per_fun[f_idx], &mut summary);
        }
    }

    // Interprocedural fixed-point propagation over the call graph (including global helpers and
    // receive case handlers) so `raise e` inside a global helper propagates to calling machines.
    let mut changed = true;
    while changed {
        changed = false;
        for f_idx in 0..n {
            let callees: Vec<FunId> = per_fun[f_idx].callees.iter().copied().collect();
            for callee in callees {
                let c_idx = callee.0 as usize;
                if c_idx >= n || c_idx == f_idx {
                    continue;
                }
                let callee_raised: Vec<EventId> = per_fun[c_idx].raised.iter().copied().collect();
                let callee_dyn = per_fun[c_idx].dynamic_raise;
                let callee_init = per_fun[c_idx].initiates;
                let caller = &mut per_fun[f_idx];
                for ev in callee_raised {
                    if caller.raised.insert(ev) {
                        changed = true;
                    }
                }
                if callee_dyn && !caller.dynamic_raise {
                    caller.dynamic_raise = true;
                    changed = true;
                }
                if callee_init && !caller.initiates {
                    caller.initiates = true;
                    changed = true;
                }
            }
        }
    }

    for fun in &core.funs {
        let f_idx = fun.id.0 as usize;
        if f_idx >= n {
            continue;
        }
        if let Some(mid) = fun.owner {
            if !per_fun[f_idx].raised.is_empty() {
                summary
                    .raised_by_machine
                    .entry(mid)
                    .or_default()
                    .extend(per_fun[f_idx].raised.iter().copied());
            }
            if per_fun[f_idx].dynamic_raise {
                summary.machine_has_dynamic_raise.insert(mid);
            }
            if per_fun[f_idx].initiates {
                summary.initiating_machines.insert(mid);
            }
        }
    }

    summary
}

fn collect_emissions_in_stmt(
    stmt: &HirStmt,
    fun_em: &mut PerFunEmission,
    summary: &mut EventEmissionSummary,
) {
    match stmt {
        HirStmt::Send {
            target,
            event,
            args,
            ..
        } => {
            fun_em.initiates = true;
            if let HirExprKind::EventRef(eid) = event.kind {
                summary.directly_emitted.insert(eid);
            } else {
                summary.has_dynamic_emission = true;
            }
            collect_event_refs_in_expr(target, fun_em, summary);
            collect_event_refs_in_expr(event, fun_em, summary);
            for a in args {
                collect_event_refs_in_expr(a, fun_em, summary);
            }
        }
        HirStmt::Announce { event, args, .. } => {
            fun_em.initiates = true;
            if let HirExprKind::EventRef(eid) = event.kind {
                summary.directly_emitted.insert(eid);
            } else {
                summary.has_dynamic_emission = true;
            }
            collect_event_refs_in_expr(event, fun_em, summary);
            for a in args {
                collect_event_refs_in_expr(a, fun_em, summary);
            }
        }
        HirStmt::Raise { event, args, .. } => {
            fun_em.initiates = true;
            if let HirExprKind::EventRef(eid) = event.kind {
                summary.directly_emitted.insert(eid);
                fun_em.raised.insert(eid);
            } else {
                summary.has_dynamic_emission = true;
                fun_em.dynamic_raise = true;
            }
            collect_event_refs_in_expr(event, fun_em, summary);
            for a in args {
                collect_event_refs_in_expr(a, fun_em, summary);
            }
        }
        HirStmt::Block(stmts, _) => {
            for s in stmts {
                collect_emissions_in_stmt(s, fun_em, summary);
            }
        }
        HirStmt::If {
            cond,
            then_branch,
            else_branch,
            ..
        } => {
            collect_event_refs_in_expr(cond, fun_em, summary);
            collect_emissions_in_stmt(then_branch, fun_em, summary);
            if let Some(eb) = else_branch {
                collect_emissions_in_stmt(eb, fun_em, summary);
            }
        }
        HirStmt::While { cond, body, .. } => {
            collect_event_refs_in_expr(cond, fun_em, summary);
            collect_emissions_in_stmt(body, fun_em, summary);
        }
        HirStmt::Foreach {
            collection, body, ..
        } => {
            collect_event_refs_in_expr(collection, fun_em, summary);
            collect_emissions_in_stmt(body, fun_em, summary);
        }
        HirStmt::Assign { lhs, rhs, .. } => {
            collect_event_refs_in_lvalue(lhs, fun_em, summary);
            collect_event_refs_in_expr(rhs, fun_em, summary);
        }
        HirStmt::Insert {
            lhs, index, value, ..
        } => {
            collect_event_refs_in_lvalue(lhs, fun_em, summary);
            collect_event_refs_in_expr(index, fun_em, summary);
            collect_event_refs_in_expr(value, fun_em, summary);
        }
        HirStmt::Add { lhs, value, .. } => {
            collect_event_refs_in_lvalue(lhs, fun_em, summary);
            collect_event_refs_in_expr(value, fun_em, summary);
        }
        HirStmt::Remove { lhs, key, .. } => {
            collect_event_refs_in_lvalue(lhs, fun_em, summary);
            collect_event_refs_in_expr(key, fun_em, summary);
        }
        HirStmt::Assert { cond, msg, .. } | HirStmt::Assume { cond, msg, .. } => {
            collect_event_refs_in_expr(cond, fun_em, summary);
            if let Some(m) = msg {
                collect_event_refs_in_expr(m, fun_em, summary);
            }
        }
        HirStmt::Print { msg, .. } => collect_event_refs_in_expr(msg, fun_em, summary),
        HirStmt::Return { value: Some(v), .. } => collect_event_refs_in_expr(v, fun_em, summary),
        HirStmt::Ctor { args, .. } => {
            fun_em.initiates = true;
            for a in args {
                collect_event_refs_in_expr(a, fun_em, summary);
            }
        }
        HirStmt::FunCall { fun, args, .. } => {
            fun_em.callees.insert(*fun);
            for a in args {
                collect_event_refs_in_expr(a, fun_em, summary);
            }
        }
        HirStmt::Goto { args, .. } => {
            for a in args {
                collect_event_refs_in_expr(a, fun_em, summary);
            }
        }
        HirStmt::Receive { cases, .. } => {
            for case in cases {
                fun_em.callees.insert(case.handler);
            }
        }
        HirStmt::Return { value: None, .. }
        | HirStmt::Break(_)
        | HirStmt::Continue(_)
        | HirStmt::Empty(_)
        | HirStmt::Error(_) => {}
    }
}

fn collect_event_refs_in_lvalue(
    lv: &HirLValue,
    fun_em: &mut PerFunEmission,
    summary: &mut EventEmissionSummary,
) {
    match &lv.kind {
        HirLValueKind::Index(base, idx) => {
            collect_event_refs_in_lvalue(base, fun_em, summary);
            collect_event_refs_in_expr(idx, fun_em, summary);
        }
        HirLValueKind::NamedField(base, _, _) | HirLValueKind::TupleIndex(base, _) => {
            collect_event_refs_in_lvalue(base, fun_em, summary);
        }
        HirLValueKind::Var(_) | HirLValueKind::Error => {}
    }
}

fn collect_event_refs_in_expr(
    expr: &HirExpr,
    fun_em: &mut PerFunEmission,
    summary: &mut EventEmissionSummary,
) {
    match &expr.kind {
        HirExprKind::EventRef(eid) => {
            summary.expr_referenced.insert(*eid);
        }
        HirExprKind::Call { fun, args } => {
            fun_em.callees.insert(*fun);
            for e in args {
                collect_event_refs_in_expr(e, fun_em, summary);
            }
        }
        HirExprKind::New { args, .. } => {
            fun_em.initiates = true;
            for e in args {
                collect_event_refs_in_expr(e, fun_em, summary);
            }
        }
        HirExprKind::Unary { expr: inner, .. }
        | HirExprKind::FieldAccess { base: inner, .. }
        | HirExprKind::MachineFieldAccess { base: inner, .. }
        | HirExprKind::EventPayloadAccess { base: inner, .. }
        | HirExprKind::TupleAccess { base: inner, .. }
        | HirExprKind::Keys(inner)
        | HirExprKind::Values(inner)
        | HirExprKind::Sizeof(inner)
        | HirExprKind::Cast { expr: inner, .. }
        | HirExprKind::Inflight(inner)
        | HirExprKind::Unsent(inner)
        | HirExprKind::Sent(inner)
        | HirExprKind::Received(inner)
        | HirExprKind::StateOf(inner)
        | HirExprKind::Is { expr: inner, .. }
        | HirExprKind::NewSends { body: inner, .. }
        | HirExprKind::Quant { body: inner, .. } => {
            collect_event_refs_in_expr(inner, fun_em, summary);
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
            collect_event_refs_in_expr(lhs, fun_em, summary);
            collect_event_refs_in_expr(rhs, fun_em, summary);
        }
        HirExprKind::Tuple(es)
        | HirExprKind::Format { args: es, .. }
        | HirExprKind::PureCall { args: es, .. } => {
            for e in es {
                collect_event_refs_in_expr(e, fun_em, summary);
            }
        }
        HirExprKind::NamedTuple(fs) => {
            for (_, e) in fs {
                collect_event_refs_in_expr(e, fun_em, summary);
            }
        }
        HirExprKind::Choose(Some(inner)) => collect_event_refs_in_expr(inner, fun_em, summary),
        _ => {}
    }
}

fn check_machine_handlers(
    machine: &IrMachine,
    core: &CoreProgram,
    reachable_states: &FxHashSet<StateId>,
    reachable_funs: &FxHashSet<FunId>,
    emissions: &EventEmissionSummary,
    is_closed_program: bool,
    diags: &mut Vec<Diagnostic>,
) {
    let is_monitor = matches!(machine.kind, MachineKind::Spec | MachineKind::Scenario);
    let kind_lbl = machine_kind_label(machine.kind);

    for st in &machine.states {
        if !reachable_states.contains(&st.id) {
            continue;
        }
        for (ev_id, action) in &st.handlers {
            if *ev_id == EVENT_NULL || *ev_id == EVENT_HALT {
                continue;
            }
            let ev_name = core
                .events
                .get(ev_id.0 as usize)
                .map_or("<event>", |e| e.name.as_str());

            if is_monitor {
                if !machine.observes.contains(ev_id) && !emissions.is_raised_in(machine.id, *ev_id)
                {
                    diags.push(
                        Diagnostic::warning(
                            action_span(action),
                            format!(
                                "handler for event '{ev_name}' in state '{}' of {kind_lbl} '{}' is unreachable because '{ev_name}' is not in its observes set",
                                st.name, machine.name
                            ),
                        )
                        .with_code(codes::L_UNREACHABLE_HANDLER)
                        .with_help(format!(
                            "add '{ev_name}' to `{kind_lbl} {} observes ...` or remove the unreachable handler",
                            machine.name
                        )),
                    );
                }
            } else if !machine.receives.contains(ev_id)
                && !emissions.is_raised_in(machine.id, *ev_id)
            {
                diags.push(
                    Diagnostic::warning(
                        action_span(action),
                        format!(
                            "handler for event '{ev_name}' in state '{}' of machine '{}' is unreachable because '{ev_name}' is not in its receives set and is never raised locally",
                            st.name, machine.name
                        ),
                    )
                    .with_code(codes::L_UNREACHABLE_HANDLER)
                    .with_help(format!(
                        "add '{ev_name}' to `receives` on machine '{}' or remove the unreachable handler",
                        machine.name
                    )),
                );
            } else if is_closed_program
                && matches!(
                    action,
                    HirStateAction::Do { .. } | HirStateAction::Goto { .. }
                )
                && !emissions.is_emitted(*ev_id)
            {
                diags.push(
                    Diagnostic::warning(
                        action_span(action),
                        format!(
                            "handler for event '{ev_name}' in state '{}' of machine '{}' is unreachable because '{ev_name}' is never sent, announced, or raised",
                            st.name, machine.name
                        ),
                    )
                    .with_code(codes::L_UNREACHABLE_HANDLER)
                    .with_help(format!(
                        "send/raise '{ev_name}' in a reachable machine or remove the dead handler"
                    )),
                );
            }
        }
    }

    // Also inspect `receive { case e: ... }` inside reachable functions of regular machines.
    if !is_monitor {
        let mut sorted_funs: Vec<FunId> = reachable_funs.iter().copied().collect();
        sorted_funs.sort_unstable();
        for fid in sorted_funs {
            if let Some(fun) = core.funs.get(fid.0 as usize) {
                for stmt in &fun.body {
                    check_receive_cases_in_stmt(
                        stmt,
                        machine,
                        core,
                        emissions,
                        is_closed_program,
                        diags,
                    );
                }
            }
        }
    }
}

fn check_receive_cases_in_stmt(
    stmt: &HirStmt,
    machine: &IrMachine,
    core: &CoreProgram,
    emissions: &EventEmissionSummary,
    is_closed_program: bool,
    diags: &mut Vec<Diagnostic>,
) {
    match stmt {
        HirStmt::Receive { cases, .. } => {
            for case in cases {
                for &ev_id in &case.events {
                    if ev_id == EVENT_NULL || ev_id == EVENT_HALT {
                        continue;
                    }
                    let ev_name = core
                        .events
                        .get(ev_id.0 as usize)
                        .map_or("<event>", |e| e.name.as_str());
                    if !machine.receives.contains(&ev_id)
                        && !emissions.is_raised_in(machine.id, ev_id)
                    {
                        diags.push(
                            Diagnostic::warning(
                                case.span,
                                format!(
                                    "receive case for event '{ev_name}' in machine '{}' is unreachable because '{ev_name}' is not in its receives set and is never raised locally",
                                    machine.name
                                ),
                            )
                            .with_code(codes::L_UNREACHABLE_HANDLER)
                            .with_help(format!(
                                "add '{ev_name}' to `receives` on machine '{}' or remove the unreachable case",
                                machine.name
                            )),
                        );
                    } else if is_closed_program && !emissions.is_emitted(ev_id) {
                        diags.push(
                            Diagnostic::warning(
                                case.span,
                                format!(
                                    "receive case for event '{ev_name}' in machine '{}' is unreachable because '{ev_name}' is never sent, announced, or raised",
                                    machine.name
                                ),
                            )
                            .with_code(codes::L_UNREACHABLE_HANDLER)
                            .with_help(format!(
                                "send/raise '{ev_name}' in a reachable machine or remove the dead receive case"
                            )),
                        );
                    }
                }
            }
        }
        HirStmt::Block(stmts, _) => {
            for s in stmts {
                check_receive_cases_in_stmt(s, machine, core, emissions, is_closed_program, diags);
            }
        }
        HirStmt::If {
            then_branch,
            else_branch,
            ..
        } => {
            check_receive_cases_in_stmt(
                then_branch,
                machine,
                core,
                emissions,
                is_closed_program,
                diags,
            );
            if let Some(eb) = else_branch {
                check_receive_cases_in_stmt(eb, machine, core, emissions, is_closed_program, diags);
            }
        }
        HirStmt::While { body, .. } | HirStmt::Foreach { body, .. } => {
            check_receive_cases_in_stmt(body, machine, core, emissions, is_closed_program, diags);
        }
        _ => {}
    }
}

fn check_block_unreachable(
    stmts: &[HirStmt],
    core: &CoreProgram,
    reported: &mut FxHashSet<Span>,
    diags: &mut Vec<Diagnostic>,
) -> Option<(&'static str, Span)> {
    let mut terminator: Option<(&'static str, Span)> = None;
    for stmt in stmts {
        if matches!(stmt, HirStmt::Empty(_)) {
            continue;
        }
        if let Some((kind, term_span)) = terminator {
            let sp = stmt_span(stmt);
            if reported.insert(sp) {
                let mut d = Diagnostic::warning(
                    sp,
                    format!("unreachable statement after unconditional '{kind}'"),
                )
                .with_code(codes::L_UNREACHABLE_HANDLER)
                .with_help(
                    "remove the unreachable statement or guard the preceding control-flow transfer",
                );
                if !term_span.is_dummy() {
                    d = d.with_secondary(
                        term_span,
                        format!("control flow unconditionally exits here via '{kind}'"),
                    );
                }
                diags.push(d);
            }
            break;
        }
        terminator = check_stmt_unreachable(stmt, core, reported, diags);
    }
    terminator
}

fn check_stmt_unreachable(
    stmt: &HirStmt,
    core: &CoreProgram,
    reported: &mut FxHashSet<Span>,
    diags: &mut Vec<Diagnostic>,
) -> Option<(&'static str, Span)> {
    match stmt {
        HirStmt::Goto { span, .. } => Some(("goto", *span)),
        HirStmt::Raise { span, .. } => Some(("raise", *span)),
        HirStmt::Return { span, .. } => Some(("return", *span)),
        HirStmt::Break(span) => Some(("break", *span)),
        HirStmt::Continue(span) => Some(("continue", *span)),
        HirStmt::Assert { cond, span, .. } if matches!(cond.kind, HirExprKind::Bool(false)) => {
            Some(("assert false", *span))
        }
        HirStmt::Assume { cond, span, .. } if matches!(cond.kind, HirExprKind::Bool(false)) => {
            Some(("assume false", *span))
        }
        HirStmt::Receive { cases, span } => {
            if !cases.is_empty()
                && cases.iter().all(|c| {
                    core.funs
                        .get(c.handler.0 as usize)
                        .is_some_and(|f| block_unconditionally_terminates(&f.body, core, 0))
                })
            {
                Some(("receive", *span))
            } else {
                None
            }
        }
        HirStmt::Block(inner, _) => check_block_unreachable(inner, core, reported, diags),
        HirStmt::If {
            then_branch,
            else_branch,
            span,
            ..
        } => {
            let then_term = check_stmt_unreachable(then_branch, core, reported, diags);
            let else_term = else_branch
                .as_deref()
                .and_then(|eb| check_stmt_unreachable(eb, core, reported, diags));
            if then_term.is_some() && else_term.is_some() {
                Some(("if/else", *span))
            } else {
                None
            }
        }
        HirStmt::While { body, .. } | HirStmt::Foreach { body, .. } => {
            let _ = check_stmt_unreachable(body, core, reported, diags);
            None
        }
        _ => None,
    }
}

fn block_unconditionally_terminates(stmts: &[HirStmt], core: &CoreProgram, depth: usize) -> bool {
    if depth > 64 {
        return false;
    }
    stmts
        .iter()
        .any(|s| stmt_unconditionally_terminates(s, core, depth))
}

fn stmt_unconditionally_terminates(stmt: &HirStmt, core: &CoreProgram, depth: usize) -> bool {
    match stmt {
        HirStmt::Goto { .. }
        | HirStmt::Raise { .. }
        | HirStmt::Return { .. }
        | HirStmt::Break(_)
        | HirStmt::Continue(_) => true,
        HirStmt::Assert { cond, .. } | HirStmt::Assume { cond, .. } => {
            matches!(cond.kind, HirExprKind::Bool(false))
        }
        HirStmt::Block(inner, _) => block_unconditionally_terminates(inner, core, depth),
        HirStmt::If {
            then_branch,
            else_branch: Some(eb),
            ..
        } => {
            stmt_unconditionally_terminates(then_branch, core, depth)
                && stmt_unconditionally_terminates(eb, core, depth)
        }
        HirStmt::Receive { cases, .. } => {
            !cases.is_empty()
                && cases.iter().all(|c| {
                    core.funs
                        .get(c.handler.0 as usize)
                        .is_some_and(|f| block_unconditionally_terminates(&f.body, core, depth + 1))
                })
        }
        _ => false,
    }
}
