//! Opt-in scalarset-gated machine-ID symmetry reduction (Specialist `W4-D`).
//!
//! # Mathematical Foundation
//! In distributed P protocols with a homogeneous pool of `N` identical-role machines spawned from
//! the same `(machine_id, interface_id)` definition (such as `N` Workers, Clients, or Replicas),
//! global states that differ solely by permuting runtime [`MachineInstanceId`]s within an eligible
//! scalarset pool — consistently across all machine fields, monitor fields, inbox payloads/senders,
//! suspended call frames/continuations, and actor slot positions — are **strongly bisimilar**
//! provided the program never inspects raw numeric machine IDs.
//!
//! ## Soundness Gate (Scalarset Eligibility)
//! [`ScalarsetSymmetry::analyze`] statically inspects every compiled function in [`Code`] via
//! interprocedural taint/type analysis and automatically rejects any machine pool whose IDs can
//! participate in a symmetry-breaking operation:
//! - Coercion (`to`) to a non-machine/non-interface/non-`any` type,
//! - String formatting (`format(...)`) whose result escapes beyond diagnostic-only (`print` or
//!   `assert`/`assume` message) contexts,
//! - Positional indexing (`IndexGet`) into a `set` containing machine IDs (because `p-vm` stores
//!   `Value::Set` sorted by raw `MachineInstanceId`),
//! - `keys(...)` / `values(...)` extraction from a `map` keyed by machine IDs (which converts an
//!   unordered map into a `seq` ordered by raw `MachineInstanceId`),
//! - Passing machine IDs (or machine sets/maps) to foreign Rust functions.
//!
//! Ordered comparisons (`<`, `<=`, `>`, `>=`) need no check: they take only numbers and strings.
//!
//! ## Canonical Orbit Representative
//! [`ScalarsetSymmetry::canonical_state_bytes`] and [`ScalarsetSymmetry::canonical_state_hash`]
//! compute a canonical representative $\text{encode}(\pi(s))$ for a valid pool-preserving
//! bijection $\pi$ using:
//! 1. **Permutation-invariant partition refinement** (structural skeletons + incoming reference
//!    profiles from fixed actors/monitors and resolved singletons),
//! 2. **Independent-bucket collapse** (O(N) handling of arbitrarily large pools of mutually
//!    non-referencing identical actors with zero permutation search), and
//! 3. **Exact lexicographic minimization** across coupled tied buckets (e.g., symmetric rings)
//!    up to [`ScalarsetConfig::max_permutations`].
//!
//! Because every candidate encoding is the exact encoding of $\pi(s)$ for a valid automorphism
//! $\pi$, quotienting the visited set by the canonical representative is **100% sound for safety
//! and deadlock verification** (zero missed bugs) while achieving up to **$N!$ exponential
//! state-space collapse**.
//!
//! > Note: When scalarset symmetry quotienting is active in `ExplicitEngine`, cyclic Emerson-Lei
//! > weak-fairness SCC liveness checking is disabled because quotient cycles may permute concrete
//! > actor identities around the cycle; all safety checks (assertions, unhandled events, null
//! > targets, queue overflow, deadlocks) and terminal hot-monitor checks remain active.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use p_ir::p_sema::hir::CollectionOp;
use p_ir::p_sema::ty::PType;
use p_vm::code::{Code, CodeConst, Instr, RecvCaseCode, Reg, StateActionCode};
use p_vm::runtime::{
    CallFrame, ChooseDomain, MachineInstance, MachineStage, MonitorInstance, QueuedEvent, Runtime,
    TransitionCont,
};
use p_vm::value::{CANONICAL_NAN_BITS, StringInterner, Value};
use p_vm::{BufferKind, MachineInstanceId};
use rustc_hash::FxHashSet;

/// Default cap on candidate permutations evaluated across coupled tied buckets.
pub const DEFAULT_MAX_PERMUTATIONS: usize = 720;

/// Configuration for [`ScalarsetSymmetry`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScalarsetConfig {
    /// Optional explicit allowlist of P machine names eligible for scalarset symmetry.
    ///
    /// When `None`, every non-monitor machine that passes the automatic static soundness gate is
    /// eligible. Even when an explicit allowlist is provided, the automatic soundness gate STILL
    /// rejects any machine whose IDs participate in a symmetry-breaking operation!
    pub allowlist: Option<Vec<String>>,
    /// Maximum number of candidate permutations evaluated across coupled tied buckets
    /// (default `720` = `6!`). Independent identical-actor buckets collapse in O(N) regardless of
    /// pool size and do not consume this budget.
    pub max_permutations: usize,
    /// The buffer of machines that do not declare one.
    pub default_buffer: BufferKind,
    /// When `true` (default), excludes write-only unhashed fields (`code.is_field_unhashed`)
    /// from canonical state keys and skeletons (matching `ExplicitConfig::enable_unhashed`).
    pub respect_unhashed: bool,
}

impl Default for ScalarsetConfig {
    fn default() -> Self {
        Self {
            allowlist: None,
            max_permutations: DEFAULT_MAX_PERMUTATIONS,
            default_buffer: BufferKind::Queue,
            respect_unhashed: true,
        }
    }
}

/// Reason why a P machine definition was rejected by the scalarset soundness gate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IneligibilityReason {
    /// `spec` and `scenario` monitors are fixed global observers and never form scalarset pools.
    IsMonitor,
    /// Machine name was not included in [`ScalarsetConfig::allowlist`].
    NotInAllowlist,
    /// Machine IDs may be coerced (`to`) into a non-machine/non-interface/non-`any` type.
    NonMachineCoercion,
    /// Machine IDs may be formatted (`format(...)`) into a string escaping diagnostic-only use.
    FormatEscape,
    /// A `set` containing machine IDs may be indexed positionally (`IndexGet`).
    OrderedSetIndexing,
    /// `keys(...)` or `values(...)` may be extracted from a `map` keyed by machine IDs.
    OrderedMapKeyOrder,
    /// Machine IDs (or machine sets/maps) may be passed to a foreign Rust function.
    ForeignCallEscape,
    /// Interprocedural taint fixpoint did not converge within the safety iteration cap.
    AnalysisNonConvergent,
}

impl IneligibilityReason {
    /// What the program does that tells machines apart, for a sentence that starts "the program ".
    fn describe(self) -> &'static str {
        match self {
            Self::IsMonitor => "uses a spec",
            Self::NotInAllowlist => "has them outside the allowed list",
            Self::NonMachineCoercion => "converts one to another type",
            Self::FormatEscape => "uses text made from one",
            Self::OrderedSetIndexing => "uses the order of a set that may hold them",
            Self::OrderedMapKeyOrder => "lists the keys or values of a map from them",
            Self::ForeignCallEscape => "passes one to a foreign function",
            Self::AnalysisNonConvergent => "is too complex to analyse",
        }
    }
}

/// Per-machine eligibility verdict produced by [`ScalarsetSymmetry::analyze`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScalarsetPoolReport {
    pub machine_id: u32,
    pub machine_name: String,
    pub eligible: bool,
    pub reason: Option<IneligibilityReason>,
}

/// Analyzed scalarset machine-ID symmetry engine (`Send + Sync`).
#[derive(Debug, Clone)]
pub struct ScalarsetSymmetry {
    config: ScalarsetConfig,
    eligible_machines: BTreeSet<u32>,
    reports: Vec<ScalarsetPoolReport>,
}

impl ScalarsetSymmetry {
    /// Statically analyzes `code` for `plan_idx` and builds a sound [`ScalarsetSymmetry`] engine.
    pub fn analyze(code: &Code, plan_idx: usize, config: &ScalarsetConfig) -> Self {
        let rejections = analyze_symmetry_breaking_ops(code, plan_idx);
        let mut eligible_machines = BTreeSet::new();
        let mut reports = Vec::with_capacity(code.machines.len());

        for mdef in &code.machines {
            let mid = mdef.id;
            let name = mdef.name.to_string();
            let reason = if mdef.is_monitor() {
                Some(IneligibilityReason::IsMonitor)
            } else if let Some(ref allow) = config.allowlist
                && !allow.iter().any(|allowed| allowed == &name)
            {
                Some(IneligibilityReason::NotInAllowlist)
            } else if let Some(&rej) = rejections.per_machine.get(&mid) {
                Some(rej)
            } else {
                rejections.wildcard
            };

            let eligible = reason.is_none();
            if eligible {
                eligible_machines.insert(mid);
            }
            reports.push(ScalarsetPoolReport {
                machine_id: mid,
                machine_name: name,
                eligible,
                reason,
            });
        }

        Self {
            config: config.clone(),
            eligible_machines,
            reports,
        }
    }

    /// Returns `true` iff `machine_id` passed the scalarset soundness gate (and optional allowlist).
    #[inline]
    pub fn is_machine_eligible(&self, machine_id: u32) -> bool {
        self.eligible_machines.contains(&machine_id)
    }

    /// Returns `true` iff at least one non-monitor machine definition is scalarset-eligible.
    #[inline]
    pub fn has_eligible_pools(&self) -> bool {
        !self.eligible_machines.is_empty()
    }

    /// Set of eligible `machine_id`s.
    #[inline]
    pub fn eligible_machine_ids(&self) -> &BTreeSet<u32> {
        &self.eligible_machines
    }

    /// Per-machine eligibility diagnostics explaining why each pool was accepted or rejected.
    #[inline]
    pub fn pool_reports(&self) -> &[ScalarsetPoolReport] {
        &self.reports
    }

    /// Why the kinds of machines in the plan cannot be exchanged. Empty if all of them can.
    pub(crate) fn describe_rejections(&self, code: &Code, plan_idx: usize) -> String {
        let bound: BTreeSet<u32> = code
            .plans
            .get(plan_idx)
            .map(|plan| plan.interface_def.values().copied().collect())
            .unwrap_or_default();
        let mut names: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for report in &self.reports {
            if let Some(reason) = report.reason
                && bound.contains(&report.machine_id)
            {
                let list = names.entry(reason.describe()).or_default();
                list.push(&report.machine_name);
            }
        }
        let parts: Vec<String> = names
            .iter()
            .map(|(why, machines)| {
                format!(
                    "{} cannot be exchanged, because the program {why}",
                    machines.join(", ")
                )
            })
            .collect();
        parts.join("; ")
    }

    /// Computes the canonical symmetry-quotiented byte key for `rt`.
    pub fn canonical_state_bytes(&self, rt: &Runtime) -> Box<[u8]> {
        let default_buffer = self.config.default_buffer;
        let num_monitors = rt.monitors().len();
        let num_machines = rt.machines().len();
        let total_ids = num_monitors + num_machines;

        // Partition eligible actors into pools keyed by `(machine_id, interface_id)`.
        let mut pool_map: BTreeMap<(u32, Option<u32>), Vec<usize>> = BTreeMap::new();
        for m in rt.machines() {
            if self.is_machine_eligible(m.machine_id) {
                pool_map
                    .entry((m.machine_id, m.interface_id))
                    .or_default()
                    .push(m.id.0 as usize);
            }
        }

        // Only pools with >= 2 live/halted instances have non-trivial permutations.
        let pools: Vec<Vec<usize>> = pool_map
            .into_values()
            .filter(|members| members.len() >= 2)
            .collect();

        let respect_unhashed = self.config.respect_unhashed;

        if pools.is_empty() {
            let identity: Vec<usize> = (0..total_ids).collect();
            return encode_permuted_state(
                rt,
                &identity,
                &identity,
                default_buffer,
                respect_unhashed,
            )
            .into_boxed_slice();
        }

        let mut pool_of: Vec<Option<usize>> = vec![None; total_ids];
        let mut color: Vec<usize> = vec![0; total_ids];
        let mut total_pool_members = 0usize;
        for (p_idx, members) in pools.iter().enumerate() {
            total_pool_members += members.len();
            for &id in members {
                pool_of[id] = Some(p_idx);
                color[id] = p_idx;
            }
        }

        // Invariant partition refinement (Weisfeiler-Leman style coloring).
        let mut is_singleton: Vec<bool> = vec![false; total_ids];
        let mut prev_num_colors = pools.len();
        let max_rounds = total_pool_members.max(2);

        for round in 0..max_rounds {
            // Recompute which pool members currently have a unique color within their pool.
            is_singleton.fill(false);
            for members in &pools {
                let mut counts: BTreeMap<usize, usize> = BTreeMap::new();
                for &id in members {
                    *counts.entry(color[id]).or_default() += 1;
                }
                for &id in members {
                    if counts[&color[id]] == 1 {
                        is_singleton[id] = true;
                    }
                }
            }

            // Collect incoming structural reference profiles from fixed actors/monitors and
            // resolved singleton pool members.
            let incoming = collect_incoming_profiles(
                rt,
                &pool_of,
                &color,
                &is_singleton,
                default_buffer,
                respect_unhashed,
            );

            let mut next_color = color.clone();
            let mut next_color_id = 0usize;

            for (p_idx, members) in pools.iter().enumerate() {
                let mut sigs: Vec<(Vec<u8>, usize)> = Vec::with_capacity(members.len());
                for &id in members {
                    let mut sig = Vec::with_capacity(128);
                    write_var_u64(&mut sig, p_idx as u64);
                    write_var_u64(&mut sig, color[id] as u64);
                    let m = &rt.machines()[id - num_monitors];
                    encode_actor_skeleton(
                        &mut sig,
                        rt.code(),
                        rt.strings(),
                        m,
                        id,
                        &pool_of,
                        &color,
                        default_buffer,
                        respect_unhashed,
                    );
                    if let Some(prof) = incoming.get(&id) {
                        write_var_u64(&mut sig, prof.len() as u64);
                        for entry in prof {
                            write_bytes_lp(&mut sig, entry);
                        }
                    } else {
                        write_var_u64(&mut sig, 0);
                    }
                    sigs.push((sig, id));
                }
                sigs.sort();

                for i in 0..sigs.len() {
                    if i > 0 && sigs[i].0 != sigs[i - 1].0 {
                        next_color_id += 1;
                    }
                    next_color[sigs[i].1] = next_color_id;
                }
                next_color_id += 1;
            }

            color = next_color;
            if round >= 1 && next_color_id == prev_num_colors {
                break;
            }
            prev_num_colors = next_color_id;
        }

        // Build ordered color buckets per pool.
        // Each bucket entry is `(canonical_slots, member_ids)`.
        let mut pool_buckets: Vec<(Vec<usize>, Vec<Vec<usize>>)> = Vec::with_capacity(pools.len());
        let mut tied_ids: FxHashSet<usize> = FxHashSet::default();

        for members in &pools {
            let mut slots = members.clone();
            slots.sort_unstable();

            let mut by_color: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
            for &id in members {
                by_color.entry(color[id]).or_default().push(id);
            }
            let mut buckets = Vec::with_capacity(by_color.len());
            for (_, mut ids) in by_color {
                ids.sort_unstable();
                if ids.len() > 1 {
                    for &id in &ids {
                        tied_ids.insert(id);
                    }
                }
                buckets.push(ids);
            }
            pool_buckets.push((slots, buckets));
        }

        // Determine which size > 1 buckets are coupled (have cross-references among tied IDs).
        let coupled_tied = find_coupled_tied_ids(rt, &tied_ids, respect_unhashed);

        // Build base permutation and list of coupled bucket ranges to permute.
        let mut base_perm: Vec<usize> = (0..total_ids).collect();
        let mut permute_groups: Vec<(Vec<usize>, Vec<usize>)> = Vec::new();

        for (slots, buckets) in &pool_buckets {
            let mut cursor = 0usize;
            for bucket in buckets {
                let target_slots = slots[cursor..cursor + bucket.len()].to_vec();
                cursor += bucket.len();

                let is_coupled =
                    bucket.len() > 1 && bucket.iter().any(|id| coupled_tied.contains(id));
                if is_coupled {
                    permute_groups.push((target_slots, bucket.clone()));
                } else {
                    for (&member_id, &slot_id) in bucket.iter().zip(target_slots.iter()) {
                        base_perm[member_id] = slot_id;
                    }
                }
            }
        }

        if permute_groups.is_empty() {
            let inv_perm = invert_perm(&base_perm);
            return encode_permuted_state(
                rt,
                &base_perm,
                &inv_perm,
                default_buffer,
                respect_unhashed,
            )
            .into_boxed_slice();
        }

        // Enumerate permutations across coupled buckets up to `self.config.max_permutations`
        // and select the exact lexicographically minimal canonical byte representation.
        let mut best: Option<Vec<u8>> = None;
        let mut budget = self.config.max_permutations.max(1);
        let mut cur_perm = base_perm;

        enumerate_group_permutations(
            rt,
            &permute_groups,
            0,
            &mut cur_perm,
            default_buffer,
            respect_unhashed,
            &mut budget,
            &mut best,
        );

        best.expect("at least one candidate permutation is always evaluated")
            .into_boxed_slice()
    }

    /// Computes the canonical symmetry-quotiented 128-bit state hash for `rt`.
    pub fn canonical_state_hash(&self, rt: &Runtime) -> u128 {
        let bytes = self.canonical_state_bytes(rt);
        hash128_bytes(&bytes)
    }
}

fn invert_perm(perm: &[usize]) -> Vec<usize> {
    let mut inv = vec![0usize; perm.len()];
    for (orig, &mapped) in perm.iter().enumerate() {
        inv[mapped] = orig;
    }
    inv
}

#[allow(clippy::too_many_arguments)]
fn enumerate_group_permutations(
    rt: &Runtime,
    groups: &[(Vec<usize>, Vec<usize>)],
    group_idx: usize,
    cur_perm: &mut [usize],
    default_buffer: BufferKind,
    respect_unhashed: bool,
    budget: &mut usize,
    best: &mut Option<Vec<u8>>,
) {
    if *budget == 0 {
        return;
    }
    if group_idx == groups.len() {
        *budget -= 1;
        let inv = invert_perm(cur_perm);
        let encoded = encode_permuted_state(rt, cur_perm, &inv, default_buffer, respect_unhashed);
        let replace = match best {
            None => true,
            Some(prev) => encoded < *prev,
        };
        if replace {
            *best = Some(encoded);
        }
        return;
    }

    let (ref target_slots, ref members) = groups[group_idx];
    let mut order = members.clone();
    permute_slice_rec(&mut order, 0, &mut |ordered_members| {
        if *budget == 0 {
            return;
        }
        for (&member_id, &slot_id) in ordered_members.iter().zip(target_slots.iter()) {
            cur_perm[member_id] = slot_id;
        }
        enumerate_group_permutations(
            rt,
            groups,
            group_idx + 1,
            cur_perm,
            default_buffer,
            respect_unhashed,
            budget,
            best,
        );
    });
}

fn permute_slice_rec<F: FnMut(&[usize])>(slice: &mut [usize], start: usize, cb: &mut F) {
    if start + 1 >= slice.len() {
        cb(slice);
        return;
    }
    for i in start..slice.len() {
        slice.swap(start, i);
        permute_slice_rec(slice, start + 1, cb);
        slice.swap(start, i);
    }
}

// ---------------------------------------------------------------------------
// Static Soundness Gate: Interprocedural Machine-ID Symmetry Analysis
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct OriginSet {
    all: bool,
    machines: BTreeSet<u32>,
}

impl OriginSet {
    fn is_empty(&self) -> bool {
        !self.all && self.machines.is_empty()
    }

    fn insert_machine(&mut self, mid: u32) -> bool {
        if self.all {
            return false;
        }
        self.machines.insert(mid)
    }

    fn set_all(&mut self) -> bool {
        if self.all {
            return false;
        }
        self.all = true;
        self.machines.clear();
        true
    }

    fn merge(&mut self, other: &Self) -> bool {
        if other.all {
            return self.set_all();
        }
        if self.all {
            return false;
        }
        let mut changed = false;
        for &mid in &other.machines {
            if self.machines.insert(mid) {
                changed = true;
            }
        }
        changed
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct RegTaint {
    /// Machine IDs that may appear directly or nested inside this register's value.
    machine_refs: OriginSet,
    /// Machine IDs that may appear inside elements of a `Value::Set` held in this register.
    set_machine_refs: OriginSet,
    /// Machine IDs that may appear inside keys of a `Value::Map` held in this register.
    map_key_machine_refs: OriginSet,
}

impl RegTaint {
    fn any_non_empty(&self) -> bool {
        !self.machine_refs.is_empty()
            || !self.set_machine_refs.is_empty()
            || !self.map_key_machine_refs.is_empty()
    }

    fn all_origins(&self) -> OriginSet {
        let mut out = self.machine_refs.clone();
        out.merge(&self.set_machine_refs);
        out.merge(&self.map_key_machine_refs);
        out
    }

    fn merge(&mut self, other: &Self) -> bool {
        let c1 = self.machine_refs.merge(&other.machine_refs);
        let c2 = self.set_machine_refs.merge(&other.set_machine_refs);
        let c3 = self.map_key_machine_refs.merge(&other.map_key_machine_refs);
        c1 || c2 || c3
    }
}

#[derive(Default)]
struct RejectionTable {
    wildcard: Option<IneligibilityReason>,
    per_machine: BTreeMap<u32, IneligibilityReason>,
}

impl RejectionTable {
    fn reject(&mut self, origins: &OriginSet, reason: IneligibilityReason) {
        if origins.all {
            if self.wildcard.is_none() {
                self.wildcard = Some(reason);
            }
            return;
        }
        for &mid in &origins.machines {
            self.per_machine.entry(mid).or_insert(reason);
        }
    }
}

fn resolve_interface_machines_exact(code: &Code, plan_idx: usize, iface_id: u32) -> OriginSet {
    let mut out = OriginSet::default();
    if let Some(plan) = code.plans.get(plan_idx) {
        if let Some(&mid) = plan.interface_def.get(&iface_id) {
            out.insert_machine(mid);
        }
        for links in plan.link_map.values() {
            if let Some(&bound) = links.get(&iface_id)
                && let Some(&mid) = plan.interface_def.get(&bound)
            {
                out.insert_machine(mid);
            }
        }
    }
    if let Some(idef) = code.interfaces.get(iface_id as usize)
        && let Some(mid) = idef.implicit_machine
    {
        out.insert_machine(mid);
    }
    out
}

fn resolve_interface_machines(code: &Code, plan_idx: usize, iface_id: u32) -> OriginSet {
    let mut out = resolve_interface_machines_exact(code, plan_idx, iface_id);
    if out.is_empty() {
        out.set_all();
    }
    out
}

/// Resolves every machine definition that can inhabit `PType::Interface(iface_id)` via either
/// explicit plan/implicit bindings OR P permission subtyping (`idef.receives ⊆ mdef.receives`).
fn resolve_interface_subtype_machines(code: &Code, plan_idx: usize, iface_id: u32) -> OriginSet {
    let mut out = resolve_interface_machines_exact(code, plan_idx, iface_id);
    if let Some(idef) = code.interfaces.get(iface_id as usize) {
        for mdef in &code.machines {
            if !mdef.is_monitor() && idef.receives.is_subset(&mdef.receives) {
                out.insert_machine(mdef.id);
            }
        }
    } else {
        out.set_all();
    }
    if out.is_empty() {
        out.set_all();
    }
    out
}

fn taint_from_ptype(code: &Code, plan_idx: usize, ty: &PType) -> RegTaint {
    let mut t = RegTaint::default();
    match ty {
        PType::NamedMachine(mid) => {
            t.machine_refs.insert_machine(mid.0);
            if let Some(req) = code.machines.get(mid.0 as usize) {
                for mdef in &code.machines {
                    if !mdef.is_monitor() && req.receives.is_subset(&mdef.receives) {
                        t.machine_refs.insert_machine(mdef.id);
                    }
                }
            }
        }
        PType::Interface(iid) => {
            t.machine_refs = resolve_interface_subtype_machines(code, plan_idx, iid.0);
        }
        PType::Machine | PType::EventSet(_) => {
            t.machine_refs.set_all();
        }
        PType::Any => {
            t.machine_refs.set_all();
            t.set_machine_refs.set_all();
            t.map_key_machine_refs.set_all();
        }
        PType::Set(elem) => {
            let inner = taint_from_ptype(code, plan_idx, elem);
            t.merge(&inner);
            t.set_machine_refs.merge(&inner.machine_refs);
        }
        PType::Map(k, v) => {
            let kt = taint_from_ptype(code, plan_idx, k);
            let vt = taint_from_ptype(code, plan_idx, v);
            t.merge(&kt);
            t.merge(&vt);
            t.map_key_machine_refs.merge(&kt.machine_refs);
        }
        PType::Seq(elem) | PType::Option(elem) => {
            let inner = taint_from_ptype(code, plan_idx, elem);
            t.merge(&inner);
        }
        PType::Tuple(elems) => {
            for e in elems {
                let et = taint_from_ptype(code, plan_idx, e);
                t.merge(&et);
            }
        }
        PType::NamedTuple(fields) => {
            for (_, ft) in fields {
                let et = taint_from_ptype(code, plan_idx, ft);
                t.merge(&et);
            }
        }
        PType::Null
        | PType::Bool
        | PType::Int
        | PType::Float
        | PType::String
        | PType::Event
        | PType::Data
        | PType::Enum(_)
        | PType::Foreign(_)
        | PType::EventInstance(_)
        | PType::Error => {}
    }
    t
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
enum EventProv {
    Unwritten,
    Const(u32),
    Unknown,
}

impl EventProv {
    #[inline]
    fn as_const(self) -> Option<u32> {
        match self {
            Self::Const(ev) => Some(ev),
            Self::Unwritten | Self::Unknown => None,
        }
    }
}

fn join_event_prov(a: EventProv, b: EventProv) -> EventProv {
    match (a, b) {
        (EventProv::Unwritten, x) | (x, EventProv::Unwritten) => x,
        (x, y) if x == y => x,
        _ => EventProv::Unknown,
    }
}

fn join_event_prov_vec(dst: &mut [EventProv], incoming: &[EventProv]) -> bool {
    let mut changed = false;
    for (d, &inc) in dst.iter_mut().zip(incoming.iter()) {
        let next = join_event_prov(*d, inc);
        if next != *d {
            *d = next;
            changed = true;
        }
    }
    changed
}

/// Computes exact per-PC constant-event register provenance (`state_at_pc[pc][reg]`).
fn analyze_const_events(code: &Code, fun_idx: usize) -> Vec<Vec<EventProv>> {
    let fun = &code.funs[fun_idx];
    let len = fun.instructions.len();
    let nregs = fun.num_regs as usize;
    if len == 0 {
        return Vec::new();
    }

    let mut state_at_pc = vec![vec![EventProv::Unwritten; nregs]; len];
    let mut visited = vec![false; len];
    for slot in state_at_pc[0].iter_mut().take(fun.num_params as usize) {
        *slot = EventProv::Unknown;
    }

    let mut queue = VecDeque::new();
    visited[0] = true;
    queue.push_back(0usize);

    let set_reg = |regs: &mut [EventProv], r: Reg, v: EventProv| {
        if let Some(slot) = regs.get_mut(r as usize) {
            *slot = v;
        }
    };

    while let Some(pc) = queue.pop_front() {
        let mut out = state_at_pc[pc].clone();
        let instr = &fun.instructions[pc];

        match *instr {
            Instr::LoadConst(dst, cidx) => {
                let kind = match code.consts.get(cidx as usize) {
                    Some(CodeConst::Event(ev_id)) => EventProv::Const(*ev_id),
                    _ => EventProv::Unknown,
                };
                set_reg(&mut out, dst, kind);
            }
            Instr::Move(dst, src)
            | Instr::OptionValue(dst, src)
            | Instr::CastAs(dst, src, _)
            | Instr::CoerceTo(dst, src, _) => {
                let next = match out.get(src as usize).copied().unwrap_or(EventProv::Unknown) {
                    EventProv::Const(ev) => EventProv::Const(ev),
                    EventProv::Unwritten | EventProv::Unknown => EventProv::Unknown,
                };
                set_reg(&mut out, dst, next);
            }
            Instr::Receive(ref cases) => {
                for c in cases {
                    let target = c.target_pc as usize;
                    if target < len {
                        let mut case_out = out.clone();
                        if let Some(r) = c.payload_reg {
                            set_reg(&mut case_out, r, EventProv::Unknown);
                        }
                        let changed = join_event_prov_vec(&mut state_at_pc[target], &case_out);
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
                    set_reg(&mut out, dst, EventProv::Unknown);
                }
            }
        }

        let mut push_succ = |target: usize, next_state: &[EventProv]| {
            if target < len {
                let changed = join_event_prov_vec(&mut state_at_pc[target], next_state);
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

fn deliver_event_taint_to_machine(
    mid: usize,
    ev_opt: Option<u32>,
    payload_t: &RegTaint,
    machine_event_taints: &mut [BTreeMap<u32, RegTaint>],
    machine_any_event_taint: &mut [RegTaint],
) -> bool {
    if let Some(ev_id) = ev_opt {
        if let Some(map) = machine_event_taints.get_mut(mid) {
            return map.entry(ev_id).or_default().merge(payload_t);
        }
    } else if let Some(slot) = machine_any_event_taint.get_mut(mid) {
        return slot.merge(payload_t);
    }
    false
}

fn is_machine_preserving_coercion(ty: &PType) -> bool {
    matches!(
        ty,
        PType::Machine
            | PType::Any
            | PType::NamedMachine(_)
            | PType::Interface(_)
            | PType::EventSet(_)
    )
}

/// Generous safety iteration cap for interprocedural taint fixed-point analysis.
const MAX_TAINT_FIXPOINT_ITERS: usize = 64;

fn analyze_symmetry_breaking_ops(code: &Code, plan_idx: usize) -> RejectionTable {
    let n_funs = code.funs.len();
    let n_machines = code.machines.len();
    let mut param_taints: Vec<Vec<RegTaint>> = code
        .funs
        .iter()
        .map(|f| vec![RegTaint::default(); f.num_params as usize])
        .collect();
    let mut ret_taints: Vec<RegTaint> = vec![RegTaint::default(); n_funs];
    let mut definitions = code.definitions_of_driver(plan_idx);
    definitions.extend(
        code.plans[plan_idx]
            .defines
            .iter()
            .map(|&(open, fun)| (open, fun, 0)),
    );

    // Per-PC constant event provenance for resolving `Send` / `Announce` / `Raise` event targets.
    let const_events: Vec<Vec<Vec<EventProv>>> = (0..n_funs)
        .map(|fid| analyze_const_events(code, fid))
        .collect();

    // Dynamic payload taints sent/announced/raised to each machine (per concrete event ID + wildcard).
    let mut machine_event_taints: Vec<BTreeMap<u32, RegTaint>> = vec![BTreeMap::new(); n_machines];
    let mut machine_any_event_taint: Vec<RegTaint> = vec![RegTaint::default(); n_machines];

    // Seed per-machine field taints from declared PTypes (and propagate StoreField -> LoadField).
    let mut field_taints: Vec<Vec<RegTaint>> = code
        .machines
        .iter()
        .map(|mdef| {
            mdef.fields
                .iter()
                .map(|f| {
                    code.types
                        .get(f.ty as usize)
                        .map(|ty| taint_from_ptype(code, plan_idx, ty))
                        .unwrap_or_default()
                })
                .collect()
        })
        .collect();

    // Seed entry & state-handler parameter taints from declared machine / event payload types.
    for mdef in &code.machines {
        let entry_payload = taint_from_ptype(code, plan_idx, &code.types[mdef.payload_ty as usize]);
        for st in &mdef.states {
            if let Some(efid) = st.entry
                && let Some(slot) = param_taints
                    .get_mut(efid as usize)
                    .and_then(|v| v.first_mut())
                && st.is_start
            {
                slot.merge(&entry_payload);
            }
            for (&ev_id, act) in &st.handlers {
                let ev_taint = code
                    .events
                    .get(ev_id as usize)
                    .map(|e| taint_from_ptype(code, plan_idx, &code.types[e.payload_ty as usize]))
                    .unwrap_or_default();
                match *act {
                    StateActionCode::Do { handler } => {
                        if let Some(slot) = param_taints
                            .get_mut(handler as usize)
                            .and_then(|v| v.first_mut())
                        {
                            slot.merge(&ev_taint);
                        }
                    }
                    StateActionCode::Goto {
                        target,
                        transition_fn,
                    } => {
                        if let Some(tf) = transition_fn
                            && let Some(slot) = param_taints
                                .get_mut(tf as usize)
                                .and_then(|v| v.first_mut())
                        {
                            slot.merge(&ev_taint);
                        }
                        if let Some(target_entry) =
                            mdef.states.get(target as usize).and_then(|s| s.entry)
                            && let Some(slot) = param_taints
                                .get_mut(target_entry as usize)
                                .and_then(|v| v.first_mut())
                        {
                            slot.merge(&ev_taint);
                        }
                    }
                    StateActionCode::Defer | StateActionCode::Ignore => {}
                }
            }
        }
    }

    // Interprocedural fixed-point propagation of parameter/field/return/event-payload taints.
    let mut func_reg_taints: Vec<Vec<RegTaint>> = code
        .funs
        .iter()
        .map(|f| vec![RegTaint::default(); f.num_regs as usize])
        .collect();

    let mut converged = false;
    for _iter in 0..MAX_TAINT_FIXPOINT_ITERS {
        let mut any_changed = false;

        // A call of an open function is a call of its definition.
        for &(open, fun, captured) in &definitions {
            let (open, fun) = (open as usize, fun as usize);
            let args = param_taints[open].clone();
            let own = param_taints[fun].iter_mut().skip(captured as usize);
            for (param, arg) in own.zip(&args) {
                any_changed |= param.merge(arg);
            }
            let result = ret_taints[fun].clone();
            any_changed |= ret_taints[open].merge(&result);
        }

        // Propagate dynamically sent/announced/raised event payload taints into matching state
        // handlers (`Do`, `Goto` transition_fn, and `Goto` target state `entry`).
        for mdef in &code.machines {
            let mid = mdef.id as usize;
            let ev_map = &machine_event_taints[mid];
            let any_ev = &machine_any_event_taint[mid];
            if ev_map.is_empty() && !any_ev.any_non_empty() {
                continue;
            }
            for st in &mdef.states {
                for (&ev_id, act) in &st.handlers {
                    let specific = ev_map.get(&ev_id);
                    if specific.is_none() && !any_ev.any_non_empty() {
                        continue;
                    }
                    let mut merge_into = |fid: u32| {
                        if let Some(slot) = param_taints
                            .get_mut(fid as usize)
                            .and_then(|v| v.first_mut())
                        {
                            if let Some(st_t) = specific {
                                any_changed |= slot.merge(st_t);
                            }
                            if any_ev.any_non_empty() {
                                any_changed |= slot.merge(any_ev);
                            }
                        }
                    };
                    match *act {
                        StateActionCode::Do { handler } => merge_into(handler),
                        StateActionCode::Goto {
                            target,
                            transition_fn,
                        } => {
                            if let Some(tf) = transition_fn {
                                merge_into(tf);
                            }
                            if let Some(target_entry) =
                                mdef.states.get(target as usize).and_then(|s| s.entry)
                            {
                                merge_into(target_entry);
                            }
                        }
                        StateActionCode::Defer | StateActionCode::Ignore => {}
                    }
                }
            }
        }

        for fid in 0..n_funs {
            let fun = &code.funs[fid];
            if fun.is_foreign {
                continue;
            }
            let regs = &mut func_reg_taints[fid];
            for (p_idx, pt) in param_taints[fid].iter().enumerate() {
                if let Some(r) = regs.get_mut(p_idx)
                    && r.merge(pt)
                {
                    any_changed = true;
                }
            }

            // Flow-insensitive intraprocedural fixed-point within `fun` (sound over-approximation).
            loop {
                let mut local_changed = false;
                for (pc, instr) in fun.instructions.iter().enumerate() {
                    match *instr {
                        Instr::LoadThis(dst) => {
                            if let Some(r) = regs.get_mut(dst as usize) {
                                let c = match fun.owner {
                                    Some(mid) => r.machine_refs.insert_machine(mid),
                                    None => r.machine_refs.set_all(),
                                };
                                local_changed |= c;
                            }
                        }
                        Instr::Create(dst, raw_iface, opt_payload) => {
                            let origins = resolve_interface_machines(code, plan_idx, raw_iface);
                            if let Some(r) = regs.get_mut(dst as usize) {
                                local_changed |= r.machine_refs.merge(&origins);
                            }
                            if let Some(payload_reg) = opt_payload
                                && let Some(pt) = regs.get(payload_reg as usize)
                                && pt.any_non_empty()
                            {
                                if origins.all {
                                    for mdef in &code.machines {
                                        if !mdef.is_monitor()
                                            && let Some(entry_fid) = mdef
                                                .states
                                                .get(mdef.start_state as usize)
                                                .and_then(|s| s.entry)
                                            && let Some(slot) = param_taints
                                                .get_mut(entry_fid as usize)
                                                .and_then(|v| v.first_mut())
                                        {
                                            any_changed |= slot.merge(pt);
                                        }
                                    }
                                } else {
                                    for &tmid in &origins.machines {
                                        if let Some(mdef) = code.machines.get(tmid as usize)
                                            && let Some(entry_fid) = mdef
                                                .states
                                                .get(mdef.start_state as usize)
                                                .and_then(|s| s.entry)
                                            && let Some(slot) = param_taints
                                                .get_mut(entry_fid as usize)
                                                .and_then(|v| v.first_mut())
                                        {
                                            any_changed |= slot.merge(pt);
                                        }
                                    }
                                }
                            }
                        }
                        Instr::Send(target_reg, ev_reg, Some(payload_reg)) => {
                            if let Some(pt) = regs.get(payload_reg as usize)
                                && pt.any_non_empty()
                            {
                                let ev_opt = const_events[fid]
                                    .get(pc)
                                    .and_then(|row| row.get(ev_reg as usize))
                                    .copied()
                                    .and_then(EventProv::as_const);
                                let target_origins =
                                    regs.get(target_reg as usize).map(|r| &r.machine_refs);
                                if let Some(orig) = target_origins
                                    && !orig.all
                                    && !orig.is_empty()
                                {
                                    for &tmid in &orig.machines {
                                        any_changed |= deliver_event_taint_to_machine(
                                            tmid as usize,
                                            ev_opt,
                                            pt,
                                            &mut machine_event_taints,
                                            &mut machine_any_event_taint,
                                        );
                                    }
                                } else {
                                    for mdef in &code.machines {
                                        if !mdef.is_monitor() {
                                            any_changed |= deliver_event_taint_to_machine(
                                                mdef.id as usize,
                                                ev_opt,
                                                pt,
                                                &mut machine_event_taints,
                                                &mut machine_any_event_taint,
                                            );
                                        }
                                    }
                                }
                                // `Send` also notifies any monitor observing the event.
                                for mdef in &code.machines {
                                    if mdef.is_monitor()
                                        && ev_opt.is_none_or(|ev_id| mdef.observes.contains(&ev_id))
                                    {
                                        any_changed |= deliver_event_taint_to_machine(
                                            mdef.id as usize,
                                            ev_opt,
                                            pt,
                                            &mut machine_event_taints,
                                            &mut machine_any_event_taint,
                                        );
                                    }
                                }
                            }
                        }
                        Instr::Announce(ev_reg, Some(payload_reg)) => {
                            if let Some(pt) = regs.get(payload_reg as usize)
                                && pt.any_non_empty()
                            {
                                let ev_opt = const_events[fid]
                                    .get(pc)
                                    .and_then(|row| row.get(ev_reg as usize))
                                    .copied()
                                    .and_then(EventProv::as_const);
                                for mdef in &code.machines {
                                    if mdef.is_monitor()
                                        && ev_opt.is_none_or(|ev_id| mdef.observes.contains(&ev_id))
                                    {
                                        any_changed |= deliver_event_taint_to_machine(
                                            mdef.id as usize,
                                            ev_opt,
                                            pt,
                                            &mut machine_event_taints,
                                            &mut machine_any_event_taint,
                                        );
                                    }
                                }
                            }
                        }
                        Instr::Raise(ev_reg, Some(payload_reg)) => {
                            if let Some(pt) = regs.get(payload_reg as usize)
                                && pt.any_non_empty()
                            {
                                let ev_opt = const_events[fid]
                                    .get(pc)
                                    .and_then(|row| row.get(ev_reg as usize))
                                    .copied()
                                    .and_then(EventProv::as_const);
                                if let Some(owner_mid) = fun.owner {
                                    any_changed |= deliver_event_taint_to_machine(
                                        owner_mid as usize,
                                        ev_opt,
                                        pt,
                                        &mut machine_event_taints,
                                        &mut machine_any_event_taint,
                                    );
                                } else {
                                    for mid in 0..n_machines {
                                        any_changed |= deliver_event_taint_to_machine(
                                            mid,
                                            ev_opt,
                                            pt,
                                            &mut machine_event_taints,
                                            &mut machine_any_event_taint,
                                        );
                                    }
                                }
                            }
                        }
                        Instr::LoadDefault(dst, ty_idx) => {
                            if let Some(ty) = code.types.get(ty_idx as usize) {
                                let t = taint_from_ptype(code, plan_idx, ty);
                                if let Some(r) = regs.get_mut(dst as usize) {
                                    local_changed |= r.merge(&t);
                                }
                            }
                        }
                        Instr::LoadField(dst, slot) => {
                            let ft = fun
                                .owner
                                .and_then(|mid| field_taints.get(mid as usize))
                                .and_then(|fields| fields.get(slot as usize))
                                .cloned()
                                .unwrap_or_default();
                            if let Some(r) = regs.get_mut(dst as usize) {
                                local_changed |= r.merge(&ft);
                            }
                        }
                        Instr::StoreField(slot, src) => {
                            if let Some(owner_mid) = fun.owner
                                && let Some(src_t) = regs.get(src as usize)
                                && let Some(ft) = field_taints
                                    .get_mut(owner_mid as usize)
                                    .and_then(|fields| fields.get_mut(slot as usize))
                            {
                                any_changed |= ft.merge(src_t);
                            }
                        }
                        Instr::Move(dst, src)
                        | Instr::OptionValue(dst, src)
                        | Instr::CastAs(dst, src, _)
                        | Instr::CoerceTo(dst, src, _) => {
                            let src_t = regs.get(src as usize).cloned().unwrap_or_default();
                            if let Some(r) = regs.get_mut(dst as usize) {
                                local_changed |= r.merge(&src_t);
                            }
                        }
                        Instr::MakeTuple(dst, base, count)
                        | Instr::MakeNamedTuple {
                            dst, base, count, ..
                        } => {
                            let mut combined = RegTaint::default();
                            for off in 0..count {
                                if let Some(sr) = regs.get((base + off) as usize) {
                                    combined.merge(sr);
                                }
                            }
                            if let Some(r) = regs.get_mut(dst as usize) {
                                local_changed |= r.merge(&combined);
                            }
                        }
                        // The other operations give numbers and booleans, which are the same
                        // however the machines are numbered.
                        Instr::BuiltIn(
                            dst,
                            CollectionOp::Concat
                            | CollectionOp::Slice
                            | CollectionOp::Union
                            | CollectionOp::Intersect
                            | CollectionOp::Difference,
                            base,
                            count,
                        ) => {
                            let mut combined = RegTaint::default();
                            for at in base..base + count {
                                combined.merge(&regs[at as usize]);
                            }
                            local_changed |= regs[dst as usize].merge(&combined);
                        }
                        Instr::TupleGet(dst, tup, _) => {
                            let tup_t = regs.get(tup as usize).cloned().unwrap_or_default();
                            if let Some(r) = regs.get_mut(dst as usize) {
                                local_changed |= r.merge(&tup_t);
                            }
                        }
                        Instr::TupleSet(tup, _, val) => {
                            let val_t = regs.get(val as usize).cloned().unwrap_or_default();
                            if let Some(r) = regs.get_mut(tup as usize) {
                                local_changed |= r.merge(&val_t);
                            }
                        }
                        Instr::IndexGet(dst, coll, _) | Instr::ElementAt(dst, coll, _) => {
                            let coll_t = regs.get(coll as usize).cloned().unwrap_or_default();
                            if let Some(r) = regs.get_mut(dst as usize) {
                                local_changed |= r.merge(&coll_t);
                            }
                        }
                        Instr::SeqInsert(seq, _, val) => {
                            let val_t = regs.get(val as usize).cloned().unwrap_or_default();
                            if let Some(r) = regs.get_mut(seq as usize) {
                                local_changed |= r.merge(&val_t);
                            }
                        }
                        Instr::SetAdd(set, val) => {
                            let val_t = regs.get(val as usize).cloned().unwrap_or_default();
                            if let Some(r) = regs.get_mut(set as usize) {
                                local_changed |= r.merge(&val_t);
                                local_changed |= r.set_machine_refs.merge(&val_t.machine_refs);
                            }
                        }
                        Instr::MapInsert(map, key, val) | Instr::IndexSet(map, key, val) => {
                            let key_t = regs.get(key as usize).cloned().unwrap_or_default();
                            let val_t = regs.get(val as usize).cloned().unwrap_or_default();
                            if let Some(r) = regs.get_mut(map as usize) {
                                local_changed |= r.merge(&key_t);
                                local_changed |= r.merge(&val_t);
                                local_changed |= r.map_key_machine_refs.merge(&key_t.machine_refs);
                            }
                        }
                        Instr::Keys(dst, map) => {
                            let map_t = regs.get(map as usize).cloned().unwrap_or_default();
                            if let Some(r) = regs.get_mut(dst as usize) {
                                local_changed |= r.machine_refs.merge(&map_t.map_key_machine_refs);
                                local_changed |= r.set_machine_refs.merge(&map_t.set_machine_refs);
                                local_changed |=
                                    r.map_key_machine_refs.merge(&map_t.map_key_machine_refs);
                            }
                        }
                        Instr::Elements(dst, coll, nested) => {
                            let coll_t = regs.get(coll as usize).cloned().unwrap_or_default();
                            if let Some(r) = regs.get_mut(dst as usize) {
                                // The result is a sequence, so only sets inside its elements
                                // have an order that could be observed.
                                local_changed |= match nested {
                                    true => r.merge(&coll_t),
                                    false => r.machine_refs.merge(&coll_t.machine_refs),
                                };
                            }
                        }
                        Instr::Values(dst, map) => {
                            let map_t = regs.get(map as usize).cloned().unwrap_or_default();
                            if let Some(r) = regs.get_mut(dst as usize) {
                                local_changed |= r.merge(&map_t);
                            }
                        }
                        Instr::Receive(ref cases) => {
                            for c in cases {
                                if let Some(pr) = c.payload_reg {
                                    let mut ct = RegTaint::default();
                                    for &ev_id in &c.events {
                                        if let Some(e) = code.events.get(ev_id as usize) {
                                            let et = taint_from_ptype(
                                                code,
                                                plan_idx,
                                                &code.types[e.payload_ty as usize],
                                            );
                                            ct.merge(&et);
                                        }
                                        if let Some(owner_mid) = fun.owner {
                                            if let Some(dt) = machine_event_taints
                                                .get(owner_mid as usize)
                                                .and_then(|m| m.get(&ev_id))
                                            {
                                                ct.merge(dt);
                                            }
                                            if let Some(at) =
                                                machine_any_event_taint.get(owner_mid as usize)
                                            {
                                                ct.merge(at);
                                            }
                                        } else {
                                            for mid in 0..n_machines {
                                                if let Some(dt) =
                                                    machine_event_taints[mid].get(&ev_id)
                                                {
                                                    ct.merge(dt);
                                                }
                                                ct.merge(&machine_any_event_taint[mid]);
                                            }
                                        }
                                    }
                                    if let Some(r) = regs.get_mut(pr as usize) {
                                        local_changed |= r.merge(&ct);
                                    }
                                }
                            }
                        }
                        Instr::Choose(dst, Some(arg)) | Instr::PickTarget(dst, arg, _) => {
                            let arg_t = regs.get(arg as usize).cloned().unwrap_or_default();
                            if let Some(r) = regs.get_mut(dst as usize) {
                                local_changed |= r.merge(&arg_t);
                            }
                        }
                        Instr::Call(dst, callee_id, base, count) => {
                            if let Some(callee_params) = param_taints.get_mut(callee_id as usize) {
                                for off in 0..count {
                                    if let (Some(arg_t), Some(param_t)) = (
                                        regs.get((base + off) as usize),
                                        callee_params.get_mut(off as usize),
                                    ) {
                                        any_changed |= param_t.merge(arg_t);
                                    }
                                }
                            }
                            if let Some(rt_t) = ret_taints.get(callee_id as usize)
                                && let Some(r) = regs.get_mut(dst as usize)
                            {
                                local_changed |= r.merge(rt_t);
                            }
                        }
                        Instr::Define(_, fun, base, count) => {
                            for off in 0..count {
                                let param = &mut param_taints[fun as usize][off as usize];
                                any_changed |= param.merge(&regs[(base + off) as usize]);
                            }
                        }
                        Instr::Return(Some(ret_reg)) => {
                            if let Some(r) = regs.get(ret_reg as usize) {
                                any_changed |= ret_taints[fid].merge(r);
                            }
                        }
                        Instr::Goto(target, Some(payload_reg)) => {
                            if let Some(owner_mid) = fun.owner
                                && let Some(mdef) = code.machines.get(owner_mid as usize)
                                && let Some(entry_fid) =
                                    mdef.states.get(target as usize).and_then(|s| s.entry)
                                && let Some(pt) = param_taints
                                    .get_mut(entry_fid as usize)
                                    .and_then(|v| v.first_mut())
                                && let Some(r) = regs.get(payload_reg as usize)
                            {
                                any_changed |= pt.merge(r);
                            }
                        }
                        _ => {}
                    }
                }
                if local_changed {
                    any_changed = true;
                } else {
                    break;
                }
            }
        }

        if !any_changed {
            converged = true;
            break;
        }
    }

    // Check every instruction in every function for symmetry-breaking operations.
    let mut rejections = RejectionTable::default();
    if !converged {
        let mut all_origins = OriginSet::default();
        all_origins.set_all();
        rejections.reject(&all_origins, IneligibilityReason::AnalysisNonConvergent);
        return rejections;
    }

    for (fid, fun) in code.funs.iter().enumerate() {
        if fun.is_foreign {
            continue;
        }
        let regs = &func_reg_taints[fid];
        for (pc, instr) in fun.instructions.iter().enumerate() {
            match *instr {
                Instr::CoerceTo(_, src, ty_idx) => {
                    if let Some(st) = regs.get(src as usize)
                        && !st.machine_refs.is_empty()
                        && let Some(target_ty) = code.types.get(ty_idx as usize)
                        && !is_machine_preserving_coercion(target_ty)
                    {
                        rejections
                            .reject(&st.machine_refs, IneligibilityReason::NonMachineCoercion);
                    }
                }
                Instr::Format(dst, _, base, count) => {
                    let mut fmt_origins = OriginSet::default();
                    for off in 0..count {
                        if let Some(at) = regs.get((base + off) as usize)
                            && at.any_non_empty()
                        {
                            fmt_origins.merge(&at.all_origins());
                        }
                    }
                    if !fmt_origins.is_empty() && !is_reg_diagnostic_only_after(fun, pc, dst) {
                        rejections.reject(&fmt_origins, IneligibilityReason::FormatEscape);
                    }
                }
                Instr::IndexGet(_, coll, _) => {
                    if let Some(ct) = regs.get(coll as usize)
                        && !ct.set_machine_refs.is_empty()
                    {
                        rejections.reject(
                            &ct.set_machine_refs,
                            IneligibilityReason::OrderedSetIndexing,
                        );
                    }
                }
                Instr::Keys(_, map) | Instr::Values(_, map) => {
                    if let Some(mt) = regs.get(map as usize)
                        && !mt.map_key_machine_refs.is_empty()
                    {
                        rejections.reject(
                            &mt.map_key_machine_refs,
                            IneligibilityReason::OrderedMapKeyOrder,
                        );
                    }
                }
                Instr::Call(_, callee_id, base, count)
                    if code
                        .funs
                        .get(callee_id as usize)
                        .is_some_and(|c| c.is_foreign) =>
                {
                    for off in 0..count {
                        if let Some(at) = regs.get((base + off) as usize)
                            && at.any_non_empty()
                        {
                            rejections
                                .reject(&at.all_origins(), IneligibilityReason::ForeignCallEscape);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    rejections
}

/// Returns `true` iff `dst` written at `def_pc` in `fun` is ONLY ever read as a diagnostic string
/// (by `Instr::Print` or the optional message register of `Instr::Assert` / `Instr::Assume`),
/// never stored into state, compared, sent, or returned.
fn is_reg_diagnostic_only_after(fun: &p_vm::code::CodeFun, def_pc: usize, dst: Reg) -> bool {
    let len = fun.instructions.len();
    let start_pc = def_pc + 1;
    if start_pc >= len {
        return true;
    }

    let mut tainted_at: Vec<FxHashSet<Reg>> = vec![FxHashSet::default(); len];
    tainted_at[start_pc].insert(dst);

    let mut queue = VecDeque::new();
    queue.push_back(start_pc);

    while let Some(pc) = queue.pop_front() {
        let mut cur = tainted_at[pc].clone();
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
            Instr::Print(_) => {}
            Instr::Assert(cond, _) | Instr::Assume(cond, _) => {
                if cur.contains(&cond) {
                    return false;
                }
            }
            Instr::Receive(ref cases) => {
                for c in cases {
                    let t = c.target_pc as usize;
                    if t < len {
                        let mut next = cur.clone();
                        if let Some(pr) = c.payload_reg {
                            next.remove(&pr);
                        }
                        if merge_reg_set(&mut tainted_at[t], &next) {
                            queue.push_back(t);
                        }
                    }
                }
                continue;
            }
            _ => {
                let mut reads = Vec::new();
                collect_instr_reads(instr, &mut reads);
                if reads.iter().any(|r| cur.contains(r)) {
                    return false;
                }
                if let Some(w) = instr_written_reg(instr) {
                    cur.remove(&w);
                }
            }
        }

        match *instr {
            Instr::Return(_) | Instr::Goto(_, _) | Instr::Raise(_, _) => {}
            Instr::Jump(t) => {
                let target = t as usize;
                if target < len && merge_reg_set(&mut tainted_at[target], &cur) {
                    queue.push_back(target);
                }
            }
            Instr::JumpIfFalse(_, t) | Instr::JumpIfTrue(_, t) => {
                let target = t as usize;
                if target < len && merge_reg_set(&mut tainted_at[target], &cur) {
                    queue.push_back(target);
                }
                if pc + 1 < len && merge_reg_set(&mut tainted_at[pc + 1], &cur) {
                    queue.push_back(pc + 1);
                }
            }
            _ => {
                if pc + 1 < len && merge_reg_set(&mut tainted_at[pc + 1], &cur) {
                    queue.push_back(pc + 1);
                }
            }
        }
    }

    true
}

fn merge_reg_set(dst: &mut FxHashSet<Reg>, incoming: &FxHashSet<Reg>) -> bool {
    let mut changed = false;
    for &r in incoming {
        if dst.insert(r) {
            changed = true;
        }
    }
    changed
}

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
        | Instr::OptionValue(d, _)
        | Instr::CoerceTo(d, _, _)
        | Instr::MakeTuple(d, _, _)
        | Instr::MakeNamedTuple { dst: d, .. }
        | Instr::TupleGet(d, _, _)
        | Instr::IndexGet(d, _, _)
        | Instr::Keys(d, _)
        | Instr::Elements(d, _, _)
        | Instr::ElementAt(d, _, _)
        | Instr::Values(d, _)
        | Instr::Sizeof(d, _)
        | Instr::Format(d, _, _, _)
        | Instr::BuiltIn(d, _, _, _)
        | Instr::Call(d, _, _, _)
        | Instr::Create(d, _, _)
        | Instr::Nondet(d, _)
        | Instr::Choose(d, _)
        | Instr::PickTarget(d, _, _) => Some(d),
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
        | Instr::Define(..)
        | Instr::Print(_) => None,
    }
}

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
        | Instr::OptionValue(_, s)
        | Instr::CoerceTo(_, s, _)
        | Instr::TupleGet(_, s, _)
        | Instr::Keys(_, s)
        | Instr::Elements(_, s, _)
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
        | Instr::ElementAt(_, l, r)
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
        | Instr::BuiltIn(_, _, base, count)
        | Instr::Define(_, _, base, count)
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
        Instr::PickTarget(_, set, ev) => {
            out.push(set);
            out.push(ev);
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

// ---------------------------------------------------------------------------
// Structural Skeletons, Incoming Reference Profiles & Coupling Detection
// ---------------------------------------------------------------------------

#[inline]
fn norm_float_bits(bits: u64) -> u64 {
    let f = f64::from_bits(bits);
    if f.is_nan() {
        CANONICAL_NAN_BITS
    } else if f == 0.0 {
        0
    } else {
        bits
    }
}

fn write_var_u64(buf: &mut Vec<u8>, mut v: u64) {
    loop {
        let mut byte = (v & 0x7f) as u8;
        v >>= 7;
        if v != 0 {
            byte |= 0x80;
        }
        buf.push(byte);
        if v == 0 {
            break;
        }
    }
}

fn write_bytes_lp(buf: &mut Vec<u8>, bytes: &[u8]) {
    write_var_u64(buf, bytes.len() as u64);
    buf.extend_from_slice(bytes);
}

fn encode_id_skeleton(
    buf: &mut Vec<u8>,
    id: MachineInstanceId,
    self_id: Option<usize>,
    pool_of: &[Option<usize>],
    color: &[usize],
) {
    let raw = id.0 as usize;
    if Some(raw) == self_id {
        buf.push(0); // SelfRef
    } else if raw < pool_of.len()
        && let Some(p_idx) = pool_of[raw]
    {
        buf.push(1); // PoolRef(pool_idx, current_color)
        write_var_u64(buf, p_idx as u64);
        write_var_u64(buf, color[raw] as u64);
    } else {
        buf.push(2); // FixedRef(raw)
        write_var_u64(buf, raw as u64);
    }
}

fn encode_value_skeleton(
    buf: &mut Vec<u8>,
    val: &Value,
    strings: &StringInterner,
    self_id: Option<usize>,
    pool_of: &[Option<usize>],
    color: &[usize],
) {
    buf.push(val.tag());
    match val {
        Value::Null => {}
        Value::Bool(b) => buf.push(*b as u8),
        Value::Int(i) => buf.extend_from_slice(&i.to_le_bytes()),
        Value::Float(bits) => buf.extend_from_slice(&norm_float_bits(*bits).to_le_bytes()),
        Value::Str(sid) => write_bytes_lp(buf, strings.get(*sid).as_bytes()),
        Value::Event(id) => write_var_u64(buf, *id as u64),
        Value::Enum(eid, v) => {
            write_var_u64(buf, *eid as u64);
            buf.extend_from_slice(&v.to_le_bytes());
        }
        Value::Machine(mid) => encode_id_skeleton(buf, *mid, self_id, pool_of, color),
        Value::Seq(rc) | Value::Tuple(rc) => {
            write_var_u64(buf, rc.len() as u64);
            for elem in rc.iter() {
                encode_value_skeleton(buf, elem, strings, self_id, pool_of, color);
            }
        }
        Value::NamedTuple(rc) => {
            write_var_u64(buf, rc.0 as u64);
            write_var_u64(buf, rc.1.len() as u64);
            for elem in &rc.1 {
                encode_value_skeleton(buf, elem, strings, self_id, pool_of, color);
            }
        }
        Value::Set(rc) => {
            let mut items: Vec<Vec<u8>> = rc
                .iter()
                .map(|elem| {
                    let mut b = Vec::new();
                    encode_value_skeleton(&mut b, elem, strings, self_id, pool_of, color);
                    b
                })
                .collect();
            items.sort();
            write_var_u64(buf, items.len() as u64);
            for item in items {
                write_bytes_lp(buf, &item);
            }
        }
        Value::Map(rc) => {
            let mut pairs: Vec<(Vec<u8>, Vec<u8>)> = rc
                .iter()
                .map(|(k, v)| {
                    let mut kb = Vec::new();
                    let mut vb = Vec::new();
                    encode_value_skeleton(&mut kb, k, strings, self_id, pool_of, color);
                    encode_value_skeleton(&mut vb, v, strings, self_id, pool_of, color);
                    (kb, vb)
                })
                .collect();
            pairs.sort();
            write_var_u64(buf, pairs.len() as u64);
            for (kb, vb) in pairs {
                write_bytes_lp(buf, &kb);
                write_bytes_lp(buf, &vb);
            }
        }
        Value::Foreign(fb) => {
            write_bytes_lp(buf, fb.0.type_name().as_bytes());
            let mut fbuf = Vec::new();
            fb.0.encode_canonical(&mut fbuf);
            write_bytes_lp(buf, &fbuf);
        }
    }
}

fn encode_frames_skeleton(
    buf: &mut Vec<u8>,
    frames: &[CallFrame],
    strings: &StringInterner,
    self_id: Option<usize>,
    pool_of: &[Option<usize>],
    color: &[usize],
) {
    write_var_u64(buf, frames.len() as u64);
    for f in frames {
        write_var_u64(buf, f.func_id as u64);
        write_var_u64(buf, f.pc as u64);
        match f.return_dst {
            None => buf.push(0),
            Some(r) => {
                buf.push(1);
                write_var_u64(buf, r as u64);
            }
        }
        write_var_u64(buf, f.regs.len() as u64);
        for v in &f.regs {
            encode_value_skeleton(buf, v, strings, self_id, pool_of, color);
        }
    }
}

fn encode_cont_skeleton(
    buf: &mut Vec<u8>,
    cont: &TransitionCont,
    strings: &StringInterner,
    self_id: Option<usize>,
    pool_of: &[Option<usize>],
    color: &[usize],
) {
    match cont {
        TransitionCont::None => buf.push(0),
        TransitionCont::AfterExit {
            target,
            transition_fn,
            payload,
        } => {
            buf.push(1);
            write_var_u64(buf, *target as u64);
            match transition_fn {
                None => buf.push(0),
                Some(fid) => {
                    buf.push(1);
                    write_var_u64(buf, *fid as u64);
                }
            }
            encode_value_skeleton(buf, payload, strings, self_id, pool_of, color);
        }
        TransitionCont::AfterTransitionFn { target, payload } => {
            buf.push(2);
            write_var_u64(buf, *target as u64);
            encode_value_skeleton(buf, payload, strings, self_id, pool_of, color);
        }
        TransitionCont::HaltAfterExit => buf.push(3),
    }
}

fn encode_recv_cases(buf: &mut Vec<u8>, cases: &[RecvCaseCode]) {
    write_var_u64(buf, cases.len() as u64);
    for c in cases {
        write_var_u64(buf, c.events.len() as u64);
        for &ev in &c.events {
            write_var_u64(buf, ev as u64);
        }
        match c.payload_reg {
            None => buf.push(0),
            Some(r) => {
                buf.push(1);
                write_var_u64(buf, r as u64);
            }
        }
        write_var_u64(buf, c.target_pc as u64);
    }
}

fn encode_queued_event_skeleton(
    buf: &mut Vec<u8>,
    qe: &QueuedEvent,
    strings: &StringInterner,
    self_id: Option<usize>,
    pool_of: &[Option<usize>],
    color: &[usize],
) {
    write_var_u64(buf, qe.event_id as u64);
    match qe.sender {
        None => buf.push(0),
        Some(sid) => {
            buf.push(1);
            encode_id_skeleton(buf, sid, self_id, pool_of, color);
        }
    }
    encode_value_skeleton(buf, &qe.payload, strings, self_id, pool_of, color);
}

#[allow(clippy::too_many_arguments)]
fn encode_actor_skeleton(
    buf: &mut Vec<u8>,
    code: &Code,
    strings: &StringInterner,
    m: &MachineInstance,
    self_id: usize,
    pool_of: &[Option<usize>],
    color: &[usize],
    default_buffer: BufferKind,
    respect_unhashed: bool,
) {
    write_var_u64(buf, m.state as u64);
    buf.push(m.halted as u8);

    for (slot, val) in m.fields.iter().enumerate() {
        if !(respect_unhashed && code.is_field_unhashed(m.machine_id, slot)) {
            write_var_u64(buf, slot as u64);
            encode_value_skeleton(buf, val, strings, Some(self_id), pool_of, color);
        }
    }

    // The part of the buffer whose order counts, then the rest sorted by content.
    let kind = code.buffer_of(m.machine_id, default_buffer);
    let mut parts: Vec<Vec<u8>> = Vec::new();
    let mut last_sender = None;
    for (i, qe) in m.queue.iter().enumerate() {
        let same_part = match kind {
            BufferKind::Queue => true,
            BufferKind::PerSender => last_sender == Some(qe.sender),
            BufferKind::Bag => false,
        };
        if i == 0 || !same_part {
            parts.push(Vec::new());
        }
        last_sender = Some(qe.sender);
        let part = parts.last_mut().expect("just added");
        encode_queued_event_skeleton(part, qe, strings, Some(self_id), pool_of, color);
    }
    parts.sort();
    write_var_u64(buf, parts.len() as u64);
    for part in parts {
        write_bytes_lp(buf, &part);
    }

    match &m.stage {
        MachineStage::PendingEntry { payload } => {
            buf.push(0);
            encode_value_skeleton(buf, payload, strings, Some(self_id), pool_of, color);
        }
        MachineStage::Idle => buf.push(1),
        MachineStage::WaitingReceive {
            frames,
            cont,
            cases,
        } => {
            buf.push(2);
            encode_frames_skeleton(buf, frames, strings, Some(self_id), pool_of, color);
            encode_cont_skeleton(buf, cont, strings, Some(self_id), pool_of, color);
            encode_recv_cases(buf, cases);
        }
        MachineStage::WaitingChoose {
            frames,
            cont,
            dst,
            choices,
            fair,
        } => {
            buf.push(3);
            encode_frames_skeleton(buf, frames, strings, Some(self_id), pool_of, color);
            encode_cont_skeleton(buf, cont, strings, Some(self_id), pool_of, color);
            write_var_u64(buf, *dst as u64);
            buf.push(u8::from(*fair));
            match choices {
                ChooseDomain::Bool => buf.push(0),
                ChooseDomain::Int(n) => {
                    buf.push(1);
                    write_var_u64(buf, *n as u64);
                }
                ChooseDomain::Values(vs) => {
                    buf.push(2);
                    let mut items: Vec<Vec<u8>> = vs
                        .iter()
                        .map(|v| {
                            let mut b = Vec::new();
                            encode_value_skeleton(
                                &mut b,
                                v,
                                strings,
                                Some(self_id),
                                pool_of,
                                color,
                            );
                            b
                        })
                        .collect();
                    items.sort();
                    write_var_u64(buf, items.len() as u64);
                    for item in items {
                        write_bytes_lp(buf, &item);
                    }
                }
            }
        }
        MachineStage::Yielded { frames, cont } => {
            buf.push(4);
            encode_frames_skeleton(buf, frames, strings, Some(self_id), pool_of, color);
            encode_cont_skeleton(buf, cont, strings, Some(self_id), pool_of, color);
        }
        MachineStage::SendInFlight {
            target,
            event_id,
            payload,
            frames,
            cont,
        } => {
            buf.push(5);
            let target = Value::Machine(*target);
            encode_value_skeleton(buf, &target, strings, Some(self_id), pool_of, color);
            write_var_u64(buf, *event_id as u64);
            encode_value_skeleton(buf, payload, strings, Some(self_id), pool_of, color);
            encode_frames_skeleton(buf, frames, strings, Some(self_id), pool_of, color);
            encode_cont_skeleton(buf, cont, strings, Some(self_id), pool_of, color);
        }
    }
}

/// Collects permutation-invariant incoming reference profiles for every pool member from:
/// - All monitors (fixed),
/// - All non-pool actors (fixed), and
/// - All singleton-color pool actors (whose canonical identity is uniquely fixed by color).
fn collect_incoming_profiles(
    rt: &Runtime,
    pool_of: &[Option<usize>],
    color: &[usize],
    is_singleton: &[bool],
    default_buffer: BufferKind,
    respect_unhashed: bool,
) -> BTreeMap<usize, Vec<Vec<u8>>> {
    let code = rt.code();
    let strings = rt.strings();
    let mut profiles: BTreeMap<usize, Vec<Vec<u8>>> = BTreeMap::new();

    // Monitors (always fixed).
    for mon in rt.monitors() {
        let mut prefix = Vec::new();
        prefix.push(0); // Monitor source
        write_var_u64(&mut prefix, mon.id.0 as u64);
        for (slot, val) in mon.fields.iter().enumerate() {
            if !(respect_unhashed && code.is_field_unhashed(mon.machine_id, slot)) {
                let mut path = prefix.clone();
                path.push(0); // Field
                write_var_u64(&mut path, slot as u64);
                record_value_refs(val, &path, strings, pool_of, color, &mut profiles);
            }
        }
    }

    // Fixed actors and singleton-color pool actors.
    for m in rt.machines() {
        let raw_id = m.id.0 as usize;
        let source_tag = if pool_of[raw_id].is_none() {
            (1u8, raw_id as u64)
        } else if is_singleton[raw_id] {
            (2u8, color[raw_id] as u64)
        } else {
            continue;
        };

        let mut prefix = Vec::new();
        prefix.push(source_tag.0);
        write_var_u64(&mut prefix, source_tag.1);

        for (slot, val) in m.fields.iter().enumerate() {
            if !(respect_unhashed && code.is_field_unhashed(m.machine_id, slot)) {
                let mut path = prefix.clone();
                path.push(0); // Field
                write_var_u64(&mut path, slot as u64);
                record_value_refs(val, &path, strings, pool_of, color, &mut profiles);
            }
        }

        let kind = code.buffer_of(m.machine_id, default_buffer);
        let mut place = 0;
        for (q_idx, qe) in m.queue.iter().enumerate() {
            let mut qpath = prefix.clone();
            qpath.push(1); // Queue
            place = match kind {
                BufferKind::Queue => q_idx,
                BufferKind::PerSender if q_idx > 0 && m.queue[q_idx - 1].sender == qe.sender => {
                    place + 1
                }
                BufferKind::PerSender | BufferKind::Bag => 0,
            };
            write_var_u64(&mut qpath, place as u64);
            write_var_u64(&mut qpath, qe.event_id as u64);
            if let Some(sid) = qe.sender {
                let mut spath = qpath.clone();
                spath.push(0); // Sender
                if kind != BufferKind::Queue {
                    // Include payload skeleton so bag entries with different payloads distinguish senders.
                    encode_value_skeleton(&mut spath, &qe.payload, strings, None, pool_of, color);
                }
                record_target_ref(sid, &spath, pool_of, &mut profiles);
            }
            let mut ppath = qpath;
            ppath.push(1); // Payload
            record_value_refs(&qe.payload, &ppath, strings, pool_of, color, &mut profiles);
        }

        match &m.stage {
            MachineStage::PendingEntry { payload } => {
                let mut path = prefix;
                path.push(2);
                record_value_refs(payload, &path, strings, pool_of, color, &mut profiles);
            }
            MachineStage::Idle => {}
            MachineStage::WaitingReceive { frames, cont, .. }
            | MachineStage::Yielded { frames, cont } => {
                record_frames_cont_refs(
                    frames,
                    cont,
                    &prefix,
                    strings,
                    pool_of,
                    color,
                    &mut profiles,
                );
            }
            MachineStage::SendInFlight {
                target,
                event_id,
                payload,
                frames,
                cont,
            } => {
                let mut path = prefix.clone();
                path.push(6); // In-flight send
                write_var_u64(&mut path, *event_id as u64);
                let mut tpath = path.clone();
                tpath.push(0); // Target
                record_target_ref(*target, &tpath, pool_of, &mut profiles);
                path.push(1); // Payload
                record_value_refs(payload, &path, strings, pool_of, color, &mut profiles);
                record_frames_cont_refs(
                    frames,
                    cont,
                    &prefix,
                    strings,
                    pool_of,
                    color,
                    &mut profiles,
                );
            }
            MachineStage::WaitingChoose {
                frames,
                cont,
                choices,
                ..
            } => {
                record_frames_cont_refs(
                    frames,
                    cont,
                    &prefix,
                    strings,
                    pool_of,
                    color,
                    &mut profiles,
                );
                if let ChooseDomain::Values(vs) = choices {
                    let mut path = prefix;
                    path.push(5); // ChooseDomain::Values (order-independent)
                    for v in vs {
                        record_value_refs(v, &path, strings, pool_of, color, &mut profiles);
                    }
                }
            }
        }
    }

    for prof in profiles.values_mut() {
        prof.sort();
    }
    profiles
}

fn record_frames_cont_refs(
    frames: &[CallFrame],
    cont: &TransitionCont,
    prefix: &[u8],
    strings: &StringInterner,
    pool_of: &[Option<usize>],
    color: &[usize],
    profiles: &mut BTreeMap<usize, Vec<Vec<u8>>>,
) {
    for (fi, f) in frames.iter().enumerate() {
        for (ri, v) in f.regs.iter().enumerate() {
            let mut path = prefix.to_vec();
            path.push(3); // Frame reg
            write_var_u64(&mut path, fi as u64);
            write_var_u64(&mut path, ri as u64);
            record_value_refs(v, &path, strings, pool_of, color, profiles);
        }
    }
    match cont {
        TransitionCont::None | TransitionCont::HaltAfterExit => {}
        TransitionCont::AfterExit { payload, .. }
        | TransitionCont::AfterTransitionFn { payload, .. } => {
            let mut path = prefix.to_vec();
            path.push(4); // Cont payload
            record_value_refs(payload, &path, strings, pool_of, color, profiles);
        }
    }
}

fn record_target_ref(
    id: MachineInstanceId,
    path: &[u8],
    pool_of: &[Option<usize>],
    profiles: &mut BTreeMap<usize, Vec<Vec<u8>>>,
) {
    let raw = id.0 as usize;
    if raw < pool_of.len() && pool_of[raw].is_some() {
        profiles.entry(raw).or_default().push(path.to_vec());
    }
}

fn record_value_refs(
    val: &Value,
    path: &[u8],
    strings: &StringInterner,
    pool_of: &[Option<usize>],
    color: &[usize],
    profiles: &mut BTreeMap<usize, Vec<Vec<u8>>>,
) {
    match val {
        Value::Machine(mid) => record_target_ref(*mid, path, pool_of, profiles),
        Value::Seq(rc) => {
            for (i, elem) in rc.iter().enumerate() {
                let mut p = path.to_vec();
                p.push(10);
                write_var_u64(&mut p, i as u64);
                record_value_refs(elem, &p, strings, pool_of, color, profiles);
            }
        }
        Value::Tuple(rc) => {
            for (i, elem) in rc.iter().enumerate() {
                let mut p = path.to_vec();
                p.push(11);
                write_var_u64(&mut p, i as u64);
                record_value_refs(elem, &p, strings, pool_of, color, profiles);
            }
        }
        Value::NamedTuple(rc) => {
            for (i, elem) in rc.1.iter().enumerate() {
                let mut p = path.to_vec();
                p.push(15);
                write_var_u64(&mut p, rc.0 as u64);
                write_var_u64(&mut p, i as u64);
                record_value_refs(elem, &p, strings, pool_of, color, profiles);
            }
        }
        Value::Set(rc) => {
            // Order-independent tag: never include sorted set index!
            let mut p = path.to_vec();
            p.push(12);
            for elem in rc.iter() {
                record_value_refs(elem, &p, strings, pool_of, color, profiles);
            }
        }
        Value::Map(rc) => {
            // Order-independent map entry tag paired with partner skeleton.
            for (k, v) in rc.iter() {
                let mut kp = path.to_vec();
                kp.push(13);
                encode_value_skeleton(&mut kp, v, strings, None, pool_of, color);
                record_value_refs(k, &kp, strings, pool_of, color, profiles);

                let mut vp = path.to_vec();
                vp.push(14);
                encode_value_skeleton(&mut vp, k, strings, None, pool_of, color);
                record_value_refs(v, &vp, strings, pool_of, color, profiles);
            }
        }
        _ => {}
    }
}

/// Identifies tied actors whose relative ordering within their bucket can affect the canonical
/// encoding (i.e., actors that reference another tied actor, are referenced by another tied actor,
/// or co-occur with another tied actor inside the same composite value/message).
fn find_coupled_tied_ids(
    rt: &Runtime,
    tied_ids: &FxHashSet<usize>,
    respect_unhashed: bool,
) -> FxHashSet<usize> {
    let mut coupled = FxHashSet::default();
    if tied_ids.is_empty() {
        return coupled;
    }
    let code = rt.code();

    // 1. Check references originating from tied actors themselves.
    for m in rt.machines() {
        let self_id = m.id.0 as usize;
        let self_is_tied = tied_ids.contains(&self_id);

        for (slot, val) in m.fields.iter().enumerate() {
            if !(respect_unhashed && code.is_field_unhashed(m.machine_id, slot)) {
                check_value_coupling(val, self_id, self_is_tied, tied_ids, &mut coupled);
            }
        }
        for qe in &m.queue {
            let mut msg_tied = Vec::new();
            if self_is_tied {
                msg_tied.push(self_id);
            }
            if let Some(sid) = qe.sender {
                let s = sid.0 as usize;
                if tied_ids.contains(&s) && !msg_tied.contains(&s) {
                    msg_tied.push(s);
                }
            }
            collect_tied_in_value(&qe.payload, tied_ids, &mut msg_tied);
            if msg_tied.len() >= 2 {
                coupled.extend(msg_tied);
            }
        }
        match &m.stage {
            MachineStage::PendingEntry { payload } => {
                check_value_coupling(payload, self_id, self_is_tied, tied_ids, &mut coupled);
            }
            MachineStage::Idle => {}
            MachineStage::WaitingReceive { frames, cont, .. }
            | MachineStage::Yielded { frames, cont } => {
                check_frames_cont_coupling(
                    frames,
                    cont,
                    self_id,
                    self_is_tied,
                    tied_ids,
                    &mut coupled,
                );
            }
            MachineStage::SendInFlight {
                target,
                payload,
                frames,
                cont,
                ..
            } => {
                // Sender, target and payload belong together, as in a queued message.
                let mut msg_tied = Vec::new();
                for id in [self_id, target.0 as usize] {
                    if tied_ids.contains(&id) && !msg_tied.contains(&id) {
                        msg_tied.push(id);
                    }
                }
                collect_tied_in_value(payload, tied_ids, &mut msg_tied);
                if msg_tied.len() >= 2 {
                    coupled.extend(msg_tied);
                }
                check_frames_cont_coupling(
                    frames,
                    cont,
                    self_id,
                    self_is_tied,
                    tied_ids,
                    &mut coupled,
                );
            }
            MachineStage::WaitingChoose {
                frames,
                cont,
                choices,
                ..
            } => {
                check_frames_cont_coupling(
                    frames,
                    cont,
                    self_id,
                    self_is_tied,
                    tied_ids,
                    &mut coupled,
                );
                if let ChooseDomain::Values(vs) = choices {
                    for v in vs {
                        check_value_coupling(v, self_id, self_is_tied, tied_ids, &mut coupled);
                    }
                }
            }
        }
    }

    // The machines that the history names, without looking at how.
    let named = std::cell::RefCell::new(&mut coupled);
    rt.history_bytes(
        &|m| {
            let id = m.0 as usize;
            if tied_ids.contains(&id) {
                named.borrow_mut().insert(id);
            }
            0
        },
        &|_, v| {
            let mut found = Vec::new();
            collect_tied_in_value(v, tied_ids, &mut found);
            named.borrow_mut().extend(found);
        },
    );

    // 2. Check monitors for composite values coupling >= 2 distinct tied IDs.
    for mon in rt.monitors() {
        for (slot, val) in mon.fields.iter().enumerate() {
            if !(respect_unhashed && code.is_field_unhashed(mon.machine_id, slot)) {
                check_value_coupling(val, mon.id.0 as usize, false, tied_ids, &mut coupled);
            }
        }
    }

    coupled
}

fn check_frames_cont_coupling(
    frames: &[CallFrame],
    cont: &TransitionCont,
    self_id: usize,
    self_is_tied: bool,
    tied_ids: &FxHashSet<usize>,
    coupled: &mut FxHashSet<usize>,
) {
    for f in frames {
        for v in &f.regs {
            check_value_coupling(v, self_id, self_is_tied, tied_ids, coupled);
        }
    }
    match cont {
        TransitionCont::None | TransitionCont::HaltAfterExit => {}
        TransitionCont::AfterExit { payload, .. }
        | TransitionCont::AfterTransitionFn { payload, .. } => {
            check_value_coupling(payload, self_id, self_is_tied, tied_ids, coupled);
        }
    }
}

fn check_value_coupling(
    val: &Value,
    self_id: usize,
    self_is_tied: bool,
    tied_ids: &FxHashSet<usize>,
    coupled: &mut FxHashSet<usize>,
) {
    let mut found = Vec::new();
    if self_is_tied {
        found.push(self_id);
    }
    collect_tied_in_value(val, tied_ids, &mut found);
    if found.len() >= 2 {
        coupled.extend(found);
    }
}

fn collect_tied_in_value(val: &Value, tied_ids: &FxHashSet<usize>, out: &mut Vec<usize>) {
    match val {
        Value::Machine(mid) => {
            let raw = mid.0 as usize;
            if tied_ids.contains(&raw) && !out.contains(&raw) {
                out.push(raw);
            }
        }
        Value::Seq(rc) | Value::Set(rc) | Value::Tuple(rc) => {
            for e in rc.iter() {
                collect_tied_in_value(e, tied_ids, out);
            }
        }
        Value::NamedTuple(rc) => {
            for e in &rc.1 {
                collect_tied_in_value(e, tied_ids, out);
            }
        }
        Value::Map(rc) => {
            for (k, v) in rc.iter() {
                collect_tied_in_value(k, tied_ids, out);
                collect_tied_in_value(v, tied_ids, out);
            }
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// Permuted Canonical State Encoder & 128-bit Hasher
// ---------------------------------------------------------------------------

#[inline]
fn remap_id(id: MachineInstanceId, perm: &[usize]) -> u32 {
    let raw = id.0 as usize;
    perm.get(raw).copied().unwrap_or(raw) as u32
}

fn encode_permuted_value(buf: &mut Vec<u8>, val: &Value, strings: &StringInterner, perm: &[usize]) {
    buf.push(val.tag());
    match val {
        Value::Null => {}
        Value::Bool(b) => buf.push(*b as u8),
        Value::Int(i) => buf.extend_from_slice(&i.to_le_bytes()),
        Value::Float(bits) => buf.extend_from_slice(&norm_float_bits(*bits).to_le_bytes()),
        Value::Str(sid) => write_bytes_lp(buf, strings.get(*sid).as_bytes()),
        Value::Event(id) => write_var_u64(buf, *id as u64),
        Value::Enum(eid, v) => {
            write_var_u64(buf, *eid as u64);
            buf.extend_from_slice(&v.to_le_bytes());
        }
        Value::Machine(mid) => write_var_u64(buf, remap_id(*mid, perm) as u64),
        Value::Seq(rc) | Value::Tuple(rc) => {
            write_var_u64(buf, rc.len() as u64);
            for elem in rc.iter() {
                encode_permuted_value(buf, elem, strings, perm);
            }
        }
        Value::NamedTuple(rc) => {
            write_var_u64(buf, rc.0 as u64);
            write_var_u64(buf, rc.1.len() as u64);
            for elem in &rc.1 {
                encode_permuted_value(buf, elem, strings, perm);
            }
        }
        Value::Set(rc) => {
            let mut items: Vec<Vec<u8>> = rc
                .iter()
                .map(|elem| {
                    let mut b = Vec::new();
                    encode_permuted_value(&mut b, elem, strings, perm);
                    b
                })
                .collect();
            items.sort();
            write_var_u64(buf, items.len() as u64);
            for item in items {
                write_bytes_lp(buf, &item);
            }
        }
        Value::Map(rc) => {
            let mut pairs: Vec<(Vec<u8>, Vec<u8>)> = rc
                .iter()
                .map(|(k, v)| {
                    let mut kb = Vec::new();
                    let mut vb = Vec::new();
                    encode_permuted_value(&mut kb, k, strings, perm);
                    encode_permuted_value(&mut vb, v, strings, perm);
                    (kb, vb)
                })
                .collect();
            pairs.sort();
            write_var_u64(buf, pairs.len() as u64);
            for (kb, vb) in pairs {
                write_bytes_lp(buf, &kb);
                write_bytes_lp(buf, &vb);
            }
        }
        Value::Foreign(fb) => {
            write_bytes_lp(buf, fb.0.type_name().as_bytes());
            let mut fbuf = Vec::new();
            fb.0.encode_canonical(&mut fbuf);
            write_bytes_lp(buf, &fbuf);
        }
    }
}

fn encode_permuted_frames(
    buf: &mut Vec<u8>,
    frames: &[CallFrame],
    strings: &StringInterner,
    perm: &[usize],
) {
    write_var_u64(buf, frames.len() as u64);
    for f in frames {
        write_var_u64(buf, f.func_id as u64);
        write_var_u64(buf, f.pc as u64);
        match f.return_dst {
            None => buf.push(0),
            Some(r) => {
                buf.push(1);
                write_var_u64(buf, r as u64);
            }
        }
        write_var_u64(buf, f.regs.len() as u64);
        for v in &f.regs {
            encode_permuted_value(buf, v, strings, perm);
        }
    }
}

fn encode_permuted_cont(
    buf: &mut Vec<u8>,
    cont: &TransitionCont,
    strings: &StringInterner,
    perm: &[usize],
) {
    match cont {
        TransitionCont::None => buf.push(0),
        TransitionCont::AfterExit {
            target,
            transition_fn,
            payload,
        } => {
            buf.push(1);
            write_var_u64(buf, *target as u64);
            match transition_fn {
                None => buf.push(0),
                Some(fid) => {
                    buf.push(1);
                    write_var_u64(buf, *fid as u64);
                }
            }
            encode_permuted_value(buf, payload, strings, perm);
        }
        TransitionCont::AfterTransitionFn { target, payload } => {
            buf.push(2);
            write_var_u64(buf, *target as u64);
            encode_permuted_value(buf, payload, strings, perm);
        }
        TransitionCont::HaltAfterExit => buf.push(3),
    }
}

fn encode_permuted_queued_event(
    buf: &mut Vec<u8>,
    qe: &QueuedEvent,
    strings: &StringInterner,
    perm: &[usize],
) {
    write_var_u64(buf, qe.event_id as u64);
    match qe.sender {
        None => buf.push(0),
        Some(sid) => {
            buf.push(1);
            write_var_u64(buf, remap_id(sid, perm) as u64);
        }
    }
    encode_permuted_value(buf, &qe.payload, strings, perm);
}

fn encode_permuted_monitor(
    buf: &mut Vec<u8>,
    code: &Code,
    strings: &StringInterner,
    mon: &MonitorInstance,
    perm: &[usize],
    respect_unhashed: bool,
) {
    write_var_u64(buf, mon.id.0 as u64);
    write_var_u64(buf, mon.machine_id as u64);
    write_var_u64(buf, mon.state as u64);
    for (slot, val) in mon.fields.iter().enumerate() {
        if !(respect_unhashed && code.is_field_unhashed(mon.machine_id, slot)) {
            write_var_u64(buf, slot as u64);
            encode_permuted_value(buf, val, strings, perm);
        }
    }
}

fn encode_permuted_state(
    rt: &Runtime,
    perm: &[usize],
    inv_perm: &[usize],
    default_buffer: BufferKind,
    respect_unhashed: bool,
) -> Vec<u8> {
    let code = rt.code();
    let strings = rt.strings();
    let num_monitors = rt.monitors().len();

    let mut buf = Vec::with_capacity(256);
    buf.extend_from_slice(b"PSS1");
    write_var_u64(&mut buf, rt.plan_idx() as u64);
    buf.push(u8::from(rt.in_setup()));

    // Monitors (never permuted; fields remapped by `perm`).
    write_var_u64(&mut buf, num_monitors as u64);
    for mon in rt.monitors() {
        encode_permuted_monitor(&mut buf, code, strings, mon, perm, respect_unhashed);
    }

    // Actors placed in canonical slot order (`inv_perm[canonical_id]`).
    let machines = rt.machines();
    write_var_u64(&mut buf, machines.len() as u64);
    for slot_idx in 0..machines.len() {
        let canonical_id = num_monitors + slot_idx;
        let orig_id = inv_perm[canonical_id];
        let m = &machines[orig_id - num_monitors];

        write_var_u64(&mut buf, canonical_id as u64);
        write_var_u64(&mut buf, m.machine_id as u64);
        match m.interface_id {
            None => buf.push(0),
            Some(iid) => {
                buf.push(1);
                write_var_u64(&mut buf, iid as u64);
            }
        }
        write_var_u64(&mut buf, m.state as u64);
        buf.push(m.halted as u8);

        for (slot, val) in m.fields.iter().enumerate() {
            if !(respect_unhashed && code.is_field_unhashed(m.machine_id, slot)) {
                write_var_u64(&mut buf, slot as u64);
                encode_permuted_value(&mut buf, val, strings, perm);
            }
        }

        // Renaming the senders may change the canonical order of a `perSender` buffer or a bag.
        write_var_u64(&mut buf, m.queue.len() as u64);
        let mut entries: Vec<(usize, Vec<u8>)> = m
            .queue
            .iter()
            .map(|qe| {
                let mut bytes = Vec::new();
                encode_permuted_queued_event(&mut bytes, qe, strings, perm);
                (
                    qe.sender.map_or(0, |id| 1 + remap_id(id, perm) as usize),
                    bytes,
                )
            })
            .collect();
        match code.buffer_of(m.machine_id, default_buffer) {
            BufferKind::Queue => {}
            BufferKind::PerSender => entries.sort_by_key(|(sender, _)| *sender),
            BufferKind::Bag => entries.sort_by(|a, b| a.1.cmp(&b.1)),
        }
        for (_, bytes) in entries {
            write_bytes_lp(&mut buf, &bytes);
        }

        match &m.stage {
            MachineStage::PendingEntry { payload } => {
                buf.push(0);
                encode_permuted_value(&mut buf, payload, strings, perm);
            }
            MachineStage::Idle => buf.push(1),
            MachineStage::WaitingReceive {
                frames,
                cont,
                cases,
            } => {
                buf.push(2);
                encode_permuted_frames(&mut buf, frames, strings, perm);
                encode_permuted_cont(&mut buf, cont, strings, perm);
                encode_recv_cases(&mut buf, cases);
            }
            MachineStage::WaitingChoose {
                frames,
                cont,
                dst,
                choices,
                fair,
            } => {
                buf.push(3);
                encode_permuted_frames(&mut buf, frames, strings, perm);
                encode_permuted_cont(&mut buf, cont, strings, perm);
                write_var_u64(&mut buf, *dst as u64);
                buf.push(u8::from(*fair));
                match choices {
                    ChooseDomain::Bool => buf.push(0),
                    ChooseDomain::Int(n) => {
                        buf.push(1);
                        write_var_u64(&mut buf, *n as u64);
                    }
                    ChooseDomain::Values(vs) => {
                        buf.push(2);
                        let mut items: Vec<Vec<u8>> = vs
                            .iter()
                            .map(|v| {
                                let mut b = Vec::new();
                                encode_permuted_value(&mut b, v, strings, perm);
                                b
                            })
                            .collect();
                        items.sort();
                        write_var_u64(&mut buf, items.len() as u64);
                        for item in items {
                            write_bytes_lp(&mut buf, &item);
                        }
                    }
                }
            }
            MachineStage::Yielded { frames, cont } => {
                buf.push(4);
                encode_permuted_frames(&mut buf, frames, strings, perm);
                encode_permuted_cont(&mut buf, cont, strings, perm);
            }
            MachineStage::SendInFlight {
                target,
                event_id,
                payload,
                frames,
                cont,
            } => {
                buf.push(5);
                write_var_u64(&mut buf, remap_id(*target, perm) as u64);
                write_var_u64(&mut buf, *event_id as u64);
                encode_permuted_value(&mut buf, payload, strings, perm);
                encode_permuted_frames(&mut buf, frames, strings, perm);
                encode_permuted_cont(&mut buf, cont, strings, perm);
            }
        }
    }

    let history = rt.history_bytes(&|m| remap_id(m, perm), &|out, v| {
        encode_permuted_value(out, v, strings, perm);
    });
    write_bytes_lp(&mut buf, &history);

    buf
}

#[inline]
fn fmix64(mut x: u64) -> u64 {
    x ^= x >> 30;
    x = x.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

pub(crate) fn hash128_bytes(bytes: &[u8]) -> u128 {
    let mut lo = fmix64(0x243f_6a88_85a3_08d3 ^ (bytes.len() as u64));
    let mut hi = fmix64(0x1319_8a2e_0370_7344 ^ (bytes.len() as u64).rotate_left(29));

    let mut feed = |w: u64| {
        let m = fmix64(w.wrapping_add(0x9e37_79b9_7f4a_7c15));
        lo = fmix64(lo.rotate_left(27).wrapping_add(m));
        hi = fmix64(
            hi.rotate_left(31)
                .wrapping_add(w.wrapping_mul(0x94d0_49bb_1331_11eb))
                ^ lo,
        );
    };

    let (chunks, rem) = bytes.as_chunks::<8>();
    for &chunk in chunks {
        feed(u64::from_le_bytes(chunk));
    }
    if !rem.is_empty() {
        let mut tail = [0u8; 8];
        tail[..rem.len()].copy_from_slice(rem);
        feed(u64::from_le_bytes(tail));
    }

    let out_lo = fmix64(lo ^ hi.rotate_left(13));
    let out_hi = fmix64(hi ^ out_lo.rotate_left(29));
    ((out_hi as u128) << 64) | (out_lo as u128)
}

const _: () = {
    fn assert_send_sync<T: Send + Sync>() {}
    let _ = assert_send_sync::<ScalarsetSymmetry>;
};
