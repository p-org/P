//! O(1) incremental per-machine `u128` state hashing (Wave 2B `W2B-2`).
//!
//! Pure clean-room deterministic dual-lane SplitMix64/fmix64 128-bit hasher with zero
//! external dependencies. Respects `Code::is_field_unhashed` (write-only field slicing)
//! and hashes `Value::Str` by content so identical states produce identical `u128` hashes
//! regardless of dynamic string interning order.
//!
//! Invariant: `incremental_state_hash(rt) == hash_full(rt)` after every VM step.

use std::hash::Hasher;

use crate::code::{Code, RecvCaseCode};
use crate::runtime::{
    CallFrame, ChooseDomain, MachineInstance, MachineStage, MonitorInstance, QueuedEvent, Runtime,
    TransitionCont,
};
use crate::value::{CANONICAL_NAN_BITS, StringInterner, Value};

const SEED_LO: u64 = 0x243f_6a88_85a3_08d3;
const SEED_HI: u64 = 0x1319_8a2e_0370_7344;

const DOMAIN_PLAN: u64 = 0x9e37_79b9_7f4a_7c15;
const DOMAIN_MONITOR: u64 = 0xbf58_476d_1ce4_e5b9;
const DOMAIN_SETUP: u64 = 0x2545_f491_4f6c_dd1d;
const DOMAIN_HISTORY: u64 = 0xd6e8_feb8_6659_fd93;
const DOMAIN_MACHINE: u64 = 0x94d0_49bb_1331_11eb;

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

/// Deterministic dual-lane 128-bit streaming hasher.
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

/// Computes the deterministic 128-bit hash of a single [`Value`].
pub fn hash_value(val: &Value, strings: &StringInterner) -> u128 {
    let mut h = Hasher128::new(0x517c_c1b7_2722_0a95);
    feed_value(&mut h, val, strings);
    h.finish128()
}

fn feed_value(h: &mut Hasher128, val: &Value, strings: &StringInterner) {
    h.write_u8_val(val.tag());
    match val {
        Value::Null => {}
        Value::Bool(b) => h.write_u8_val(*b as u8),
        Value::Int(i) => h.write_u64_word(*i as u64),
        Value::Float(bits) => h.write_u64_word(norm_float_bits(*bits)),
        Value::Str(sid) => {
            h.write_bytes_len_prefixed(strings.get(*sid).as_bytes());
        }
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
            // Commutative combination over canonical element hashes makes set hashes
            // independent of dynamic StringInterner StrId ordering.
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
            // Commutative combination over `(key, val)` pair hashes makes map hashes
            // independent of dynamic StringInterner StrId ordering.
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

fn feed_queued_event(h: &mut Hasher128, qe: &QueuedEvent, strings: &StringInterner) {
    h.write_u32_val(qe.event_id);
    match qe.sender {
        None => h.write_u8_val(0),
        Some(sid) => {
            h.write_u8_val(1);
            h.write_u32_val(sid.0);
        }
    }
    feed_value(h, &qe.payload, strings);
}

fn hash_machine_instance(
    code: &Code,
    strings: &StringInterner,
    m: &MachineInstance,
    respect_unhashed: bool,
) -> u128 {
    let mut h = Hasher128::new(DOMAIN_MACHINE);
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

    // Slice out write-only unhashed fields (`code.is_field_unhashed`) when enabled.
    for (slot, val) in m.fields.iter().enumerate() {
        if !(respect_unhashed && code.is_field_unhashed(m.machine_id, slot)) {
            h.write_u32_val(slot as u32);
            feed_value(&mut h, val, strings);
        }
    }

    h.write_u64_word(m.queue.len() as u64);
    for qe in &m.queue {
        feed_queued_event(&mut h, qe, strings);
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

    mix128_tag(DOMAIN_MACHINE, m.id.0, h.finish128())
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

#[inline]
fn plan_contrib(plan_idx: usize) -> u128 {
    mix128_tag(DOMAIN_PLAN, plan_idx as u32, 0x9e37_79b9_7f4a_7c15_u128)
}

/// The hash of what belongs to no single machine and can change. It is cheap, so
/// [`incremental_state_hash`] computes it anew each time.
#[inline]
pub(crate) fn shared_contrib(rt: &Runtime) -> u128 {
    let mut acc = 0;
    if rt.in_setup {
        acc ^= mix128_tag(DOMAIN_SETUP, 0, 1);
    }
    if !rt.record.is_empty() || !rt.definitions.is_empty() {
        let bytes = rt.history_bytes(&|m| m.0, &|out, v| {
            out.extend_from_slice(&hash_value(v, &rt.strings).to_le_bytes());
        });
        let mut h = Hasher128::new(DOMAIN_HISTORY);
        h.write_bytes_len_prefixed(&bytes);
        acc ^= mix128_tag(DOMAIN_HISTORY, 0, h.finish128());
    }
    acc
}

/// Recomputes the complete `u128` state hash from scratch with zero cached state,
/// skipping write-only unhashed fields (`code.is_field_unhashed`).
pub fn hash_full(rt: &Runtime) -> u128 {
    hash_full_with_unhashed(rt, true)
}

/// Recomputes the complete `u128` state hash from scratch with configurable write-only
/// unhashed-field projection (`respect_unhashed`).
pub fn hash_full_with_unhashed(rt: &Runtime, respect_unhashed: bool) -> u128 {
    let mut acc = plan_contrib(rt.plan_idx);
    for mon in &rt.monitors {
        acc ^= hash_monitor_instance(&rt.code, &rt.strings, mon, respect_unhashed);
    }
    for m in &rt.machines {
        acc ^= hash_machine_instance(&rt.code, &rt.strings, m, respect_unhashed);
    }
    acc ^ shared_contrib(rt)
}

/// Computes the `u128` state hash incrementally in O(k) time for `k` touched machines/monitors.
///
/// Guaranteed to equal [`hash_full(rt)`] after every VM step.
pub fn incremental_state_hash(rt: &mut Runtime) -> u128 {
    if !rt.hash_initialized {
        rt.dirty_monitors.clear();
        rt.dirty_machines.clear();
        let mut acc = plan_contrib(rt.plan_idx);
        for mon in &mut rt.monitors {
            let c = hash_monitor_instance(&rt.code, &rt.strings, mon, true);
            mon.hashed_contrib = Some(c);
            mon.dirty = false;
            acc ^= c;
        }
        for m in &mut rt.machines {
            let c = hash_machine_instance(&rt.code, &rt.strings, m, true);
            m.hashed_contrib = Some(c);
            m.dirty = false;
            acc ^= c;
        }
        rt.combined_hash = acc;
        rt.hash_initialized = true;
        return acc ^ shared_contrib(rt);
    }

    // Drain dirty monitors (O(k_mon)).
    for idx in rt.dirty_monitors.drain(..) {
        let mon = &mut rt.monitors[idx];
        if !mon.dirty {
            continue;
        }
        if let Some(old) = mon.hashed_contrib {
            rt.combined_hash ^= old;
        }
        let new_c = hash_monitor_instance(&rt.code, &rt.strings, mon, true);
        rt.combined_hash ^= new_c;
        mon.hashed_contrib = Some(new_c);
        mon.dirty = false;
    }

    // Drain dirty machines (O(k_mach)).
    for idx in rt.dirty_machines.drain(..) {
        let m = &mut rt.machines[idx];
        if !m.dirty {
            continue;
        }
        if let Some(old) = m.hashed_contrib {
            rt.combined_hash ^= old;
        }
        let new_c = hash_machine_instance(&rt.code, &rt.strings, m, true);
        rt.combined_hash ^= new_c;
        m.hashed_contrib = Some(new_c);
        m.dirty = false;
    }

    rt.combined_hash ^ shared_contrib(rt)
}
