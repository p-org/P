//! Canonical `Send`-safe `Box<[u8]>` state encoder & decoder (Wave 2B `W2B-2`).
//!
//! Snapshots the complete semantic execution state of a [`Runtime`] (including
//! active `WaitingReceive` / `WaitingChoose` continuations, buffers, interned
//! dynamic strings, monitors, and foreign values) into a compact, deterministic
//! byte slice safe to transfer across worker threads.

use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::Arc;

use crate::buffer::BufferKind;
use crate::code::{Code, RecvCaseCode};
use crate::foreign::{ForeignRegistry, ForeignType};
use crate::meta::MachineInstanceId;
use crate::property::{Kept, Place, Record};
use crate::runtime::{
    CallFrame, ChooseDomain, Definition, MachineInstance, MachineStage, MonitorInstance,
    QueuedEvent, Runtime, RuntimeConfig, TransitionCont,
};
use crate::value::{CANONICAL_NAN_BITS, ForeignBox, StrId, StringInterner, Value};

const CODEC_MAGIC: [u8; 4] = *b"PVM1";

/// Optional callback used to reconstruct custom non-default foreign values during decoding.
pub type ForeignDecoderFn = dyn Fn(&str, &[u8]) -> Result<Box<dyn ForeignType>, String>;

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

struct Encoder {
    buf: Vec<u8>,
}

impl Encoder {
    fn new() -> Self {
        let mut buf = Vec::with_capacity(256);
        buf.extend_from_slice(&CODEC_MAGIC);
        Self { buf }
    }

    #[inline]
    fn write_u8(&mut self, v: u8) {
        self.buf.push(v);
    }

    #[inline]
    fn write_u16(&mut self, v: u16) {
        self.write_var_u64(v as u64);
    }

    #[inline]
    fn write_u32(&mut self, v: u32) {
        self.write_var_u64(v as u64);
    }

    #[inline]
    fn write_var_u64(&mut self, mut v: u64) {
        loop {
            let mut byte = (v & 0x7f) as u8;
            v >>= 7;
            if v != 0 {
                byte |= 0x80;
            }
            self.buf.push(byte);
            if v == 0 {
                break;
            }
        }
    }

    #[inline]
    fn write_i32_le(&mut self, v: i32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    #[inline]
    fn write_i64_le(&mut self, v: i64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    #[inline]
    fn write_u64_le(&mut self, v: u64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    fn write_bytes(&mut self, bytes: &[u8]) {
        self.write_var_u64(bytes.len() as u64);
        self.buf.extend_from_slice(bytes);
    }

    fn write_opt_u16(&mut self, v: Option<u16>) {
        match v {
            None => self.write_u8(0),
            Some(x) => {
                self.write_u8(1);
                self.write_u16(x);
            }
        }
    }

    fn write_opt_u32(&mut self, v: Option<u32>) {
        match v {
            None => self.write_u8(0),
            Some(x) => {
                self.write_u8(1);
                self.write_u32(x);
            }
        }
    }

    fn write_opt_usize(&mut self, v: Option<usize>) {
        match v {
            None => self.write_u8(0),
            Some(x) => {
                self.write_u8(1);
                self.write_var_u64(x as u64);
            }
        }
    }

    fn write_value(&mut self, val: &Value) {
        self.write_u8(val.tag());
        match val {
            Value::Null => {}
            Value::Bool(b) => self.write_u8(*b as u8),
            Value::Int(i) => self.write_i64_le(*i),
            Value::Float(bits) => self.write_u64_le(norm_float_bits(*bits)),
            Value::Str(sid) => self.write_u32(sid.0),
            Value::Event(id) => self.write_u32(*id),
            Value::Enum(eid, v) => {
                self.write_u32(*eid);
                self.write_i32_le(*v);
            }
            Value::Machine(mid) => self.write_u32(mid.0),
            Value::Seq(rc) | Value::Set(rc) | Value::Tuple(rc) => {
                self.write_var_u64(rc.len() as u64);
                for elem in rc.iter() {
                    self.write_value(elem);
                }
            }
            Value::NamedTuple(rc) => {
                self.write_u32(rc.0);
                self.write_var_u64(rc.1.len() as u64);
                for elem in &rc.1 {
                    self.write_value(elem);
                }
            }
            Value::Map(rc) => {
                self.write_var_u64(rc.len() as u64);
                for (k, v) in rc.iter() {
                    self.write_value(k);
                    self.write_value(v);
                }
            }
            Value::Foreign(fb) => {
                self.write_bytes(fb.0.type_name().as_bytes());
                let mut fbuf = Vec::new();
                fb.0.encode_canonical(&mut fbuf);
                self.write_bytes(&fbuf);
            }
        }
    }

    fn write_frames(&mut self, frames: &[CallFrame]) {
        self.write_var_u64(frames.len() as u64);
        for f in frames {
            self.write_u32(f.func_id);
            self.write_u32(f.pc);
            self.write_opt_u16(f.return_dst);
            self.write_var_u64(f.regs.len() as u64);
            for v in &f.regs {
                self.write_value(v);
            }
        }
    }

    fn write_cont(&mut self, cont: &TransitionCont) {
        match cont {
            TransitionCont::None => self.write_u8(0),
            TransitionCont::AfterExit {
                target,
                transition_fn,
                payload,
            } => {
                self.write_u8(1);
                self.write_u32(*target);
                self.write_opt_u32(*transition_fn);
                self.write_value(payload);
            }
            TransitionCont::AfterTransitionFn { target, payload } => {
                self.write_u8(2);
                self.write_u32(*target);
                self.write_value(payload);
            }
            TransitionCont::HaltAfterExit => self.write_u8(3),
        }
    }

    fn write_recv_cases(&mut self, cases: &[RecvCaseCode]) {
        self.write_var_u64(cases.len() as u64);
        for c in cases {
            self.write_var_u64(c.events.len() as u64);
            for &ev in &c.events {
                self.write_u32(ev);
            }
            self.write_opt_u16(c.payload_reg);
            self.write_u32(c.target_pc);
        }
    }

    fn write_choose_domain(&mut self, domain: &ChooseDomain) {
        match domain {
            ChooseDomain::Bool => self.write_u8(0),
            ChooseDomain::Int(n) => {
                self.write_u8(1);
                self.write_var_u64(*n as u64);
            }
            ChooseDomain::Values(vs) => {
                self.write_u8(2);
                self.write_var_u64(vs.len() as u64);
                for v in vs {
                    self.write_value(v);
                }
            }
        }
    }
}

struct Decoder<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Decoder<'a> {
    fn new(bytes: &'a [u8]) -> Result<Self, String> {
        if bytes.len() < 4 || bytes[..4] != CODEC_MAGIC {
            return Err("invalid canonical snapshot header (expected PVM1)".into());
        }
        Ok(Self { bytes, pos: 4 })
    }

    fn ensure_eof(&self) -> Result<(), String> {
        if self.pos != self.bytes.len() {
            Err(format!(
                "trailing {} unexpected byte(s) in canonical snapshot",
                self.bytes.len() - self.pos
            ))
        } else {
            Ok(())
        }
    }

    fn read_u8(&mut self) -> Result<u8, String> {
        if self.pos >= self.bytes.len() {
            return Err("unexpected EOF while reading u8".into());
        }
        let b = self.bytes[self.pos];
        self.pos += 1;
        Ok(b)
    }

    fn read_exact<const N: usize>(&mut self) -> Result<[u8; N], String> {
        if self.bytes.len().saturating_sub(self.pos) < N {
            return Err(format!("unexpected EOF while reading {N} bytes"));
        }
        let mut out = [0u8; N];
        out.copy_from_slice(&self.bytes[self.pos..self.pos + N]);
        self.pos += N;
        Ok(out)
    }

    fn read_var_u64(&mut self) -> Result<u64, String> {
        let mut out: u64 = 0;
        let mut shift = 0u32;
        loop {
            let b = self.read_u8()?;
            if shift >= 64 {
                return Err("varint overflow in canonical snapshot".into());
            }
            out |= ((b & 0x7f) as u64) << shift;
            if (b & 0x80) == 0 {
                return Ok(out);
            }
            shift += 7;
        }
    }

    fn read_u16(&mut self) -> Result<u16, String> {
        let v = self.read_var_u64()?;
        u16::try_from(v).map_err(|_| format!("u16 overflow in canonical snapshot: {v}"))
    }

    fn read_u32(&mut self) -> Result<u32, String> {
        let v = self.read_var_u64()?;
        u32::try_from(v).map_err(|_| format!("u32 overflow in canonical snapshot: {v}"))
    }

    fn read_usize(&mut self) -> Result<usize, String> {
        let v = self.read_var_u64()?;
        usize::try_from(v).map_err(|_| format!("usize overflow in canonical snapshot: {v}"))
    }

    fn read_i32_le(&mut self) -> Result<i32, String> {
        Ok(i32::from_le_bytes(self.read_exact::<4>()?))
    }

    fn read_i64_le(&mut self) -> Result<i64, String> {
        Ok(i64::from_le_bytes(self.read_exact::<8>()?))
    }

    fn read_u64_le(&mut self) -> Result<u64, String> {
        Ok(u64::from_le_bytes(self.read_exact::<8>()?))
    }

    fn read_bytes(&mut self) -> Result<&'a [u8], String> {
        let len = self.read_usize()?;
        if self.bytes.len().saturating_sub(self.pos) < len {
            return Err(format!("unexpected EOF while reading {len}-byte slice"));
        }
        let slice = &self.bytes[self.pos..self.pos + len];
        self.pos += len;
        Ok(slice)
    }

    fn read_str(&mut self) -> Result<&'a str, String> {
        let bytes = self.read_bytes()?;
        std::str::from_utf8(bytes).map_err(|e| format!("invalid UTF-8 in snapshot: {e}"))
    }

    fn read_opt_u16(&mut self) -> Result<Option<u16>, String> {
        match self.read_u8()? {
            0 => Ok(None),
            1 => Ok(Some(self.read_u16()?)),
            t => Err(format!("invalid Option<u16> tag {t}")),
        }
    }

    fn read_opt_u32(&mut self) -> Result<Option<u32>, String> {
        match self.read_u8()? {
            0 => Ok(None),
            1 => Ok(Some(self.read_u32()?)),
            t => Err(format!("invalid Option<u32> tag {t}")),
        }
    }

    fn read_opt_usize(&mut self) -> Result<Option<usize>, String> {
        match self.read_u8()? {
            0 => Ok(None),
            1 => Ok(Some(self.read_usize()?)),
            t => Err(format!("invalid Option<usize> tag {t}")),
        }
    }

    fn read_value(
        &mut self,
        strings: &StringInterner,
        registry: &ForeignRegistry,
        foreign_decoder: Option<&ForeignDecoderFn>,
    ) -> Result<Value, String> {
        let tag = self.read_u8()?;
        match tag {
            0 => Ok(Value::Null),
            1 => match self.read_u8()? {
                0 => Ok(Value::Bool(false)),
                1 => Ok(Value::Bool(true)),
                b => Err(format!("invalid bool value {b}")),
            },
            2 => Ok(Value::Int(self.read_i64_le()?)),
            3 => Ok(Value::Float(norm_float_bits(self.read_u64_le()?))),
            4 => Ok(Value::Str(StrId(self.read_u32()?))),
            5 => Ok(Value::Event(self.read_u32()?)),
            6 => {
                let eid = self.read_u32()?;
                let v = self.read_i32_le()?;
                Ok(Value::Enum(eid, v))
            }
            7 => Ok(Value::Machine(MachineInstanceId(self.read_u32()?))),
            8 => {
                let len = self.read_usize()?;
                let mut elems = Vec::with_capacity(len);
                for _ in 0..len {
                    elems.push(self.read_value(strings, registry, foreign_decoder)?);
                }
                Ok(Value::Seq(Rc::new(elems)))
            }
            9 => {
                let len = self.read_usize()?;
                let mut elems = Vec::with_capacity(len);
                for _ in 0..len {
                    elems.push(self.read_value(strings, registry, foreign_decoder)?);
                }
                Ok(Value::set_from_iter_with(elems, strings))
            }
            10 => {
                let len = self.read_usize()?;
                let mut pairs = Vec::with_capacity(len);
                for _ in 0..len {
                    let k = self.read_value(strings, registry, foreign_decoder)?;
                    let v = self.read_value(strings, registry, foreign_decoder)?;
                    pairs.push((k, v));
                }
                Ok(Value::map_from_iter_with(pairs, strings))
            }
            11 => {
                let len = self.read_usize()?;
                let mut elems = Vec::with_capacity(len);
                for _ in 0..len {
                    elems.push(self.read_value(strings, registry, foreign_decoder)?);
                }
                Ok(Value::Tuple(Rc::new(elems)))
            }
            12 => {
                let type_name = self.read_str()?;
                let payload = self.read_bytes()?;
                if let Some(dec) = foreign_decoder {
                    let boxed = dec(type_name, payload)?;
                    return Ok(Value::Foreign(Rc::new(ForeignBox(boxed))));
                }
                if let Some(default_val) = registry.default_value(type_name) {
                    if let Value::Foreign(ref fb) = default_val {
                        let mut default_bytes = Vec::new();
                        fb.0.encode_canonical(&mut default_bytes);
                        if default_bytes == payload {
                            return Ok(default_val);
                        }
                    }
                    return Err(format!(
                        "cannot decode non-default foreign value of type '{type_name}' without a custom ForeignDecoderFn"
                    ));
                }
                Err(format!(
                    "foreign type '{type_name}' is not registered in ForeignRegistry for decoding"
                ))
            }
            13 => {
                let schema = self.read_u32()?;
                let len = self.read_usize()?;
                let mut elems = Vec::with_capacity(len);
                for _ in 0..len {
                    elems.push(self.read_value(strings, registry, foreign_decoder)?);
                }
                Ok(Value::NamedTuple(Rc::new((schema, elems))))
            }
            other => Err(format!("unknown Value tag {other} in canonical snapshot")),
        }
    }

    fn read_frames(
        &mut self,
        code: &Code,
        strings: &StringInterner,
        registry: &ForeignRegistry,
        foreign_decoder: Option<&ForeignDecoderFn>,
    ) -> Result<Vec<CallFrame>, String> {
        let len = self.read_usize()?;
        let mut frames = Vec::with_capacity(len);
        for _ in 0..len {
            let func_id = self.read_u32()?;
            if (func_id as usize) >= code.funs.len() {
                return Err(format!("invalid func_id {func_id} in snapshot"));
            }
            let pc = self.read_u32()?;
            let return_dst = self.read_opt_u16()?;
            let reg_len = self.read_usize()?;
            let mut regs = Vec::with_capacity(reg_len);
            for _ in 0..reg_len {
                regs.push(self.read_value(strings, registry, foreign_decoder)?);
            }
            frames.push(CallFrame {
                func_id,
                pc,
                regs,
                return_dst,
            });
        }
        Ok(frames)
    }

    fn read_cont(
        &mut self,
        strings: &StringInterner,
        registry: &ForeignRegistry,
        foreign_decoder: Option<&ForeignDecoderFn>,
    ) -> Result<TransitionCont, String> {
        match self.read_u8()? {
            0 => Ok(TransitionCont::None),
            1 => {
                let target = self.read_u32()?;
                let transition_fn = self.read_opt_u32()?;
                let payload = self.read_value(strings, registry, foreign_decoder)?;
                Ok(TransitionCont::AfterExit {
                    target,
                    transition_fn,
                    payload,
                })
            }
            2 => {
                let target = self.read_u32()?;
                let payload = self.read_value(strings, registry, foreign_decoder)?;
                Ok(TransitionCont::AfterTransitionFn { target, payload })
            }
            3 => Ok(TransitionCont::HaltAfterExit),
            t => Err(format!("invalid TransitionCont tag {t}")),
        }
    }

    fn read_recv_cases(&mut self) -> Result<Vec<RecvCaseCode>, String> {
        let len = self.read_usize()?;
        let mut cases = Vec::with_capacity(len);
        for _ in 0..len {
            let ev_len = self.read_usize()?;
            let mut events = Vec::with_capacity(ev_len);
            for _ in 0..ev_len {
                events.push(self.read_u32()?);
            }
            let payload_reg = self.read_opt_u16()?;
            let target_pc = self.read_u32()?;
            cases.push(RecvCaseCode {
                events,
                payload_reg,
                target_pc,
            });
        }
        Ok(cases)
    }

    fn read_choose_domain(
        &mut self,
        strings: &StringInterner,
        registry: &ForeignRegistry,
        foreign_decoder: Option<&ForeignDecoderFn>,
    ) -> Result<ChooseDomain, String> {
        match self.read_u8()? {
            0 => Ok(ChooseDomain::Bool),
            1 => {
                let n = self.read_usize()?;
                if n == 0 {
                    return Err("invalid ChooseDomain::Int(0) in snapshot".into());
                }
                Ok(ChooseDomain::Int(n))
            }
            2 => {
                let len = self.read_usize()?;
                if len == 0 {
                    return Err("invalid empty ChooseDomain::Values in snapshot".into());
                }
                let mut vs = Vec::with_capacity(len);
                for _ in 0..len {
                    vs.push(self.read_value(strings, registry, foreign_decoder)?);
                }
                Ok(ChooseDomain::Values(vs))
            }
            t => Err(format!("invalid ChooseDomain tag {t}")),
        }
    }
}

impl Runtime {
    /// The sender, event and payload of a message in the buffer of `actor`. Strings are encoded by
    /// their text, so equal messages have equal bytes in every state.
    pub fn encode_message(&self, actor: MachineInstanceId, index: usize) -> Option<Box<[u8]>> {
        let machine = self.machines.iter().find(|m| m.id == actor)?;
        let message = machine.queue.get(index)?;
        let mut buf = Vec::new();
        sk_encode_message(&mut buf, message, &self.strings);
        Some(buf.into_boxed_slice())
    }
}

/// Encodes the complete [`Runtime`] execution state into a canonical, `Send`-safe `Box<[u8]>`.
pub fn encode_canonical(rt: &Runtime) -> Box<[u8]> {
    let mut enc = Encoder::new();
    enc.write_u32(rt.plan_idx as u32);
    enc.write_u32(rt.next_instance_id);
    enc.write_var_u64(rt.step_count);
    enc.write_u8(u8::from(rt.in_setup));
    enc.write_opt_usize(rt.config.max_queue_size);
    enc.write_opt_usize(rt.config.max_instructions_per_step);
    enc.write_u8(rt.config.default_buffer as u8);
    enc.write_u8(u8::from(rt.config.send_all_in_order));

    // Encode dynamic strings appended after the compile-time interner seed.
    let base_len = if rt.code.strings.is_empty() {
        1 // StringInterner::new() seeds "" at StrId(0)
    } else {
        rt.code.strings.len()
    };
    let all_strs = rt.strings.as_slice();
    let extra = all_strs.get(base_len..).unwrap_or(&[]);
    enc.write_var_u64(extra.len() as u64);
    for s in extra {
        enc.write_bytes(s.as_bytes());
    }

    for kept in [&rt.record.left, &rt.record.in_order] {
        enc.write_var_u64(kept.len() as u64);
        for k in kept {
            enc.write_u32(k.event);
            enc.write_value(&k.payload);
            enc.write_u32(k.target.0);
            enc.write_u8(k.place as u8);
            enc.write_opt_u32(k.sender.map(|s| s.0));
            enc.write_u32(k.count);
        }
    }
    enc.write_var_u64(rt.record.assigned.len() as u64);
    for &(machine, field) in &rt.record.assigned {
        enc.write_u32(machine.0);
        enc.write_u16(field);
    }

    enc.write_var_u64(rt.definitions.len() as u64);
    for d in &rt.definitions {
        enc.write_u32(d.open);
        enc.write_u32(d.fun);
        enc.write_var_u64(d.captured.len() as u64);
        for v in &d.captured {
            enc.write_value(v);
        }
    }

    // Encode monitors.
    enc.write_var_u64(rt.monitors.len() as u64);
    for mon in &rt.monitors {
        enc.write_u32(mon.id.0);
        enc.write_u32(mon.machine_id);
        enc.write_u32(mon.state);
        enc.write_var_u64(mon.monitored_interfaces.len() as u64);
        for &iid in &mon.monitored_interfaces {
            enc.write_u32(iid);
        }
        enc.write_var_u64(mon.fields.len() as u64);
        for v in &mon.fields {
            enc.write_value(v);
        }
    }

    // Encode machines.
    enc.write_var_u64(rt.machines.len() as u64);
    for m in &rt.machines {
        enc.write_u32(m.id.0);
        enc.write_u32(m.machine_id);
        enc.write_opt_u32(m.interface_id);
        enc.write_u32(m.state);
        enc.write_u8(m.halted as u8);

        enc.write_var_u64(m.fields.len() as u64);
        for v in &m.fields {
            enc.write_value(v);
        }

        enc.write_var_u64(m.queue.len() as u64);
        for qe in &m.queue {
            enc.write_u32(qe.event_id);
            enc.write_opt_u32(qe.sender.map(|s| s.0));
            enc.write_value(&qe.payload);
        }

        match &m.stage {
            MachineStage::PendingEntry { payload } => {
                enc.write_u8(0);
                enc.write_value(payload);
            }
            MachineStage::Idle => {
                enc.write_u8(1);
                enc.write_var_u64(m.ready_actions.len() as u64);
                for &index in &m.ready_actions {
                    enc.write_u32(index);
                }
            }
            MachineStage::WaitingReceive {
                frames,
                cont,
                cases,
            } => {
                enc.write_u8(2);
                enc.write_frames(frames);
                enc.write_cont(cont);
                enc.write_recv_cases(cases);
            }
            MachineStage::WaitingChoose {
                frames,
                cont,
                dst,
                choices,
                fair,
            } => {
                enc.write_u8(3);
                enc.write_frames(frames);
                enc.write_cont(cont);
                enc.write_u16(*dst);
                enc.write_u8(u8::from(*fair));
                enc.write_choose_domain(choices);
            }
            MachineStage::Yielded { frames, cont } => {
                enc.write_u8(4);
                enc.write_frames(frames);
                enc.write_cont(cont);
            }
            MachineStage::SendInFlight {
                target,
                event_id,
                payload,
                frames,
                cont,
            } => {
                enc.write_u8(5);
                enc.write_u32(target.0);
                enc.write_u32(*event_id);
                enc.write_value(payload);
                enc.write_frames(frames);
                enc.write_cont(cont);
            }
        }
    }

    enc.buf.into_boxed_slice()
}

const STATE_KEY_MAGIC: [u8; 4] = *b"PSK1";

/// Encodes the semantic state of `rt` into a step-count-independent, string-interning-order-
/// independent canonical byte key (`Box<[u8]>`) for `StateKeyMode::ExactBytes`.
///
/// Unlike [`encode_canonical`] (which preserves raw `StrId` tables and `step_count` for exact
/// snapshot [`decode_canonical`] round-trips), `encode_state_key`:
/// - encodes `Value::Str` directly by UTF-8 content (invariant under dynamic interning order),
/// - canonically sorts `Value::Set` and `Value::Map` entries by normalized bytes,
/// - skips write-only unhashed fields (`code.is_field_unhashed`) iff `respect_unhashed == true`.
///
/// Aligned 1:1 with [`crate::hash::hash_full_with_unhashed`].
pub fn encode_state_key(rt: &Runtime, respect_unhashed: bool) -> Box<[u8]> {
    let mut buf = Vec::with_capacity(256);
    buf.extend_from_slice(&STATE_KEY_MAGIC);
    sk_write_var_u64(&mut buf, rt.plan_idx as u64);
    buf.push(u8::from(rt.in_setup));

    let code = &rt.code;
    let strings = &rt.strings;

    // Monitors
    sk_write_var_u64(&mut buf, rt.monitors.len() as u64);
    for mon in &rt.monitors {
        sk_write_var_u64(&mut buf, mon.id.0 as u64);
        sk_write_var_u64(&mut buf, mon.machine_id as u64);
        sk_write_var_u64(&mut buf, mon.state as u64);
        let included_count = mon
            .fields
            .iter()
            .enumerate()
            .filter(|(slot, _)| {
                !(respect_unhashed && code.is_field_unhashed(mon.machine_id, *slot))
            })
            .count();
        sk_write_var_u64(&mut buf, included_count as u64);
        for (slot, val) in mon.fields.iter().enumerate() {
            if !(respect_unhashed && code.is_field_unhashed(mon.machine_id, slot)) {
                sk_write_var_u64(&mut buf, slot as u64);
                sk_encode_value(&mut buf, val, strings);
            }
        }
    }

    // Machines
    sk_write_var_u64(&mut buf, rt.machines.len() as u64);
    for m in &rt.machines {
        sk_write_var_u64(&mut buf, m.id.0 as u64);
        sk_write_var_u64(&mut buf, m.machine_id as u64);
        match m.interface_id {
            None => buf.push(0),
            Some(iid) => {
                buf.push(1);
                sk_write_var_u64(&mut buf, iid as u64);
            }
        }
        sk_write_var_u64(&mut buf, m.state as u64);
        buf.push(m.halted as u8);

        let included_count = m
            .fields
            .iter()
            .enumerate()
            .filter(|(slot, _)| !(respect_unhashed && code.is_field_unhashed(m.machine_id, *slot)))
            .count();
        sk_write_var_u64(&mut buf, included_count as u64);
        for (slot, val) in m.fields.iter().enumerate() {
            if !(respect_unhashed && code.is_field_unhashed(m.machine_id, slot)) {
                sk_write_var_u64(&mut buf, slot as u64);
                sk_encode_value(&mut buf, val, strings);
            }
        }

        sk_write_var_u64(&mut buf, m.queue.len() as u64);
        for qe in &m.queue {
            sk_encode_message(&mut buf, qe, strings);
        }

        match &m.stage {
            MachineStage::PendingEntry { payload } => {
                buf.push(0);
                sk_encode_value(&mut buf, payload, strings);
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
                sk_encode_frames(&mut buf, frames, strings);
                sk_encode_cont(&mut buf, cont, strings);
                sk_encode_recv_cases(&mut buf, cases);
            }
            MachineStage::WaitingChoose {
                frames,
                cont,
                dst,
                choices,
                fair,
            } => {
                buf.push(3);
                sk_encode_frames(&mut buf, frames, strings);
                sk_encode_cont(&mut buf, cont, strings);
                sk_write_var_u64(&mut buf, *dst as u64);
                buf.push(u8::from(*fair));
                sk_encode_choose_domain(&mut buf, choices, strings);
            }
            MachineStage::Yielded { frames, cont } => {
                buf.push(4);
                sk_encode_frames(&mut buf, frames, strings);
                sk_encode_cont(&mut buf, cont, strings);
            }
            MachineStage::SendInFlight {
                target,
                event_id,
                payload,
                frames,
                cont,
            } => {
                buf.push(5);
                sk_write_var_u64(&mut buf, target.0 as u64);
                sk_write_var_u64(&mut buf, *event_id as u64);
                sk_encode_value(&mut buf, payload, strings);
                sk_encode_frames(&mut buf, frames, strings);
                sk_encode_cont(&mut buf, cont, strings);
            }
        }
    }

    sk_write_history(&mut buf, rt);
    buf.into_boxed_slice()
}

/// Appends what the properties of `rt` need to know about the past.
pub(crate) fn sk_write_history(buf: &mut Vec<u8>, rt: &Runtime) {
    let history = rt.history_bytes(&|m| m.0, &|out, v| sk_encode_value(out, v, &rt.strings));
    sk_write_bytes_lp(buf, &history);
}

fn sk_write_var_u64(buf: &mut Vec<u8>, mut v: u64) {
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

fn sk_write_bytes_lp(buf: &mut Vec<u8>, bytes: &[u8]) {
    sk_write_var_u64(buf, bytes.len() as u64);
    buf.extend_from_slice(bytes);
}

fn sk_encode_message(buf: &mut Vec<u8>, message: &QueuedEvent, strings: &StringInterner) {
    sk_write_var_u64(buf, message.event_id as u64);
    match message.sender {
        None => buf.push(0),
        Some(s) => {
            buf.push(1);
            sk_write_var_u64(buf, s.0 as u64);
        }
    }
    sk_encode_value(buf, &message.payload, strings);
}

fn sk_encode_value(buf: &mut Vec<u8>, val: &Value, strings: &crate::value::StringInterner) {
    buf.push(val.tag());
    match val {
        Value::Null => {}
        Value::Bool(b) => buf.push(*b as u8),
        Value::Int(i) => buf.extend_from_slice(&i.to_le_bytes()),
        Value::Float(bits) => buf.extend_from_slice(&norm_float_bits(*bits).to_le_bytes()),
        Value::Str(sid) => sk_write_bytes_lp(buf, strings.get(*sid).as_bytes()),
        Value::Event(id) => sk_write_var_u64(buf, *id as u64),
        Value::Enum(eid, v) => {
            sk_write_var_u64(buf, *eid as u64);
            buf.extend_from_slice(&v.to_le_bytes());
        }
        Value::Machine(mid) => sk_write_var_u64(buf, mid.0 as u64),
        Value::Seq(rc) | Value::Tuple(rc) => {
            sk_write_var_u64(buf, rc.len() as u64);
            for elem in rc.iter() {
                sk_encode_value(buf, elem, strings);
            }
        }
        Value::NamedTuple(rc) => {
            sk_write_var_u64(buf, rc.0 as u64);
            sk_write_var_u64(buf, rc.1.len() as u64);
            for elem in &rc.1 {
                sk_encode_value(buf, elem, strings);
            }
        }
        Value::Set(rc) => {
            let mut items: Vec<Vec<u8>> = rc
                .iter()
                .map(|elem| {
                    let mut b = Vec::new();
                    sk_encode_value(&mut b, elem, strings);
                    b
                })
                .collect();
            items.sort();
            sk_write_var_u64(buf, items.len() as u64);
            for item in items {
                sk_write_bytes_lp(buf, &item);
            }
        }
        Value::Map(rc) => {
            let mut pairs: Vec<(Vec<u8>, Vec<u8>)> = rc
                .iter()
                .map(|(k, v)| {
                    let mut kb = Vec::new();
                    let mut vb = Vec::new();
                    sk_encode_value(&mut kb, k, strings);
                    sk_encode_value(&mut vb, v, strings);
                    (kb, vb)
                })
                .collect();
            pairs.sort();
            sk_write_var_u64(buf, pairs.len() as u64);
            for (kb, vb) in pairs {
                sk_write_bytes_lp(buf, &kb);
                sk_write_bytes_lp(buf, &vb);
            }
        }
        Value::Foreign(fb) => {
            sk_write_bytes_lp(buf, fb.0.type_name().as_bytes());
            let mut fbuf = Vec::new();
            fb.0.encode_canonical(&mut fbuf);
            sk_write_bytes_lp(buf, &fbuf);
        }
    }
}

fn sk_encode_frames(
    buf: &mut Vec<u8>,
    frames: &[CallFrame],
    strings: &crate::value::StringInterner,
) {
    sk_write_var_u64(buf, frames.len() as u64);
    for f in frames {
        sk_write_var_u64(buf, f.func_id as u64);
        sk_write_var_u64(buf, f.pc as u64);
        match f.return_dst {
            None => buf.push(0),
            Some(r) => {
                buf.push(1);
                sk_write_var_u64(buf, r as u64);
            }
        }
        sk_write_var_u64(buf, f.regs.len() as u64);
        for v in &f.regs {
            sk_encode_value(buf, v, strings);
        }
    }
}

fn sk_encode_cont(
    buf: &mut Vec<u8>,
    cont: &TransitionCont,
    strings: &crate::value::StringInterner,
) {
    match cont {
        TransitionCont::None => buf.push(0),
        TransitionCont::AfterExit {
            target,
            transition_fn,
            payload,
        } => {
            buf.push(1);
            sk_write_var_u64(buf, *target as u64);
            match transition_fn {
                None => buf.push(0),
                Some(fid) => {
                    buf.push(1);
                    sk_write_var_u64(buf, *fid as u64);
                }
            }
            sk_encode_value(buf, payload, strings);
        }
        TransitionCont::AfterTransitionFn { target, payload } => {
            buf.push(2);
            sk_write_var_u64(buf, *target as u64);
            sk_encode_value(buf, payload, strings);
        }
        TransitionCont::HaltAfterExit => buf.push(3),
    }
}

fn sk_encode_recv_cases(buf: &mut Vec<u8>, cases: &[RecvCaseCode]) {
    sk_write_var_u64(buf, cases.len() as u64);
    for c in cases {
        sk_write_var_u64(buf, c.events.len() as u64);
        for &ev in &c.events {
            sk_write_var_u64(buf, ev as u64);
        }
        match c.payload_reg {
            None => buf.push(0),
            Some(r) => {
                buf.push(1);
                sk_write_var_u64(buf, r as u64);
            }
        }
        sk_write_var_u64(buf, c.target_pc as u64);
    }
}

fn sk_encode_choose_domain(
    buf: &mut Vec<u8>,
    domain: &ChooseDomain,
    strings: &crate::value::StringInterner,
) {
    match domain {
        ChooseDomain::Bool => buf.push(0),
        ChooseDomain::Int(n) => {
            buf.push(1);
            sk_write_var_u64(buf, *n as u64);
        }
        ChooseDomain::Values(vs) => {
            buf.push(2);
            sk_write_var_u64(buf, vs.len() as u64);
            for v in vs {
                sk_encode_value(buf, v, strings);
            }
        }
    }
}

/// Decodes a canonical snapshot produced by [`encode_canonical`] back into an executable [`Runtime`].
pub fn decode_canonical(
    code: Arc<Code>,
    registry: Arc<ForeignRegistry>,
    bytes: &[u8],
) -> Result<Runtime, String> {
    decode_canonical_with(code, registry, bytes, None)
}

/// Decodes a canonical snapshot with an optional custom foreign-value decoder callback.
pub fn decode_canonical_with(
    code: Arc<Code>,
    registry: Arc<ForeignRegistry>,
    bytes: &[u8],
    foreign_decoder: Option<&ForeignDecoderFn>,
) -> Result<Runtime, String> {
    let mut dec = Decoder::new(bytes)?;
    let plan_idx = dec.read_u32()? as usize;
    if plan_idx >= code.plans.len() {
        return Err(format!(
            "plan_idx {plan_idx} out of range (code has {} plans)",
            code.plans.len()
        ));
    }
    let next_instance_id = dec.read_u32()?;
    let step_count = dec.read_var_u64()?;
    let in_setup = dec.read_u8()? != 0;
    let max_queue_size = dec.read_opt_usize()?;
    let max_instructions_per_step = dec.read_opt_usize()?;
    let tag = dec.read_u8()?;
    let default_buffer = BufferKind::ALL
        .into_iter()
        .find(|kind| *kind as u8 == tag)
        .ok_or_else(|| format!("invalid buffer kind {tag}"))?;
    let config = RuntimeConfig {
        max_queue_size,
        max_instructions_per_step,
        default_buffer,
        send_all_in_order: dec.read_u8()? != 0,
        spec_events: None,
        properties: None,
    };

    let mut strings = code.make_interner();
    let extra_str_count = dec.read_usize()?;
    for _ in 0..extra_str_count {
        let s = dec.read_str()?;
        strings.intern(s);
    }

    let mut record = Record::default();
    for kept in [&mut record.left, &mut record.in_order] {
        for _ in 0..dec.read_usize()? {
            kept.push(Kept {
                event: dec.read_u32()?,
                payload: dec.read_value(&strings, &registry, foreign_decoder)?,
                target: MachineInstanceId(dec.read_u32()?),
                place: match dec.read_u8()? {
                    0 => Place::Waits,
                    1 => Place::Taken,
                    2 => Place::Gone,
                    t => return Err(format!("invalid message place {t}")),
                },
                sender: dec.read_opt_u32()?.map(MachineInstanceId),
                count: dec.read_u32()?,
            });
        }
    }
    for _ in 0..dec.read_usize()? {
        let machine = MachineInstanceId(dec.read_u32()?);
        record.assigned.insert((machine, dec.read_u16()?));
    }

    let mut definitions = Vec::new();
    for _ in 0..dec.read_usize()? {
        let (open, fun) = (dec.read_u32()?, dec.read_u32()?);
        for id in [open, fun] {
            if (id as usize) >= code.funs.len() {
                return Err(format!("invalid function {id} in a definition"));
            }
        }
        let mut captured = Vec::new();
        for _ in 0..dec.read_usize()? {
            captured.push(dec.read_value(&strings, &registry, foreign_decoder)?);
        }
        definitions.push(Definition {
            open,
            fun,
            captured,
        });
    }

    let mon_count = dec.read_usize()?;
    let mut monitors = Vec::with_capacity(mon_count);
    for _ in 0..mon_count {
        let id = MachineInstanceId(dec.read_u32()?);
        let machine_id = dec.read_u32()?;
        if (machine_id as usize) >= code.machines.len() {
            return Err(format!("invalid monitor machine_id {machine_id}"));
        }
        let state = dec.read_u32()?;
        if (state as usize) >= code.machines[machine_id as usize].states.len() {
            return Err(format!("invalid monitor state {state}"));
        }
        let iface_len = dec.read_usize()?;
        let mut monitored_interfaces = Vec::with_capacity(iface_len);
        for _ in 0..iface_len {
            monitored_interfaces.push(dec.read_u32()?);
        }
        let field_len = dec.read_usize()?;
        let mut fields = Vec::with_capacity(field_len);
        for _ in 0..field_len {
            fields.push(dec.read_value(&strings, &registry, foreign_decoder)?);
        }
        monitors.push(MonitorInstance {
            id,
            machine_id,
            monitored_interfaces,
            fields,
            state,
            hashed_contrib: None,
            dirty: true,
        });
    }

    let mach_count = dec.read_usize()?;
    let mut machines = Vec::with_capacity(mach_count);
    for _ in 0..mach_count {
        let id = MachineInstanceId(dec.read_u32()?);
        let machine_id = dec.read_u32()?;
        if (machine_id as usize) >= code.machines.len() {
            return Err(format!("invalid machine_id {machine_id}"));
        }
        let interface_id = dec.read_opt_u32()?;
        let state = dec.read_u32()?;
        if (state as usize) >= code.machines[machine_id as usize].states.len() {
            return Err(format!("invalid state {state} for machine_id {machine_id}"));
        }
        let halted = match dec.read_u8()? {
            0 => false,
            1 => true,
            b => return Err(format!("invalid halted flag {b}")),
        };

        let field_len = dec.read_usize()?;
        let mut fields = Vec::with_capacity(field_len);
        for _ in 0..field_len {
            fields.push(dec.read_value(&strings, &registry, foreign_decoder)?);
        }

        let q_len = dec.read_usize()?;
        let mut queue = VecDeque::with_capacity(q_len);
        for _ in 0..q_len {
            let event_id = dec.read_u32()?;
            let sender = dec.read_opt_u32()?.map(MachineInstanceId);
            let payload = dec.read_value(&strings, &registry, foreign_decoder)?;
            queue.push_back(QueuedEvent {
                event_id,
                payload,
                sender,
            });
        }

        let mut ready_actions = Vec::new();
        let stage = match dec.read_u8()? {
            0 => {
                let payload = dec.read_value(&strings, &registry, foreign_decoder)?;
                MachineStage::PendingEntry { payload }
            }
            1 => {
                let declared = &code.machines[machine_id as usize].states[state as usize].actions;
                for _ in 0..dec.read_usize()? {
                    let index = dec.read_u32()?;
                    if (index as usize) >= declared.len() {
                        return Err(format!("invalid action {index} in state {state}"));
                    }
                    ready_actions.push(index);
                }
                MachineStage::Idle
            }
            2 => {
                let frames = dec.read_frames(&code, &strings, &registry, foreign_decoder)?;
                let cont = dec.read_cont(&strings, &registry, foreign_decoder)?;
                let cases = dec.read_recv_cases()?;
                MachineStage::WaitingReceive {
                    frames,
                    cont,
                    cases,
                }
            }
            3 => {
                let frames = dec.read_frames(&code, &strings, &registry, foreign_decoder)?;
                let cont = dec.read_cont(&strings, &registry, foreign_decoder)?;
                let dst = dec.read_u16()?;
                let fair = match dec.read_u8()? {
                    0 => false,
                    1 => true,
                    b => return Err(format!("invalid fair flag {b}")),
                };
                let choices = dec.read_choose_domain(&strings, &registry, foreign_decoder)?;
                MachineStage::WaitingChoose {
                    frames,
                    cont,
                    dst,
                    choices,
                    fair,
                }
            }
            4 => {
                let frames = dec.read_frames(&code, &strings, &registry, foreign_decoder)?;
                let cont = dec.read_cont(&strings, &registry, foreign_decoder)?;
                MachineStage::Yielded { frames, cont }
            }
            5 => {
                let target = dec.read_u32()?;
                let event_id = dec.read_u32()?;
                if (event_id as usize) >= code.events.len() {
                    return Err(format!("invalid event_id {event_id} in snapshot"));
                }
                let payload = dec.read_value(&strings, &registry, foreign_decoder)?;
                let frames = dec.read_frames(&code, &strings, &registry, foreign_decoder)?;
                let cont = dec.read_cont(&strings, &registry, foreign_decoder)?;
                MachineStage::SendInFlight {
                    target: MachineInstanceId(target),
                    event_id,
                    payload,
                    frames,
                    cont,
                }
            }
            t => return Err(format!("invalid MachineStage tag {t}")),
        };

        machines.push(MachineInstance {
            id,
            machine_id,
            interface_id,
            fields,
            state,
            queue,
            stage,
            ready_actions,
            halted,
            hashed_contrib: None,
            dirty: true,
        });
    }

    dec.ensure_eof()?;

    Ok(Runtime::from_decoded(
        code,
        plan_idx,
        registry,
        config,
        strings,
        monitors,
        machines,
        next_instance_id,
        step_count,
        in_setup,
        definitions,
        record,
    ))
}
