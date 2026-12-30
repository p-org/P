//! `choose(n)` value-class symmetry reduction & `CompositeReduction` (Specialist `W3-A2`).
//!
//! Provides:
//! - [`analyze_choose_sites`]: exact intraprocedural forward dataflow taint/liveness analysis
//!   identifying provably dead/unused `choose(...)` and unfair `$` sites (including transitive
//!   `Move` copies and stores into write-only `unhashed` fields).
//! - [`ChooseSymmetryReduction`]: implements [`Reduction`] by collapsing symmetric/dead
//!   `StepAction::Choose` domains `0..k` to canonical representative `0` with 100% soundness.
//! - [`CompositeReduction`]: cleanly composes any two [`Reduction`] strategies (such as
//!   `ActorDporReduction` + `ChooseSymmetryReduction`) for `ExplicitEngine::run_with_reduction`.

use std::collections::VecDeque;
use std::sync::Arc;

use p_vm::code::{Code, CodeConst, FuncId, Instr, Reg, StateActionCode};
use p_vm::{MachineInstanceId, StepAction, TransitionMeta};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::explicit::Reduction;

/// Static analysis summary for a single `Instr::Choose` or `Instr::Nondet` site in [`Code`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChooseSiteInfo {
    pub func_id: FuncId,
    pub owner_machine: Option<u32>,
    pub pc: usize,
    pub dst: Reg,
    /// Statically known domain size (e.g. `Some(2)` for `choose()` / `$`, `Some(n + 1)` for `choose(n)`),
    /// or `None` when the bound is computed dynamically.
    pub const_bound: Option<usize>,
    /// `true` for fair `$$` (`Instr::Nondet(_, true)`), which is never collapsed.
    pub is_fair: bool,
    /// `true` iff the chosen value written into `dst` is provably never observed along any
    /// execution path (including across `Move` chains and stores into `unhashed` write-only fields).
    pub is_dead: bool,
}

/// Analyzes every `Instr::Choose` and `Instr::Nondet` instruction in `code` to determine its
/// static domain bound and whether its result is provably dead/unused.
pub fn analyze_choose_sites(code: &Code) -> Vec<ChooseSiteInfo> {
    let mut sites = Vec::new();
    for (fid, fun) in code.funs.iter().enumerate() {
        let const_ints_by_pc = analyze_const_int_regs(code, fid);
        for (pc, instr) in fun.instructions.iter().enumerate() {
            match *instr {
                Instr::Choose(dst, opt_arg) => {
                    let const_bound = match opt_arg {
                        None => Some(2),
                        Some(arg_reg) => const_ints_by_pc[pc]
                            .get(arg_reg as usize)
                            .copied()
                            .and_then(|s| match s {
                                // `choose(n)` includes `n`.
                                IntConstState::Const(n) if n > 0 => Some(n as usize + 1),
                                _ => None,
                            }),
                    };
                    let is_dead = is_reg_dead_after(code, fid, pc, dst);
                    sites.push(ChooseSiteInfo {
                        func_id: fun.id,
                        owner_machine: fun.owner,
                        pc,
                        dst,
                        const_bound,
                        is_fair: false,
                        is_dead,
                    });
                }
                Instr::Nondet(dst, fair) => {
                    let is_dead = !fair && is_reg_dead_after(code, fid, pc, dst);
                    sites.push(ChooseSiteInfo {
                        func_id: fun.id,
                        owner_machine: fun.owner,
                        pc,
                        dst,
                        const_bound: Some(2),
                        is_fair: fair,
                        is_dead,
                    });
                }
                _ => {}
            }
        }
    }
    sites
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
enum IntConstState {
    Unwritten,
    Const(i64),
    Unknown,
}

fn join_int_const(a: IntConstState, b: IntConstState) -> IntConstState {
    match (a, b) {
        (IntConstState::Unwritten, x) | (x, IntConstState::Unwritten) => x,
        (IntConstState::Const(x), IntConstState::Const(y)) if x == y => IntConstState::Const(x),
        _ => IntConstState::Unknown,
    }
}

fn join_int_const_vec(dst: &mut [IntConstState], incoming: &[IntConstState]) -> bool {
    let mut changed = false;
    for (d, &inc) in dst.iter_mut().zip(incoming.iter()) {
        let next = join_int_const(*d, inc);
        if next != *d {
            *d = next;
            changed = true;
        }
    }
    changed
}

/// Computes exact per-PC forward dataflow constant-integer provenance (`state_at_pc[pc][reg]`).
fn analyze_const_int_regs(code: &Code, fun_idx: usize) -> Vec<Vec<IntConstState>> {
    let fun = &code.funs[fun_idx];
    let len = fun.instructions.len();
    let nregs = fun.num_regs as usize;
    if len == 0 {
        return Vec::new();
    }

    let mut state_at_pc = vec![vec![IntConstState::Unwritten; nregs]; len];
    let mut visited = vec![false; len];
    for slot in state_at_pc[0].iter_mut().take(fun.num_params as usize) {
        *slot = IntConstState::Unknown;
    }

    let mut queue = VecDeque::new();
    visited[0] = true;
    queue.push_back(0usize);

    let set_reg = |regs: &mut [IntConstState], r: Reg, v: IntConstState| {
        if let Some(slot) = regs.get_mut(r as usize) {
            *slot = v;
        }
    };

    while let Some(pc) = queue.pop_front() {
        let mut out = state_at_pc[pc].clone();
        let instr = &fun.instructions[pc];

        match *instr {
            Instr::LoadConst(dst, cidx) => {
                let next = match code.consts.get(cidx as usize) {
                    Some(CodeConst::Int(n)) => IntConstState::Const(*n),
                    _ => IntConstState::Unknown,
                };
                set_reg(&mut out, dst, next);
            }
            Instr::Move(dst, src) => {
                let next = match out
                    .get(src as usize)
                    .copied()
                    .unwrap_or(IntConstState::Unknown)
                {
                    IntConstState::Const(n) => IntConstState::Const(n),
                    IntConstState::Unwritten | IntConstState::Unknown => IntConstState::Unknown,
                };
                set_reg(&mut out, dst, next);
            }
            Instr::Receive(ref cases) => {
                for c in cases {
                    let target = c.target_pc as usize;
                    if target < len {
                        let mut case_out = out.clone();
                        if let Some(r) = c.payload_reg {
                            set_reg(&mut case_out, r, IntConstState::Unknown);
                        }
                        let changed = join_int_const_vec(&mut state_at_pc[target], &case_out);
                        if !visited[target] || changed {
                            visited[target] = true;
                            queue.push_back(target);
                        }
                    }
                }
                continue;
            }
            _ => {
                if let Some(dst) = instr_written_reg(instr) {
                    set_reg(&mut out, dst, IntConstState::Unknown);
                }
            }
        }

        let mut push_succ = |target: usize, next_state: &[IntConstState]| {
            if target < len {
                let changed = join_int_const_vec(&mut state_at_pc[target], next_state);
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

/// Exhaustive destination-register extractor for `Instr` (excludes `Receive` case payloads).
fn instr_written_reg(instr: &Instr) -> Option<Reg> {
    match *instr {
        Instr::LoadConst(d, _)
        | Instr::LoadDefault(d, _)
        | Instr::Move(d, _)
        | Instr::LoadField(d, _)
        | Instr::LoadThis(d)
        | Instr::LoadParam(d, _)
        | Instr::Neg(d, _)
        | Instr::Not(d, _)
        | Instr::Add(d, _, _)
        | Instr::Sub(d, _, _)
        | Instr::Mul(d, _, _)
        | Instr::Div(d, _, _)
        | Instr::Mod(d, _, _)
        | Instr::Lt(d, _, _)
        | Instr::Le(d, _, _)
        | Instr::Gt(d, _, _)
        | Instr::Ge(d, _, _)
        | Instr::Eq(d, _, _)
        | Instr::Ne(d, _, _)
        | Instr::In(d, _, _)
        | Instr::CastAs(d, _, _)
        | Instr::CoerceTo(d, _, _)
        | Instr::MakeTuple(d, _, _)
        | Instr::MakeNamedTuple { dst: d, .. }
        | Instr::TupleGet(d, _, _)
        | Instr::IndexGet(d, _, _)
        | Instr::Keys(d, _)
        | Instr::Values(d, _)
        | Instr::Sizeof(d, _)
        | Instr::Format(d, _, _, _)
        | Instr::Call(d, _, _, _)
        | Instr::Create(d, _, _)
        | Instr::Nondet(d, _)
        | Instr::Choose(d, _) => Some(d),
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
        | Instr::CheckPayload(_, _)
        | Instr::Goto(_, _)
        | Instr::Receive(_)
        | Instr::Assert(_, _)
        | Instr::Assume(_, _)
        | Instr::Print(_) => None,
    }
}

/// Exhaustively appends every register read by `instr` into `out`.
fn collect_instr_reads(instr: &Instr, out: &mut Vec<Reg>) {
    match *instr {
        Instr::LoadConst(_, _)
        | Instr::LoadDefault(_, _)
        | Instr::LoadField(_, _)
        | Instr::LoadThis(_)
        | Instr::LoadParam(_, _)
        | Instr::Jump(_)
        | Instr::Receive(_)
        | Instr::Nondet(_, _) => {}
        Instr::Move(_, s)
        | Instr::StoreField(_, s)
        | Instr::Neg(_, s)
        | Instr::Not(_, s)
        | Instr::CastAs(_, s, _)
        | Instr::CoerceTo(_, s, _)
        | Instr::TupleGet(_, s, _)
        | Instr::Keys(_, s)
        | Instr::Values(_, s)
        | Instr::Sizeof(_, s)
        | Instr::JumpIfFalse(s, _)
        | Instr::JumpIfTrue(s, _)
        | Instr::Print(s) => out.push(s),
        Instr::Add(_, l, r)
        | Instr::Sub(_, l, r)
        | Instr::Mul(_, l, r)
        | Instr::Div(_, l, r)
        | Instr::Mod(_, l, r)
        | Instr::Lt(_, l, r)
        | Instr::Le(_, l, r)
        | Instr::Gt(_, l, r)
        | Instr::Ge(_, l, r)
        | Instr::Eq(_, l, r)
        | Instr::Ne(_, l, r)
        | Instr::In(_, l, r)
        | Instr::IndexGet(_, l, r)
        | Instr::TupleSet(l, _, r)
        | Instr::SetAdd(l, r)
        | Instr::Remove(l, r) => {
            out.push(l);
            out.push(r);
        }
        Instr::IndexSet(a, b, c) | Instr::SeqInsert(a, b, c) | Instr::MapInsert(a, b, c) => {
            out.push(a);
            out.push(b);
            out.push(c);
        }
        Instr::MakeTuple(_, base, count)
        | Instr::MakeNamedTuple { base, count, .. }
        | Instr::Format(_, _, base, count)
        | Instr::Call(_, _, base, count) => {
            for offset in 0..count {
                out.push(base + offset);
            }
        }
        Instr::Return(opt) | Instr::Create(_, _, opt) | Instr::Goto(_, opt) => {
            if let Some(r) = opt {
                out.push(r);
            }
        }
        Instr::Choose(_, opt) => {
            if let Some(r) = opt {
                out.push(r);
            }
        }
        Instr::Send(t, ev, opt) => {
            out.push(t);
            out.push(ev);
            if let Some(r) = opt {
                out.push(r);
            }
        }
        Instr::Announce(ev, opt) | Instr::Raise(ev, opt) | Instr::CheckPayload(ev, opt) => {
            out.push(ev);
            if let Some(r) = opt {
                out.push(r);
            }
        }
        Instr::Assert(cond, opt_msg) | Instr::Assume(cond, opt_msg) => {
            out.push(cond);
            if let Some(r) = opt_msg {
                out.push(r);
            }
        }
    }
}

/// Forward intraprocedural taint/liveness analysis checking whether `dst` written at `choose_pc`
/// can ever be observed along any execution path in `code.funs[fun_idx]`.
fn is_reg_dead_after(code: &Code, fun_idx: usize, choose_pc: usize, dst: Reg) -> bool {
    let fun = &code.funs[fun_idx];
    let len = fun.instructions.len();
    let start_pc = choose_pc + 1;
    if start_pc >= len {
        return true;
    }

    // `tainted_at_pc[p]` accumulates the set of registers that may hold the chosen value at PC `p`.
    let mut tainted_at_pc: Vec<FxHashSet<Reg>> = vec![FxHashSet::default(); len];
    tainted_at_pc[start_pc].insert(dst);

    let mut queue = VecDeque::new();
    queue.push_back(start_pc);
    let mut reads_buf: Vec<Reg> = Vec::new();

    while let Some(pc) = queue.pop_front() {
        let mut cur = tainted_at_pc[pc].clone();
        if cur.is_empty() {
            continue;
        }

        let instr = &fun.instructions[pc];
        match *instr {
            Instr::Move(d, s) => {
                if cur.contains(&s) {
                    cur.insert(d);
                } else {
                    cur.remove(&d);
                }
            }
            Instr::StoreField(slot, s) => {
                if cur.contains(&s) {
                    let is_write_only = fun
                        .owner
                        .is_some_and(|mid| code.is_field_unhashed(mid, slot as usize));
                    if !is_write_only {
                        return false;
                    }
                }
            }
            Instr::Receive(ref cases) => {
                for c in cases {
                    let target = c.target_pc as usize;
                    if target < len {
                        let mut next_set = cur.clone();
                        if let Some(pr) = c.payload_reg {
                            next_set.remove(&pr);
                        }
                        if merge_taint(&mut tainted_at_pc[target], &next_set) {
                            queue.push_back(target);
                        }
                    }
                }
                continue;
            }
            _ => {
                reads_buf.clear();
                collect_instr_reads(instr, &mut reads_buf);
                if reads_buf.iter().any(|r| cur.contains(r)) {
                    return false;
                }
                if let Some(w) = instr_written_reg(instr) {
                    cur.remove(&w);
                }
            }
        }

        // Propagate `cur` to CFG successors of `pc`.
        match *instr {
            Instr::Return(_) | Instr::Goto(_, _) | Instr::Raise(_, _) => {}
            Instr::Jump(target) => {
                let t = target as usize;
                if t < len && merge_taint(&mut tainted_at_pc[t], &cur) {
                    queue.push_back(t);
                }
            }
            Instr::JumpIfFalse(_, target) | Instr::JumpIfTrue(_, target) => {
                let t = target as usize;
                if t < len && merge_taint(&mut tainted_at_pc[t], &cur) {
                    queue.push_back(t);
                }
                if pc + 1 < len && merge_taint(&mut tainted_at_pc[pc + 1], &cur) {
                    queue.push_back(pc + 1);
                }
            }
            _ => {
                if pc + 1 < len && merge_taint(&mut tainted_at_pc[pc + 1], &cur) {
                    queue.push_back(pc + 1);
                }
            }
        }
    }

    true
}

fn merge_taint(dst: &mut FxHashSet<Reg>, incoming: &FxHashSet<Reg>) -> bool {
    let mut changed = false;
    for &r in incoming {
        if dst.insert(r) {
            changed = true;
        }
    }
    changed
}

fn collect_machine_reachable_funs(code: &Code, machine_id: u32) -> FxHashSet<FuncId> {
    let mut visited = FxHashSet::default();
    let mut worklist = Vec::new();
    if let Some(mdef) = code.machines.get(machine_id as usize) {
        for st in &mdef.states {
            if let Some(f) = st.entry
                && visited.insert(f)
            {
                worklist.push(f);
            }
            if let Some(f) = st.exit
                && visited.insert(f)
            {
                worklist.push(f);
            }
            for act in st.handlers.values() {
                match *act {
                    StateActionCode::Do { handler } if visited.insert(handler) => {
                        worklist.push(handler);
                    }
                    StateActionCode::Goto {
                        transition_fn: Some(tf),
                        ..
                    } if visited.insert(tf) => {
                        worklist.push(tf);
                    }
                    _ => {}
                }
            }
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

fn discover_creatable_non_main_machines(code: &Code, plan_idx: usize) -> Vec<u32> {
    let Some(plan) = code.plans.get(plan_idx) else {
        return Vec::new();
    };
    let Some(main_mid) = plan.main else {
        return Vec::new();
    };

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

    let mut visited: FxHashSet<(u32, Option<u32>)> = FxHashSet::default();
    let mut worklist = vec![(main_mid, main_iface)];
    visited.insert((main_mid, main_iface));

    let mut creatable = Vec::new();

    while let Some((mid, creator_iface)) = worklist.pop() {
        for fid in collect_machine_reachable_funs(code, mid) {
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
                        if !creatable.contains(&tmid) {
                            creatable.push(tmid);
                        }
                        if visited.insert((tmid, Some(bound_iface))) {
                            worklist.push((tmid, Some(bound_iface)));
                        }
                    }
                }
            }
        }
    }

    creatable
}

/// Sound `choose(n)` value-class symmetry reduction implementing [`Reduction`].
///
/// Statically analyzes `Code` to identify provably dead/symmetric `choose(n)` domains per
/// machine & domain bound (and supports explicit symmetric domain bounds), collapsing
/// redundant symmetric branches `1..k` to canonical representative `0` while preserving
/// every live branch and bug state.
#[derive(Debug)]
pub struct ChooseSymmetryReduction {
    _code: Arc<Code>,
    main_actor_id: Option<MachineInstanceId>,
    main_reachable_funs: FxHashSet<FuncId>,
    non_main_reachable_funs: FxHashSet<FuncId>,
    sites: Vec<ChooseSiteInfo>,
    explicit_symmetric_bounds: FxHashSet<usize>,
    pruned_actions: usize,
}

impl ChooseSymmetryReduction {
    /// Creates a new [`ChooseSymmetryReduction`] for plan `0` of `code`.
    pub fn new(code: Arc<Code>) -> Self {
        Self::for_plan(code, 0)
    }

    /// Creates a new [`ChooseSymmetryReduction`] for a specific `plan_idx` of `code`.
    pub fn for_plan(code: Arc<Code>, plan_idx: usize) -> Self {
        let sites = analyze_choose_sites(&code);
        let (main_actor_id, main_reachable_funs, non_main_reachable_funs) =
            if let Some(plan) = code.plans.get(plan_idx) {
                let main_actor = plan
                    .main
                    .map(|_| MachineInstanceId(plan.monitor_map.len() as u32));
                let main_funs = plan
                    .main
                    .map(|mid| collect_machine_reachable_funs(&code, mid))
                    .unwrap_or_default();
                let mut non_main_funs = FxHashSet::default();
                for tmid in discover_creatable_non_main_machines(&code, plan_idx) {
                    non_main_funs.extend(collect_machine_reachable_funs(&code, tmid));
                }
                (main_actor, main_funs, non_main_funs)
            } else {
                (None, FxHashSet::default(), FxHashSet::default())
            };

        Self {
            _code: code,
            main_actor_id,
            main_reachable_funs,
            non_main_reachable_funs,
            sites,
            explicit_symmetric_bounds: FxHashSet::default(),
            pruned_actions: 0,
        }
    }

    /// Explicitly marks `choose(bound)` domains of size `bound` as value-symmetric (all choices
    /// belong to a single equivalence class with canonical representative `0`).
    ///
    /// Fair `$$` choices (`ChooseSiteInfo::is_fair`) are NEVER collapsed even when `bound == 2`.
    pub fn with_symmetric_bound(mut self, bound: usize) -> Self {
        if bound >= 2 {
            self.explicit_symmetric_bounds.insert(bound);
        }
        self
    }

    /// Returns all statically analyzed `Choose` / `Nondet` sites in the program.
    pub fn choose_sites(&self) -> &[ChooseSiteInfo] {
        &self.sites
    }

    /// Returns the number of provably dead `Choose` / `Nondet` sites discovered statically.
    pub fn dead_choose_site_count(&self) -> usize {
        self.sites.iter().filter(|s| s.is_dead).count()
    }

    fn can_collapse_choose_group(&self, actor: MachineInstanceId, domain_size: usize) -> bool {
        if domain_size < 2 {
            return false;
        }

        let candidate_funs = if Some(actor) == self.main_actor_id {
            &self.main_reachable_funs
        } else {
            &self.non_main_reachable_funs
        };

        // Never collapse any domain that may belong to a fair `$$` (`Instr::Nondet(_, true)`)
        // site — even when `explicit_symmetric_bounds` includes `domain_size` (e.g. `2`).
        let has_matching_fair_site = self.sites.iter().any(|site| {
            candidate_funs.contains(&site.func_id)
                && site.is_fair
                && site.const_bound.is_none_or(|b| b == domain_size)
        });
        if has_matching_fair_site {
            return false;
        }
        if candidate_funs.is_empty()
            && self
                .sites
                .iter()
                .any(|site| site.is_fair && site.const_bound.is_none_or(|b| b == domain_size))
        {
            return false;
        }

        if self.explicit_symmetric_bounds.contains(&domain_size) {
            return true;
        }

        let mut matched_any = false;
        for site in &self.sites {
            if !candidate_funs.contains(&site.func_id) {
                continue;
            }
            let bound_matches = match site.const_bound {
                Some(b) => b == domain_size,
                None => true,
            };
            if !bound_matches {
                continue;
            }
            matched_any = true;
            if !site.is_dead || site.is_fair {
                return false;
            }
        }
        matched_any
    }

    /// Transport-independent `choose(n)` symmetry filtering over [`p_vm::BagAction`] slices.
    ///
    /// Collapses provably dead/symmetric `BagAction::Step(StepAction::Choose { actor, choice })`
    /// domains `0..k` to canonical representative `0`, leaving all `DeliverInbox` and `RunActor`
    /// actions untouched so it remains 100% sound under `TransportMode::UnorderedBag`.
    pub fn select_bag_actions(&mut self, enabled: &[p_vm::BagAction]) -> Vec<p_vm::BagAction> {
        let mut choose_counts: FxHashMap<MachineInstanceId, (usize, usize)> = FxHashMap::default();
        for &act in enabled {
            if let p_vm::BagAction::Step(StepAction::Choose { actor, choice }) = act {
                let entry = choose_counts.entry(actor).or_insert((0, 0));
                entry.0 += 1;
                if choice > entry.1 {
                    entry.1 = choice;
                }
            }
        }
        if choose_counts.is_empty() {
            return enabled.to_vec();
        }
        let mut collapsible_actors: FxHashSet<MachineInstanceId> = FxHashSet::default();
        for (actor, (count, max_choice)) in choose_counts {
            if count >= 2 && max_choice + 1 == count && self.can_collapse_choose_group(actor, count)
            {
                collapsible_actors.insert(actor);
            }
        }
        if collapsible_actors.is_empty() {
            return enabled.to_vec();
        }
        let mut out = Vec::with_capacity(enabled.len());
        for &act in enabled {
            match act {
                p_vm::BagAction::Step(StepAction::Choose { actor, choice })
                    if collapsible_actors.contains(&actor) =>
                {
                    if choice == 0 {
                        out.push(act);
                    } else {
                        self.pruned_actions += 1;
                    }
                }
                _ => out.push(act),
            }
        }
        out
    }
}

impl Reduction for ChooseSymmetryReduction {
    fn select_actions(&mut self, _state_hash: u128, enabled: &[StepAction]) -> Vec<StepAction> {
        // Count `StepAction::Choose` actions per actor and verify contiguous `0..k` coverage.
        let mut choose_counts: FxHashMap<MachineInstanceId, (usize, usize)> = FxHashMap::default();
        for &act in enabled {
            if let StepAction::Choose { actor, choice } = act {
                let entry = choose_counts.entry(actor).or_insert((0, 0));
                entry.0 += 1;
                if choice > entry.1 {
                    entry.1 = choice;
                }
            }
        }

        if choose_counts.is_empty() {
            return enabled.to_vec();
        }

        let mut collapsible_actors: FxHashSet<MachineInstanceId> = FxHashSet::default();
        for (actor, (count, max_choice)) in choose_counts {
            // Only collapse when we observe the complete `0..count` choice domain.
            if count >= 2 && max_choice + 1 == count && self.can_collapse_choose_group(actor, count)
            {
                collapsible_actors.insert(actor);
            }
        }

        if collapsible_actors.is_empty() {
            return enabled.to_vec();
        }

        let mut out = Vec::with_capacity(enabled.len());
        for &act in enabled {
            match act {
                StepAction::Choose { actor, choice } if collapsible_actors.contains(&actor) => {
                    if choice == 0 {
                        out.push(act);
                    } else {
                        self.pruned_actions += 1;
                    }
                }
                _ => out.push(act),
            }
        }
        out
    }

    fn select_unreduced(&mut self, state_hash: u128, enabled: &[StepAction]) -> Vec<StepAction> {
        // Merging equal choice values loses no behaviour, so it is not what a cycle endangers.
        let already_counted = self.pruned_actions;
        let selected = self.select_actions(state_hash, enabled);
        self.pruned_actions = already_counted;
        selected
    }

    fn on_transition(&mut self, _state_hash: u128, _action: StepAction, _meta: &TransitionMeta) {}

    fn pruned_count(&self) -> usize {
        self.pruned_actions
    }
}

/// Composes two [`Reduction`] strategies sequentially (`first` then `second`).
///
/// Enables combining [`crate::explicit::dpor::ActorDporReduction`] and
/// [`ChooseSymmetryReduction`] cleanly inside `ExplicitEngine::run_with_reduction`.
#[derive(Debug)]
pub struct CompositeReduction<A, B> {
    pub first: A,
    pub second: B,
}

impl<A: Reduction, B: Reduction> CompositeReduction<A, B> {
    /// Creates a composite reduction applying `first` followed by `second`.
    pub fn new(first: A, second: B) -> Self {
        Self { first, second }
    }
}

impl<A: Reduction, B: Reduction> Reduction for CompositeReduction<A, B> {
    fn select_actions(&mut self, state_hash: u128, enabled: &[StepAction]) -> Vec<StepAction> {
        let filtered = self.first.select_actions(state_hash, enabled);
        self.second.select_actions(state_hash, &filtered)
    }

    fn select_unreduced(&mut self, state_hash: u128, enabled: &[StepAction]) -> Vec<StepAction> {
        let filtered = self.first.select_unreduced(state_hash, enabled);
        self.second.select_unreduced(state_hash, &filtered)
    }

    fn on_transition(&mut self, state_hash: u128, action: StepAction, meta: &TransitionMeta) {
        self.first.on_transition(state_hash, action, meta);
        self.second.on_transition(state_hash, action, meta);
    }

    fn on_backtrack(&mut self, state_hash: u128) {
        self.first.on_backtrack(state_hash);
        self.second.on_backtrack(state_hash);
    }

    fn reset(&mut self) {
        self.first.reset();
        self.second.reset();
    }

    fn pruned_count(&self) -> usize {
        self.first.pruned_count() + self.second.pruned_count()
    }
}
