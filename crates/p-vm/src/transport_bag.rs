//! Opt-in safety-only `UnorderedBag` transport mode aligning with `PLean .bag` semantics
//! (Specialist `W4-D`).
//!
//! # Semantics & Safety-Only Invariant
//! - [`TransportMode::ReceiverFifo`] (default): standard P receiver-FIFO delivery per actor inbox
//!   (earliest non-deferred message in each live actor's inbox).
//! - [`TransportMode::UnorderedBag`]: opt-in unordered multiset ("bag") network semantics matching
//!   `PLean`'s `.bag` transport model. Any **non-deferred** message index in a live actor's inbox
//!   (or any matching/`halt` message index for an actor blocked in `receive`) is an enabled delivery
//!   action, modeling arbitrary in-transit message reordering.
//!
//! ## Safety-Only Contract
//! Under [`TransportMode::UnorderedBag`]:
//! 1. **Receiver-FIFO DPOR assumptions are invalid and MUST be disabled**: two sends to the same
//!    receiver no longer establish a FIFO arrival-order dependency, while delivery choices branch
//!    across all distinct non-deferred messages in the receiver's bag.
//! 2. **Weak-fairness FIFO liveness checking is disabled**: `UnorderedBag` exploration verifies
//!    safety properties (assertions, unhandled events, null targets, queue bounds, and deadlocks)
//!    only, without weak-fairness FIFO liveness assumptions.
//! 3. **Canonical bag multiset hashing**: [`bag_state_hash`] and [`bag_canonical_bytes`] treat
//!    each actor's inbox as an unordered multiset so states differing solely in arrival order
//!    collapse to the exact same canonical state key.

use std::collections::VecDeque;
use std::hash::Hasher;
use std::sync::Arc;

use rustc_hash::FxHashSet;

use crate::VmStepper;
use crate::code::{Code, RecvCaseCode};
use crate::foreign::ForeignRegistry;
use crate::hash::hash_value;
use crate::meta::{MachineInstanceId, StepAction, TransitionMeta, VmError};
use crate::runtime::{
    CallFrame, ChooseDomain, MachineInstance, MachineStage, MonitorInstance, QueuedEvent, Runtime,
    RuntimeConfig, TransitionCont,
};
use crate::value::{CANONICAL_NAN_BITS, StringInterner, Value};

/// Transport ordering semantics for P message delivery.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TransportMode {
    /// Standard P receiver-FIFO delivery per actor inbox.
    #[default]
    ReceiverFifo,
    /// Opt-in safety-only unordered bag delivery (any non-deferred inbox message may be delivered
    /// next; disables receiver-FIFO POR assumptions and matches `PLean .bag`).
    UnorderedBag,
}

/// Schedulable action for [`BagRuntime`] supporting both standard [`StepAction`] transitions
/// and arbitrary non-deferred inbox index deliveries under [`TransportMode::UnorderedBag`].
#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)]
pub enum BagAction {
    /// Standard non-reordered VM step (`PendingEntry`, `Yielded`, `Choose`, `on null`, or
    /// receiver-FIFO delivery when running under [`TransportMode::ReceiverFifo`]).
    Step(StepAction),
    /// Deliver the non-deferred inbox entry at `queue_index` on `actor`
    /// (enabled under [`TransportMode::UnorderedBag`]).
    DeliverInbox {
        actor: MachineInstanceId,
        queue_index: usize,
    },
}

impl BagAction {
    /// Returns the actor targeted by this action.
    #[inline]
    pub fn actor(self) -> MachineInstanceId {
        match self {
            BagAction::Step(StepAction::RunActor(id))
            | BagAction::Step(StepAction::Choose { actor: id, .. })
            | BagAction::DeliverInbox { actor: id, .. } => id,
        }
    }
}

/// Wrapper around [`Runtime`] parameterized by [`TransportMode`].
///
/// Under [`TransportMode::ReceiverFifo`], delegates directly to [`Runtime`]'s standard
/// receiver-FIFO [`VmStepper`] semantics. Under [`TransportMode::UnorderedBag`], exposes all
/// distinct non-deferred inbox indices as enabled [`BagAction::DeliverInbox`] transitions and
/// computes arrival-order-independent bag multiset state hashes and canonical encodings.
#[derive(Clone, Debug)]
pub struct BagRuntime {
    rt: Runtime,
    mode: TransportMode,
}

impl BagRuntime {
    /// Wraps `rt` with the requested [`TransportMode`].
    pub fn new(mut rt: Runtime, mode: TransportMode) -> Self {
        rt.config.transport = mode;
        Self { rt, mode }
    }

    /// Returns the active [`TransportMode`].
    #[inline]
    pub fn mode(&self) -> TransportMode {
        self.mode
    }

    /// Immutable reference to the underlying [`Runtime`].
    #[inline]
    pub fn runtime(&self) -> &Runtime {
        &self.rt
    }

    /// Mutable reference to the underlying [`Runtime`].
    #[inline]
    pub fn runtime_mut(&mut self) -> &mut Runtime {
        &mut self.rt
    }

    /// Unwraps and returns the underlying [`Runtime`].
    #[inline]
    pub fn into_runtime(self) -> Runtime {
        self.rt
    }

    /// Returns all enabled [`BagAction`] transitions under the active [`TransportMode`].
    ///
    /// Under [`TransportMode::UnorderedBag`], every non-deferred inbox index on an `Idle` actor
    /// (and every matching-case or `halt` inbox index on a `WaitingReceive` actor) is enabled.
    /// Exact duplicate `(event_id, sender, payload)` entries within the same actor's inbox are
    /// deduplicated to their earliest index because removing either identical copy yields the
    /// exact same post-state multiset and transition.
    pub fn enabled_actions(&self) -> Vec<BagAction> {
        match self.mode {
            TransportMode::ReceiverFifo => self
                .rt
                .enabled_actions()
                .into_iter()
                .map(BagAction::Step)
                .collect(),
            TransportMode::UnorderedBag => {
                let mut actions = Vec::new();
                for m in self.rt.machines() {
                    if m.halted {
                        continue;
                    }
                    match &m.stage {
                        MachineStage::PendingEntry { .. }
                        | MachineStage::Yielded { .. }
                        | MachineStage::SendInFlight { .. } => {
                            actions.push(BagAction::Step(StepAction::RunActor(m.id)));
                        }
                        MachineStage::WaitingChoose { choices, .. } => {
                            for choice in 0..choices.len() {
                                actions.push(BagAction::Step(StepAction::Choose {
                                    actor: m.id,
                                    choice,
                                }));
                            }
                        }
                        MachineStage::Idle | MachineStage::WaitingReceive { .. } => {
                            let indices = self.rt.non_deferred_inbox_indices(m.id);
                            if !indices.is_empty() {
                                // Deduplicate structurally identical queued messages within the
                                // same bag so identical copies do not cause redundant branches.
                                let mut seen_indices: Vec<usize> =
                                    Vec::with_capacity(indices.len());
                                for idx in indices {
                                    let qe = &m.queue[idx];
                                    let is_dup = seen_indices.iter().any(|&prev| {
                                        queued_events_equiv(&m.queue[prev], qe, self.rt.strings())
                                    });
                                    if !is_dup {
                                        seen_indices.push(idx);
                                        actions.push(BagAction::DeliverInbox {
                                            actor: m.id,
                                            queue_index: idx,
                                        });
                                    }
                                }
                            } else if self.rt.has_null_fallback(m.id) {
                                actions.push(BagAction::Step(StepAction::RunActor(m.id)));
                            }
                        }
                    }
                }
                actions
            }
        }
    }

    /// Executes a single [`BagAction`] step.
    pub fn step(&mut self, action: BagAction) -> Result<TransitionMeta, VmError> {
        match action {
            BagAction::Step(sa) => self.rt.step(sa),
            BagAction::DeliverInbox { actor, queue_index } => match self.mode {
                TransportMode::UnorderedBag => self.rt.step_inbox_index(actor, queue_index),
                TransportMode::ReceiverFifo => Err(VmError::InvalidOperation(format!(
                    "BagAction::DeliverInbox(actor={}, idx={queue_index}) is only valid under TransportMode::UnorderedBag",
                    actor.0
                ))),
            },
        }
    }

    /// Computes the transport-appropriate 128-bit state hash.
    ///
    /// - [`TransportMode::ReceiverFifo`]: standard O(k) incremental FIFO state hash.
    /// - [`TransportMode::UnorderedBag`]: arrival-order-independent [`bag_state_hash`].
    pub fn state_hash_u128(&mut self) -> u128 {
        match self.mode {
            TransportMode::ReceiverFifo => self.rt.state_hash_u128(),
            TransportMode::UnorderedBag => bag_state_hash(&self.rt),
        }
    }

    /// Computes the transport-appropriate canonical state key bytes.
    ///
    /// - [`TransportMode::ReceiverFifo`]: standard canonical snapshot bytes.
    /// - [`TransportMode::UnorderedBag`]: arrival-order-independent [`bag_canonical_bytes`].
    pub fn canonical_state_bytes(&self) -> Box<[u8]> {
        match self.mode {
            TransportMode::ReceiverFifo => crate::codec::encode_state_key(&self.rt, true),
            TransportMode::UnorderedBag => bag_canonical_bytes(&self.rt),
        }
    }

    /// Returns `true` if no action is enabled under the active [`TransportMode`] while at least
    /// one live actor is blocked inside a `receive` statement.
    pub fn is_deadlocked(&self) -> bool {
        self.enabled_actions().is_empty() && self.rt.has_blocked_receives()
    }
}

// ---------------------------------------------------------------------------
// Canonical bag-sorted inbox hashing & byte encoding
// ---------------------------------------------------------------------------

const SEED_LO: u64 = 0x243f_6a88_85a3_08d3;
const SEED_HI: u64 = 0x1319_8a2e_0370_7344;

const DOMAIN_PLAN: u64 = 0x9e37_79b9_7f4a_7c15;
const DOMAIN_MONITOR: u64 = 0xbf58_476d_1ce4_e5b9;
const DOMAIN_MACHINE_BAG: u64 = 0xd6e8_feb8_6659_fd93;
const DOMAIN_QUEUED_EVENT: u64 = 0xa076_1d64_78bd_642f;

#[inline]
fn fmix64(mut x: u64) -> u64 {
    x ^= x >> 30;
    x = x.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

#[inline]
fn mix128_tag(domain: u64, id: u32, payload: u128) -> u128 {
    let lo = payload as u64;
    let hi = (payload >> 64) as u64;
    let id_mix = fmix64((id as u64).wrapping_add(domain));
    let out_lo = fmix64(lo ^ id_mix ^ domain.rotate_left(17));
    let out_hi = fmix64(hi ^ id_mix.rotate_left(31) ^ out_lo.wrapping_mul(0x9e37_79b9_7f4a_7c15));
    ((out_hi as u128) << 64) | (out_lo as u128)
}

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

#[derive(Clone, Debug)]
struct Hasher128 {
    lo: u64,
    hi: u64,
}

impl Hasher128 {
    #[inline]
    fn new(seed: u64) -> Self {
        Self {
            lo: fmix64(SEED_LO ^ seed),
            hi: fmix64(SEED_HI ^ seed.rotate_left(29)),
        }
    }

    #[inline]
    fn write_u64_word(&mut self, w: u64) {
        let m = fmix64(w.wrapping_add(0x9e37_79b9_7f4a_7c15));
        self.lo = fmix64(self.lo.rotate_left(27).wrapping_add(m));
        self.hi = fmix64(
            self.hi
                .rotate_left(31)
                .wrapping_add(w.wrapping_mul(0x94d0_49bb_1331_11eb))
                ^ self.lo,
        );
    }

    #[inline]
    fn write_u8_val(&mut self, v: u8) {
        self.write_u64_word(v as u64);
    }

    #[inline]
    fn write_u16_val(&mut self, v: u16) {
        self.write_u64_word(v as u64);
    }

    #[inline]
    fn write_u32_val(&mut self, v: u32) {
        self.write_u64_word(v as u64);
    }

    #[inline]
    fn write_u128_val(&mut self, v: u128) {
        self.write_u64_word(v as u64);
        self.write_u64_word((v >> 64) as u64);
    }

    #[inline]
    fn write_bytes_len_prefixed(&mut self, bytes: &[u8]) {
        self.write_u64_word(bytes.len() as u64);
        let (chunks, rem) = bytes.as_chunks::<8>();
        for &chunk in chunks {
            self.write_u64_word(u64::from_le_bytes(chunk));
        }
        if !rem.is_empty() {
            let mut tail = [0u8; 8];
            tail[..rem.len()].copy_from_slice(rem);
            self.write_u64_word(u64::from_le_bytes(tail));
        }
    }

    #[inline]
    fn finish128(self) -> u128 {
        let lo = fmix64(self.lo ^ self.hi.rotate_left(13));
        let hi = fmix64(self.hi ^ lo.rotate_left(29));
        ((hi as u128) << 64) | (lo as u128)
    }
}

impl Hasher for Hasher128 {
    fn finish(&self) -> u64 {
        self.lo ^ self.hi
    }

    fn write(&mut self, bytes: &[u8]) {
        self.write_bytes_len_prefixed(bytes);
    }
}

fn feed_value(h: &mut Hasher128, val: &Value, strings: &StringInterner) {
    h.write_u8_val(val.tag());
    match val {
        Value::Null => {}
        Value::Bool(b) => h.write_u8_val(*b as u8),
        Value::Int(i) => h.write_u64_word(*i as u64),
        Value::Float(bits) => h.write_u64_word(norm_float_bits(*bits)),
        Value::Str(sid) => h.write_bytes_len_prefixed(strings.get(*sid).as_bytes()),
        Value::Event(id) => h.write_u32_val(*id),
        Value::Enum(eid, v) => {
            h.write_u32_val(*eid);
            h.write_u32_val(*v as u32);
        }
        Value::Machine(mid) => h.write_u32_val(mid.0),
        Value::Seq(rc) | Value::Tuple(rc) => {
            h.write_u64_word(rc.len() as u64);
            for elem in rc.iter() {
                feed_value(h, elem, strings);
            }
        }
        Value::NamedTuple(rc) => {
            h.write_u32_val(rc.0);
            h.write_u64_word(rc.1.len() as u64);
            for elem in &rc.1 {
                feed_value(h, elem, strings);
            }
        }
        Value::Set(rc) => {
            h.write_u64_word(rc.len() as u64);
            let mut xor_acc: u128 = 0;
            let mut sum_acc: u128 = 0;
            for elem in rc.iter() {
                let eh = hash_value(elem, strings);
                xor_acc ^= eh;
                sum_acc = sum_acc.wrapping_add(eh);
            }
            h.write_u128_val(xor_acc);
            h.write_u128_val(sum_acc);
        }
        Value::Map(rc) => {
            h.write_u64_word(rc.len() as u64);
            let mut xor_acc: u128 = 0;
            let mut sum_acc: u128 = 0;
            for (k, v) in rc.iter() {
                let mut ph = Hasher128::new(0x6a09_e667_f3bc_c908);
                feed_value(&mut ph, k, strings);
                feed_value(&mut ph, v, strings);
                let pair_h = ph.finish128();
                xor_acc ^= pair_h;
                sum_acc = sum_acc.wrapping_add(pair_h);
            }
            h.write_u128_val(xor_acc);
            h.write_u128_val(sum_acc);
        }
        Value::Foreign(fb) => {
            h.write_bytes_len_prefixed(fb.0.type_name().as_bytes());
            fb.0.hash_dyn(h);
        }
    }
}

fn hash_queued_event(qe: &QueuedEvent, strings: &StringInterner) -> u128 {
    let mut h = Hasher128::new(DOMAIN_QUEUED_EVENT);
    h.write_u32_val(qe.event_id);
    match qe.sender {
        None => h.write_u8_val(0),
        Some(sid) => {
            h.write_u8_val(1);
            h.write_u32_val(sid.0);
        }
    }
    feed_value(&mut h, &qe.payload, strings);
    h.finish128()
}

fn feed_frames(h: &mut Hasher128, frames: &[CallFrame], strings: &StringInterner) {
    h.write_u64_word(frames.len() as u64);
    for f in frames {
        h.write_u32_val(f.func_id);
        h.write_u32_val(f.pc);
        match f.return_dst {
            None => h.write_u8_val(0),
            Some(r) => {
                h.write_u8_val(1);
                h.write_u16_val(r);
            }
        }
        h.write_u64_word(f.regs.len() as u64);
        for v in &f.regs {
            feed_value(h, v, strings);
        }
    }
}

fn feed_cont(h: &mut Hasher128, cont: &TransitionCont, strings: &StringInterner) {
    match cont {
        TransitionCont::None => h.write_u8_val(0),
        TransitionCont::AfterExit {
            target,
            transition_fn,
            payload,
        } => {
            h.write_u8_val(1);
            h.write_u32_val(*target);
            match transition_fn {
                None => h.write_u8_val(0),
                Some(fid) => {
                    h.write_u8_val(1);
                    h.write_u32_val(*fid);
                }
            }
            feed_value(h, payload, strings);
        }
        TransitionCont::AfterTransitionFn { target, payload } => {
            h.write_u8_val(2);
            h.write_u32_val(*target);
            feed_value(h, payload, strings);
        }
        TransitionCont::HaltAfterExit => h.write_u8_val(3),
    }
}

fn feed_recv_cases(h: &mut Hasher128, cases: &[RecvCaseCode]) {
    h.write_u64_word(cases.len() as u64);
    for c in cases {
        h.write_u64_word(c.events.len() as u64);
        for &ev in &c.events {
            h.write_u32_val(ev);
        }
        match c.payload_reg {
            None => h.write_u8_val(0),
            Some(r) => {
                h.write_u8_val(1);
                h.write_u16_val(r);
            }
        }
        h.write_u32_val(c.target_pc);
    }
}

fn feed_choose_domain(h: &mut Hasher128, domain: &ChooseDomain, strings: &StringInterner) {
    match domain {
        ChooseDomain::Bool => h.write_u8_val(0),
        ChooseDomain::Int(n) => {
            h.write_u8_val(1);
            h.write_u64_word(*n as u64);
        }
        ChooseDomain::Values(vs) => {
            h.write_u8_val(2);
            h.write_u64_word(vs.len() as u64);
            for v in vs {
                feed_value(h, v, strings);
            }
        }
    }
}

fn hash_monitor_instance(
    code: &Code,
    strings: &StringInterner,
    mon: &MonitorInstance,
    respect_unhashed: bool,
) -> u128 {
    let mut h = Hasher128::new(DOMAIN_MONITOR);
    h.write_u32_val(mon.machine_id);
    h.write_u32_val(mon.state);
    for (slot, val) in mon.fields.iter().enumerate() {
        if !(respect_unhashed && code.is_field_unhashed(mon.machine_id, slot)) {
            h.write_u32_val(slot as u32);
            feed_value(&mut h, val, strings);
        }
    }
    mix128_tag(DOMAIN_MONITOR, mon.id.0, h.finish128())
}

fn hash_machine_instance_bag(
    code: &Code,
    strings: &StringInterner,
    m: &MachineInstance,
    respect_unhashed: bool,
) -> u128 {
    let mut h = Hasher128::new(DOMAIN_MACHINE_BAG);
    h.write_u32_val(m.machine_id);
    match m.interface_id {
        None => h.write_u8_val(0),
        Some(iid) => {
            h.write_u8_val(1);
            h.write_u32_val(iid);
        }
    }
    h.write_u32_val(m.state);
    h.write_u8_val(m.halted as u8);

    for (slot, val) in m.fields.iter().enumerate() {
        if !(respect_unhashed && code.is_field_unhashed(m.machine_id, slot)) {
            h.write_u32_val(slot as u32);
            feed_value(&mut h, val, strings);
        }
    }

    // Canonical bag-sorted multiset inbox hash: sort per-message 128-bit hashes so
    // arrival-order permutations collapse while preserving exact multiplicity of duplicates.
    h.write_u64_word(m.queue.len() as u64);
    let mut q_hashes: Vec<u128> = m
        .queue
        .iter()
        .map(|qe| hash_queued_event(qe, strings))
        .collect();
    q_hashes.sort_unstable();
    for qh in q_hashes {
        h.write_u128_val(qh);
    }

    match &m.stage {
        MachineStage::PendingEntry { payload } => {
            h.write_u8_val(0);
            feed_value(&mut h, payload, strings);
        }
        MachineStage::Idle => {
            h.write_u8_val(1);
        }
        MachineStage::WaitingReceive {
            frames,
            cont,
            cases,
        } => {
            h.write_u8_val(2);
            feed_frames(&mut h, frames, strings);
            feed_cont(&mut h, cont, strings);
            feed_recv_cases(&mut h, cases);
        }
        MachineStage::WaitingChoose {
            frames,
            cont,
            dst,
            choices,
            fair,
        } => {
            h.write_u8_val(3);
            feed_frames(&mut h, frames, strings);
            feed_cont(&mut h, cont, strings);
            h.write_u16_val(*dst);
            h.write_u8_val(u8::from(*fair));
            feed_choose_domain(&mut h, choices, strings);
        }
        MachineStage::Yielded { frames, cont } => {
            h.write_u8_val(4);
            feed_frames(&mut h, frames, strings);
            feed_cont(&mut h, cont, strings);
        }
        MachineStage::SendInFlight {
            target,
            event_id,
            payload,
            frames,
            cont,
        } => {
            h.write_u8_val(5);
            h.write_u32_val(target.0);
            h.write_u32_val(*event_id);
            feed_value(&mut h, payload, strings);
            feed_frames(&mut h, frames, strings);
            feed_cont(&mut h, cont, strings);
        }
    }

    mix128_tag(DOMAIN_MACHINE_BAG, m.id.0, h.finish128())
}

/// Computes the deterministic, arrival-order-independent 128-bit state hash for
/// [`TransportMode::UnorderedBag`].
///
/// Two states whose actor inboxes contain the same multiset of messages in different arrival
/// orders are guaranteed to produce the exact same `u128` hash. Respects `code.is_field_unhashed`
/// and hashes `Value::Str` by content.
pub fn bag_state_hash(rt: &Runtime) -> u128 {
    bag_state_hash_with_unhashed(rt, true)
}

/// Configurable version of [`bag_state_hash`] controlling write-only unhashed-field projection.
pub fn bag_state_hash_with_unhashed(rt: &Runtime, respect_unhashed: bool) -> u128 {
    let mut acc = mix128_tag(
        DOMAIN_PLAN,
        rt.plan_idx() as u32,
        0x9e37_79b9_7f4a_7c15_u128,
    );
    for mon in rt.monitors() {
        acc ^= hash_monitor_instance(rt.code(), rt.strings(), mon, respect_unhashed);
    }
    for m in rt.machines() {
        acc ^= hash_machine_instance_bag(rt.code(), rt.strings(), m, respect_unhashed);
    }
    acc
}

fn queued_events_equiv(a: &QueuedEvent, b: &QueuedEvent, strings: &StringInterner) -> bool {
    if a.event_id != b.event_id || a.sender != b.sender {
        return false;
    }
    let mut ba = Vec::new();
    let mut bb = Vec::new();
    encode_value_canonical(&mut ba, &a.payload, strings);
    encode_value_canonical(&mut bb, &b.payload, strings);
    ba == bb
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

fn encode_value_canonical(buf: &mut Vec<u8>, val: &Value, strings: &StringInterner) {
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
        Value::Machine(mid) => write_var_u64(buf, mid.0 as u64),
        Value::Seq(rc) | Value::Tuple(rc) => {
            write_var_u64(buf, rc.len() as u64);
            for elem in rc.iter() {
                encode_value_canonical(buf, elem, strings);
            }
        }
        Value::NamedTuple(rc) => {
            write_var_u64(buf, rc.0 as u64);
            write_var_u64(buf, rc.1.len() as u64);
            for elem in &rc.1 {
                encode_value_canonical(buf, elem, strings);
            }
        }
        Value::Set(rc) => {
            let mut items: Vec<Vec<u8>> = rc
                .iter()
                .map(|elem| {
                    let mut b = Vec::new();
                    encode_value_canonical(&mut b, elem, strings);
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
                    encode_value_canonical(&mut kb, k, strings);
                    encode_value_canonical(&mut vb, v, strings);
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

fn encode_frames_canonical(buf: &mut Vec<u8>, frames: &[CallFrame], strings: &StringInterner) {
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
            encode_value_canonical(buf, v, strings);
        }
    }
}

fn encode_cont_canonical(buf: &mut Vec<u8>, cont: &TransitionCont, strings: &StringInterner) {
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
            encode_value_canonical(buf, payload, strings);
        }
        TransitionCont::AfterTransitionFn { target, payload } => {
            buf.push(2);
            write_var_u64(buf, *target as u64);
            encode_value_canonical(buf, payload, strings);
        }
        TransitionCont::HaltAfterExit => buf.push(3),
    }
}

fn encode_recv_cases_canonical(buf: &mut Vec<u8>, cases: &[RecvCaseCode]) {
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

fn encode_choose_domain_canonical(
    buf: &mut Vec<u8>,
    domain: &ChooseDomain,
    strings: &StringInterner,
) {
    match domain {
        ChooseDomain::Bool => buf.push(0),
        ChooseDomain::Int(n) => {
            buf.push(1);
            write_var_u64(buf, *n as u64);
        }
        ChooseDomain::Values(vs) => {
            buf.push(2);
            write_var_u64(buf, vs.len() as u64);
            for v in vs {
                encode_value_canonical(buf, v, strings);
            }
        }
    }
}

fn encode_queued_event_canonical(buf: &mut Vec<u8>, qe: &QueuedEvent, strings: &StringInterner) {
    write_var_u64(buf, qe.event_id as u64);
    match qe.sender {
        None => buf.push(0),
        Some(sid) => {
            buf.push(1);
            write_var_u64(buf, sid.0 as u64);
        }
    }
    encode_value_canonical(buf, &qe.payload, strings);
}

/// Computes an exact, step-count-independent, arrival-order-independent canonical byte key
/// (`Box<[u8]>`) for [`TransportMode::UnorderedBag`].
///
/// Every actor's inbox is encoded as a lexicographically sorted multiset of canonical
/// `QueuedEvent` records, guaranteeing zero hash-collision risk under `StateKeyMode::ExactBytes`.
pub fn bag_canonical_bytes(rt: &Runtime) -> Box<[u8]> {
    bag_canonical_bytes_with_unhashed(rt, true)
}

/// Configurable version of [`bag_canonical_bytes`] controlling write-only unhashed-field projection.
pub fn bag_canonical_bytes_with_unhashed(rt: &Runtime, respect_unhashed: bool) -> Box<[u8]> {
    let code = rt.code();
    let strings = rt.strings();
    let mut buf = Vec::with_capacity(256);
    buf.extend_from_slice(b"PBG1");
    write_var_u64(&mut buf, rt.plan_idx() as u64);

    // Monitors (optionally respecting `code.is_field_unhashed`).
    write_var_u64(&mut buf, rt.monitors().len() as u64);
    for mon in rt.monitors() {
        write_var_u64(&mut buf, mon.id.0 as u64);
        write_var_u64(&mut buf, mon.machine_id as u64);
        write_var_u64(&mut buf, mon.state as u64);
        for (slot, val) in mon.fields.iter().enumerate() {
            if !(respect_unhashed && code.is_field_unhashed(mon.machine_id, slot)) {
                write_var_u64(&mut buf, slot as u64);
                encode_value_canonical(&mut buf, val, strings);
            }
        }
    }

    // Machines with canonically sorted bag inboxes.
    write_var_u64(&mut buf, rt.machines().len() as u64);
    for m in rt.machines() {
        write_var_u64(&mut buf, m.id.0 as u64);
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
                encode_value_canonical(&mut buf, val, strings);
            }
        }

        // Canonical sorted multiset inbox encoding.
        let mut q_entries: Vec<Vec<u8>> = m
            .queue
            .iter()
            .map(|qe| {
                let mut eb = Vec::new();
                encode_queued_event_canonical(&mut eb, qe, strings);
                eb
            })
            .collect();
        q_entries.sort();
        write_var_u64(&mut buf, q_entries.len() as u64);
        for entry in q_entries {
            write_bytes_lp(&mut buf, &entry);
        }

        match &m.stage {
            MachineStage::PendingEntry { payload } => {
                buf.push(0);
                encode_value_canonical(&mut buf, payload, strings);
            }
            MachineStage::Idle => {
                buf.push(1);
            }
            MachineStage::WaitingReceive {
                frames,
                cont,
                cases,
            } => {
                buf.push(2);
                encode_frames_canonical(&mut buf, frames, strings);
                encode_cont_canonical(&mut buf, cont, strings);
                encode_recv_cases_canonical(&mut buf, cases);
            }
            MachineStage::WaitingChoose {
                frames,
                cont,
                dst,
                choices,
                fair,
            } => {
                buf.push(3);
                encode_frames_canonical(&mut buf, frames, strings);
                encode_cont_canonical(&mut buf, cont, strings);
                write_var_u64(&mut buf, *dst as u64);
                buf.push(u8::from(*fair));
                encode_choose_domain_canonical(&mut buf, choices, strings);
            }
            MachineStage::Yielded { frames, cont } => {
                buf.push(4);
                encode_frames_canonical(&mut buf, frames, strings);
                encode_cont_canonical(&mut buf, cont, strings);
            }
            MachineStage::SendInFlight {
                target,
                event_id,
                payload,
                frames,
                cont,
            } => {
                buf.push(5);
                write_var_u64(&mut buf, target.0 as u64);
                write_var_u64(&mut buf, *event_id as u64);
                encode_value_canonical(&mut buf, payload, strings);
                encode_frames_canonical(&mut buf, frames, strings);
                encode_cont_canonical(&mut buf, cont, strings);
            }
        }
    }

    buf.into_boxed_slice()
}

// ---------------------------------------------------------------------------
// Self-contained safety-only BFS explorer over `BagRuntime`
// ---------------------------------------------------------------------------

/// Configuration for [`explore_bag_safety`].
#[derive(Clone, Debug)]
pub struct BagExploreConfig {
    pub mode: TransportMode,
    pub max_states: usize,
    pub max_depth: usize,
    pub runtime_config: RuntimeConfig,
}

impl Default for BagExploreConfig {
    fn default() -> Self {
        Self {
            mode: TransportMode::UnorderedBag,
            max_states: 50_000,
            max_depth: 200,
            runtime_config: RuntimeConfig::default(),
        }
    }
}

/// Safety counterexample discovered by [`explore_bag_safety`].
#[derive(Clone, Debug)]
pub struct BagExploreBug {
    pub error: VmError,
    pub trace: Vec<BagAction>,
}

/// Summary report returned by [`explore_bag_safety`].
#[derive(Clone, Debug)]
pub struct BagExploreReport {
    pub mode: TransportMode,
    pub states_visited: usize,
    pub transitions_explored: usize,
    pub max_depth_reached: usize,
    pub exhaustive_completed: bool,
    pub bug: Option<BagExploreBug>,
}

/// Runs a self-contained, safety-only BFS exploration under `config.mode`
/// ([`TransportMode::ReceiverFifo`] or [`TransportMode::UnorderedBag`]).
///
/// Checks all safety errors (assertions, unhandled events, null targets, queue overflow,
/// invalid operations) and blocked-`receive` deadlocks, pruning `assume false` paths cleanly.
/// Never applies FIFO DPOR assumptions or FIFO weak-fairness liveness checks.
pub fn explore_bag_safety(
    code: Arc<Code>,
    plan_idx: usize,
    registry: Arc<ForeignRegistry>,
    config: &BagExploreConfig,
) -> BagExploreReport {
    let root_rt =
        match Runtime::new_with_config(code, plan_idx, registry, config.runtime_config.clone()) {
            Ok(rt) => rt,
            Err(err) => {
                let bug = if Runtime::is_assumption_failure(&err) {
                    None
                } else {
                    Some(BagExploreBug {
                        error: err,
                        trace: Vec::new(),
                    })
                };
                return BagExploreReport {
                    mode: config.mode,
                    states_visited: 0,
                    transitions_explored: 0,
                    max_depth_reached: 0,
                    exhaustive_completed: bug.is_none(),
                    bug,
                };
            }
        };

    let mut root = BagRuntime::new(root_rt, config.mode);
    let mut visited: FxHashSet<u128> = FxHashSet::default();
    let root_hash = root.state_hash_u128();
    visited.insert(root_hash);

    let mut report = BagExploreReport {
        mode: config.mode,
        states_visited: 1,
        transitions_explored: 0,
        max_depth_reached: 0,
        exhaustive_completed: false,
        bug: None,
    };

    if root.is_deadlocked() {
        report.bug = Some(BagExploreBug {
            error: VmError::Deadlock,
            trace: Vec::new(),
        });
        return report;
    }

    if root.enabled_actions().is_empty() {
        report.exhaustive_completed = true;
        return report;
    }

    let mut queue: VecDeque<(BagRuntime, Vec<BagAction>)> = VecDeque::new();
    queue.push_back((root, Vec::new()));
    let mut truncated = false;

    'bfs: while let Some((cur, path)) = queue.pop_front() {
        if path.len() >= config.max_depth {
            truncated = true;
            continue;
        }
        let actions = cur.enabled_actions();
        for action in actions {
            let mut next = cur.clone();
            report.transitions_explored += 1;
            match next.step(action) {
                Err(err) => {
                    if Runtime::is_assumption_failure(&err) {
                        continue;
                    }
                    let mut bug_path = path.clone();
                    bug_path.push(action);
                    report.bug = Some(BagExploreBug {
                        error: err,
                        trace: bug_path,
                    });
                    break 'bfs;
                }
                Ok(_) => {
                    let h = next.state_hash_u128();
                    if !visited.insert(h) {
                        continue;
                    }
                    let depth = path.len() + 1;
                    if depth > report.max_depth_reached {
                        report.max_depth_reached = depth;
                    }
                    report.states_visited = visited.len();

                    if next.is_deadlocked() {
                        let mut bug_path = path.clone();
                        bug_path.push(action);
                        report.bug = Some(BagExploreBug {
                            error: VmError::Deadlock,
                            trace: bug_path,
                        });
                        break 'bfs;
                    }

                    if visited.len() >= config.max_states {
                        truncated = true;
                        break 'bfs;
                    }

                    if !next.enabled_actions().is_empty() {
                        let mut next_path = path.clone();
                        next_path.push(action);
                        queue.push_back((next, next_path));
                    }
                }
            }
        }
    }

    report.exhaustive_completed = !truncated && report.bug.is_none();
    report
}
