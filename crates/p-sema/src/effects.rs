//! What the code of a machine can do when it runs: the events it can send or announce, the
//! machines it can create, and the global `param`s it reads.
//!
//! The analysis starts from the entry, exit, event and transition code of every state and follows
//! calls. An event passed as a constant to a helper that sends it (`broadcast(all, eDone)`) is
//! followed into that call, separately for each calling machine. Any other event value counts as
//! every event, so the result is never too small.

use std::collections::{BTreeMap, BTreeSet};

use p_diag::{Diagnostic, DiagnosticBag, StrictAbort, codes};
use p_span::Span;
use rustc_hash::FxHashSet;

use crate::check::{action_span, undeclared_send};
use crate::hir::{
    EVENT_HALT, EventId, FunId, HirExpr, HirExprKind, HirLValue, HirLValueKind, HirSpecUse,
    HirStmt, HirTestDecl, InterfaceId, MachineId, ModuleInfo, Program, PureId, StateId, VarId,
    VarRole,
};
use crate::ty::PType;

/// Effects of one machine or monitor, over all its states.
#[derive(Debug, Default)]
struct Effects {
    /// Events whose name is known at a `send` or `announce`.
    sends: BTreeSet<EventId>,
    /// Some `send` or `announce` has an event that is known only when the program runs.
    sends_unknown: bool,
    raises: BTreeSet<EventId>,
    raises_unknown: bool,
    gotos: BTreeSet<StateId>,
    /// The machines that it creates, each with one place.
    creates: BTreeMap<InterfaceId, Span>,
    /// Events with a case in some `receive`.
    receives: BTreeSet<EventId>,
    /// Global `param`s, each with one place that reads it.
    param_reads: BTreeMap<VarId, Span>,
    /// What the model leaves open, each with one place that uses it.
    open_names: BTreeMap<PureId, Span>,
    /// The same, with one place that defines it.
    defines: BTreeMap<PureId, Span>,
    undeclared_sends: Vec<UndeclaredSend>,
    /// Each `send` of a known event to a machine whose kind is known.
    directed_sends: BTreeSet<DirectedSend>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct DirectedSend {
    /// Where the event leaves the machine's own code, as in [`UndeclaredSend`].
    span: Span,
    inner: Option<Span>,
    target: MachineId,
    event: EventId,
}

/// A `send` or `announce` of a known event that is not in the machine's `sends` list.
#[derive(Debug)]
struct UndeclaredSend {
    event: EventId,
    /// Where the event leaves the machine's own code: the call of a helper, or the send itself.
    span: Span,
    /// The `send` or `announce` inside the helper.
    inner: Option<Span>,
}

/// One call to analyze. `args` holds the parameters whose value is a known event.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Call {
    fun: FunId,
    args: BTreeMap<VarId, EventId>,
    /// The last call made by the machine's own code on the way here.
    via: Option<Span>,
}

struct Walker<'a> {
    prog: &'a Program,
    mid: MachineId,
    /// Variables that some statement assigns, so their value at a `send` is not the argument.
    assigned: &'a BTreeSet<VarId>,
    seen_calls: FxHashSet<Call>,
    seen_pures: BTreeSet<PureId>,
    pending: Vec<Call>,
    out: Effects,
}

/// Infers [`HirMachine::can_send`](crate::hir::HirMachine::can_send) for every machine, and
/// reports sends through helpers that a `sends` list does not allow.
pub fn infer_send_sets(prog: &mut Program, diag: &mut DiagnosticBag) -> Result<(), StrictAbort> {
    let assigned = assigned_vars(prog);
    for idx in 0..prog.machines.len() {
        if prog.machines[idx].is_monitor() {
            continue;
        }
        let mid = MachineId(idx as u32);
        let effects = machine_effects(prog, mid, &assigned);
        for u in &effects.undeclared_sends {
            let mut d = undeclared_send(prog, mid, u.event, u.span);
            if let Some(inner) = u.inner {
                d = d.with_secondary(inner, "the event is sent here");
            }
            diag.report(d)?;
        }
        let m = &mut prog.machines[idx];
        m.can_send = if effects.sends_unknown {
            m.sends.clone()
        } else {
            effects.sends.intersection(&m.sends).copied().collect()
        };
    }
    Ok(())
}

/// Reports each `send` of an event that its target takes in no state.
pub fn check_that_targets_take_events(
    prog: &Program,
    diag: &mut DiagnosticBag,
) -> Result<(), StrictAbort> {
    let assigned = assigned_vars(prog);
    let mut takes: BTreeMap<MachineId, BTreeSet<EventId>> = BTreeMap::new();
    let mut sends = BTreeSet::new();
    for m in &prog.machines {
        let effects = machine_effects(prog, m.id, &assigned);
        let mut taken = effects.receives;
        taken.extend(m.states.iter().flat_map(|s| s.handlers.keys()));
        // It takes its own `halt`, too.
        taken.insert(EVENT_HALT);
        takes.insert(m.id, taken);
        sends.extend(effects.directed_sends);
    }
    for s in sends
        .iter()
        .filter(|s| !takes[&s.target].contains(&s.event))
    {
        let target = &prog.machines[s.target.0 as usize];
        let event = &prog.events[s.event.0 as usize].name;
        let text = format!("'{}' takes '{event}' in none of its states", target.name);
        let mut d = Diagnostic::error(s.span, text)
            .with_code(codes::E_NEVER_TAKEN)
            .with_secondary(target.span, format!("'{}' is declared here", target.name))
            .with_help(format!(
                "handle '{event}' in '{}', or `ignore` it there",
                target.name
            ));
        if let Some(inner) = s.inner {
            d = d.with_secondary(inner, "the event is sent here");
        }
        diag.report(d)?;
    }
    Ok(())
}

/// The machine that `target` stands for, if its type says which kind it is.
fn machine_kind(target: &HirExpr) -> Option<MachineId> {
    match (&target.ty, &target.kind) {
        (PType::NamedMachine(m), _) => Some(*m),
        (_, HirExprKind::Cast { expr, .. }) => machine_kind(expr),
        _ => None,
    }
}

/// Warns about handlers that a monitor can never run: it neither observes nor raises the event.
pub fn check_monitor_handlers(prog: &Program, diag: &mut DiagnosticBag) {
    let assigned = assigned_vars(prog);
    for m in prog.machines.iter().filter(|m| m.is_monitor()) {
        let unobserved = |eid: &EventId| !m.observes.contains(eid);
        if !m.states.iter().any(|st| st.handlers.keys().any(unobserved)) {
            continue;
        }
        let effects = machine_effects(prog, m.id, &assigned);
        if effects.raises_unknown {
            continue;
        }
        for (eid, action) in m.states.iter().flat_map(|st| &st.handlers) {
            if unobserved(eid) && !effects.raises.contains(eid) {
                diag.warn(Diagnostic::warning(
                    action_span(action),
                    format!(
                        "spec '{}' handles event '{}' which is not in its observes set",
                        m.name, prog.events[eid.0 as usize].name
                    ),
                ));
            }
        }
    }
}

/// Global `param`s read by the machines that a run starting with `main` can create, and by the
/// monitors attached to the module or in `checks`. Each comes with a machine that reads it and the
/// place.
pub fn params_read(
    prog: &Program,
    main: Option<MachineId>,
    info: &ModuleInfo,
    checks: &[HirSpecUse],
) -> BTreeMap<VarId, (MachineId, Span)> {
    if prog.global_params.is_empty() {
        return BTreeMap::new();
    }
    let assigned = assigned_vars(prog);
    let mut reads = BTreeMap::new();
    let mut note = |mid: MachineId, effects: &Effects| {
        for (&vid, &span) in &effects.param_reads {
            reads.entry(vid).or_insert((mid, span));
        }
    };
    each_creatable(prog, main, info, &assigned, &mut note);
    for mon in (info.monitor_map.keys().copied()).chain(checks.iter().map(|used| used.spec)) {
        note(mon, &machine_effects(prog, mon, &assigned));
    }
    reads
}

/// The machines of a module that a run starting with `main` can create, and `main`.
pub fn creatable(
    prog: &Program,
    main: Option<MachineId>,
    info: &ModuleInfo,
) -> BTreeSet<InterfaceId> {
    each_creatable(prog, main, info, &assigned_vars(prog), &mut |_, _| {})
}

/// A `send` of an event to `old`, while `new` stands for it and takes this event in no state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Misfit {
    pub old: MachineId,
    pub new: MachineId,
    pub event: EventId,
}

/// What the machines that a run starting with `main` can create send to machines that cannot take
/// it, because they replace other ones. Each comes with a sender and the place.
pub fn misfits(
    prog: &Program,
    main: Option<MachineId>,
    info: &ModuleInfo,
) -> BTreeMap<Misfit, (MachineId, Span)> {
    let replaced = info.interface_def.iter().filter_map(|(iid, &new)| {
        let old = prog.interfaces[iid.0 as usize].implicit_machine?;
        (old != new).then(|| (old, (new, taken_events(prog, new))))
    });
    let replaced: BTreeMap<MachineId, (MachineId, BTreeSet<EventId>)> = replaced.collect();
    let mut found = BTreeMap::new();
    // Most tests replace nothing.
    if replaced.is_empty() {
        return found;
    }
    let mut note = |sender: MachineId, effects: &Effects| {
        for send in &effects.directed_sends {
            let (old, event) = (send.target, send.event);
            if let Some((new, takes)) = replaced.get(&old)
                && event != EVENT_HALT
                && !takes.contains(&event)
            {
                let new = *new;
                let misfit = Misfit { old, new, event };
                found.entry(misfit).or_insert((sender, send.span));
            }
        }
    };
    each_creatable(prog, main, info, &assigned_vars(prog), &mut note);
    found
}

fn each_creatable(
    prog: &Program,
    main: Option<MachineId>,
    info: &ModuleInfo,
    assigned: &BTreeSet<VarId>,
    visit: &mut dyn FnMut(MachineId, &Effects),
) -> BTreeSet<InterfaceId> {
    let mut pending: Vec<InterfaceId> = info
        .interface_def
        .iter()
        .filter(|&(_, &mid)| Some(mid) == main)
        .map(|(&iid, _)| iid)
        .collect();
    let mut seen: BTreeSet<InterfaceId> = pending.iter().copied().collect();
    while let Some(iid) = pending.pop() {
        let Some(&mid) = info.interface_def.get(&iid) else {
            continue;
        };
        let effects = machine_effects(prog, mid, assigned);
        visit(mid, &effects);
        let links = info.link_map.get(&iid);
        for &created in effects.creates.keys() {
            let bound = links
                .and_then(|l| l.get(&created))
                .copied()
                .unwrap_or(created);
            if seen.insert(bound) {
                pending.push(bound);
            }
        }
    }
    seen
}

/// A place in the code of machine `mid` that creates `created`.
pub fn creation_site(prog: &Program, mid: MachineId, created: InterfaceId) -> Option<Span> {
    let effects = machine_effects(prog, mid, &assigned_vars(prog));
    effects.creates.get(&created).copied()
}

/// The events that a machine takes from its buffer in some state: with a handler, `defer`, `ignore`
/// or `receive`.
pub fn taken_events(prog: &Program, mid: MachineId) -> BTreeSet<EventId> {
    let mut taken = machine_effects(prog, mid, &assigned_vars(prog)).receives;
    for state in &prog.machines[mid.0 as usize].states {
        taken.extend(state.handlers.keys());
    }
    taken
}

/// The `pure` functions and constants that the model leaves open.
pub struct OpenNames {
    /// Each with who uses it, in words, and one place.
    pub used: BTreeMap<PureId, (String, Span)>,
    /// What the driver defines.
    pub defined: BTreeMap<PureId, Span>,
    /// What another machine or a spec defines, which is an error when it runs.
    pub misplaced: Vec<(MachineId, PureId, Span)>,
}

/// The open names in the machines that a run of the test can create, and in the specs that it
/// checks.
pub fn open_names(prog: &Program, test: &HirTestDecl) -> OpenNames {
    let mut names = OpenNames {
        used: BTreeMap::new(),
        defined: BTreeMap::new(),
        misplaced: Vec::new(),
    };
    let Some(info) = &test.info else {
        return names;
    };
    let assigned = assigned_vars(prog);
    let mut note = |mid: MachineId, effects: &Effects| {
        for (&pure, &span) in &effects.open_names {
            let who = || format!("'{}'", prog.machines[mid.0 as usize].name);
            names.used.entry(pure).or_insert_with(|| (who(), span));
        }
        if Some(mid) == test.main {
            names.defined.extend(&effects.defines);
        } else {
            let defines = effects.defines.iter();
            (names.misplaced).extend(defines.map(|(&pure, &span)| (mid, pure, span)));
        }
    };
    each_creatable(prog, test.main, info, &assigned, &mut note);
    for used in &test.checks {
        note(used.spec, &machine_effects(prog, used.spec, &assigned));
    }
    names
}

/// The open names that a function of a test uses, each with one place.
pub fn open_names_in(prog: &Program, fun: FunId) -> BTreeMap<PureId, Span> {
    // Code in a test does not send, so it does not matter which machine it belongs to.
    effects_of(prog, MachineId(0), &assigned_vars(prog), [fun]).open_names
}

/// The open names that a spec uses when it starts, each with one place. A `goto` belongs to the
/// start; what a `raise` runs there is left to the run.
pub fn open_names_at_start(prog: &Program, spec: MachineId) -> BTreeMap<PureId, Span> {
    let spec = &prog.machines[spec.0 as usize];
    let assigned = assigned_vars(prog);
    let mut names = BTreeMap::new();
    let mut seen = BTreeSet::new();
    let mut pending: Vec<StateId> = spec.start_state.into_iter().collect();
    while let Some(id) = pending.pop() {
        if !seen.insert(id) {
            continue;
        }
        let state = &spec.states[id.0 as usize];
        let entry = effects_of(prog, spec.id, &assigned, state.entry);
        let exit = state.exit.filter(|_| !entry.gotos.is_empty());
        names.extend(entry.open_names);
        names.extend(effects_of(prog, spec.id, &assigned, exit).open_names);
        pending.extend(entry.gotos);
    }
    names
}

fn machine_effects(prog: &Program, mid: MachineId, assigned: &BTreeSet<VarId>) -> Effects {
    let states = &prog.machines[mid.0 as usize].states;
    effects_of(prog, mid, assigned, states.iter().flat_map(|st| st.code()))
}

fn effects_of(
    prog: &Program,
    mid: MachineId,
    assigned: &BTreeSet<VarId>,
    code: impl IntoIterator<Item = FunId>,
) -> Effects {
    let mut walker = Walker {
        prog,
        mid,
        assigned,
        seen_calls: FxHashSet::default(),
        seen_pures: BTreeSet::new(),
        pending: Vec::new(),
        out: Effects::default(),
    };
    for fun in code {
        walker.call(Call {
            fun,
            args: BTreeMap::new(),
            via: None,
        });
    }
    while let Some(call) = walker.pending.pop() {
        walker.function(&call);
    }
    walker.out
}

/// All variables that are the target of an assignment or the variable of a `foreach`.
pub(crate) fn assigned_vars(prog: &Program) -> BTreeSet<VarId> {
    fn root(lv: &HirLValue) -> Option<VarId> {
        match &lv.kind {
            HirLValueKind::Var(vid) => Some(*vid),
            HirLValueKind::NamedField(base, _, _)
            | HirLValueKind::TupleIndex(base, _)
            | HirLValueKind::Index(base, _) => root(base),
            HirLValueKind::Error => None,
        }
    }
    fn stmt(s: &HirStmt, out: &mut BTreeSet<VarId>) {
        match s {
            HirStmt::Assign { lhs, .. }
            | HirStmt::Insert { lhs, .. }
            | HirStmt::Add { lhs, .. }
            | HirStmt::Remove { lhs, .. } => out.extend(root(lhs)),
            HirStmt::Foreach { item, body, .. } => {
                out.insert(*item);
                stmt(body, out);
            }
            HirStmt::While { body, .. } => stmt(body, out),
            HirStmt::Block(stmts, _) => stmts.iter().for_each(|s| stmt(s, out)),
            HirStmt::If {
                then_branch,
                else_branch,
                ..
            } => {
                stmt(then_branch, out);
                if let Some(eb) = else_branch {
                    stmt(eb, out);
                }
            }
            _ => {}
        }
    }
    let mut out = BTreeSet::new();
    for f in &prog.funs {
        f.body.iter().for_each(|s| stmt(s, &mut out));
    }
    out
}

impl Walker<'_> {
    fn call(&mut self, call: Call) {
        if self.seen_calls.insert(call.clone()) {
            self.pending.push(call);
        }
    }

    fn function(&mut self, call: &Call) {
        let prog = self.prog;
        let f = &prog.funs[call.fun.0 as usize];
        // Foreign code cannot send. What it may create is declared.
        if let Some(created) = f.declared_creates {
            self.out.creates.entry(created).or_insert(f.span);
        }
        self.stmts(&f.body, call);
    }

    fn in_own_code(&self, call: &Call) -> bool {
        self.prog.funs[call.fun.0 as usize].owner == Some(self.mid)
    }

    /// The event that `expr` stands for in this call, if it is the same in every run.
    fn known_event(&self, expr: &HirExpr, call: &Call) -> Option<EventId> {
        match &expr.kind {
            HirExprKind::EventRef(eid) => Some(*eid),
            HirExprKind::Var(vid) => call.args.get(vid).copied(),
            HirExprKind::Cast { expr, .. } => self.known_event(expr, call),
            _ => None,
        }
    }

    fn enter_call(&mut self, fun: FunId, args: &[HirExpr], span: Span, call: &Call) {
        let prog = self.prog;
        let args = prog.funs[fun.0 as usize]
            .params
            .iter()
            .zip(args)
            .filter(|(vid, _)| !self.assigned.contains(vid))
            .filter_map(|(&vid, a)| self.known_event(a, call).map(|eid| (vid, eid)))
            .collect();
        let via = if self.in_own_code(call) {
            Some(span)
        } else {
            call.via
        };
        self.call(Call { fun, args, via });
    }

    /// Records a `send` or `announce` of `event`.
    fn emit(&mut self, event: &HirExpr, span: Span, call: &Call) {
        let Some(eid) = self.known_event(event, call) else {
            self.out.sends_unknown = true;
            return;
        };
        self.out.sends.insert(eid);
        let m = &self.prog.machines[self.mid.0 as usize];
        // The type checker has already reported a constant in the machine's own functions.
        let reported = matches!(event.kind, HirExprKind::EventRef(_)) && self.in_own_code(call);
        if !m.has_explicit_sends || m.sends.contains(&eid) || eid == EVENT_HALT || reported {
            return;
        }
        let at = call.via.unwrap_or(span);
        if (self.out.undeclared_sends.iter()).any(|u| u.event == eid && u.span == at) {
            return;
        }
        self.out.undeclared_sends.push(UndeclaredSend {
            event: eid,
            span: at,
            inner: call.via.map(|_| span),
        });
    }

    fn stmts(&mut self, stmts: &[HirStmt], call: &Call) {
        for s in stmts {
            self.stmt(s, call);
        }
    }

    fn stmt(&mut self, stmt: &HirStmt, call: &Call) {
        match stmt {
            HirStmt::Block(stmts, _) => self.stmts(stmts, call),
            HirStmt::Define(d) => {
                self.out.defines.entry(d.pure).or_insert(d.span);
                self.call(Call {
                    fun: d.fun,
                    args: BTreeMap::new(),
                    via: None,
                });
            }
            HirStmt::Assert { cond, msg, .. } | HirStmt::Assume { cond, msg, .. } => {
                self.expr(cond, call);
                self.exprs(msg, call);
            }
            HirStmt::Print { msg, .. } => self.expr(msg, call),
            HirStmt::Return { value, .. } => self.exprs(value, call),
            HirStmt::Assign { lhs, rhs, .. } => {
                self.lvalue(lhs, call);
                self.expr(rhs, call);
            }
            HirStmt::Insert {
                lhs, index, value, ..
            } => {
                self.lvalue(lhs, call);
                self.exprs([index, value], call);
            }
            HirStmt::Add { lhs, value: e, .. } | HirStmt::Remove { lhs, key: e, .. } => {
                self.lvalue(lhs, call);
                self.expr(e, call);
            }
            // Loop invariants are only for proofs: they do not run.
            HirStmt::While { cond, body, .. } => {
                self.expr(cond, call);
                self.stmt(body, call);
            }
            HirStmt::Foreach {
                collection, body, ..
            } => {
                self.expr(collection, call);
                self.stmt(body, call);
            }
            HirStmt::If {
                cond,
                then_branch,
                else_branch,
                ..
            } => {
                self.expr(cond, call);
                self.stmt(then_branch, call);
                if let Some(eb) = else_branch {
                    self.stmt(eb, call);
                }
            }
            HirStmt::Ctor {
                interface,
                args,
                span,
            } => {
                self.out.creates.entry(*interface).or_insert(*span);
                self.exprs(args, call);
            }
            HirStmt::FunCall { fun, args, span } => {
                self.exprs(args, call);
                self.enter_call(*fun, args, *span, call);
            }
            HirStmt::Raise { event, args, .. } => {
                self.expr(event, call);
                self.exprs(args, call);
                match self.known_event(event, call) {
                    Some(eid) => _ = self.out.raises.insert(eid),
                    None => self.out.raises_unknown = true,
                }
            }
            HirStmt::Send {
                target,
                event,
                args,
                span,
                is_ghost,
            } => {
                self.exprs([target, event], call);
                self.exprs(args, call);
                self.emit(event, *span, call);
                // A proof does not ask a machine to handle a ghost message.
                if !is_ghost
                    && let Some(target) = machine_kind(target)
                    && let Some(event) = self.known_event(event, call)
                {
                    self.out.directed_sends.insert(DirectedSend {
                        span: call.via.unwrap_or(*span),
                        inner: call.via.map(|_| *span),
                        target,
                        event,
                    });
                }
            }
            HirStmt::Announce {
                event, args, span, ..
            } => {
                self.expr(event, call);
                self.exprs(args, call);
                self.emit(event, *span, call);
            }
            HirStmt::Goto { target, args, .. } => {
                self.exprs(args, call);
                self.out.gotos.insert(*target);
            }
            // A case is a function of its own, but it sees the parameters around it.
            HirStmt::Receive { cases, .. } => {
                let prog = self.prog;
                for c in cases {
                    self.out.receives.extend(&c.events);
                    self.stmts(&prog.funs[c.handler.0 as usize].body, call);
                }
            }
            HirStmt::Break(_) | HirStmt::Continue(_) | HirStmt::Empty(_) | HirStmt::Error(_) => {}
        }
    }

    fn lvalue(&mut self, lv: &HirLValue, call: &Call) {
        match &lv.kind {
            HirLValueKind::NamedField(base, _, _) | HirLValueKind::TupleIndex(base, _) => {
                self.lvalue(base, call);
            }
            HirLValueKind::Index(base, index) => {
                self.lvalue(base, call);
                self.expr(index, call);
            }
            HirLValueKind::Var(_) | HirLValueKind::Error => {}
        }
    }

    fn exprs<'e>(&mut self, exprs: impl IntoIterator<Item = &'e HirExpr>, call: &Call) {
        for e in exprs {
            self.expr(e, call);
        }
    }

    fn expr(&mut self, expr: &HirExpr, call: &Call) {
        // Only proofs evaluate these.
        if matches!(
            expr.kind,
            HirExprKind::MachineFieldAccess { .. }
                | HirExprKind::EventPayloadAccess { .. }
                | HirExprKind::Is { .. }
                | HirExprKind::Targets { .. }
                | HirExprKind::SentBy { .. }
                | HirExprKind::Inflight(_)
                | HirExprKind::Sent(_)
                | HirExprKind::Received(_)
                | HirExprKind::Unsent(_)
                | HirExprKind::StateOf(_)
                | HirExprKind::NewSends { .. }
                | HirExprKind::Quant { .. }
        ) {
            return;
        }
        self.exprs(expr.children(), call);
        match &expr.kind {
            HirExprKind::Var(vid) => {
                if self.prog.vars[vid.0 as usize].role == VarRole::GlobalParam {
                    self.out.param_reads.entry(*vid).or_insert(expr.span);
                }
            }
            HirExprKind::Call { fun, args } => self.enter_call(*fun, args, expr.span, call),
            HirExprKind::PureCall { pure, .. } => {
                let f = &self.prog.pures[pure.0 as usize];
                if f.is_open {
                    self.out.open_names.entry(*pure).or_insert(expr.span);
                }
                if let Some(body) = &f.body
                    && self.seen_pures.insert(*pure)
                {
                    self.expr(body, call);
                }
            }
            HirExprKind::New { interface, .. } => {
                self.out.creates.entry(*interface).or_insert(expr.span);
            }
            _ => {}
        }
    }
}
