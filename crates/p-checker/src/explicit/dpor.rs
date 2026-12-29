//! Receiver-FIFO Actor DPOR (Source Sets & Sleep Sets + Sound Local-Actor Ample Sets)
//! (Specialist `W3-A2`).
//!
//! Provides:
//! - [`are_independent`]: sound receiver-FIFO actor independence relation over [`TransitionMeta`].
//! - [`ActorDporReduction`]: implements [`Reduction`] for [`crate::explicit::engine::ExplicitEngine`]
//!   using statically verified, locally-acyclic ample sets (`Peled C0–C3`) plus dynamic transition
//!   dependence tracking.
//! - [`run_source_set_dpor`]: full dynamic Source-Set / Sleep-Set DPOR (Flanagan-Godefroid /
//!   Abdulla et al.) directly over `p_vm::runtime::Runtime`, exploring exact Mazurkiewicz trace
//!   equivalence classes with cycle cutoff and zero missed safety/deadlock bugs.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use p_ir::CoreProgram;
use p_span::SourceMap;
use p_vm::code::{
    CODE_EVENT_HALT, CODE_EVENT_NULL, Code, CodeConst, FuncId, Instr, Reg, StateActionCode,
};
use p_vm::runtime::{Runtime, RuntimeConfig};
use p_vm::{ActionKind, ForeignRegistry, MachineInstanceId, StepAction, TransitionMeta, VmStepper};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::bugfinding::CheckOutcome;
use crate::explicit::engine::{
    StateKey, StateKeyer, apply_expect_bug, check_blocking_lints_early, runtime_config_for,
};
use crate::explicit::liveness::action_actor;
use crate::explicit::{ExplicitConfig, ExplicitOutcome, ExplicitStats, Reduction};
use crate::quality::coverage::CoverageAggregator;
use crate::quality::lint::run_lints;
use crate::quality::shrink::{DEFAULT_MAX_SHRINK_REPLAYS, classify_vm_error, shrink_bug_trace};
use crate::quality::trace_convert::{
    find_deadlocked_machine_info, find_hot_monitor_info, format_vm_error, replay_for_bug_report,
};
use crate::report::{
    BugCategory, BugSummary, CHECK_SCHEMA_VERSION, CheckReport, CoverageSummary, ExecutionTrace,
};

/// Receiver-FIFO actor independence relation over [`TransitionMeta`].
///
/// Two transitions `a` and `b` are independent iff they belong to distinct actors and satisfy:
/// 1. Neither reads/mutates shared `spec`/`scenario` monitors (`!reads_shared_spec`),
/// 2. Neither targets the same receiver queue (`sends` have disjoint receiver sets),
/// 3. Neither sends to the other's actor (prevents `on null`, `receive`, `halt`, and queue-bound races),
/// 4. Neither creates the other's actor, sends to a child created by the other, or concurrently
///    creates machines (which share `next_instance_id`) via either `ActionKind::Create` or
///    `TransitionMeta::created`.
pub fn are_independent(a: &TransitionMeta, b: &TransitionMeta) -> bool {
    if a.actor == b.actor {
        return false;
    }
    if a.reads_shared_spec || b.reads_shared_spec {
        return false;
    }

    let a_creates = matches!(a.kind, ActionKind::Create { .. }) || !a.created.is_empty();
    let b_creates = matches!(b.kind, ActionKind::Create { .. }) || !b.created.is_empty();
    if a_creates && b_creates {
        return false;
    }

    if let ActionKind::Create { child } = a.kind
        && (child == b.actor || b.sends.iter().any(|s| s.receiver == child))
    {
        return false;
    }
    for &child in &a.created {
        if child == b.actor || b.sends.iter().any(|s| s.receiver == child) {
            return false;
        }
    }
    if let ActionKind::Create { child } = b.kind
        && (child == a.actor || a.sends.iter().any(|s| s.receiver == child))
    {
        return false;
    }
    for &child in &b.created {
        if child == a.actor || a.sends.iter().any(|s| s.receiver == child) {
            return false;
        }
    }

    for sa in &a.sends {
        if sa.receiver == b.actor {
            return false;
        }
        if b.sends.iter().any(|sb| sb.receiver == sa.receiver) {
            return false;
        }
    }
    for sb in &b.sends {
        if sb.receiver == a.actor {
            return false;
        }
    }

    true
}

/// Static independence and acyclicity summary for a single [`p_vm::code::CodeMachine`].
#[derive(Debug, Clone, Default)]
struct MachineStaticInfo {
    has_create: bool,
    has_announce: bool,
    has_assume: bool,
    has_null_handler: bool,
    has_halt: bool,
    sends_to_other: bool,
    sends_to_self: bool,
    sends_monitored_event: bool,
    is_locally_acyclic: bool,
}

impl MachineStaticInfo {
    /// Strictly local, acyclic, no-send actor (cannot conflict with any other actor when
    /// no queue overflow bound is active).
    fn is_purely_local_no_send(&self) -> bool {
        !self.has_create
            && !self.has_announce
            && !self.has_assume
            && !self.has_null_handler
            && !self.has_halt
            && !self.sends_to_other
            && !self.sends_to_self
            && !self.sends_monitored_event
            && self.is_locally_acyclic
    }

    /// Isolated, acyclic actor that only ever sends to `this` (never sends to another actor,
    /// never touches monitors, never creates/assumes/halts/runs `on null`).
    fn is_isolated_self_send_only(&self) -> bool {
        !self.has_create
            && !self.has_announce
            && !self.has_assume
            && !self.has_null_handler
            && !self.has_halt
            && !self.sends_to_other
            && !self.sends_monitored_event
            && self.is_locally_acyclic
    }
}

/// Plan-level static ample-set eligibility profile derived from `Code`.
#[derive(Debug, Clone, Default)]
struct PlanDporProfile {
    main_actor_id: Option<MachineInstanceId>,
    all_non_main_purely_local_no_send: bool,
    all_non_main_isolated: bool,
}

/// Per-state DFS frame maintained 1:1 with `engine.rs` `select_actions`/`on_transition`/`on_backtrack`.
#[derive(Debug, Clone)]
struct DporFrame {
    state_hash: u128,
    explored_metas: Vec<(StepAction, TransitionMeta)>,
}

/// Sound Receiver-FIFO Actor DPOR reduction implementing [`Reduction`] for `ExplicitEngine`.
///
/// Uses statically verified, locally-acyclic actor ample sets (satisfying Peled's C0–C3
/// conditions, compatible with both `StateKeyMode::Hash128` and `StateKeyMode::ExactBytes`
/// visited-state caching) while dynamically tracking `are_independent` statistics over
/// explored sibling transitions.
#[derive(Debug)]
pub struct ActorDporReduction {
    _code: Arc<Code>,
    profile: PlanDporProfile,
    has_queue_bound: bool,
    stack: Vec<DporFrame>,
    pruned_actions: usize,
    observed_independent_pairs: usize,
    observed_dependent_pairs: usize,
}

impl ActorDporReduction {
    /// Creates a new [`ActorDporReduction`] analyzing plan `0` of `code`.
    pub fn new(code: Arc<Code>) -> Self {
        Self::for_plan(code, 0)
    }

    /// Creates a new [`ActorDporReduction`] analyzing a specific `plan_idx` of `code`.
    pub fn for_plan(code: Arc<Code>, plan_idx: usize) -> Self {
        let profile = analyze_plan_profile(&code, plan_idx);
        Self {
            _code: code,
            profile,
            has_queue_bound: false,
            stack: Vec::new(),
            pruned_actions: 0,
            observed_independent_pairs: 0,
            observed_dependent_pairs: 0,
        }
    }

    /// Configures whether the runtime enforces a finite `max_queue_size` bound (conservatively
    /// disables dequeuing ahead of a concurrent sender when `true`).
    pub fn with_queue_bound(mut self, has_queue_bound: bool) -> Self {
        self.has_queue_bound = has_queue_bound;
        self
    }

    /// Number of independent sibling transition pairs observed via [`are_independent`].
    #[inline]
    pub fn observed_independent_pairs(&self) -> usize {
        self.observed_independent_pairs
    }

    /// Number of dependent sibling transition pairs observed via [`are_independent`].
    #[inline]
    pub fn observed_dependent_pairs(&self) -> usize {
        self.observed_dependent_pairs
    }
}

impl Reduction for ActorDporReduction {
    fn select_actions(&mut self, state_hash: u128, enabled: &[StepAction]) -> Vec<StepAction> {
        let mut distinct_actors: Vec<MachineInstanceId> = Vec::new();
        for &act in enabled {
            let actor = action_actor(act);
            if !distinct_actors.contains(&actor) {
                distinct_actors.push(actor);
            }
        }

        let selected = if distinct_actors.len() <= 1 {
            enabled.to_vec()
        } else {
            let main_enabled = self
                .profile
                .main_actor_id
                .is_some_and(|mid| distinct_actors.contains(&mid));

            let chosen_actor = if !main_enabled && self.profile.all_non_main_isolated {
                // Every enabled actor is a non-main isolated, locally-acyclic actor;
                // `main` is quiescent and cannot be re-enabled by any non-main actor.
                Some(distinct_actors[0])
            } else if !self.has_queue_bound && self.profile.all_non_main_purely_local_no_send {
                // Pick any non-main actor that never sends (not even to `this`) and is acyclic.
                distinct_actors
                    .iter()
                    .copied()
                    .find(|&a| Some(a) != self.profile.main_actor_id)
            } else {
                None
            };

            if let Some(target_actor) = chosen_actor {
                let subset: Vec<StepAction> = enabled
                    .iter()
                    .copied()
                    .filter(|&a| action_actor(a) == target_actor)
                    .collect();
                self.pruned_actions += enabled.len().saturating_sub(subset.len());
                subset
            } else {
                enabled.to_vec()
            }
        };

        self.stack.push(DporFrame {
            state_hash,
            explored_metas: Vec::new(),
        });

        selected
    }

    fn on_transition(&mut self, state_hash: u128, action: StepAction, meta: &TransitionMeta) {
        if let Some(frame) = self.stack.last_mut()
            && frame.state_hash == state_hash
        {
            for (_, prev_meta) in &frame.explored_metas {
                if are_independent(prev_meta, meta) {
                    self.observed_independent_pairs += 1;
                } else {
                    self.observed_dependent_pairs += 1;
                }
            }
            frame.explored_metas.push((action, meta.clone()));
        }
    }

    fn on_backtrack(&mut self, state_hash: u128) {
        if let Some(top) = self.stack.last()
            && top.state_hash == state_hash
        {
            self.stack.pop();
        }
    }

    fn reset(&mut self) {
        self.stack.clear();
    }

    fn pruned_count(&self) -> usize {
        self.pruned_actions
    }
}

// ---------------------------------------------------------------------------
// Static bytecode analysis for sound ample-set eligibility
// ---------------------------------------------------------------------------

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
enum RegProv {
    Unwritten,
    This,
    ConstEvent(u32),
    Unknown,
}

fn join_prov(a: RegProv, b: RegProv) -> RegProv {
    match (a, b) {
        (RegProv::Unwritten, x) | (x, RegProv::Unwritten) => x,
        (x, y) if x == y => x,
        _ => RegProv::Unknown,
    }
}

fn join_prov_vec(dst: &mut [RegProv], incoming: &[RegProv]) -> bool {
    let mut changed = false;
    for (d, &inc) in dst.iter_mut().zip(incoming.iter()) {
        let next = join_prov(*d, inc);
        if next != *d {
            *d = next;
            changed = true;
        }
    }
    changed
}

/// Computes exact per-PC forward dataflow register provenance (`state_at_pc[pc][reg]`).
fn analyze_reg_provenance(code: &Code, fun_idx: usize) -> Vec<Vec<RegProv>> {
    let fun = &code.funs[fun_idx];
    let len = fun.instructions.len();
    let nregs = fun.num_regs as usize;
    if len == 0 {
        return Vec::new();
    }

    let mut state_at_pc = vec![vec![RegProv::Unwritten; nregs]; len];
    let mut visited = vec![false; len];
    for slot in state_at_pc[0].iter_mut().take(fun.num_params as usize) {
        *slot = RegProv::Unknown;
    }

    let mut queue = VecDeque::new();
    visited[0] = true;
    queue.push_back(0usize);

    let set_reg = |regs: &mut [RegProv], r: Reg, v: RegProv| {
        if let Some(slot) = regs.get_mut(r as usize) {
            *slot = v;
        }
    };

    while let Some(pc) = queue.pop_front() {
        let mut out = state_at_pc[pc].clone();
        let instr = &fun.instructions[pc];

        match *instr {
            Instr::LoadThis(dst) => set_reg(&mut out, dst, RegProv::This),
            Instr::LoadConst(dst, cidx) => {
                let kind = match code.consts.get(cidx as usize) {
                    Some(CodeConst::Event(ev_id)) => RegProv::ConstEvent(*ev_id),
                    _ => RegProv::Unknown,
                };
                set_reg(&mut out, dst, kind);
            }
            Instr::Move(dst, src) | Instr::CastAs(dst, src, _) | Instr::CoerceTo(dst, src, _) => {
                let propagated = match out.get(src as usize).copied().unwrap_or(RegProv::Unknown) {
                    RegProv::This => RegProv::This,
                    RegProv::ConstEvent(e) => RegProv::ConstEvent(e),
                    RegProv::Unwritten | RegProv::Unknown => RegProv::Unknown,
                };
                set_reg(&mut out, dst, propagated);
            }
            Instr::LoadDefault(dst, _)
            | Instr::LoadField(dst, _)
            | Instr::LoadParam(dst, _)
            | Instr::Neg(dst, _)
            | Instr::Not(dst, _)
            | Instr::Add(dst, _, _)
            | Instr::Sub(dst, _, _)
            | Instr::Mul(dst, _, _)
            | Instr::Div(dst, _, _)
            | Instr::Mod(dst, _, _)
            | Instr::Lt(dst, _, _)
            | Instr::Le(dst, _, _)
            | Instr::Gt(dst, _, _)
            | Instr::Ge(dst, _, _)
            | Instr::Eq(dst, _, _)
            | Instr::Ne(dst, _, _)
            | Instr::In(dst, _, _)
            | Instr::MakeTuple(dst, _, _)
            | Instr::MakeNamedTuple { dst, .. }
            | Instr::TupleGet(dst, _, _)
            | Instr::IndexGet(dst, _, _)
            | Instr::Keys(dst, _)
            | Instr::Values(dst, _)
            | Instr::Sizeof(dst, _)
            | Instr::Format(dst, _, _, _)
            | Instr::Call(dst, _, _, _)
            | Instr::Create(dst, _, _)
            | Instr::Nondet(dst, _)
            | Instr::Choose(dst, _) => set_reg(&mut out, dst, RegProv::Unknown),
            Instr::Receive(ref cases) => {
                for c in cases {
                    let target = c.target_pc as usize;
                    if target < len {
                        let mut case_out = out.clone();
                        if let Some(r) = c.payload_reg {
                            set_reg(&mut case_out, r, RegProv::Unknown);
                        }
                        let changed = join_prov_vec(&mut state_at_pc[target], &case_out);
                        if !visited[target] || changed {
                            visited[target] = true;
                            queue.push_back(target);
                        }
                    }
                }
                continue;
            }
            Instr::StoreField(_, _)
            | Instr::TupleSet(_, _, _)
            | Instr::IndexSet(_, _, _)
            | Instr::SeqInsert(_, _, _)
            | Instr::SetAdd(_, _)
            | Instr::MapInsert(_, _, _)
            | Instr::Remove(_, _)
            | Instr::Jump(_)
            | Instr::JumpIfFalse(_, _)
            | Instr::JumpIfTrue(_, _)
            | Instr::Return(_)
            | Instr::Send(_, _, _)
            | Instr::Announce(_, _)
            | Instr::Raise(_, _)
            | Instr::Goto(_, _)
            | Instr::Assert(_, _)
            | Instr::Assume(_, _)
            | Instr::Print(_) => {}
        }

        let mut push_succ = |target: usize, next_state: &[RegProv]| {
            if target < len {
                let changed = join_prov_vec(&mut state_at_pc[target], next_state);
                if !visited[target] || changed {
                    visited[target] = true;
                    queue.push_back(target);
                }
            }
        };

        match *instr {
            Instr::Return(_) | Instr::Goto(_, _) | Instr::Raise(_, _) => {}
            Instr::Jump(t) => push_succ(t as usize, &out),
            Instr::JumpIfFalse(_, t) | Instr::JumpIfTrue(_, t) => {
                push_succ(t as usize, &out);
                push_succ(pc + 1, &out);
            }
            _ => push_succ(pc + 1, &out),
        }
    }

    state_at_pc
}

fn collect_reachable_funs(code: &Code, roots: &[FuncId]) -> FxHashSet<FuncId> {
    let mut visited = FxHashSet::default();
    let mut worklist: Vec<FuncId> = Vec::new();
    for &fid in roots {
        if visited.insert(fid) {
            worklist.push(fid);
        }
    }
    while let Some(fid) = worklist.pop() {
        let Some(fun) = code.funs.get(fid as usize) else {
            continue;
        };
        for instr in &fun.instructions {
            if let Instr::Call(_, callee, _, _) = *instr
                && visited.insert(callee)
            {
                worklist.push(callee);
            }
        }
    }
    visited
}

fn collect_machine_root_funs(code: &Code, machine_id: u32) -> Vec<FuncId> {
    let mut roots = Vec::new();
    let Some(mdef) = code.machines.get(machine_id as usize) else {
        return roots;
    };
    for st in &mdef.states {
        if let Some(f) = st.entry {
            roots.push(f);
        }
        if let Some(f) = st.exit {
            roots.push(f);
        }
        for act in st.handlers.values() {
            match *act {
                StateActionCode::Do { handler } => roots.push(handler),
                StateActionCode::Goto {
                    transition_fn: Some(tf),
                    ..
                } => roots.push(tf),
                StateActionCode::Defer
                | StateActionCode::Ignore
                | StateActionCode::Goto {
                    transition_fn: None,
                    ..
                } => {}
            }
        }
    }
    roots
}

fn has_nondet_in_loop(code: &Code, fun_idx: usize, fun_has_nondet: &[bool]) -> bool {
    let fun = &code.funs[fun_idx];
    for (pc, instr) in fun.instructions.iter().enumerate() {
        let back_target = match *instr {
            Instr::Jump(t) | Instr::JumpIfFalse(_, t) | Instr::JumpIfTrue(_, t)
                if (t as usize) <= pc =>
            {
                Some(t as usize)
            }
            _ => None,
        };
        if let Some(start) = back_target {
            for body_instr in &fun.instructions[start..=pc] {
                match *body_instr {
                    Instr::Choose(_, _) | Instr::Nondet(_, _) => return true,
                    Instr::Call(_, callee, _, _)
                        if fun_has_nondet.get(callee as usize).copied().unwrap_or(true) =>
                    {
                        return true;
                    }
                    _ => {}
                }
            }
        }
    }
    false
}

fn has_nondet_in_call_cycle(
    code: &Code,
    reachable: &FxHashSet<FuncId>,
    fun_has_nondet: &[bool],
) -> bool {
    for &start_fid in reachable {
        if !fun_has_nondet
            .get(start_fid as usize)
            .copied()
            .unwrap_or(false)
        {
            continue;
        }
        // Check if `start_fid` can reach itself via 1+ `Instr::Call` edges.
        let mut seen = FxHashSet::default();
        let mut work = Vec::new();
        if let Some(fun) = code.funs.get(start_fid as usize) {
            for instr in &fun.instructions {
                if let Instr::Call(_, callee, _, _) = *instr {
                    if callee == start_fid {
                        return true;
                    }
                    if seen.insert(callee) {
                        work.push(callee);
                    }
                }
            }
        }
        while let Some(fid) = work.pop() {
            let Some(fun) = code.funs.get(fid as usize) else {
                continue;
            };
            for instr in &fun.instructions {
                if let Instr::Call(_, callee, _, _) = *instr {
                    if callee == start_fid {
                        return true;
                    }
                    if seen.insert(callee) {
                        work.push(callee);
                    }
                }
            }
        }
    }
    false
}

fn is_graph_acyclic(adj: &[Vec<usize>]) -> bool {
    // 0 = unvisited, 1 = on current DFS path, 2 = finished
    let mut color = vec![0u8; adj.len()];
    for start in 0..adj.len() {
        if color[start] != 0 {
            continue;
        }
        let mut stack: Vec<(usize, usize)> = vec![(start, 0)];
        color[start] = 1;
        while let Some((u, idx)) = stack.last_mut() {
            let u = *u;
            if *idx < adj[u].len() {
                let v = adj[u][*idx];
                *idx += 1;
                if color[v] == 1 {
                    return false;
                }
                if color[v] == 0 {
                    color[v] = 1;
                    stack.push((v, 0));
                }
            } else {
                color[u] = 2;
                stack.pop();
            }
        }
    }
    true
}

fn analyze_machine_static(
    code: &Code,
    machine_id: u32,
    observed_events: &FxHashSet<u32>,
    reg_provs: &[Vec<Vec<RegProv>>],
    fun_has_nondet: &[bool],
) -> MachineStaticInfo {
    let mut info = MachineStaticInfo::default();
    let Some(mdef) = code.machines.get(machine_id as usize) else {
        return info;
    };

    for st in &mdef.states {
        if matches!(
            st.handlers.get(&CODE_EVENT_NULL),
            Some(StateActionCode::Do { .. } | StateActionCode::Goto { .. })
        ) {
            info.has_null_handler = true;
        }
    }

    let roots = collect_machine_root_funs(code, machine_id);
    let reachable = collect_reachable_funs(code, &roots);

    let mut has_nondet_loop = has_nondet_in_call_cycle(code, &reachable, fun_has_nondet);
    for &fid in &reachable {
        let Some(fun) = code.funs.get(fid as usize) else {
            continue;
        };
        let prov_by_pc = &reg_provs[fid as usize];
        if has_nondet_in_loop(code, fid as usize, fun_has_nondet) {
            has_nondet_loop = true;
        }
        for (pc, instr) in fun.instructions.iter().enumerate() {
            let prov = &prov_by_pc[pc];
            match *instr {
                Instr::Create(_, _, _) => info.has_create = true,
                Instr::Announce(_, _) => info.has_announce = true,
                Instr::Assume(_, _) => info.has_assume = true,
                Instr::Receive(ref cases) => {
                    if cases.iter().any(|c| c.events.contains(&CODE_EVENT_NULL)) {
                        info.has_null_handler = true;
                    }
                }
                Instr::Raise(ev_reg, _) => match prov.get(ev_reg as usize).copied() {
                    Some(RegProv::ConstEvent(ev_id)) if ev_id != CODE_EVENT_HALT => {}
                    _ => info.has_halt = true,
                },
                Instr::Send(target_reg, ev_reg, _) => {
                    match prov.get(target_reg as usize).copied() {
                        Some(RegProv::This) => info.sends_to_self = true,
                        _ => info.sends_to_other = true,
                    }
                    match prov.get(ev_reg as usize).copied() {
                        Some(RegProv::ConstEvent(ev_id)) => {
                            if ev_id == CODE_EVENT_HALT {
                                info.has_halt = true;
                            }
                            if observed_events.contains(&ev_id) {
                                info.sends_monitored_event = true;
                            }
                        }
                        _ => {
                            info.has_halt = true;
                            info.sends_monitored_event = true;
                        }
                    }
                }
                _ => {}
            }
        }
    }

    // Peled C3 cycle proviso: ALWAYS check BOTH state-transition graph acyclicity (over
    // `StateActionCode::Goto`, `Instr::Goto`, `Instr::Raise`, including `st.exit` on every `Goto`)
    // AND event-dispatch graph acyclicity (`Instr::Raise` + `Instr::Send(this, ...)`) regardless
    // of whether `info.sends_to_self` is true!
    let mut locally_acyclic = !has_nondet_loop;

    if locally_acyclic {
        let num_states = mdef.states.len();
        let mut state_adj: Vec<Vec<usize>> = vec![Vec::new(); num_states];
        'state_graph: for (st_idx, st) in mdef.states.iter().enumerate() {
            let mut st_roots = Vec::new();
            if let Some(ef) = st.entry {
                st_roots.push(ef);
            }
            if let Some(xf) = st.exit {
                st_roots.push(xf);
            }
            for act in st.handlers.values() {
                match *act {
                    StateActionCode::Do { handler } => st_roots.push(handler),
                    StateActionCode::Goto {
                        target,
                        transition_fn,
                    } => {
                        if (target as usize) < num_states {
                            state_adj[st_idx].push(target as usize);
                        }
                        if let Some(tf) = transition_fn {
                            st_roots.push(tf);
                        }
                    }
                    StateActionCode::Defer | StateActionCode::Ignore => {}
                }
            }
            let st_funs = collect_reachable_funs(code, &st_roots);
            for fid in st_funs {
                let Some(fun) = code.funs.get(fid as usize) else {
                    continue;
                };
                let prov_by_pc = &reg_provs[fid as usize];
                for (pc, instr) in fun.instructions.iter().enumerate() {
                    let prov = &prov_by_pc[pc];
                    match *instr {
                        Instr::Goto(target, _) => {
                            if (target as usize) < num_states {
                                state_adj[st_idx].push(target as usize);
                            }
                        }
                        Instr::Raise(r_ev, _) => match prov.get(r_ev as usize).copied() {
                            Some(RegProv::ConstEvent(_)) => {}
                            _ => {
                                locally_acyclic = false;
                                break 'state_graph;
                            }
                        },
                        _ => {}
                    }
                }
            }
        }
        if locally_acyclic && !is_graph_acyclic(&state_adj) {
            locally_acyclic = false;
        }
    }

    if locally_acyclic {
        let ev_count = code.events.len();
        let mut adj: Vec<Vec<usize>> = vec![Vec::new(); ev_count];

        'events: for st in &mdef.states {
            for (&ev_id, act) in &st.handlers {
                let mut handler_roots = Vec::new();
                let mut target_states = Vec::new();
                match *act {
                    StateActionCode::Do { handler } => handler_roots.push(handler),
                    StateActionCode::Goto {
                        target,
                        transition_fn,
                    } => {
                        if let Some(xf) = st.exit {
                            handler_roots.push(xf);
                        }
                        if let Some(tf) = transition_fn {
                            handler_roots.push(tf);
                        }
                        target_states.push(target);
                    }
                    StateActionCode::Defer | StateActionCode::Ignore => continue,
                }

                let mut seen_states = FxHashSet::default();
                let mut seen_funs = FxHashSet::default();
                let mut fun_work: Vec<FuncId> = Vec::new();

                for f in handler_roots {
                    if seen_funs.insert(f) {
                        fun_work.push(f);
                    }
                }
                while let Some(ts) = target_states.pop() {
                    if seen_states.insert(ts)
                        && let Some(tdef) = mdef.states.get(ts as usize)
                    {
                        if let Some(ef) = tdef.entry
                            && seen_funs.insert(ef)
                        {
                            fun_work.push(ef);
                        }
                        if let Some(xf) = tdef.exit
                            && seen_funs.insert(xf)
                        {
                            fun_work.push(xf);
                        }
                    }
                }

                while let Some(fid) = fun_work.pop() {
                    let Some(fun) = code.funs.get(fid as usize) else {
                        continue;
                    };
                    let prov_by_pc = &reg_provs[fid as usize];
                    for (pc, instr) in fun.instructions.iter().enumerate() {
                        let prov = &prov_by_pc[pc];
                        match *instr {
                            Instr::Call(_, callee, _, _) => {
                                if seen_funs.insert(callee) {
                                    fun_work.push(callee);
                                }
                            }
                            Instr::Goto(target, _) => {
                                // `Instr::Goto` runs current state's `exit` before entering `target`.
                                if let Some(xf) = st.exit
                                    && seen_funs.insert(xf)
                                {
                                    fun_work.push(xf);
                                }
                                if seen_states.insert(target)
                                    && let Some(tdef) = mdef.states.get(target as usize)
                                {
                                    if let Some(ef) = tdef.entry
                                        && seen_funs.insert(ef)
                                    {
                                        fun_work.push(ef);
                                    }
                                    if let Some(xf) = tdef.exit
                                        && seen_funs.insert(xf)
                                    {
                                        fun_work.push(xf);
                                    }
                                }
                            }
                            Instr::Raise(r_ev, _) => {
                                // `raise` dispatches another event handler synchronously;
                                // conservatively connect `ev_id` to raised event if constant.
                                match prov.get(r_ev as usize).copied() {
                                    Some(RegProv::ConstEvent(ev2)) if (ev2 as usize) < ev_count => {
                                        adj[ev_id as usize].push(ev2 as usize);
                                    }
                                    _ => {
                                        locally_acyclic = false;
                                        break 'events;
                                    }
                                }
                            }
                            Instr::Send(target_reg, ev_reg, _)
                                if prov.get(target_reg as usize).copied()
                                    == Some(RegProv::This) =>
                            {
                                match prov.get(ev_reg as usize).copied() {
                                    Some(RegProv::ConstEvent(ev2)) if (ev2 as usize) < ev_count => {
                                        adj[ev_id as usize].push(ev2 as usize);
                                    }
                                    _ => {
                                        locally_acyclic = false;
                                        break 'events;
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
        }

        if locally_acyclic && !is_graph_acyclic(&adj) {
            locally_acyclic = false;
        }
    }

    info.is_locally_acyclic = locally_acyclic;
    info
}

fn analyze_plan_profile(code: &Code, plan_idx: usize) -> PlanDporProfile {
    let Some(plan) = code.plans.get(plan_idx) else {
        return PlanDporProfile::default();
    };
    let Some(main_mid) = plan.main else {
        return PlanDporProfile::default();
    };

    let main_actor_id = Some(MachineInstanceId(plan.monitor_map.len() as u32));

    let mut observed_events: FxHashSet<u32> = FxHashSet::default();
    for m in &code.machines {
        if m.is_monitor() {
            for &ev in &m.observes {
                observed_events.insert(ev);
            }
        }
    }

    let reg_provs: Vec<Vec<Vec<RegProv>>> = (0..code.funs.len())
        .map(|i| analyze_reg_provenance(code, i))
        .collect();

    // Transitive `fun_has_nondet` for backward-loop and recursive-call checking.
    let mut fun_has_nondet: Vec<bool> = code
        .funs
        .iter()
        .map(|f| {
            f.instructions
                .iter()
                .any(|i| matches!(i, Instr::Choose(_, _) | Instr::Nondet(_, _)))
        })
        .collect();
    loop {
        let mut changed = false;
        for (idx, fun) in code.funs.iter().enumerate() {
            if fun_has_nondet[idx] {
                continue;
            }
            for instr in &fun.instructions {
                if let Instr::Call(_, callee, _, _) = *instr
                    && fun_has_nondet
                        .get(callee as usize)
                        .copied()
                        .unwrap_or(false)
                {
                    fun_has_nondet[idx] = true;
                    changed = true;
                    break;
                }
            }
        }
        if !changed {
            break;
        }
    }

    // Check if any function in the program can send/raise `halt` (conservative global check).
    let mut program_can_halt = false;
    for (fid, fun) in code.funs.iter().enumerate() {
        let prov_by_pc = &reg_provs[fid];
        for (pc, instr) in fun.instructions.iter().enumerate() {
            let prov = &prov_by_pc[pc];
            match *instr {
                Instr::Send(_, ev_reg, _) | Instr::Raise(ev_reg, _) => {
                    match prov.get(ev_reg as usize).copied() {
                        Some(RegProv::ConstEvent(ev_id)) if ev_id != CODE_EVENT_HALT => {}
                        _ => program_can_halt = true,
                    }
                }
                _ => {}
            }
        }
    }

    // Discover all non-main machines creatable under `plan`.
    // Key `visited_machines` on `(tmid, bound_iface)` so a machine instantiated under multiple
    // distinct interfaces with different `plan.link_map` bindings is explored under every binding.
    let mut visited_machines: FxHashSet<(u32, Option<u32>)> = FxHashSet::default();
    let mut worklist: Vec<(u32, Option<u32>)> = Vec::new();
    let main_iface = plan
        .main_interface
        .or_else(|| {
            plan.interface_def
                .iter()
                .find_map(|(&iid, &mid)| (mid == main_mid).then_some(iid))
        })
        .or_else(|| {
            code.machines
                .get(main_mid as usize)
                .and_then(|m| m.implicit_interface)
        });
    visited_machines.insert((main_mid, main_iface));
    worklist.push((main_mid, main_iface));

    let mut creatable_non_main: Vec<u32> = Vec::new();

    while let Some((mid, creator_iface)) = worklist.pop() {
        let roots = collect_machine_root_funs(code, mid);
        let reachable = collect_reachable_funs(code, &roots);
        for fid in reachable {
            let Some(fun) = code.funs.get(fid as usize) else {
                continue;
            };
            for instr in &fun.instructions {
                if let Instr::Create(_, raw_iface_id, _) = *instr {
                    let bound_iface = creator_iface
                        .and_then(|ci| plan.link_map.get(&ci))
                        .and_then(|links| links.get(&raw_iface_id))
                        .copied()
                        .unwrap_or(raw_iface_id);
                    let target_mid = plan.interface_def.get(&bound_iface).copied().or_else(|| {
                        code.interfaces
                            .get(bound_iface as usize)
                            .and_then(|i| i.implicit_machine)
                    });
                    if let Some(tmid) = target_mid {
                        if !creatable_non_main.contains(&tmid) {
                            creatable_non_main.push(tmid);
                        }
                        if visited_machines.insert((tmid, Some(bound_iface))) {
                            worklist.push((tmid, Some(bound_iface)));
                        }
                    }
                }
            }
        }
    }

    if creatable_non_main.is_empty() || program_can_halt {
        return PlanDporProfile {
            main_actor_id,
            all_non_main_purely_local_no_send: false,
            all_non_main_isolated: false,
        };
    }

    let mut all_no_send = true;
    let mut all_isolated = true;
    for &tmid in &creatable_non_main {
        let info =
            analyze_machine_static(code, tmid, &observed_events, &reg_provs, &fun_has_nondet);
        if !info.is_purely_local_no_send() {
            all_no_send = false;
        }
        if !info.is_isolated_self_send_only() {
            all_isolated = false;
        }
    }

    PlanDporProfile {
        main_actor_id,
        all_non_main_purely_local_no_send: all_no_send,
        all_non_main_isolated: all_isolated,
    }
}

// ---------------------------------------------------------------------------
// Full Dynamic Stateful Source-Set / Sleep-Set DPOR over `Runtime`
// ---------------------------------------------------------------------------

/// Per-actor observable effect summary accumulated over a fully explored subtree.
///
/// Used on `visited_sleep` cache hits to backpropagate all direct happens-before races
/// between transitions on the current DFS prefix and transitions hidden inside the
/// cached subtree (Yang et al., SPIN 2008 stateful DPOR soundness condition).
#[derive(Clone, Debug)]
struct ActorSubtreeEffects {
    actor: MachineInstanceId,
    reads_shared_spec: bool,
    creates: bool,
    created_children: Vec<MachineInstanceId>,
    send_receivers: Vec<MachineInstanceId>,
}

impl ActorSubtreeEffects {
    fn from_meta(meta: &TransitionMeta) -> Self {
        let mut created_children = Vec::new();
        if let ActionKind::Create { child } = meta.kind {
            created_children.push(child);
        }
        for &child in &meta.created {
            if !created_children.contains(&child) {
                created_children.push(child);
            }
        }
        let mut send_receivers = Vec::new();
        for s in &meta.sends {
            if !send_receivers.contains(&s.receiver) {
                send_receivers.push(s.receiver);
            }
        }
        let creates = matches!(meta.kind, ActionKind::Create { .. }) || !meta.created.is_empty();
        Self {
            actor: meta.actor,
            reads_shared_spec: meta.reads_shared_spec,
            creates,
            created_children,
            send_receivers,
        }
    }

    fn merge_meta(&mut self, meta: &TransitionMeta) {
        self.reads_shared_spec |= meta.reads_shared_spec;
        self.creates |= matches!(meta.kind, ActionKind::Create { .. }) || !meta.created.is_empty();
        if let ActionKind::Create { child } = meta.kind
            && !self.created_children.contains(&child)
        {
            self.created_children.push(child);
        }
        for &child in &meta.created {
            if !self.created_children.contains(&child) {
                self.created_children.push(child);
            }
        }
        for s in &meta.sends {
            if !self.send_receivers.contains(&s.receiver) {
                self.send_receivers.push(s.receiver);
            }
        }
    }

    fn merge_other(&mut self, other: &Self) {
        self.reads_shared_spec |= other.reads_shared_spec;
        self.creates |= other.creates;
        for &child in &other.created_children {
            if !self.created_children.contains(&child) {
                self.created_children.push(child);
            }
        }
        for &rx in &other.send_receivers {
            if !self.send_receivers.contains(&rx) {
                self.send_receivers.push(rx);
            }
        }
    }

    fn approx_bytes(&self) -> usize {
        32 + (self.created_children.len() + self.send_receivers.len())
            * std::mem::size_of::<MachineInstanceId>()
    }
}

#[derive(Clone, Debug, Default)]
struct SubtreeSummary {
    /// When `true`, the cached subtree exited via a proper ancestor cycle or scalarset quotient;
    /// on a cache hit, conservatively schedule all remaining non-sleeping enabled actions along
    /// the current prefix so no cross-cycle or permuted-actor race can ever be missed.
    opaque: bool,
    actors: Vec<ActorSubtreeEffects>,
}

impl SubtreeSummary {
    fn record_step(&mut self, meta: &TransitionMeta) {
        if let Some(existing) = self.actors.iter_mut().find(|a| a.actor == meta.actor) {
            existing.merge_meta(meta);
        } else {
            self.actors.push(ActorSubtreeEffects::from_meta(meta));
        }
    }

    fn merge(&mut self, other: &Self) {
        self.opaque |= other.opaque;
        for eff in &other.actors {
            if let Some(existing) = self.actors.iter_mut().find(|a| a.actor == eff.actor) {
                existing.merge_other(eff);
            } else {
                self.actors.push(eff.clone());
            }
        }
    }

    fn approx_bytes(&self) -> usize {
        24 + self
            .actors
            .iter()
            .map(ActorSubtreeEffects::approx_bytes)
            .sum::<usize>()
    }
}

#[derive(Clone, Debug)]
struct CachedSleepEntry {
    sleep: Vec<StepAction>,
    summary: SubtreeSummary,
}

impl CachedSleepEntry {
    fn approx_bytes(&self) -> usize {
        32 + self.sleep.len() * std::mem::size_of::<StepAction>() + self.summary.approx_bytes()
    }
}

#[inline]
fn sleep_is_subset(sub: &[StepAction], sup: &[StepAction]) -> bool {
    sub.iter().all(|a| sup.contains(a))
}

fn step_conflicts_with_summary(step: &TransitionMeta, eff: &ActorSubtreeEffects) -> bool {
    if step.actor == eff.actor {
        return true;
    }
    if step.reads_shared_spec || eff.reads_shared_spec {
        return true;
    }
    let step_creates = matches!(step.kind, ActionKind::Create { .. }) || !step.created.is_empty();
    if step_creates && eff.creates {
        return true;
    }
    if let ActionKind::Create { child } = step.kind
        && (child == eff.actor || eff.send_receivers.contains(&child))
    {
        return true;
    }
    for &child in &step.created {
        if child == eff.actor || eff.send_receivers.contains(&child) {
            return true;
        }
    }
    for &child in &eff.created_children {
        if child == step.actor || step.sends.iter().any(|s| s.receiver == child) {
            return true;
        }
    }
    for sa in &step.sends {
        if sa.receiver == eff.actor || eff.send_receivers.contains(&sa.receiver) {
            return true;
        }
    }
    eff.send_receivers.contains(&step.actor)
}

fn step_strictly_causes_actor(step: &TransitionMeta, target: MachineInstanceId) -> bool {
    if let ActionKind::Create { child } = step.kind
        && child == target
    {
        return true;
    }
    step.created.contains(&target)
}

struct SourceSetFrame {
    state_key: StateKey,
    rt: Runtime,
    enabled: Vec<StepAction>,
    backtrack: Vec<StepAction>,
    done: Vec<StepAction>,
    done_metas: Vec<(StepAction, TransitionMeta)>,
    sleep: Vec<(StepAction, TransitionMeta)>,
    subtree_summary: SubtreeSummary,
    truncated_subtree: bool,
    min_cycle_ancestor_depth: Option<usize>,
    min_sleeping_cycle_ancestor_depth: Option<usize>,
}

struct FoundDporBug {
    category: BugCategory,
    message: String,
    actions: Vec<StepAction>,
}

fn check_quiescence_bug(
    code: &Code,
    rt: &Runtime,
    actions: &[StepAction],
    check_liveness: bool,
) -> Option<FoundDporBug> {
    if check_liveness && rt.has_hot_monitor() {
        let (m_label, st_name, _) = find_hot_monitor_info(code, rt);
        let message = match (m_label, st_name) {
            (Some(m), Some(s)) => {
                format!("Liveness violation: monitor {m} ended in hot state '{s}' at termination")
            }
            _ => "Liveness violation: monitor ended in hot state at termination".to_string(),
        };
        return Some(FoundDporBug {
            category: BugCategory::LivenessViolation,
            message,
            actions: actions.to_vec(),
        });
    }
    if rt.is_deadlocked() {
        let (m_label, st_name, _) = find_deadlocked_machine_info(code, rt);
        let message = match (m_label, st_name) {
            (Some(m), Some(s)) => {
                format!("Deadlock detected: machine {m} is stuck in state '{s}'")
            }
            _ => "Deadlock detected: no enabled actions remain".to_string(),
        };
        return Some(FoundDporBug {
            category: BugCategory::Deadlock,
            message,
            actions: actions.to_vec(),
        });
    }
    None
}

fn schedule_all_unsleep_enabled(frame: &mut SourceSetFrame) {
    let enabled_copy = frame.enabled.clone();
    for act in enabled_copy {
        if !frame.done.contains(&act)
            && !frame.backtrack.contains(&act)
            && !frame.sleep.iter().any(|(sa, _)| *sa == act)
        {
            frame.backtrack.push(act);
        }
    }
}

/// Updates `frame.backtrack` at race index `i` for a direct race `(i, target_actor)` following
/// Flanagan-Godefroid / Abdulla et al. Source-Set DPOR.
fn update_backtrack_for_race(
    frame: &mut SourceSetFrame,
    step_i: &TransitionMeta,
    cand_actors: &[MachineInstanceId],
    target_actor: MachineInstanceId,
) {
    let initials: Vec<StepAction> = frame
        .enabled
        .iter()
        .copied()
        .filter(|a| cand_actors.contains(&action_actor(*a)))
        .collect();

    if !initials.is_empty() {
        let already_covered = initials
            .iter()
            .any(|a| frame.backtrack.contains(a) || frame.done.contains(a));
        if already_covered {
            return;
        }
        if let Some(first_unsleep) = initials
            .iter()
            .copied()
            .find(|a| !frame.sleep.iter().any(|(sa, _)| sa == a))
        {
            let chosen = action_actor(first_unsleep);
            for &act in &frame.enabled {
                if action_actor(act) == chosen
                    && !frame.backtrack.contains(&act)
                    && !frame.done.contains(&act)
                    && !frame.sleep.iter().any(|(sa, _)| *sa == act)
                {
                    frame.backtrack.push(act);
                }
            }
        }
        return;
    }

    if step_strictly_causes_actor(step_i, target_actor) {
        return;
    }

    // Defensive soundness fallback: schedule all remaining non-sleeping enabled actions at `i`.
    schedule_all_unsleep_enabled(frame);
}

/// Updates `frame.backtrack` at race index `i` for a direct race `(i, depth)`.
fn update_backtrack_at_race(
    frame: &mut SourceSetFrame,
    path_metas: &[TransitionMeta],
    i: usize,
    depth: usize,
    cur_hb: &[bool],
    dpor_meta: &TransitionMeta,
) {
    let mut cand_actors: Vec<MachineInstanceId> = vec![dpor_meta.actor];
    for j in (i + 1)..depth {
        if cur_hb[j] {
            let act_j = path_metas[j].actor;
            if !cand_actors.contains(&act_j) {
                cand_actors.push(act_j);
            }
        }
    }
    update_backtrack_for_race(frame, &path_metas[i], &cand_actors, dpor_meta.actor);
}

/// Sound stateful DPOR race backpropagation on a `visited_sleep` cache hit: checks every
/// actor effect recorded in `summary` against prefix steps `0..=depth` (`path_metas[0..depth]`
/// followed by `dpor_meta` at index `depth`) and schedules any required backtrack actions.
///
/// Because `ActorSubtreeEffects` merges transitions across multiple branches of the cached
/// subtree, direct races MUST NOT be masked via a single transitive `eff_hb` vector across
/// distinct prefix steps.
fn propagate_summary_races(
    stack: &mut [SourceSetFrame],
    path_metas: &[TransitionMeta],
    dpor_meta: &TransitionMeta,
    depth: usize,
    summary: &SubtreeSummary,
) {
    if summary.opaque {
        for frame in stack.iter_mut().take(depth + 1) {
            schedule_all_unsleep_enabled(frame);
        }
        return;
    }

    let prefix_len = depth + 1;
    for eff in &summary.actors {
        let cand_actors = [eff.actor];
        for i in (0..prefix_len).rev() {
            let step_i = if i == depth {
                dpor_meta
            } else {
                &path_metas[i]
            };
            if step_i.actor != eff.actor && step_conflicts_with_summary(step_i, eff) {
                update_backtrack_for_race(&mut stack[i], step_i, &cand_actors, eff.actor);
            }
        }
    }
}

/// Runs full dynamic Receiver-FIFO Source-Set / Sleep-Set DPOR directly over `Runtime`.
///
/// Explores exact Mazurkiewicz trace equivalence classes with dynamic happens-before race
/// detection, sleep-set pruning, sound sleep-set-aware visited-state caching (with subtree
/// race backpropagation), and DFS-stack cycle cutoff. Preserves 100% of safety bugs,
/// deadlocks, and (when `config.check_liveness`) terminal hot-monitor violations.
pub fn run_source_set_dpor(
    core: &CoreProgram,
    code: Arc<Code>,
    plan_idx: usize,
    registry: Arc<ForeignRegistry>,
    config: &ExplicitConfig,
) -> ExplicitOutcome {
    run_source_set_dpor_with_context(core, code, plan_idx, registry, None, config)
}

/// Runs full dynamic Receiver-FIFO Source-Set / Sleep-Set DPOR with an optional [`SourceMap`]
/// so bug reports and static lints preserve `.p` file/line/column locations.
pub fn run_source_set_dpor_with_context(
    core: &CoreProgram,
    code: Arc<Code>,
    plan_idx: usize,
    registry: Arc<ForeignRegistry>,
    sm: Option<&SourceMap>,
    config: &ExplicitConfig,
) -> ExplicitOutcome {
    let start_time = Instant::now();
    if let Some(early) = check_blocking_lints_early(
        core,
        &code,
        plan_idx,
        sm,
        config,
        "explicit-dpor",
        start_time,
    ) {
        return early;
    }
    let deadline = config
        .timeout_ms
        .map(|ms| start_time + Duration::from_millis(ms));
    let runtime_config = runtime_config_for(config);

    let (found_bug, stats, timed_out) = run_source_set_dpor_inner(
        Arc::clone(&code),
        plan_idx,
        Arc::clone(&registry),
        &runtime_config,
        config,
        deadline,
    );

    finalize_dpor_outcome(
        core,
        code,
        plan_idx,
        registry,
        sm,
        runtime_config,
        config,
        start_time,
        found_bug,
        stats,
        timed_out,
    )
}

fn run_source_set_dpor_inner(
    code: Arc<Code>,
    plan_idx: usize,
    registry: Arc<ForeignRegistry>,
    runtime_config: &RuntimeConfig,
    config: &ExplicitConfig,
    deadline: Option<Instant>,
) -> (Option<FoundDporBug>, ExplicitStats, bool) {
    let mut stats = ExplicitStats::default();

    let mut root_rt = match Runtime::new_with_config(
        Arc::clone(&code),
        plan_idx,
        Arc::clone(&registry),
        runtime_config.clone(),
    ) {
        Ok(rt) => rt,
        Err(err) => {
            return match classify_vm_error(&err) {
                None => {
                    stats.exhaustive_completed = true;
                    (None, stats, false)
                }
                Some(category) => (
                    Some(FoundDporBug {
                        category,
                        message: format_vm_error(&code, None, &err),
                        actions: Vec::new(),
                    }),
                    stats,
                    false,
                ),
            };
        }
    };

    if config.max_states == 0 || config.max_memory_bytes == 0 {
        return (None, stats, false);
    }

    let keyer = StateKeyer::for_config(&code, plan_idx, config);
    let (_, root_key) = keyer.state_key(config.state_key_mode, &mut root_rt);
    let root_enabled = root_rt.enabled_actions();
    stats.states_visited = 1;

    if root_enabled.is_empty() {
        if let Some(bug) = check_quiescence_bug(&code, &root_rt, &[], config.check_liveness) {
            return (Some(bug), stats, false);
        }
        stats.exhaustive_completed = true;
        return (None, stats, false);
    }

    if config.max_depth == 0 {
        return (None, stats, false);
    }

    let root_actor = action_actor(root_enabled[0]);
    let root_backtrack: Vec<StepAction> = root_enabled
        .iter()
        .copied()
        .filter(|a| action_actor(*a) == root_actor)
        .collect();

    let mut stack: Vec<SourceSetFrame> = vec![SourceSetFrame {
        state_key: root_key.clone(),
        rt: root_rt,
        enabled: root_enabled,
        backtrack: root_backtrack,
        done: Vec::new(),
        done_metas: Vec::new(),
        sleep: Vec::new(),
        subtree_summary: SubtreeSummary::default(),
        truncated_subtree: false,
        min_cycle_ancestor_depth: None,
        min_sleeping_cycle_ancestor_depth: None,
    }];
    let mut on_stack_depth: FxHashMap<StateKey, usize> = FxHashMap::default();
    on_stack_depth.insert(root_key, 0);

    // Sound sleep-set-aware stateful visited-state cache: maps `StateKey` to an antichain of
    // `(sleep_set, subtree_summary)` entries whose exploration completed without truncation.
    let mut visited_sleep: FxHashMap<StateKey, Vec<CachedSleepEntry>> = FxHashMap::default();
    let mut visited_bytes: usize = 0;

    let mut path_actions: Vec<StepAction> = Vec::new();
    let mut path_metas: Vec<TransitionMeta> = Vec::new();
    let mut path_hb: Vec<Vec<bool>> = Vec::new();

    let mut found_bug: Option<FoundDporBug> = None;
    let mut truncated = false;
    let mut timed_out = false;

    while let Some(frame) = stack.last_mut() {
        if stats.transitions_explored & 0xFF == 0
            && let Some(dl) = deadline
            && Instant::now() >= dl
        {
            timed_out = true;
            truncated = true;
            break;
        }

        let next_action = frame
            .backtrack
            .iter()
            .copied()
            .find(|a| !frame.done.contains(a) && !frame.sleep.iter().any(|(sa, _)| sa == a));

        let Some(action) = next_action else {
            let my_depth = stack.len() - 1;
            let finished = stack.pop().expect("DPOR stack non-empty");
            on_stack_depth.remove(&finished.state_key);
            let skipped = finished.enabled.len().saturating_sub(finished.done.len());
            stats.dpor_pruned_actions += skipped;

            // Propagate subtree summary and truncation/cycle status to parent frame.
            if let Some(parent) = stack.last_mut() {
                parent.subtree_summary.merge(&finished.subtree_summary);
                parent.truncated_subtree |= finished.truncated_subtree;
                if let Some(anc) = finished.min_cycle_ancestor_depth
                    && anc < my_depth
                {
                    parent.min_cycle_ancestor_depth = Some(
                        parent
                            .min_cycle_ancestor_depth
                            .map_or(anc, |cur| cur.min(anc)),
                    );
                }
                if let Some(anc) = finished.min_sleeping_cycle_ancestor_depth
                    && anc < my_depth
                {
                    parent.min_sleeping_cycle_ancestor_depth = Some(
                        parent
                            .min_sleeping_cycle_ancestor_depth
                            .map_or(anc, |cur| cur.min(anc)),
                    );
                }
            }

            // Cache completed frame in `visited_sleep` iff it was not truncated and did not
            // cycle back to itself or any ancestor carrying a non-empty sleep set.
            let hit_sleeping_anc = finished
                .min_sleeping_cycle_ancestor_depth
                .is_some_and(|anc| anc <= my_depth);
            if !finished.truncated_subtree && !hit_sleeping_anc {
                let sleep_actions: Vec<StepAction> =
                    finished.sleep.iter().map(|(a, _)| *a).collect();
                let mut cached_summary = finished.subtree_summary;
                if finished
                    .min_cycle_ancestor_depth
                    .is_some_and(|anc| anc <= my_depth)
                    || keyer.is_scalarset()
                {
                    cached_summary.opaque = true;
                }
                let key_bytes = finished.state_key.approx_bytes();
                let is_new_bucket = !visited_sleep.contains_key(&finished.state_key);
                let bucket = visited_sleep.entry(finished.state_key).or_default();
                let already_subsumed = bucket.iter().any(|old| {
                    if keyer.is_scalarset() {
                        old.sleep.is_empty()
                    } else {
                        sleep_is_subset(&old.sleep, &sleep_actions)
                    }
                });
                if !already_subsumed {
                    let mut removed_bytes = 0usize;
                    bucket.retain(|old| {
                        let dominated = sleep_is_subset(&sleep_actions, &old.sleep);
                        if dominated {
                            removed_bytes += old.approx_bytes();
                        }
                        !dominated
                    });
                    visited_bytes = visited_bytes.saturating_sub(removed_bytes);
                    let entry = CachedSleepEntry {
                        sleep: sleep_actions,
                        summary: cached_summary,
                    };
                    let added =
                        entry.approx_bytes() + if is_new_bucket { key_bytes + 64 } else { 0 };
                    if visited_bytes.saturating_add(added) <= config.max_memory_bytes {
                        visited_bytes += added;
                        bucket.push(entry);
                    } else {
                        truncated = true;
                        break;
                    }
                }
            }

            path_actions.pop();
            path_metas.pop();
            path_hb.pop();
            continue;
        };

        frame.done.push(action);
        let depth = path_actions.len();
        let mut child_rt = frame.rt.clone();
        stats.transitions_explored += 1;

        match child_rt.step(action) {
            Err(err) => match classify_vm_error(&err) {
                None => {
                    // `assume false` pruned this action without returning `TransitionMeta`, so
                    // any ancestor step along `0..=depth` may have raced with the assumption.
                    // Conservatively wake all non-sleeping enabled actions on EVERY active frame
                    // `0..=depth` and mark this subtree summary `opaque` for future cache hits.
                    for anc_frame in &mut stack[..=depth] {
                        schedule_all_unsleep_enabled(anc_frame);
                    }
                    stack[depth].subtree_summary.opaque = true;
                    continue;
                }
                Some(category) => {
                    let mut bug_actions = path_actions.clone();
                    bug_actions.push(action);
                    found_bug = Some(FoundDporBug {
                        category,
                        message: format_vm_error(&code, Some(&child_rt), &err),
                        actions: bug_actions,
                    });
                    break;
                }
            },
            Ok(dpor_meta) => {
                // 1. Dynamic happens-before & direct-race backtrack updates.
                let mut cur_hb = vec![false; depth];
                for i in (0..depth).rev() {
                    if !are_independent(&path_metas[i], &dpor_meta) {
                        let is_direct = !cur_hb[i];
                        if is_direct && path_metas[i].actor != dpor_meta.actor {
                            update_backtrack_at_race(
                                &mut stack[i],
                                &path_metas,
                                i,
                                depth,
                                &cur_hb,
                                &dpor_meta,
                            );
                        }
                        cur_hb[i] = true;
                        for k in 0..i {
                            if path_hb[i][k] {
                                cur_hb[k] = true;
                            }
                        }
                    }
                }

                // 2. Propagate sleep set to child, record step in `done_metas` & `subtree_summary`.
                let mut child_sleep: Vec<(StepAction, TransitionMeta)> = Vec::new();
                {
                    let cur_frame = stack.last_mut().expect("DPOR stack non-empty");
                    for (sa, s_meta) in &cur_frame.sleep {
                        if are_independent(s_meta, &dpor_meta) {
                            child_sleep.push((*sa, s_meta.clone()));
                        }
                    }
                    for (da, d_meta) in &cur_frame.done_metas {
                        if are_independent(d_meta, &dpor_meta)
                            && !child_sleep.iter().any(|(sa, _)| sa == da)
                        {
                            child_sleep.push((*da, d_meta.clone()));
                        }
                    }
                    cur_frame.done_metas.push((action, dpor_meta.clone()));
                    cur_frame.subtree_summary.record_step(&dpor_meta);
                }

                // 3. Cycle cutoff on active DFS stack with Peled C3 cycle proviso.
                let (_, child_key) = keyer.state_key(config.state_key_mode, &mut child_rt);
                if let Some(&anc_idx) = on_stack_depth.get(&child_key) {
                    let anc_has_sleep = !stack[anc_idx].sleep.is_empty();
                    let cur_frame = stack.last_mut().expect("DPOR stack non-empty");
                    schedule_all_unsleep_enabled(cur_frame);
                    cur_frame.min_cycle_ancestor_depth = Some(
                        cur_frame
                            .min_cycle_ancestor_depth
                            .map_or(anc_idx, |cur| cur.min(anc_idx)),
                    );
                    if anc_has_sleep {
                        cur_frame.min_sleeping_cycle_ancestor_depth = Some(
                            cur_frame
                                .min_sleeping_cycle_ancestor_depth
                                .map_or(anc_idx, |cur| cur.min(anc_idx)),
                        );
                    }
                    continue;
                }

                // 4. Sound sleep-set-aware stateful visited cache lookup:
                //    if `child_key` was already completely explored with a sleep set `Z' ⊆ Z`,
                //    backpropagate all races from `cached.summary` along `0..=depth` and skip!
                let child_sleep_actions: Vec<StepAction> =
                    child_sleep.iter().map(|(a, _)| *a).collect();
                if let Some(bucket) = visited_sleep.get(&child_key)
                    && let Some(cached) = bucket.iter().find(|entry| {
                        if keyer.is_scalarset() {
                            entry.sleep.is_empty()
                        } else {
                            sleep_is_subset(&entry.sleep, &child_sleep_actions)
                        }
                    })
                {
                    propagate_summary_races(
                        &mut stack,
                        &path_metas,
                        &dpor_meta,
                        depth,
                        &cached.summary,
                    );
                    stack[depth].subtree_summary.merge(&cached.summary);
                    continue;
                }

                let child_enabled = child_rt.enabled_actions();
                let child_depth = depth + 1;
                if child_depth > stats.max_depth_reached {
                    stats.max_depth_reached = child_depth;
                }

                // 5. Quiescence check (hot monitor when `check_liveness` / deadlock).
                if child_enabled.is_empty() {
                    stats.states_visited += 1;
                    let mut candidate_actions = path_actions.clone();
                    candidate_actions.push(action);
                    if let Some(bug) = check_quiescence_bug(
                        &code,
                        &child_rt,
                        &candidate_actions,
                        config.check_liveness,
                    ) {
                        found_bug = Some(bug);
                        break;
                    }
                    // Cache clean quiescent terminal state with empty sleep set so converging
                    // DAG paths never re-visit or double-count it.
                    let key_bytes = child_key.approx_bytes();
                    let entry = CachedSleepEntry {
                        sleep: Vec::new(),
                        summary: SubtreeSummary::default(),
                    };
                    let added = entry.approx_bytes() + key_bytes + 64;
                    if visited_bytes.saturating_add(added) <= config.max_memory_bytes {
                        visited_bytes += added;
                        visited_sleep.entry(child_key).or_default().push(entry);
                    }
                    if stats.states_visited >= config.max_states {
                        truncated = true;
                        break;
                    }
                    continue;
                }

                // 6. Sleep-set blocked check.
                let non_sleep: Vec<StepAction> = child_enabled
                    .iter()
                    .copied()
                    .filter(|a| !child_sleep.iter().any(|(sa, _)| sa == a))
                    .collect();
                if non_sleep.is_empty() {
                    stats.dpor_pruned_actions += child_enabled.len();
                    continue;
                }

                if stats.states_visited >= config.max_states {
                    truncated = true;
                    break;
                }
                if child_depth >= config.max_depth {
                    truncated = true;
                    stack[depth].truncated_subtree = true;
                    continue;
                }

                stats.states_visited += 1;

                // 7. Seed child backtrack set with one non-sleeping actor's enabled actions.
                let chosen_actor = action_actor(non_sleep[0]);
                let child_backtrack: Vec<StepAction> = non_sleep
                    .iter()
                    .copied()
                    .filter(|a| action_actor(*a) == chosen_actor)
                    .collect();

                let next_stack_idx = stack.len();
                on_stack_depth.insert(child_key.clone(), next_stack_idx);
                path_actions.push(action);
                path_metas.push(dpor_meta);
                path_hb.push(cur_hb);
                stack.push(SourceSetFrame {
                    state_key: child_key,
                    rt: child_rt,
                    enabled: child_enabled,
                    backtrack: child_backtrack,
                    done: Vec::new(),
                    done_metas: Vec::new(),
                    sleep: child_sleep,
                    subtree_summary: SubtreeSummary::default(),
                    truncated_subtree: false,
                    min_cycle_ancestor_depth: None,
                    min_sleeping_cycle_ancestor_depth: None,
                });
            }
        }
    }

    stats.exhaustive_completed = !truncated && found_bug.is_none();
    (found_bug, stats, timed_out)
}

#[allow(clippy::too_many_arguments)]
fn finalize_dpor_outcome(
    core: &CoreProgram,
    code: Arc<Code>,
    plan_idx: usize,
    registry: Arc<ForeignRegistry>,
    sm: Option<&SourceMap>,
    runtime_config: RuntimeConfig,
    config: &ExplicitConfig,
    start_time: Instant,
    found_bug: Option<FoundDporBug>,
    stats: ExplicitStats,
    timed_out: bool,
) -> ExplicitOutcome {
    let test_case = code
        .plans
        .get(plan_idx)
        .map(|p| p.name.to_string())
        .unwrap_or_else(|| format!("plan_{plan_idx}"));

    let lint_json = run_lints(core, sm).json_diagnostics;
    let mut cov_agg = CoverageAggregator::new();

    let (bugs_found, bug_summary, exec_trace): (usize, Option<BugSummary>, Option<ExecutionTrace>) =
        if let Some(found) = found_bug {
            let original_steps = found.actions.len();
            let final_actions = if config.shrink_bug_trace && original_steps > 1 {
                let shrunk = shrink_bug_trace(
                    Arc::clone(&code),
                    plan_idx,
                    Arc::clone(&registry),
                    runtime_config.clone(),
                    usize::MAX,
                    &found.actions,
                    found.category,
                    DEFAULT_MAX_SHRINK_REPLAYS,
                );
                shrunk.actions
            } else {
                found.actions
            };

            let (trace, summary, replay_cov) = replay_for_bug_report(
                Arc::clone(&code),
                plan_idx,
                Arc::clone(&registry),
                runtime_config,
                usize::MAX,
                &test_case,
                0,
                &final_actions,
                original_steps,
                found.category,
                &found.message,
                sm,
            );
            cov_agg.merge_snapshot(&replay_cov);
            (1, Some(summary), Some(trace))
        } else {
            (0, None, None)
        };

    let coverage_summary = if bugs_found > 0 {
        cov_agg.to_summary(&code)
    } else {
        CoverageSummary::default()
    };

    let mut report = CheckReport {
        schema_version: CHECK_SCHEMA_VERSION,
        ok: bugs_found == 0,
        test_case,
        mode: "explicit-dpor".to_string(),
        schedules_explored: 1,
        bugs_found,
        lints: lint_json,
        bug: bug_summary,
        coverage: coverage_summary,
        scenarios: None,
    };

    apply_expect_bug(&mut report, config.expect_bug);

    let check = CheckOutcome {
        report,
        trace: exec_trace,
        coverage_snapshot: if bugs_found > 0 {
            cov_agg.into_snapshot()
        } else {
            p_vm::replay::CoverageSnapshot::default()
        },
        strategy_name: "explicit-dpor".to_string(),
        seed: 0,
        winning_seed: None,
        pruned_schedules: 0,
        timed_out,
        elapsed_ms: start_time.elapsed().as_millis() as u64,
    };

    ExplicitOutcome { check, stats }
}
