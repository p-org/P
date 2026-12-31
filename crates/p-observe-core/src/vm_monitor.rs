//! Zero-compile interpreted `p-vm` runtime monitors (`VmMonitor` & `VmMonitorFactory`).
//!
//! Executes compiled `p-vm` register bytecode (`Arc<Code>`) synchronously inside the
//! unified [`Monitor`] trait with `#![forbid(unsafe_code)]`, zero OS I/O, and 100% `Send + Sync`
//! factory sharing across parallel key-partitioned workers.

use std::cmp::Ordering;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::Arc;

use p_ir::CoreProgram;
use p_ir::p_sema::hir::CollectionOp;
use p_ir::p_sema::ty::PType;
use p_ir::p_sema::{MachineKind, Temperature};
use p_vm::code::{CODE_EVENT_NULL, Code, CodeConst, FuncId, Instr, Pc, Reg, StateActionCode};
use p_vm::compile::compile_program;
use p_vm::runtime::Runtime;
use p_vm::value::{CANONICAL_NAN_BITS, EMPTY_STR_ID, LINEAR_SCAN_THRESHOLD, StringInterner};
use p_vm::{ForeignBox, ForeignRegistry, MachineInstanceId, StrId, Value, VmError};
use rustc_hash::{FxHashMap, FxHashSet};
use smol_str::SmolStr;

use crate::{EventRecord, Monitor, MonitorError, MonitorVerdict, RecordError};

/// Default per-event bytecode instruction budget guarding against non-terminating monitor loops.
pub const DEFAULT_MAX_INSTRUCTIONS_PER_EVENT: usize = 1_000_000;

/// Maximum nested function call depth inside a single monitor event handler.
const MAX_CALL_DEPTH: usize = 1024;

/// Bit of a machine ID that marks the other bits as the [`StrId`] of the machine's name.
const NAMED_MACHINE: u32 = 0x8000_0000;

// ---------------------------------------------------------------------------
// Thread-safe (`Send + Sync`) copy-on-write runtime value mirroring `p_vm::Value`
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
enum MonValue {
    Null,
    Bool(bool),
    Int(i64),
    Float(u64),
    Str(StrId),
    Event(u32),
    Enum(u32, i32),
    Machine(MachineInstanceId),
    Seq(Arc<Vec<MonValue>>),
    Set(Arc<Vec<MonValue>>),
    Map(Arc<Vec<(MonValue, MonValue)>>),
    Tuple(Arc<Vec<MonValue>>),
    Foreign(Arc<ForeignBox>),
    NamedTuple(Arc<(u32, Vec<MonValue>)>),
}

const _: () = {
    fn assert_send_sync<T: Send + Sync>() {}
    let _ = assert_send_sync::<MonValue>;
};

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

impl MonValue {
    #[inline]
    fn float(f: f64) -> Self {
        Self::Float(Value::canonical_f64_bits(f))
    }

    #[inline]
    fn empty_seq() -> Self {
        Self::Seq(Arc::new(Vec::new()))
    }

    #[inline]
    fn seq(elems: Vec<MonValue>) -> Self {
        Self::Seq(Arc::new(elems))
    }

    #[inline]
    fn empty_set() -> Self {
        Self::Set(Arc::new(Vec::new()))
    }

    /// Orders two values as [`Value::cmp_by_content`] does.
    fn cmp_by_content(&self, other: &Self, strings: &StringInterner) -> Ordering {
        cmp_values(self, other, &|a: StrId, b: StrId| {
            strings.get(a).cmp(strings.get(b))
        })
    }

    fn set_from_iter(iter: impl IntoIterator<Item = MonValue>, strings: &StringInterner) -> Self {
        let mut v: Vec<MonValue> = iter.into_iter().collect();
        v.sort_by(|a, b| a.cmp_by_content(b, strings));
        v.dedup();
        Self::Set(Arc::new(v))
    }

    #[inline]
    fn empty_map() -> Self {
        Self::Map(Arc::new(Vec::new()))
    }

    fn map_from_iter(
        iter: impl IntoIterator<Item = (MonValue, MonValue)>,
        strings: &StringInterner,
    ) -> Self {
        let mut map = Self::empty_map();
        for (k, v) in iter {
            let _ = map.map_insert_or_update(k, v, strings);
        }
        map
    }

    #[inline]
    fn tuple(elems: Vec<MonValue>) -> Self {
        Self::Tuple(Arc::new(elems))
    }

    #[inline]
    fn named_tuple(schema: u32, elems: Vec<MonValue>) -> Self {
        Self::NamedTuple(Arc::new((schema, elems)))
    }

    #[inline]
    fn tag(&self) -> u8 {
        match self {
            MonValue::Null => 0,
            MonValue::Bool(_) => 1,
            MonValue::Int(_) => 2,
            MonValue::Float(_) => 3,
            MonValue::Str(_) => 4,
            MonValue::Event(_) => 5,
            MonValue::Enum(_, _) => 6,
            MonValue::Machine(_) => 7,
            MonValue::Seq(_) => 8,
            MonValue::Set(_) => 9,
            MonValue::Map(_) => 10,
            MonValue::Tuple(_) => 11,
            MonValue::Foreign(_) => 12,
            MonValue::NamedTuple(_) => 13,
        }
    }

    fn from_const(c: CodeConst) -> Self {
        match c {
            CodeConst::Null => MonValue::Null,
            CodeConst::Bool(b) => MonValue::Bool(b),
            CodeConst::Int(i) => MonValue::Int(i),
            CodeConst::Float(bits) => MonValue::Float(bits),
            CodeConst::Str(id) => MonValue::Str(id),
            CodeConst::Event(id) => MonValue::Event(id),
            CodeConst::Enum(eid, val) => MonValue::Enum(eid, val),
        }
    }

    fn to_vm_value(&self) -> Value {
        match self {
            MonValue::Null => Value::Null,
            MonValue::Bool(b) => Value::Bool(*b),
            MonValue::Int(i) => Value::Int(*i),
            MonValue::Float(bits) => Value::Float(*bits),
            MonValue::Str(id) => Value::Str(*id),
            MonValue::Event(id) => Value::Event(*id),
            MonValue::Enum(eid, v) => Value::Enum(*eid, *v),
            MonValue::Machine(id) => Value::Machine(*id),
            MonValue::Seq(arc) => Value::seq(arc.iter().map(MonValue::to_vm_value).collect()),
            MonValue::Set(arc) => {
                Value::Set(Rc::new(arc.iter().map(MonValue::to_vm_value).collect()))
            }
            MonValue::Map(arc) => Value::Map(Rc::new(
                arc.iter()
                    .map(|(k, v)| (k.to_vm_value(), v.to_vm_value()))
                    .collect(),
            )),
            MonValue::Tuple(arc) => Value::tuple(arc.iter().map(MonValue::to_vm_value).collect()),
            MonValue::NamedTuple(arc) => {
                Value::named_tuple(arc.0, arc.1.iter().map(MonValue::to_vm_value).collect())
            }
            MonValue::Foreign(arc) => Value::Foreign(Rc::new(arc.as_ref().clone())),
        }
    }

    fn from_vm_value(v: &Value) -> Self {
        match v {
            Value::Null => MonValue::Null,
            Value::Bool(b) => MonValue::Bool(*b),
            Value::Int(i) => MonValue::Int(*i),
            Value::Float(bits) => MonValue::Float(*bits),
            Value::Str(id) => MonValue::Str(*id),
            Value::Event(id) => MonValue::Event(*id),
            Value::Enum(eid, val) => MonValue::Enum(*eid, *val),
            Value::Machine(id) => MonValue::Machine(*id),
            Value::Seq(rc) => MonValue::seq(rc.iter().map(MonValue::from_vm_value).collect()),
            Value::Set(rc) => {
                MonValue::Set(Arc::new(rc.iter().map(MonValue::from_vm_value).collect()))
            }
            Value::Map(rc) => MonValue::Map(Arc::new(
                rc.iter()
                    .map(|(k, v)| (MonValue::from_vm_value(k), MonValue::from_vm_value(v)))
                    .collect(),
            )),
            Value::Tuple(rc) => MonValue::tuple(rc.iter().map(MonValue::from_vm_value).collect()),
            Value::NamedTuple(rc) => {
                MonValue::named_tuple(rc.0, rc.1.iter().map(MonValue::from_vm_value).collect())
            }
            Value::Foreign(rc) => MonValue::Foreign(Arc::new(rc.as_ref().clone())),
        }
    }

    fn default_for_type(ty: &PType, code: &Code, registry: &ForeignRegistry) -> Self {
        match ty {
            PType::Bool => MonValue::Bool(false),
            PType::Int => MonValue::Int(0),
            PType::Float => MonValue::float(0.0),
            PType::String => MonValue::Str(EMPTY_STR_ID),
            PType::Enum(eid) => {
                let dv = code
                    .enums
                    .get(eid.0 as usize)
                    .map(|e| e.default_value)
                    .unwrap_or(0);
                MonValue::Enum(eid.0, dv)
            }
            PType::Seq(_) => MonValue::empty_seq(),
            PType::Set(_) => MonValue::empty_set(),
            PType::Map(_, _) => MonValue::empty_map(),
            PType::Tuple(elems) => MonValue::tuple(
                elems
                    .iter()
                    .map(|t| MonValue::default_for_type(t, code, registry))
                    .collect(),
            ),
            PType::NamedTuple(fields) => {
                let elems = fields
                    .iter()
                    .map(|(_, t)| MonValue::default_for_type(t, code, registry))
                    .collect();
                if let Some(schema) = code.named_tuple_schema_for_fields(fields) {
                    MonValue::named_tuple(schema, elems)
                } else {
                    MonValue::tuple(elems)
                }
            }
            PType::Foreign(fid) => code
                .foreign_types
                .get(fid.0 as usize)
                .and_then(|name| registry.default_value(name.as_str()))
                .map(|v| MonValue::from_vm_value(&v))
                .unwrap_or(MonValue::Null),
            PType::Null
            | PType::Any
            | PType::Event
            | PType::Machine
            | PType::Data
            | PType::NamedMachine(_)
            | PType::Interface(_)
            | PType::EventSet(_)
            | PType::Option(_)
            | PType::EventInstance(_)
            | PType::Error => MonValue::Null,
        }
    }

    #[inline]
    fn as_bool(&self) -> Result<bool, String> {
        match self {
            MonValue::Bool(b) => Ok(*b),
            other => Err(format!("expected bool value, found tag {}", other.tag())),
        }
    }

    #[inline]
    fn as_i64(&self) -> Result<i64, String> {
        match self {
            MonValue::Int(i) => Ok(*i),
            other => Err(format!("expected int value, found tag {}", other.tag())),
        }
    }

    fn seq_get(&self, idx: i64) -> Result<&MonValue, String> {
        let MonValue::Seq(arc) = self else {
            return Err("expected seq".into());
        };
        let u = checked_index(idx, arc.len(), "seq")?;
        Ok(&arc[u])
    }

    fn seq_set(&mut self, idx: i64, val: MonValue) -> Result<(), String> {
        let MonValue::Seq(arc) = self else {
            return Err("expected seq".into());
        };
        let u = checked_index(idx, arc.len(), "seq")?;
        Arc::make_mut(arc)[u] = val;
        Ok(())
    }

    fn seq_insert(&mut self, idx: i64, val: MonValue) -> Result<(), String> {
        let MonValue::Seq(arc) = self else {
            return Err("expected seq".into());
        };
        let Ok(u) = usize::try_from(idx) else {
            return Err(format!(
                "seq insert index {idx} out of bounds for len {}",
                arc.len()
            ));
        };
        if u > arc.len() {
            return Err(format!(
                "seq insert index {idx} out of bounds for len {}",
                arc.len()
            ));
        }
        Arc::make_mut(arc).insert(u, val);
        Ok(())
    }

    fn seq_remove(&mut self, idx: i64) -> Result<MonValue, String> {
        let MonValue::Seq(arc) = self else {
            return Err("expected seq".into());
        };
        let u = checked_index(idx, arc.len(), "seq")?;
        Ok(Arc::make_mut(arc).remove(u))
    }

    fn set_add(&mut self, val: MonValue, strings: &StringInterner) -> Result<(), String> {
        let MonValue::Set(arc) = self else {
            return Err("expected set".into());
        };
        if arc
            .last()
            .is_none_or(|last| last.cmp_by_content(&val, strings).is_lt())
        {
            Arc::make_mut(arc).push(val);
            return Ok(());
        }
        if let Err(pos) = find_in_sorted_set(arc, &val, strings) {
            Arc::make_mut(arc).insert(pos, val);
        }
        Ok(())
    }

    fn set_remove(&mut self, val: &MonValue, strings: &StringInterner) -> Result<(), String> {
        let MonValue::Set(arc) = self else {
            return Err("expected set".into());
        };
        if let Ok(pos) = find_in_sorted_set(arc, val, strings) {
            Arc::make_mut(arc).remove(pos);
        }
        Ok(())
    }

    fn set_get(&self, idx: i64) -> Result<&MonValue, String> {
        let MonValue::Set(arc) = self else {
            return Err("expected set".into());
        };
        let u = checked_index(idx, arc.len(), "set")?;
        Ok(&arc[u])
    }

    fn map_get(&self, key: &MonValue, strings: &StringInterner) -> Result<&MonValue, String> {
        let MonValue::Map(arc) = self else {
            return Err("expected map".into());
        };
        match find_in_sorted_map(arc, key, strings) {
            Ok(pos) => Ok(&arc[pos].1),
            Err(_) => Err("key not found in map".into()),
        }
    }

    fn map_insert_or_update(
        &mut self,
        key: MonValue,
        val: MonValue,
        strings: &StringInterner,
    ) -> Result<(), String> {
        let MonValue::Map(arc) = self else {
            return Err("expected map".into());
        };
        if arc
            .last()
            .is_none_or(|(last_k, _)| last_k.cmp_by_content(&key, strings).is_lt())
        {
            Arc::make_mut(arc).push((key, val));
            return Ok(());
        }
        match find_in_sorted_map(arc, &key, strings) {
            Ok(pos) => Arc::make_mut(arc)[pos].1 = val,
            Err(pos) => Arc::make_mut(arc).insert(pos, (key, val)),
        }
        Ok(())
    }

    fn map_insert_new(
        &mut self,
        key: MonValue,
        val: MonValue,
        strings: &StringInterner,
    ) -> Result<(), String> {
        let MonValue::Map(arc) = self else {
            return Err("expected map".into());
        };
        if arc
            .last()
            .is_none_or(|(last_k, _)| last_k.cmp_by_content(&key, strings).is_lt())
        {
            Arc::make_mut(arc).push((key, val));
            return Ok(());
        }
        match find_in_sorted_map(arc, &key, strings) {
            Ok(_) => Err("duplicate key inserted into map".into()),
            Err(pos) => {
                Arc::make_mut(arc).insert(pos, (key, val));
                Ok(())
            }
        }
    }

    fn map_remove(&mut self, key: &MonValue, strings: &StringInterner) -> Result<(), String> {
        let MonValue::Map(arc) = self else {
            return Err("expected map".into());
        };
        if let Ok(pos) = find_in_sorted_map(arc, key, strings) {
            Arc::make_mut(arc).remove(pos);
        }
        Ok(())
    }

    fn map_keys(&self) -> Result<MonValue, String> {
        let MonValue::Map(arc) = self else {
            return Err("expected map".into());
        };
        Ok(MonValue::seq(arc.iter().map(|(k, _)| k.clone()).collect()))
    }

    fn elements(&self) -> Result<MonValue, String> {
        match self {
            MonValue::Seq(arc) | MonValue::Set(arc) => Ok(MonValue::Seq(arc.clone())),
            _ => self.map_keys(),
        }
    }

    fn map_values(&self) -> Result<MonValue, String> {
        let MonValue::Map(arc) = self else {
            return Err("expected map".into());
        };
        Ok(MonValue::seq(arc.iter().map(|(_, v)| v.clone()).collect()))
    }

    fn tuple_get(&self, idx: usize) -> Result<&MonValue, String> {
        match self {
            MonValue::Tuple(arc) => arc
                .get(idx)
                .ok_or_else(|| format!("tuple index {idx} out of bounds for arity {}", arc.len())),
            MonValue::NamedTuple(arc) => arc.1.get(idx).ok_or_else(|| {
                format!(
                    "named tuple index {idx} out of bounds for arity {}",
                    arc.1.len()
                )
            }),
            _ => Err("expected tuple".into()),
        }
    }

    fn tuple_set(&mut self, idx: usize, val: MonValue) -> Result<(), String> {
        match self {
            MonValue::Tuple(arc) => {
                if idx >= arc.len() {
                    return Err(format!(
                        "tuple index {idx} out of bounds for arity {}",
                        arc.len()
                    ));
                }
                Arc::make_mut(arc)[idx] = val;
                Ok(())
            }
            MonValue::NamedTuple(arc) => {
                if idx >= arc.1.len() {
                    return Err(format!(
                        "named tuple index {idx} out of bounds for arity {}",
                        arc.1.len()
                    ));
                }
                Arc::make_mut(arc).1[idx] = val;
                Ok(())
            }
            _ => Err("expected tuple".into()),
        }
    }

    fn container_len(&self) -> Result<usize, String> {
        match self {
            MonValue::Seq(arc) | MonValue::Set(arc) => Ok(arc.len()),
            MonValue::Map(arc) => Ok(arc.len()),
            _ => Err("sizeof requires seq, set, or map".into()),
        }
    }

    fn container_contains(
        &self,
        elem: &MonValue,
        strings: &StringInterner,
    ) -> Result<bool, String> {
        match self {
            MonValue::Seq(arc) => Ok(arc.contains(elem)),
            MonValue::Set(arc) => Ok(find_in_sorted_set(arc, elem, strings).is_ok()),
            MonValue::Map(arc) => Ok(find_in_sorted_map(arc, elem, strings).is_ok()),
            _ => Err("'in' requires seq, set, or map".into()),
        }
    }

    fn index_get(&self, idx: &MonValue, strings: &StringInterner) -> Result<MonValue, String> {
        match self {
            MonValue::Seq(_) => Ok(self.seq_get(idx.as_i64()?)?.clone()),
            MonValue::Set(_) => Ok(self.set_get(idx.as_i64()?)?.clone()),
            MonValue::Map(_) => Ok(self.map_get(idx, strings)?.clone()),
            _ => Err("indexing requires seq, set, or map".into()),
        }
    }

    fn index_set(
        &mut self,
        idx: MonValue,
        val: MonValue,
        strings: &StringInterner,
    ) -> Result<(), String> {
        match self {
            MonValue::Seq(_) => self.seq_set(idx.as_i64()?, val),
            MonValue::Map(_) => self.map_insert_or_update(idx, val, strings),
            _ => Err("index assignment requires seq or map".into()),
        }
    }

    fn container_remove(&mut self, key: &MonValue, strings: &StringInterner) -> Result<(), String> {
        match self {
            MonValue::Seq(_) => {
                self.seq_remove(key.as_i64()?)?;
                Ok(())
            }
            MonValue::Set(_) => self.set_remove(key, strings),
            MonValue::Map(_) => self.map_remove(key, strings),
            _ => Err("remove '-=' requires seq, set, or map".into()),
        }
    }

    fn format_display(&self, interner: &StringInterner, code: &Code) -> String {
        match self {
            MonValue::Null => "null".to_string(),
            MonValue::Bool(b) => b.to_string(),
            MonValue::Int(i) => i.to_string(),
            MonValue::Float(bits) => f64::from_bits(norm_float_bits(*bits)).to_string(),
            MonValue::Str(id) => interner.get(*id).to_string(),
            MonValue::Event(id) => code.event_name(*id).to_string(),
            MonValue::Enum(eid, val) => code
                .enums
                .get(*eid as usize)
                .and_then(|e| e.element_name(*val))
                .map(str::to_string)
                .unwrap_or_else(|| val.to_string()),
            MonValue::Machine(mid) if mid.0 >= NAMED_MACHINE => {
                format!("machine({})", interner.get(StrId(mid.0 & !NAMED_MACHINE)))
            }
            MonValue::Machine(mid) => format!("machine({})", mid.0),
            MonValue::Seq(arc) => {
                let items: Vec<String> = arc
                    .iter()
                    .map(|v| v.format_display(interner, code))
                    .collect();
                format!("[{}]", items.join(", "))
            }
            MonValue::Set(arc) => {
                let items: Vec<String> = arc
                    .iter()
                    .map(|v| v.format_display(interner, code))
                    .collect();
                format!("{{{}}}", items.join(", "))
            }
            MonValue::Map(arc) => {
                let items: Vec<String> = arc
                    .iter()
                    .map(|(k, v)| {
                        format!(
                            "{}: {}",
                            k.format_display(interner, code),
                            v.format_display(interner, code)
                        )
                    })
                    .collect();
                format!("{{{}}}", items.join(", "))
            }
            MonValue::Tuple(arc) => {
                let items: Vec<String> = arc
                    .iter()
                    .map(|v| v.format_display(interner, code))
                    .collect();
                format!("({})", items.join(", "))
            }
            MonValue::NamedTuple(arc) => {
                let (schema_id, elems) = arc.as_ref();
                let schema = code.named_tuple_schemas.get(*schema_id as usize);
                let items: Vec<String> = elems
                    .iter()
                    .enumerate()
                    .map(|(i, v)| {
                        let rendered = v.format_display(interner, code);
                        if let Some(fname) = schema
                            .and_then(|s| s.get(i))
                            .and_then(|&sid| code.resolve_str(sid))
                        {
                            format!("{fname} = {rendered}")
                        } else {
                            rendered
                        }
                    })
                    .collect();
                format!("({})", items.join(", "))
            }
            MonValue::Foreign(fb) => format!("{:?}", fb.0),
        }
    }
}

impl PartialEq for MonValue {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (MonValue::Null, MonValue::Null) => true,
            (MonValue::Bool(a), MonValue::Bool(b)) => a == b,
            (MonValue::Int(a), MonValue::Int(b)) => a == b,
            (MonValue::Float(a), MonValue::Float(b)) => norm_float_bits(*a) == norm_float_bits(*b),
            (MonValue::Str(a), MonValue::Str(b)) => a == b,
            (MonValue::Event(a), MonValue::Event(b)) => a == b,
            (MonValue::Enum(ea, va), MonValue::Enum(eb, vb)) => ea == eb && va == vb,
            (MonValue::Machine(a), MonValue::Machine(b)) => a == b,
            (MonValue::Seq(a), MonValue::Seq(b)) => Arc::ptr_eq(a, b) || a == b,
            (MonValue::Set(a), MonValue::Set(b)) => Arc::ptr_eq(a, b) || a == b,
            (MonValue::Map(a), MonValue::Map(b)) => Arc::ptr_eq(a, b) || a == b,
            (MonValue::Tuple(a), MonValue::Tuple(b)) => Arc::ptr_eq(a, b) || a == b,
            (MonValue::NamedTuple(a), MonValue::NamedTuple(b)) => Arc::ptr_eq(a, b) || a == b,
            (MonValue::Foreign(a), MonValue::Foreign(b)) => Arc::ptr_eq(a, b) || a == b,
            _ => false,
        }
    }
}

impl Eq for MonValue {}

impl Hash for MonValue {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.tag().hash(state);
        match self {
            MonValue::Null => {}
            MonValue::Bool(b) => b.hash(state),
            MonValue::Int(i) => i.hash(state),
            MonValue::Float(bits) => norm_float_bits(*bits).hash(state),
            MonValue::Str(id) => id.hash(state),
            MonValue::Event(id) => id.hash(state),
            MonValue::Enum(eid, v) => {
                eid.hash(state);
                v.hash(state);
            }
            MonValue::Machine(id) => id.hash(state),
            MonValue::Seq(arc) | MonValue::Set(arc) | MonValue::Tuple(arc) => arc.hash(state),
            MonValue::NamedTuple(arc) => arc.hash(state),
            MonValue::Map(arc) => arc.hash(state),
            MonValue::Foreign(arc) => arc.hash(state),
        }
    }
}

/// Orders two values by content, comparing strings with `str_cmp`.
///
/// `MonValue` deliberately has no `Ord` implementation: a [`StrId`] reflects when a string was
/// first created, so ordering by it would make the iteration order of sets and maps depend on
/// the history of the run.
fn cmp_values<F>(lhs: &MonValue, rhs: &MonValue, str_cmp: &F) -> Ordering
where
    F: Fn(StrId, StrId) -> Ordering,
{
    match (lhs, rhs) {
        (MonValue::Null, MonValue::Null) => Ordering::Equal,
        (MonValue::Bool(a), MonValue::Bool(b)) => a.cmp(b),
        (MonValue::Int(a), MonValue::Int(b)) => a.cmp(b),
        (MonValue::Float(a), MonValue::Float(b)) => {
            let fa = f64::from_bits(norm_float_bits(*a));
            let fb = f64::from_bits(norm_float_bits(*b));
            fa.total_cmp(&fb)
        }
        (MonValue::Str(a), MonValue::Str(b)) => {
            if a == b {
                Ordering::Equal
            } else {
                str_cmp(*a, *b)
            }
        }
        (MonValue::Event(a), MonValue::Event(b)) => a.cmp(b),
        (MonValue::Enum(ea, va), MonValue::Enum(eb, vb)) => ea.cmp(eb).then_with(|| va.cmp(vb)),
        (MonValue::Machine(a), MonValue::Machine(b)) => match (a.0, b.0) {
            (x, y) if a != b && x >= NAMED_MACHINE && y >= NAMED_MACHINE => {
                str_cmp(StrId(x & !NAMED_MACHINE), StrId(y & !NAMED_MACHINE))
            }
            (x, y) => x.cmp(&y),
        },
        (MonValue::Seq(a), MonValue::Seq(b))
        | (MonValue::Set(a), MonValue::Set(b))
        | (MonValue::Tuple(a), MonValue::Tuple(b)) => {
            if Arc::ptr_eq(a, b) {
                return Ordering::Equal;
            }
            a.iter()
                .zip(b.iter())
                .map(|(x, y)| cmp_values(x, y, str_cmp))
                .find(|ord| ord.is_ne())
                .unwrap_or_else(|| a.len().cmp(&b.len()))
        }
        (MonValue::NamedTuple(a), MonValue::NamedTuple(b)) => {
            if Arc::ptr_eq(a, b) {
                return Ordering::Equal;
            }
            a.0.cmp(&b.0).then_with(|| {
                a.1.iter()
                    .zip(b.1.iter())
                    .map(|(x, y)| cmp_values(x, y, str_cmp))
                    .find(|ord| ord.is_ne())
                    .unwrap_or_else(|| a.1.len().cmp(&b.1.len()))
            })
        }
        (MonValue::Map(a), MonValue::Map(b)) => {
            if Arc::ptr_eq(a, b) {
                return Ordering::Equal;
            }
            a.iter()
                .zip(b.iter())
                .map(|((ka, va), (kb, vb))| {
                    cmp_values(ka, kb, str_cmp).then_with(|| cmp_values(va, vb, str_cmp))
                })
                .find(|ord| ord.is_ne())
                .unwrap_or_else(|| a.len().cmp(&b.len()))
        }
        (MonValue::Foreign(a), MonValue::Foreign(b)) => {
            if Arc::ptr_eq(a, b) {
                Ordering::Equal
            } else {
                a.cmp(b)
            }
        }
        _ => lhs.tag().cmp(&rhs.tag()),
    }
}

#[inline]
fn checked_index(idx: i64, len: usize, kind: &str) -> Result<usize, String> {
    match usize::try_from(idx) {
        Ok(u) if u < len => Ok(u),
        _ => Err(format!("{kind} index {idx} out of bounds for len {len}")),
    }
}

#[inline]
fn find_in_sorted_set(
    slice: &[MonValue],
    key: &MonValue,
    strings: &StringInterner,
) -> Result<usize, usize> {
    find_sorted(slice, |item| item.cmp_by_content(key, strings))
}

#[inline]
fn find_in_sorted_map(
    slice: &[(MonValue, MonValue)],
    key: &MonValue,
    strings: &StringInterner,
) -> Result<usize, usize> {
    find_sorted(slice, |(k, _)| k.cmp_by_content(key, strings))
}

#[inline]
fn find_sorted<E>(slice: &[E], cmp: impl Fn(&E) -> Ordering) -> Result<usize, usize> {
    if slice.len() <= LINEAR_SCAN_THRESHOLD {
        for (i, item) in slice.iter().enumerate() {
            match cmp(item) {
                Ordering::Equal => return Ok(i),
                Ordering::Greater => return Err(i),
                Ordering::Less => {}
            }
        }
        Err(slice.len())
    } else {
        slice.binary_search_by(cmp)
    }
}

// ---------------------------------------------------------------------------
// Shared immutable metadata & `VmMonitorFactory`
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct SharedMonitorMeta {
    code: Arc<Code>,
    registry: Arc<ForeignRegistry>,
    event_by_name: FxHashMap<SmolStr, u32>,
    param_values: Vec<CodeConst>,
    /// What the test defines, see [`CodePlan::defines`](p_vm::code::CodePlan::defines).
    defines: Vec<(FuncId, FuncId)>,
    /// Also holds the strings in the arguments of the specs.
    strings: StringInterner,
    max_instructions_per_event: usize,
}

#[derive(Debug)]
struct PerMonitorMeta {
    machine_id: u32,
    /// Its name, with the arguments if it has parameters: `AtMost(most = 5)`.
    label: String,
    /// The values of its parameters, which are its first fields.
    args: Vec<MonValue>,
    observed_names: FxHashSet<SmolStr>,
}

/// Thread-safe (`Send + Sync`), cheaply clonable factory that instantiates independent
/// [`VmMonitor`] sets per partition key across worker threads with zero locking.
#[derive(Clone, Debug)]
pub struct VmMonitorFactory {
    shared: Arc<SharedMonitorMeta>,
    monitors: Arc<Vec<PerMonitorMeta>>,
}

const _: () = {
    fn assert_send_sync<T: Send + Sync>() {}
    let _ = assert_send_sync::<VmMonitorFactory>;
};

impl VmMonitorFactory {
    /// Compiles a [`CoreProgram`] to `p-vm` bytecode and builds a factory for `selected_monitors`.
    ///
    /// If `selected_monitors` is empty, all `spec` and `scenario` monitors of the project itself are
    /// selected in declaration order. One with parameters needs [`Self::from_test`].
    pub fn from_core_program(
        core: &CoreProgram,
        selected_monitors: &[String],
    ) -> Result<Self, String> {
        let code = compile_program(core).map_err(|diags| {
            diags
                .into_iter()
                .map(|d| d.message)
                .collect::<Vec<_>>()
                .join("; ")
        })?;
        Self::from_code(code, selected_monitors, Arc::new(ForeignRegistry::new()))
    }

    /// Builds a factory from pre-compiled `Arc<Code>` and a Rust [`ForeignRegistry`].
    pub fn from_code(
        code: Arc<Code>,
        selected_monitors: &[String],
        registry: Arc<ForeignRegistry>,
    ) -> Result<Self, String> {
        let param_values = if let Some(first_plan) = code.plans.first() {
            first_plan.param_values.clone()
        } else {
            code.global_params.iter().map(|p| p.default_val).collect()
        };

        let mut selected_ids = Vec::new();
        if selected_monitors.is_empty() {
            // `common.Rising` belongs to another project.
            let specs = code.machines.iter().filter(|m| m.is_monitor());
            let (others, own): (Vec<_>, Vec<_>) = specs.partition(|m| m.name.contains('.'));
            if let ([], [other, ..]) = (&own[..], &others[..]) {
                return Err(format!(
                    "the project has no spec of its own: name one of another project with \
                     `--monitor {}`",
                    other.name
                ));
            }
            selected_ids.extend(own.iter().map(|m| m.id));
        } else {
            let mut seen = FxHashSet::default();
            for name in selected_monitors {
                let Some(m) = code.machine_by_name(name) else {
                    return Err(format!("monitor '{name}' not found in compiled P program"));
                };
                if !m.is_monitor() {
                    return Err(format!(
                        "'{name}' is a machine, not a spec or scenario monitor"
                    ));
                }
                if seen.insert(m.id) {
                    selected_ids.push(m.id);
                }
            }
        }

        let with_params = (selected_ids.iter())
            .map(|&mid| &code.machines[mid as usize])
            .find(|m| m.param_count > 0);
        if let Some(m) = with_params {
            return Err(format!(
                "'{}' has parameters: name a test that checks it with '-tc <test>', so that it \
                 gets the arguments from there",
                m.name
            ));
        }
        for &mid in &selected_ids {
            if let Some(open) = code.undefined_name(mid, &[]) {
                return Err(format!(
                    "'{}' uses '{}', which only a test defines: name a test that checks it with \
                     '-tc <test>'",
                    code.machines[mid as usize].name, open.name
                ));
            }
        }
        let strings = code.make_interner();
        let specs = selected_ids.into_iter().map(|mid| (mid, Value::Null));
        Ok(Self::with_specs(
            code,
            registry,
            param_values,
            Vec::new(),
            strings,
            specs,
        ))
    }

    /// Builds a factory for the specs that a test checks, with the arguments that it gives them, or
    /// for those among them that `selected_monitors` names.
    pub fn from_test(
        code: Arc<Code>,
        test: &str,
        selected_monitors: &[String],
        registry: Arc<ForeignRegistry>,
    ) -> Result<Self, String> {
        let Some((plan_idx, plan)) = code.plan_by_name(test) else {
            let names: Vec<&str> = (code.plans.iter())
                .filter(|p| p.base_test.as_deref() == Some(test))
                .map(|p| p.name.as_str())
                .collect();
            return Err(if names.is_empty() {
                format!("there is no test '{test}'")
            } else {
                let names = names.join("', '");
                format!("test '{test}' has parameters: name one of '{names}'")
            });
        };
        let name = |mid: u32| &code.machines[mid as usize].name;
        for wanted in selected_monitors {
            if !(plan.monitors.iter()).any(|m| name(m.machine_id) == wanted) {
                return Err(format!("test '{test}' does not check '{wanted}'"));
            }
        }
        if plan.monitors.is_empty() {
            return Err(format!("test '{test}' checks no spec"));
        }
        let is_selected = |spec: &str| {
            selected_monitors.is_empty() || selected_monitors.iter().any(|s| s == spec)
        };
        for m in plan
            .monitors
            .iter()
            .filter(|m| is_selected(name(m.machine_id)))
        {
            if let Some(module) = &m.within {
                let spec = name(m.machine_id);
                return Err(format!(
                    "test '{test}' checks '{spec}' only in '{module}', and a log does not say which \
                     machine sent an event"
                ));
            }
            if let Some(open) = code.undefined_name(m.machine_id, &plan.defines) {
                return Err(format!(
                    "'{}' uses '{}', which the driver of test '{test}' defines, and a log does not \
                     have that value; define it in the test",
                    name(m.machine_id),
                    open.name
                ));
            }
        }
        let (args, strings) =
            Runtime::spec_arguments(Arc::clone(&code), plan_idx, Arc::clone(&registry))
                .map_err(vm_err_to_string)?;
        let specs: Vec<(u32, Value)> = (plan.monitors.iter().zip(args))
            .map(|(m, args)| (m.machine_id, args))
            .filter(|(mid, _)| is_selected(name(*mid)))
            .collect();
        let param_values = plan.param_values.clone();
        let defines = plan.defines.clone();
        Ok(Self::with_specs(
            code,
            registry,
            param_values,
            defines,
            strings,
            specs,
        ))
    }

    fn with_specs(
        code: Arc<Code>,
        registry: Arc<ForeignRegistry>,
        param_values: Vec<CodeConst>,
        defines: Vec<(FuncId, FuncId)>,
        strings: StringInterner,
        specs: impl IntoIterator<Item = (u32, Value)>,
    ) -> Self {
        let mut event_by_name = FxHashMap::default();
        for ev in &code.events {
            event_by_name.insert(ev.name.clone(), ev.id);
        }
        let mut monitors = Vec::new();
        for (mid, args) in specs {
            let mdef = &code.machines[mid as usize];
            let label = match &args {
                Value::Null => mdef.name.to_string(),
                args => format!("{}{}", mdef.name, args.format_display(&strings, &code)),
            };
            let args = match args {
                Value::NamedTuple(args) => args.1.iter().map(MonValue::from_vm_value).collect(),
                _ => Vec::new(),
            };
            let mut observed_names = FxHashSet::default();
            for &eid in &mdef.observes {
                if let Some(ev) = code.events.get(eid as usize) {
                    observed_names.insert(ev.name.clone());
                }
            }
            monitors.push(PerMonitorMeta {
                machine_id: mid,
                label,
                args,
                observed_names,
            });
        }

        let shared = Arc::new(SharedMonitorMeta {
            code,
            registry,
            event_by_name,
            param_values,
            defines,
            strings,
            max_instructions_per_event: DEFAULT_MAX_INSTRUCTIONS_PER_EVENT,
        });

        Self {
            shared,
            monitors: Arc::new(monitors),
        }
    }

    /// Returns the compiled `Arc<Code>` backing this factory.
    pub fn code(&self) -> &Arc<Code> {
        &self.shared.code
    }

    /// Returns the names of all monitors instantiated by this factory.
    pub fn monitor_names(&self) -> Vec<String> {
        self.monitors.iter().map(|pm| pm.label.clone()).collect()
    }

    /// Instantiates a fresh set of [`VmMonitor`] instances, returning an error immediately if any
    /// start-state `entry` handler fails.
    pub fn create_monitors(&self) -> Result<Vec<Box<dyn Monitor>>, Box<MonitorError>> {
        let mut out: Vec<Box<dyn Monitor>> = Vec::with_capacity(self.monitors.len());
        for (idx, _) in self.monitors.iter().enumerate() {
            let mon = VmMonitor::new_internal(
                Arc::clone(&self.shared),
                Arc::clone(&self.monitors),
                idx,
                true,
            )?;
            out.push(Box::new(mon));
        }
        Ok(out)
    }

    /// Instantiates a fresh set of [`VmMonitor`] instances for use inside
    /// [`crate::ParallelObserveEngine`]. Any start-state `entry` error is deferred to the first
    /// event handled by that monitor so factory invocation is infallible.
    pub fn instantiate(&self) -> Vec<Box<dyn Monitor>> {
        let mut out: Vec<Box<dyn Monitor>> = Vec::with_capacity(self.monitors.len());
        for (idx, _) in self.monitors.iter().enumerate() {
            let mon = VmMonitor::new_internal(
                Arc::clone(&self.shared),
                Arc::clone(&self.monitors),
                idx,
                false,
            )
            .expect("infallible mode records init_error internally");
            out.push(Box::new(mon));
        }
        out
    }
}

// ---------------------------------------------------------------------------
// Single-monitor bytecode interpreter (`VmMonitor`)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct CallFrame {
    func_id: FuncId,
    pc: Pc,
    regs: Vec<MonValue>,
    return_dst: Option<Reg>,
}

#[derive(Clone, Debug)]
enum TransitionCont {
    None,
    AfterExit {
        target: u32,
        transition_fn: Option<FuncId>,
        payload: MonValue,
    },
    AfterTransitionFn {
        target: u32,
        payload: MonValue,
    },
}

/// Zero-compile `p-vm` interpreted runtime monitor implementing [`Monitor`].
#[derive(Debug)]
pub struct VmMonitor {
    shared: Arc<SharedMonitorMeta>,
    monitors_meta: Arc<Vec<PerMonitorMeta>>,
    meta_idx: usize,
    strings: StringInterner,
    fields: Vec<MonValue>,
    state: u32,
    observed_any: bool,
    init_error: Option<Box<MonitorError>>,
}

const _: () = {
    fn assert_send<T: Send>() {}
    let _ = assert_send::<VmMonitor>;
};

impl VmMonitor {
    /// Returns any initialization error recorded during start-state `entry` execution.
    pub fn init_error(&self) -> Option<&MonitorError> {
        self.init_error.as_deref()
    }

    /// Instantiates a single `VmMonitor` for `monitor_name` directly from compiled `Arc<Code>`.
    pub fn new(
        code: Arc<Code>,
        monitor_name: &str,
        registry: Arc<ForeignRegistry>,
    ) -> Result<Self, Box<MonitorError>> {
        let factory = VmMonitorFactory::from_code(code, &[monitor_name.to_string()], registry)
            .map_err(|msg| {
                Box::new(MonitorError {
                    monitor: monitor_name.to_string(),
                    state: String::new(),
                    event: "<init>".to_string(),
                    message: msg,
                    partition: None,
                    event_index: 0,
                    timestamp_ns: None,
                })
            })?;
        Self::new_internal(factory.shared, factory.monitors, 0, true)
    }

    fn new_internal(
        shared: Arc<SharedMonitorMeta>,
        monitors_meta: Arc<Vec<PerMonitorMeta>>,
        meta_idx: usize,
        fail_immediately: bool,
    ) -> Result<Self, Box<MonitorError>> {
        let machine_id = monitors_meta[meta_idx].machine_id;
        let mdef = &shared.code.machines[machine_id as usize];
        let strings = shared.strings.clone();
        let mut fields = Vec::with_capacity(mdef.fields.len());
        for f in &mdef.fields {
            fields.push(match &f.init {
                Some(init) => MonValue::from_vm_value(&init.to_value(&shared.code, &strings)),
                None => {
                    let ty = &shared.code.types[f.ty as usize];
                    MonValue::default_for_type(ty, &shared.code, &shared.registry)
                }
            });
        }
        let args = &monitors_meta[meta_idx].args;
        fields[..args.len()].clone_from_slice(args);
        let start_state = mdef.start_state;

        let mut mon = Self {
            shared,
            monitors_meta,
            meta_idx,
            strings,
            fields,
            state: start_state,
            observed_any: false,
            init_error: None,
        };

        if let Err(msg) = mon.run_start_entry() {
            let err = Box::new(MonitorError {
                monitor: mon.name().to_string(),
                state: mon.current_state().to_string(),
                event: "<entry>".to_string(),
                message: msg,
                partition: None,
                event_index: 0,
                timestamp_ns: None,
            });
            if fail_immediately {
                return Err(err);
            }
            mon.init_error = Some(err);
        }

        Ok(mon)
    }

    #[inline]
    fn machine_id(&self) -> u32 {
        self.monitors_meta[self.meta_idx].machine_id
    }

    #[inline]
    fn machine_def(&self) -> &p_vm::code::CodeMachine {
        &self.shared.code.machines[self.machine_id() as usize]
    }

    fn run_start_entry(&mut self) -> Result<(), String> {
        let start_state = self.state;
        let mut frames = Vec::new();
        let mut cont = TransitionCont::None;
        self.enter_state(start_state, MonValue::Null, &mut frames, &mut cont)?;
        if !frames.is_empty() {
            self.run_frames(frames, cont)?;
        }
        Ok(())
    }

    fn make_frame_with_optional_payload(
        &self,
        func_id: FuncId,
        payload: MonValue,
        return_dst: Option<Reg>,
    ) -> Result<CallFrame, String> {
        let fun = self
            .shared
            .code
            .funs
            .get(func_id as usize)
            .ok_or_else(|| format!("invalid func_id {func_id}"))?;
        let mut regs = vec![MonValue::Null; fun.num_regs as usize];
        if fun.num_params >= 1 && !regs.is_empty() {
            regs[0] = payload;
        }
        Ok(CallFrame {
            func_id,
            pc: 0,
            regs,
            return_dst,
        })
    }

    fn enter_state(
        &mut self,
        target_state: u32,
        payload: MonValue,
        frames: &mut Vec<CallFrame>,
        cont: &mut TransitionCont,
    ) -> Result<(), String> {
        self.state = target_state;
        *cont = TransitionCont::None;
        let entry_fn = self.machine_def().states[target_state as usize].entry;
        if let Some(efid) = entry_fn {
            frames.push(self.make_frame_with_optional_payload(efid, payload, None)?);
        }
        Ok(())
    }

    fn begin_goto_transition(
        &mut self,
        target_state: u32,
        transition_fn: Option<FuncId>,
        payload: MonValue,
        already_exiting: bool,
        frames: &mut Vec<CallFrame>,
        cont: &mut TransitionCont,
    ) -> Result<(), String> {
        let mdef = self.machine_def();
        if (target_state as usize) >= mdef.states.len() {
            return Err(format!(
                "invalid target state {target_state} for monitor '{}'",
                mdef.name
            ));
        }
        let exit_fn = mdef.states[self.state as usize].exit;

        if !already_exiting && let Some(xfid) = exit_fn {
            *cont = TransitionCont::AfterExit {
                target: target_state,
                transition_fn,
                payload,
            };
            frames.push(self.make_frame_with_optional_payload(xfid, MonValue::Null, None)?);
            return Ok(());
        }

        if let Some(tfid) = transition_fn {
            *cont = TransitionCont::AfterTransitionFn {
                target: target_state,
                payload: payload.clone(),
            };
            frames.push(self.make_frame_with_optional_payload(tfid, payload, None)?);
            return Ok(());
        }

        self.enter_state(target_state, payload, frames, cont)
    }

    fn dispatch_event_in_state(
        &mut self,
        event_id: u32,
        payload: MonValue,
        frames: &mut Vec<CallFrame>,
        cont: &mut TransitionCont,
    ) -> Result<(), String> {
        let action = self.machine_def().states[self.state as usize]
            .handlers
            .get(&event_id)
            .cloned();

        match action {
            Some(StateActionCode::Ignore) => {
                *cont = TransitionCont::None;
                Ok(())
            }
            Some(StateActionCode::Defer) => Err(format!(
                "monitor '{}' cannot defer event '{}'",
                self.machine_def().name,
                self.shared.code.event_name(event_id)
            )),
            Some(StateActionCode::Do { handler }) => {
                *cont = TransitionCont::None;
                frames.push(self.make_frame_with_optional_payload(handler, payload, None)?);
                Ok(())
            }
            Some(StateActionCode::Goto {
                target,
                transition_fn,
            }) => self.begin_goto_transition(target, transition_fn, payload, false, frames, cont),
            None => Err(format!(
                "unhandled event '{}' in state '{}' of monitor '{}'",
                self.shared.code.event_name(event_id),
                self.current_state(),
                self.name()
            )),
        }
    }

    fn run_frames(
        &mut self,
        mut frames: Vec<CallFrame>,
        mut cont: TransitionCont,
    ) -> Result<(), String> {
        let mut budget = self.shared.max_instructions_per_event;
        loop {
            while let Some(frame) = frames.last_mut() {
                if budget == 0 {
                    return Err("instruction budget exceeded in monitor handler".to_string());
                }
                budget -= 1;

                let func_id = frame.func_id;
                let pc = frame.pc;
                let fun = &self.shared.code.funs[func_id as usize];
                if (pc as usize) >= fun.instructions.len() {
                    let _ = frames.pop();
                    continue;
                }

                let instr = fun.instructions[pc as usize].clone();
                frame.pc = pc + 1;

                match instr {
                    Instr::LoadConst(dst, cidx) => {
                        frame.regs[dst as usize] =
                            MonValue::from_const(self.shared.code.consts[cidx as usize]);
                    }
                    Instr::LoadDefault(dst, ty_idx) => {
                        let ty = &self.shared.code.types[ty_idx as usize];
                        frame.regs[dst as usize] = MonValue::default_for_type(
                            ty,
                            &self.shared.code,
                            &self.shared.registry,
                        );
                    }
                    Instr::Move(dst, src) => {
                        frame.regs[dst as usize] = frame.regs[src as usize].clone();
                    }
                    Instr::LoadField(dst, slot) => {
                        frame.regs[dst as usize] = self.fields[slot as usize].clone();
                    }
                    Instr::StoreField(slot, src) => {
                        self.fields[slot as usize] = frame.regs[src as usize].clone();
                    }
                    Instr::LoadThis(dst) => {
                        frame.regs[dst as usize] = MonValue::Machine(MachineInstanceId(0));
                    }
                    Instr::LoadParam(dst, slot) => {
                        let v = self
                            .shared
                            .param_values
                            .get(slot as usize)
                            .copied()
                            .map(MonValue::from_const)
                            .unwrap_or(MonValue::Null);
                        frame.regs[dst as usize] = v;
                    }
                    Instr::Neg(dst, src) => {
                        let res = match &frame.regs[src as usize] {
                            MonValue::Int(i) => MonValue::Int(i.wrapping_neg()),
                            MonValue::Float(bits) => MonValue::float(-f64::from_bits(*bits)),
                            other => {
                                return Err(format!("cannot negate value tag {}", other.tag()));
                            }
                        };
                        frame.regs[dst as usize] = res;
                    }
                    Instr::Not(dst, src) => {
                        let b = frame.regs[src as usize].as_bool()?;
                        frame.regs[dst as usize] = MonValue::Bool(!b);
                    }
                    Instr::Add(dst, l, r) => {
                        let res = match (&frame.regs[l as usize], &frame.regs[r as usize]) {
                            (MonValue::Int(a), MonValue::Int(b)) => {
                                MonValue::Int(a.wrapping_add(*b))
                            }
                            (MonValue::Float(a), MonValue::Float(b)) => {
                                MonValue::float(f64::from_bits(*a) + f64::from_bits(*b))
                            }
                            (MonValue::Str(a), MonValue::Str(b)) => {
                                let mut s = String::with_capacity(
                                    self.strings.get(*a).len() + self.strings.get(*b).len(),
                                );
                                s.push_str(self.strings.get(*a));
                                s.push_str(self.strings.get(*b));
                                MonValue::Str(self.strings.intern(&s))
                            }
                            (a, b) => {
                                return Err(format!(
                                    "invalid operands for '+': tag {} and tag {}",
                                    a.tag(),
                                    b.tag()
                                ));
                            }
                        };
                        frame.regs[dst as usize] = res;
                    }
                    Instr::Sub(dst, l, r) => {
                        let res = match (&frame.regs[l as usize], &frame.regs[r as usize]) {
                            (MonValue::Int(a), MonValue::Int(b)) => {
                                MonValue::Int(a.wrapping_sub(*b))
                            }
                            (MonValue::Float(a), MonValue::Float(b)) => {
                                MonValue::float(f64::from_bits(*a) - f64::from_bits(*b))
                            }
                            (a, b) => {
                                return Err(format!(
                                    "invalid operands for '-': tag {} and tag {}",
                                    a.tag(),
                                    b.tag()
                                ));
                            }
                        };
                        frame.regs[dst as usize] = res;
                    }
                    Instr::Mul(dst, l, r) => {
                        let res = match (&frame.regs[l as usize], &frame.regs[r as usize]) {
                            (MonValue::Int(a), MonValue::Int(b)) => {
                                MonValue::Int(a.wrapping_mul(*b))
                            }
                            (MonValue::Float(a), MonValue::Float(b)) => {
                                MonValue::float(f64::from_bits(*a) * f64::from_bits(*b))
                            }
                            (a, b) => {
                                return Err(format!(
                                    "invalid operands for '*': tag {} and tag {}",
                                    a.tag(),
                                    b.tag()
                                ));
                            }
                        };
                        frame.regs[dst as usize] = res;
                    }
                    Instr::Div(dst, l, r) => {
                        let res = match (&frame.regs[l as usize], &frame.regs[r as usize]) {
                            (MonValue::Int(a), MonValue::Int(b)) => {
                                if *b == 0 {
                                    return Err("integer division by zero".into());
                                }
                                MonValue::Int(a.wrapping_div(*b))
                            }
                            (MonValue::Float(a), MonValue::Float(b)) => {
                                MonValue::float(f64::from_bits(*a) / f64::from_bits(*b))
                            }
                            (a, b) => {
                                return Err(format!(
                                    "invalid operands for '/': tag {} and tag {}",
                                    a.tag(),
                                    b.tag()
                                ));
                            }
                        };
                        frame.regs[dst as usize] = res;
                    }
                    Instr::Mod(dst, l, r) => {
                        let res = match (&frame.regs[l as usize], &frame.regs[r as usize]) {
                            (MonValue::Int(a), MonValue::Int(b)) => {
                                if *b == 0 {
                                    return Err("integer modulo by zero".into());
                                }
                                MonValue::Int(a.wrapping_rem(*b))
                            }
                            (MonValue::Float(a), MonValue::Float(b)) => {
                                MonValue::float(f64::from_bits(*a) % f64::from_bits(*b))
                            }
                            (a, b) => {
                                return Err(format!(
                                    "invalid operands for '%': tag {} and tag {}",
                                    a.tag(),
                                    b.tag()
                                ));
                            }
                        };
                        frame.regs[dst as usize] = res;
                    }
                    Instr::Lt(dst, l, r) => {
                        let ord = compare_ordered(
                            &frame.regs[l as usize],
                            &frame.regs[r as usize],
                            &self.strings,
                        )?;
                        frame.regs[dst as usize] = MonValue::Bool(ord == Some(Ordering::Less));
                    }
                    Instr::Le(dst, l, r) => {
                        let ord = compare_ordered(
                            &frame.regs[l as usize],
                            &frame.regs[r as usize],
                            &self.strings,
                        )?;
                        frame.regs[dst as usize] =
                            MonValue::Bool(matches!(ord, Some(Ordering::Less | Ordering::Equal)));
                    }
                    Instr::Gt(dst, l, r) => {
                        let ord = compare_ordered(
                            &frame.regs[l as usize],
                            &frame.regs[r as usize],
                            &self.strings,
                        )?;
                        frame.regs[dst as usize] = MonValue::Bool(ord == Some(Ordering::Greater));
                    }
                    Instr::Ge(dst, l, r) => {
                        let ord = compare_ordered(
                            &frame.regs[l as usize],
                            &frame.regs[r as usize],
                            &self.strings,
                        )?;
                        frame.regs[dst as usize] = MonValue::Bool(matches!(
                            ord,
                            Some(Ordering::Greater | Ordering::Equal)
                        ));
                    }
                    Instr::Eq(dst, l, r) => {
                        let eq = frame.regs[l as usize] == frame.regs[r as usize];
                        frame.regs[dst as usize] = MonValue::Bool(eq);
                    }
                    Instr::Ne(dst, l, r) => {
                        let ne = frame.regs[l as usize] != frame.regs[r as usize];
                        frame.regs[dst as usize] = MonValue::Bool(ne);
                    }
                    Instr::In(dst, elem, coll) => {
                        let ok = frame.regs[coll as usize]
                            .container_contains(&frame.regs[elem as usize], &self.strings)?;
                        frame.regs[dst as usize] = MonValue::Bool(ok);
                    }
                    Instr::CastAs(dst, src, ty_idx) => {
                        let val = frame.regs[src as usize].clone();
                        let target_ty = &self.shared.code.types[ty_idx as usize];
                        if !self.value_matches_type(&val, target_ty) {
                            return Err(format!("invalid 'as' cast to {target_ty:?}"));
                        }
                        frame.regs[dst as usize] = val;
                    }
                    Instr::CoerceTo(dst, src, ty_idx) => {
                        let val = frame.regs[src as usize].clone();
                        let target_ty = &self.shared.code.types[ty_idx as usize];
                        let coerced = self.coerce_value(val, target_ty)?;
                        frame.regs[dst as usize] = coerced;
                    }
                    Instr::MakeTuple(dst, base, count) => {
                        let start = base as usize;
                        let end = start + count as usize;
                        let elems = frame.regs[start..end].to_vec();
                        frame.regs[dst as usize] = MonValue::tuple(elems);
                    }
                    Instr::MakeNamedTuple {
                        dst,
                        schema,
                        base,
                        count,
                    } => {
                        let start = base as usize;
                        let end = start + count as usize;
                        let elems = frame.regs[start..end].to_vec();
                        frame.regs[dst as usize] = MonValue::named_tuple(schema, elems);
                    }
                    Instr::TupleGet(dst, tup, idx) => {
                        let v = frame.regs[tup as usize].tuple_get(idx as usize)?.clone();
                        frame.regs[dst as usize] = v;
                    }
                    Instr::TupleSet(tup, idx, val) => {
                        let v = frame.regs[val as usize].clone();
                        frame.regs[tup as usize].tuple_set(idx as usize, v)?;
                    }
                    Instr::IndexGet(dst, coll, idx) => {
                        let v = frame.regs[coll as usize]
                            .index_get(&frame.regs[idx as usize], &self.strings)?;
                        frame.regs[dst as usize] = v;
                    }
                    Instr::OptionValue(dst, src) => {
                        let value = frame.regs[src as usize].clone();
                        if value == MonValue::Null {
                            return Err("the option is empty".to_string());
                        }
                        frame.regs[dst as usize] = value;
                    }
                    Instr::IndexSet(coll, idx, val) => {
                        let k = frame.regs[idx as usize].clone();
                        let v = frame.regs[val as usize].clone();
                        frame.regs[coll as usize].index_set(k, v, &self.strings)?;
                    }
                    Instr::SeqInsert(seq, idx, val) => {
                        let i = frame.regs[idx as usize].as_i64()?;
                        let v = frame.regs[val as usize].clone();
                        frame.regs[seq as usize].seq_insert(i, v)?;
                    }
                    Instr::SetAdd(set, val) => {
                        let v = frame.regs[val as usize].clone();
                        frame.regs[set as usize].set_add(v, &self.strings)?;
                    }
                    Instr::MapInsert(map, key, val) => {
                        let k = frame.regs[key as usize].clone();
                        let v = frame.regs[val as usize].clone();
                        frame.regs[map as usize].map_insert_new(k, v, &self.strings)?;
                    }
                    Instr::Remove(coll, key) => {
                        let k = frame.regs[key as usize].clone();
                        frame.regs[coll as usize].container_remove(&k, &self.strings)?;
                    }
                    Instr::Keys(dst, map) => {
                        let ks = frame.regs[map as usize].map_keys()?;
                        frame.regs[dst as usize] = ks;
                    }
                    Instr::Elements(dst, coll, _) => {
                        let all = frame.regs[coll as usize].elements()?;
                        frame.regs[dst as usize] = all;
                    }
                    Instr::ElementAt(dst, seq, idx) => {
                        let i = frame.regs[idx as usize].as_i64()?;
                        frame.regs[dst as usize] = frame.regs[seq as usize].seq_get(i)?.clone();
                    }
                    Instr::Values(dst, map) => {
                        let vs = frame.regs[map as usize].map_values()?;
                        frame.regs[dst as usize] = vs;
                    }
                    Instr::Sizeof(dst, coll) => {
                        let len = frame.regs[coll as usize].container_len()?;
                        frame.regs[dst as usize] = MonValue::Int(len as i64);
                    }
                    Instr::BuiltIn(dst, op, base, count) => {
                        let args = &frame.regs[base as usize..(base + count) as usize];
                        let value = built_in(op, args, &self.strings)?;
                        frame.regs[dst as usize] = value;
                    }
                    Instr::Format(dst, tmpl_id, base, count) => {
                        let start = base as usize;
                        let end = start + count as usize;
                        let args = &frame.regs[start..end];
                        let formatted = format_p_string(
                            self.strings.get(tmpl_id),
                            args,
                            &self.strings,
                            &self.shared.code,
                        )?;
                        let sid = self.strings.intern(&formatted);
                        frame.regs[dst as usize] = MonValue::Str(sid);
                    }
                    Instr::Jump(target_pc) => {
                        frame.pc = target_pc;
                    }
                    Instr::JumpIfFalse(cond, target_pc) => {
                        if !frame.regs[cond as usize].as_bool()? {
                            frame.pc = target_pc;
                        }
                    }
                    Instr::JumpIfTrue(cond, target_pc) => {
                        if frame.regs[cond as usize].as_bool()? {
                            frame.pc = target_pc;
                        }
                    }
                    Instr::Call(dst, callee_id, base, count) => {
                        let start = base as usize;
                        let end = start + count as usize;
                        let args = frame.regs[start..end].to_vec();
                        let defines = &self.shared.defines;
                        let callee_id = (defines.iter())
                            .find(|(open, _)| *open == callee_id)
                            .map_or(callee_id, |&(_, definition)| definition);
                        let callee = self
                            .shared
                            .code
                            .funs
                            .get(callee_id as usize)
                            .ok_or_else(|| format!("invalid callee func_id {callee_id}"))?;
                        if callee.is_foreign {
                            let ret_ty_idx = callee.ret_ty;
                            let vm_args: Vec<Value> =
                                args.iter().map(MonValue::to_vm_value).collect();
                            let vm_res = self
                                .shared
                                .registry
                                .call_fn(callee.name.as_str(), &vm_args)
                                .map_err(vm_err_to_string)?;
                            let ret_ty = &self.shared.code.types[ret_ty_idx as usize];
                            frame.regs[dst as usize] = self.normalize_foreign_mon_value(
                                MonValue::from_vm_value(&vm_res),
                                ret_ty,
                            );
                        } else {
                            if frames.len() >= MAX_CALL_DEPTH {
                                return Err("maximum call depth exceeded".into());
                            }
                            let mut regs = vec![MonValue::Null; callee.num_regs as usize];
                            for (i, arg) in args.into_iter().enumerate() {
                                if i < regs.len() {
                                    regs[i] = arg;
                                }
                            }
                            frames.push(CallFrame {
                                func_id: callee_id,
                                pc: 0,
                                regs,
                                return_dst: Some(dst),
                            });
                        }
                    }
                    Instr::Define(open, ..) => {
                        return Err(format!(
                            "only the driver of a test defines something, but '{}' defines '{}'",
                            self.name(),
                            self.shared.code.funs[open as usize].name
                        ));
                    }
                    Instr::Return(opt_reg) => {
                        let ret_val = opt_reg
                            .map(|r| frame.regs[r as usize].clone())
                            .unwrap_or(MonValue::Null);
                        let popped = frames.pop().unwrap();
                        if let Some(caller) = frames.last_mut()
                            && let Some(dst) = popped.return_dst
                        {
                            caller.regs[dst as usize] = ret_val;
                        }
                    }
                    Instr::CheckPayload(ev_reg, opt_payload) => {
                        // A `null` or non-event value is reported by the instruction that follows.
                        if let MonValue::Event(ev_id) = frame.regs[ev_reg as usize]
                            && ev_id != CODE_EVENT_NULL
                            && let Some(ev) = self.shared.code.events.get(ev_id as usize)
                        {
                            let payload = opt_payload
                                .map(|r| frame.regs[r as usize].clone())
                                .unwrap_or(MonValue::Null);
                            let ty = &self.shared.code.types[ev.payload_ty as usize];
                            if !self.value_matches_type(&payload, ty) {
                                return Err(format!(
                                    "payload {} does not match the payload type of event '{}'",
                                    payload.format_display(&self.strings, &self.shared.code),
                                    ev.name
                                ));
                            }
                        }
                    }
                    Instr::Raise(ev_reg, opt_payload) => {
                        if matches!(
                            cont,
                            TransitionCont::AfterExit { .. }
                                | TransitionCont::AfterTransitionFn { .. }
                        ) {
                            return Err(
                                "cannot execute 'raise' inside state exit or transition function"
                                    .into(),
                            );
                        }
                        let ev_val = frame.regs[ev_reg as usize].clone();
                        let payload = opt_payload
                            .map(|r| frame.regs[r as usize].clone())
                            .unwrap_or(MonValue::Null);
                        let ev_id = match ev_val {
                            MonValue::Null | MonValue::Event(CODE_EVENT_NULL) => {
                                return Err("cannot raise null event".into());
                            }
                            MonValue::Event(id) => id,
                            other => {
                                return Err(format!(
                                    "raise requires an event, found tag {}",
                                    other.tag()
                                ));
                            }
                        };
                        frames.clear();
                        cont = TransitionCont::None;
                        self.dispatch_event_in_state(ev_id, payload, &mut frames, &mut cont)?;
                    }
                    Instr::Goto(target_state, opt_payload) => {
                        if matches!(
                            cont,
                            TransitionCont::AfterExit { .. }
                                | TransitionCont::AfterTransitionFn { .. }
                        ) {
                            return Err(
                                "cannot execute 'goto' inside state exit or transition function"
                                    .into(),
                            );
                        }
                        let payload = opt_payload
                            .map(|r| frame.regs[r as usize].clone())
                            .unwrap_or(MonValue::Null);
                        frames.clear();
                        cont = TransitionCont::None;
                        self.begin_goto_transition(
                            target_state,
                            None,
                            payload,
                            false,
                            &mut frames,
                            &mut cont,
                        )?;
                    }
                    Instr::Assert(cond_reg, opt_msg) => {
                        let ok = frame.regs[cond_reg as usize].as_bool()?;
                        if !ok {
                            let message = opt_msg
                                .map(|r| {
                                    frame.regs[r as usize]
                                        .format_display(&self.strings, &self.shared.code)
                                })
                                .unwrap_or_else(|| "assertion failed".to_string());
                            return Err(message);
                        }
                    }
                    Instr::Assume(_, _) => {
                        // `assume` is a model-checking trace filter, not a runtime safety violation.
                    }
                    Instr::Print(_) => {}
                    Instr::Create(..)
                    | Instr::Send(..)
                    | Instr::Announce(..)
                    | Instr::Receive(..)
                    | Instr::Nondet(..)
                    | Instr::Choose(..)
                    | Instr::PickTarget(..) => {
                        return Err(format!(
                            "monitor '{}' cannot execute actor/nondet instruction {:?}",
                            self.name(),
                            instr
                        ));
                    }
                }
            }

            match std::mem::replace(&mut cont, TransitionCont::None) {
                TransitionCont::None => return Ok(()),
                TransitionCont::AfterExit {
                    target,
                    transition_fn,
                    payload,
                } => {
                    if let Some(tfid) = transition_fn {
                        cont = TransitionCont::AfterTransitionFn {
                            target,
                            payload: payload.clone(),
                        };
                        frames.push(self.make_frame_with_optional_payload(tfid, payload, None)?);
                    } else {
                        self.enter_state(target, payload, &mut frames, &mut cont)?;
                    }
                }
                TransitionCont::AfterTransitionFn { target, payload } => {
                    self.enter_state(target, payload, &mut frames, &mut cont)?;
                }
            }
        }
    }

    fn value_matches_type(&self, val: &MonValue, ty: &PType) -> bool {
        match ty {
            PType::Any | PType::Error => true,
            PType::Data => !value_contains_machine_or_foreign(val),
            PType::Null => matches!(val, MonValue::Null),
            PType::Bool => matches!(val, MonValue::Bool(_)),
            PType::Int => matches!(val, MonValue::Int(_)),
            PType::Float => matches!(val, MonValue::Float(_)),
            PType::String => matches!(val, MonValue::Str(_)),
            PType::Event => matches!(val, MonValue::Null | MonValue::Event(_)),
            PType::EventInstance(eid) => match val {
                MonValue::Null => true,
                MonValue::Event(ev_id) => self.shared.code.map_hir_event(*eid) == Some(*ev_id),
                _ => false,
            },
            PType::Enum(eid) => matches!(val, MonValue::Enum(e, _) if *e == eid.0),
            PType::Machine | PType::NamedMachine(_) | PType::Interface(_) | PType::EventSet(_) => {
                matches!(val, MonValue::Null | MonValue::Machine(_))
            }
            PType::Seq(elem_ty) => {
                matches!(val, MonValue::Seq(arc) if arc.iter().all(|v| self.value_matches_type(v, elem_ty)))
            }
            PType::Set(elem_ty) => {
                matches!(val, MonValue::Set(arc) if arc.iter().all(|v| self.value_matches_type(v, elem_ty)))
            }
            PType::Map(k_ty, v_ty) => {
                matches!(val, MonValue::Map(arc) if arc.iter().all(|(k, v)| self.value_matches_type(k, k_ty) && self.value_matches_type(v, v_ty)))
            }
            PType::Tuple(ts) => {
                matches!(val, MonValue::Tuple(arc) if arc.len() == ts.len() && arc.iter().zip(ts).all(|(v, t)| self.value_matches_type(v, t)))
            }
            PType::NamedTuple(fs) => {
                let MonValue::NamedTuple(arc) = val else {
                    return false;
                };
                let (schema_id, elems) = arc.as_ref();
                if elems.len() != fs.len() {
                    return false;
                }
                let Some(schema) = self
                    .shared
                    .code
                    .named_tuple_schemas
                    .get(*schema_id as usize)
                else {
                    return false;
                };
                if schema.len() != fs.len() {
                    return false;
                }
                schema
                    .iter()
                    .zip(elems.iter())
                    .zip(fs.iter())
                    .all(|((&sid, v), (fname, t))| {
                        self.shared.code.resolve_str(sid) == Some(fname.as_str())
                            && self.value_matches_type(v, t)
                    })
            }
            PType::Foreign(fid) => match val {
                MonValue::Null => true,
                MonValue::Foreign(fb) => self
                    .shared
                    .code
                    .foreign_types
                    .get(fid.0 as usize)
                    .is_some_and(|n| n.as_str() == fb.0.type_name()),
                _ => false,
            },
            PType::Option(inner) => {
                matches!(val, MonValue::Null) || self.value_matches_type(val, inner)
            }
        }
    }

    fn normalize_foreign_mon_value(&self, val: MonValue, ty: &PType) -> MonValue {
        match (val, ty) {
            (MonValue::Tuple(arc), PType::NamedTuple(fields)) if arc.len() == fields.len() => {
                let elems: Vec<MonValue> = arc
                    .iter()
                    .zip(fields.iter())
                    .map(|(v, (_, fty))| self.normalize_foreign_mon_value(v.clone(), fty))
                    .collect();
                if let Some(schema) = self.shared.code.named_tuple_schema_for_fields(fields) {
                    MonValue::named_tuple(schema, elems)
                } else {
                    MonValue::tuple(elems)
                }
            }
            (MonValue::NamedTuple(arc), PType::NamedTuple(fields))
                if arc.1.len() == fields.len() =>
            {
                let elems: Vec<MonValue> = arc
                    .1
                    .iter()
                    .zip(fields.iter())
                    .map(|(v, (_, fty))| self.normalize_foreign_mon_value(v.clone(), fty))
                    .collect();
                MonValue::named_tuple(arc.0, elems)
            }
            (MonValue::Tuple(arc), PType::Tuple(ts)) if arc.len() == ts.len() => MonValue::tuple(
                arc.iter()
                    .zip(ts.iter())
                    .map(|(v, t)| self.normalize_foreign_mon_value(v.clone(), t))
                    .collect(),
            ),
            (MonValue::Seq(arc), PType::Seq(elem_ty)) => MonValue::seq(
                arc.iter()
                    .map(|v| self.normalize_foreign_mon_value(v.clone(), elem_ty))
                    .collect(),
            ),
            (MonValue::Set(arc), PType::Set(elem_ty)) => MonValue::set_from_iter(
                arc.iter()
                    .map(|v| self.normalize_foreign_mon_value(v.clone(), elem_ty)),
                &self.strings,
            ),
            (MonValue::Map(arc), PType::Map(k_ty, v_ty)) => MonValue::map_from_iter(
                arc.iter().map(|(k, v)| {
                    (
                        self.normalize_foreign_mon_value(k.clone(), k_ty),
                        self.normalize_foreign_mon_value(v.clone(), v_ty),
                    )
                }),
                &self.strings,
            ),
            (v, PType::Option(inner)) if !matches!(v, MonValue::Null) => {
                self.normalize_foreign_mon_value(v, inner)
            }
            (v, _) => v,
        }
    }

    fn coerce_value(&self, val: MonValue, target_ty: &PType) -> Result<MonValue, String> {
        match target_ty {
            PType::Int => match val {
                MonValue::Int(i) => Ok(MonValue::Int(i)),
                MonValue::Float(bits) => Ok(MonValue::Int(f64::from_bits(bits) as i64)),
                MonValue::Enum(_, v) => Ok(MonValue::Int(v as i64)),
                other => Err(format!("cannot coerce value tag {} to int", other.tag())),
            },
            PType::Float => match val {
                MonValue::Float(bits) => Ok(MonValue::Float(bits)),
                MonValue::Int(i) => Ok(MonValue::float(i as f64)),
                other => Err(format!("cannot coerce value tag {} to float", other.tag())),
            },
            PType::Enum(eid) => match val {
                MonValue::Enum(e, v) if e == eid.0 => Ok(MonValue::Enum(e, v)),
                MonValue::Int(i) => {
                    let v =
                        i32::try_from(i).map_err(|_| format!("int {i} out of range for enum"))?;
                    let enum_def = self
                        .shared
                        .code
                        .enums
                        .get(eid.0 as usize)
                        .ok_or_else(|| format!("invalid enum id {}", eid.0))?;
                    if !enum_def.contains_value(v) {
                        return Err(format!(
                            "integer {v} is not a valid element of enum '{}'",
                            enum_def.name
                        ));
                    }
                    Ok(MonValue::Enum(eid.0, v))
                }
                other => Err(format!("cannot coerce value tag {} to enum", other.tag())),
            },
            PType::Machine | PType::NamedMachine(_) | PType::Interface(_) | PType::EventSet(_) => {
                if self.value_matches_type(&val, target_ty) {
                    Ok(val)
                } else {
                    Err(format!("illegal permission coercion to {target_ty:?}"))
                }
            }
            _ => Err(format!("unsupported 'to' coercion target {target_ty:?}")),
        }
    }

    // ---- JSON payload decoding into `MonValue` ----

    /// Interns the name of a machine. The high bit keeps names (`0x8000_0000 | StrId`) apart from
    /// machine IDs that are numbers in the log, and `cmp_values` uses it to order them by name.
    fn intern_machine_name(&mut self, name: &str) -> MachineInstanceId {
        MachineInstanceId(NAMED_MACHINE | self.strings.intern(name).0)
    }

    /// A machine ID that is a number. Large ones do not fit below the high bit and become names.
    fn decode_machine_number(&mut self, n: u64) -> MachineInstanceId {
        match u32::try_from(n) {
            Ok(id) if id < NAMED_MACHINE => MachineInstanceId(id),
            _ => self.intern_machine_name(&n.to_string()),
        }
    }

    /// `"7"` is the machine `7`, which JSON has to write as a string in the key of an object.
    fn decode_machine_str(&mut self, s: &str) -> MachineInstanceId {
        match s.parse::<u64>() {
            Ok(n) if n.to_string() == s => self.decode_machine_number(n),
            _ => self.intern_machine_name(s),
        }
    }

    /// Decodes the payload of `record`, which the program declares as event `event_id`.
    fn decode_payload(&mut self, record: &EventRecord, event_id: u32) -> Result<MonValue, String> {
        let payload_ty_idx = self.shared.code.events[event_id as usize].payload_ty;
        let payload_ty = self.shared.code.types[payload_ty_idx as usize].clone();
        self.decode_json_value(&record.payload, &payload_ty)
    }

    /// Builds a map from decoded pairs, in which no key may appear twice.
    fn decoded_map(&self, pairs: Vec<(MonValue, MonValue)>) -> Result<MonValue, String> {
        let count = pairs.len();
        let map = MonValue::map_from_iter(pairs, &self.strings);
        if map.container_len()? != count {
            return Err("the same map key appears twice".to_string());
        }
        Ok(map)
    }

    fn decode_json_value(
        &mut self,
        json: &serde_json::Value,
        ty: &PType,
    ) -> Result<MonValue, String> {
        match ty {
            PType::Null if json.is_null() => Ok(MonValue::Null),
            PType::Null => Err(format!("expected no payload, found {json}")),
            PType::Bool => json
                .as_bool()
                .map(MonValue::Bool)
                .ok_or_else(|| format!("expected JSON bool, found {json}")),
            PType::Int => {
                if let Some(i) = json.as_i64() {
                    Ok(MonValue::Int(i))
                } else if let Some(u) = json.as_u64() {
                    i64::try_from(u)
                        .map(MonValue::Int)
                        .map_err(|_| format!("integer {u} overflows i64"))
                } else if let Some(f) = json.as_f64()
                    && f.is_finite()
                    && f.fract() == 0.0
                    && f >= (i64::MIN as f64)
                    && f < 9223372036854775808.0
                {
                    Ok(MonValue::Int(f as i64))
                } else {
                    Err(format!("expected JSON int, found {json}"))
                }
            }
            PType::Float => {
                if let Some(f) = json.as_f64() {
                    Ok(MonValue::float(f))
                } else if let Some(i) = json.as_i64() {
                    Ok(MonValue::float(i as f64))
                } else if let Some(u) = json.as_u64() {
                    Ok(MonValue::float(u as f64))
                } else {
                    Err(format!("expected JSON float, found {json}"))
                }
            }
            PType::String => match json {
                serde_json::Value::String(s) => Ok(MonValue::Str(self.strings.intern(s))),
                _ => Err(format!("expected JSON string, found {json}")),
            },
            PType::Enum(eid) => {
                let enum_def = self
                    .shared
                    .code
                    .enums
                    .get(eid.0 as usize)
                    .ok_or_else(|| format!("invalid enum id {}", eid.0))?;
                match json {
                    serde_json::Value::String(name) => {
                        if let Some((_, val)) =
                            enum_def.elements.iter().find(|(n, _)| n.as_str() == name)
                        {
                            Ok(MonValue::Enum(eid.0, *val))
                        } else if let Ok(v) = name.parse::<i32>()
                            && enum_def.contains_value(v)
                        {
                            Ok(MonValue::Enum(eid.0, v))
                        } else {
                            Err(format!(
                                "unknown element '{name}' for enum '{}'",
                                enum_def.name
                            ))
                        }
                    }
                    serde_json::Value::Number(num) => {
                        let i = num
                            .as_i64()
                            .ok_or_else(|| format!("expected integer enum value, found {json}"))?;
                        let v = i32::try_from(i)
                            .map_err(|_| format!("enum value {i} out of i32 range"))?;
                        if !enum_def.contains_value(v) {
                            return Err(format!(
                                "integer {v} is not a valid element of enum '{}'",
                                enum_def.name
                            ));
                        }
                        Ok(MonValue::Enum(eid.0, v))
                    }
                    _ => Err(format!(
                        "expected string or integer for enum '{}', found {json}",
                        enum_def.name
                    )),
                }
            }
            PType::Machine | PType::NamedMachine(_) | PType::Interface(_) | PType::EventSet(_) => {
                match json {
                    serde_json::Value::Null => Ok(MonValue::Null),
                    serde_json::Value::Number(n) => {
                        let id = n
                            .as_u64()
                            .ok_or_else(|| format!("invalid machine id number {n}"))?;
                        Ok(MonValue::Machine(self.decode_machine_number(id)))
                    }
                    serde_json::Value::String(s) => {
                        Ok(MonValue::Machine(self.decode_machine_str(s)))
                    }
                    _ => Err(format!("expected machine id string/int/null, found {json}")),
                }
            }
            PType::Event | PType::EventInstance(_) => match json {
                serde_json::Value::Null => Ok(MonValue::Null),
                serde_json::Value::String(s) => {
                    let Some(&eid) = self.shared.event_by_name.get(s.as_str()) else {
                        return Err(format!("unknown P event name '{s}'"));
                    };
                    Ok(MonValue::Event(eid))
                }
                _ => Err(format!("expected event name or null, found {json}")),
            },
            PType::Seq(elem_ty) => {
                let arr = json
                    .as_array()
                    .ok_or_else(|| format!("expected JSON array for seq, found {json}"))?;
                let mut elems = Vec::with_capacity(arr.len());
                for item in arr {
                    elems.push(self.decode_json_value(item, elem_ty)?);
                }
                Ok(MonValue::seq(elems))
            }
            PType::Set(elem_ty) => {
                let arr = json
                    .as_array()
                    .ok_or_else(|| format!("expected JSON array for set, found {json}"))?;
                let mut elems = Vec::with_capacity(arr.len());
                for item in arr {
                    elems.push(self.decode_json_value(item, elem_ty)?);
                }
                Ok(MonValue::set_from_iter(elems, &self.strings))
            }
            PType::Map(k_ty, v_ty) => match json {
                serde_json::Value::Object(obj) => {
                    let mut pairs = Vec::with_capacity(obj.len());
                    for (k_str, v_json) in obj {
                        let k = self.decode_map_key_str(k_str, k_ty)?;
                        let v = self.decode_json_value(v_json, v_ty)?;
                        pairs.push((k, v));
                    }
                    self.decoded_map(pairs)
                }
                serde_json::Value::Array(arr) => {
                    let mut pairs = Vec::with_capacity(arr.len());
                    for entry in arr {
                        match entry {
                            serde_json::Value::Array(pair) if pair.len() == 2 => {
                                let k = self.decode_json_value(&pair[0], k_ty)?;
                                let v = self.decode_json_value(&pair[1], v_ty)?;
                                pairs.push((k, v));
                            }
                            serde_json::Value::Object(obj)
                                if obj.contains_key("key") && obj.contains_key("value") =>
                            {
                                let k = self.decode_json_value(&obj["key"], k_ty)?;
                                let v = self.decode_json_value(&obj["value"], v_ty)?;
                                pairs.push((k, v));
                            }
                            _ => {
                                return Err(format!(
                                    "expected [key, value] pair in map array, found {entry}"
                                ));
                            }
                        }
                    }
                    self.decoded_map(pairs)
                }
                _ => Err(format!(
                    "expected JSON object or array of [k, v] pairs for map, found {json}"
                )),
            },
            PType::NamedTuple(fields) => match json {
                serde_json::Value::Object(obj) => {
                    let mut elems = Vec::with_capacity(fields.len());
                    for (fname, fty) in fields {
                        let fval = obj
                            .get(fname.as_str())
                            .ok_or_else(|| format!("missing field '{fname}'"))?;
                        elems.push(self.decode_json_value(fval, fty)?);
                    }
                    if let Some(schema) = self.shared.code.named_tuple_schema_for_fields(fields) {
                        Ok(MonValue::named_tuple(schema, elems))
                    } else {
                        Ok(MonValue::tuple(elems))
                    }
                }
                serde_json::Value::Array(arr) => {
                    if arr.len() != fields.len() {
                        return Err(format!(
                            "named tuple arity mismatch: expected {}, found {}",
                            fields.len(),
                            arr.len()
                        ));
                    }
                    let mut elems = Vec::with_capacity(fields.len());
                    for (item, (_, fty)) in arr.iter().zip(fields.iter()) {
                        elems.push(self.decode_json_value(item, fty)?);
                    }
                    if let Some(schema) = self.shared.code.named_tuple_schema_for_fields(fields) {
                        Ok(MonValue::named_tuple(schema, elems))
                    } else {
                        Ok(MonValue::tuple(elems))
                    }
                }
                _ => Err(format!(
                    "expected JSON object or array for named tuple, found {json}"
                )),
            },
            PType::Tuple(elem_tys) => {
                let arr = json
                    .as_array()
                    .ok_or_else(|| format!("expected JSON array for tuple, found {json}"))?;
                if arr.len() != elem_tys.len() {
                    return Err(format!(
                        "tuple arity mismatch: expected {}, found {}",
                        elem_tys.len(),
                        arr.len()
                    ));
                }
                let mut elems = Vec::with_capacity(elem_tys.len());
                for (item, ety) in arr.iter().zip(elem_tys.iter()) {
                    elems.push(self.decode_json_value(item, ety)?);
                }
                Ok(MonValue::tuple(elems))
            }
            PType::Option(inner) => {
                if json.is_null() {
                    Ok(MonValue::Null)
                } else {
                    self.decode_json_value(json, inner)
                }
            }
            PType::Any | PType::Data | PType::Error => Ok(self.decode_json_dynamic(json)),
            PType::Foreign(_) => {
                if json.is_null() {
                    Err("expected a value of a foreign type, found null".to_string())
                } else {
                    Ok(self.decode_json_dynamic(json))
                }
            }
        }
    }

    fn decode_map_key_str(&mut self, key: &str, k_ty: &PType) -> Result<MonValue, String> {
        match k_ty {
            PType::String | PType::Any | PType::Data => Ok(MonValue::Str(self.strings.intern(key))),
            PType::Int => key
                .trim()
                .parse::<i64>()
                .map(MonValue::Int)
                .map_err(|_| format!("invalid int map key '{key}'")),
            PType::Float => key
                .trim()
                .parse::<f64>()
                .map(MonValue::float)
                .map_err(|_| format!("invalid float map key '{key}'")),
            PType::Bool => match key.trim() {
                "true" => Ok(MonValue::Bool(true)),
                "false" => Ok(MonValue::Bool(false)),
                _ => Err(format!("invalid bool map key '{key}'")),
            },
            PType::Enum(_) => {
                self.decode_json_value(&serde_json::Value::String(key.to_string()), k_ty)
            }
            PType::Machine | PType::NamedMachine(_) | PType::Interface(_) | PType::EventSet(_) => {
                Ok(MonValue::Machine(self.decode_machine_str(key)))
            }
            PType::Event | PType::EventInstance(_) => {
                self.decode_json_value(&serde_json::Value::String(key.to_string()), k_ty)
            }
            _ => {
                let parsed: serde_json::Value = serde_json::from_str(key)
                    .map_err(|e| format!("failed to parse structured map key '{key}': {e}"))?;
                self.decode_json_value(&parsed, k_ty)
            }
        }
    }

    fn decode_json_dynamic(&mut self, json: &serde_json::Value) -> MonValue {
        match json {
            serde_json::Value::Null => MonValue::Null,
            serde_json::Value::Bool(b) => MonValue::Bool(*b),
            serde_json::Value::Number(n) => {
                if let Some(i) = n.as_i64() {
                    MonValue::Int(i)
                } else if let Some(u) = n.as_u64()
                    && let Ok(i) = i64::try_from(u)
                {
                    MonValue::Int(i)
                } else {
                    MonValue::float(n.as_f64().unwrap_or(0.0))
                }
            }
            serde_json::Value::String(s) => MonValue::Str(self.strings.intern(s)),
            serde_json::Value::Array(arr) => {
                MonValue::seq(arr.iter().map(|v| self.decode_json_dynamic(v)).collect())
            }
            serde_json::Value::Object(obj) => {
                let pairs: Vec<(MonValue, MonValue)> = obj
                    .iter()
                    .map(|(k, v)| {
                        (
                            MonValue::Str(self.strings.intern(k)),
                            self.decode_json_dynamic(v),
                        )
                    })
                    .collect();
                MonValue::map_from_iter(pairs, &self.strings)
            }
        }
    }
}

impl Monitor for VmMonitor {
    fn name(&self) -> &str {
        self.monitors_meta[self.meta_idx].label.as_str()
    }

    fn is_scenario(&self) -> bool {
        self.machine_def().kind == MachineKind::Scenario
    }

    fn observes(&self, event_name: &str) -> bool {
        self.monitors_meta[self.meta_idx]
            .observed_names
            .contains(event_name)
    }

    fn check_record(&mut self, record: &EventRecord) -> Result<(), RecordError> {
        // `null` is a value of type `event`, but nothing that can happen.
        let event_id = self.shared.event_by_name.get(record.event.as_str());
        let Some(&event_id) = event_id.filter(|_| record.event != "null") else {
            return Err(RecordError::UnknownEvent);
        };
        self.decode_payload(record, event_id)
            .map(|_| ())
            .map_err(RecordError::BadPayload)
    }

    fn on_event(
        &mut self,
        record: &EventRecord,
        event_index: usize,
    ) -> Result<(), Box<MonitorError>> {
        if let Some(init_err) = &self.init_error {
            let mut err = init_err.clone();
            err.partition = record.key.clone();
            err.event_index = event_index;
            err.timestamp_ns = record.timestamp_ns;
            return Err(err);
        }

        let Some(&event_id) = self.shared.event_by_name.get(record.event.as_str()) else {
            return Ok(());
        };
        if !self.machine_def().observes.contains(&event_id) {
            return Ok(());
        }

        let payload = self.decode_payload(record, event_id).map_err(|msg| {
            Box::new(MonitorError {
                monitor: self.name().to_string(),
                state: self.current_state().to_string(),
                event: record.event.clone(),
                message: format!("payload decode error for '{}': {msg}", record.event),
                partition: record.key.clone(),
                event_index,
                timestamp_ns: record.timestamp_ns,
            })
        })?;

        let mut frames = Vec::new();
        let mut cont = TransitionCont::None;

        if let Err(msg) = self.dispatch_event_in_state(event_id, payload, &mut frames, &mut cont) {
            return Err(Box::new(MonitorError {
                monitor: self.name().to_string(),
                state: self.current_state().to_string(),
                event: record.event.clone(),
                message: msg,
                partition: record.key.clone(),
                event_index,
                timestamp_ns: record.timestamp_ns,
            }));
        }

        if !frames.is_empty()
            && let Err(msg) = self.run_frames(frames, cont)
        {
            return Err(Box::new(MonitorError {
                monitor: self.name().to_string(),
                state: self.current_state().to_string(),
                event: record.event.clone(),
                message: msg,
                partition: record.key.clone(),
                event_index,
                timestamp_ns: record.timestamp_ns,
            }));
        }

        self.observed_any = true;
        Ok(())
    }

    fn finish(&self, partition: Option<&str>) -> Vec<MonitorVerdict> {
        let part = partition.map(str::to_string);
        let state_def = &self.machine_def().states[self.state as usize];
        let monitor = self.name().to_string();
        let state = state_def.name.to_string();

        if self.is_scenario() {
            if self.init_error.is_none()
                && self.observed_any
                && state_def.temperature == Temperature::Cold
            {
                vec![MonitorVerdict::ScenarioSatisfied {
                    monitor,
                    state,
                    partition: part,
                }]
            } else {
                vec![MonitorVerdict::ScenarioUnsatisfied {
                    monitor,
                    state,
                    partition: part,
                }]
            }
        } else if state_def.temperature == Temperature::Hot {
            vec![MonitorVerdict::HotAtEnd {
                monitor,
                state,
                partition: part,
            }]
        } else {
            vec![MonitorVerdict::Ok { monitor, state }]
        }
    }

    fn current_state(&self) -> &str {
        self.machine_def().states[self.state as usize].name.as_str()
    }

    fn take_init_error(&mut self) -> Option<Box<MonitorError>> {
        self.init_error.take()
    }
}

// ---------------------------------------------------------------------------
// Helpers matching `p_vm::runtime` semantics 1:1
// ---------------------------------------------------------------------------

/// The operations of the library. `p-vm` has its own version, and tests compare the two.
fn built_in(
    op: CollectionOp,
    args: &[MonValue],
    strings: &StringInterner,
) -> Result<MonValue, String> {
    use MonValue::{Float, Int, Seq, Set};
    let is = |x: &MonValue, y: &MonValue, order| {
        Ok::<bool, String>(compare_ordered(x, y, strings)? == Some(order))
    };
    Ok(match (op, args) {
        (CollectionOp::Concat, [Seq(s), Seq(t)]) => {
            MonValue::seq(s.iter().chain(t.iter()).cloned().collect())
        }
        (CollectionOp::Slice, [Seq(s), Int(from), Int(to)]) => {
            let range = usize::try_from(*from).ok().zip(usize::try_from(*to).ok());
            match range.and_then(|(from, to)| s.get(from..to)) {
                Some(part) => MonValue::seq(part.to_vec()),
                None => {
                    let size = s.len();
                    return Err(format!(
                        "slice({from}, {to}) of a sequence with {size} elements"
                    ));
                }
            }
        }
        (CollectionOp::IndexOf, [Seq(s), x]) => {
            let mut places = (0..).zip(s.iter()).filter(|(_, y)| *y == x);
            places.next().map_or(MonValue::Null, |(at, _)| Int(at))
        }
        (CollectionOp::Sum, [Seq(all) | Set(all), Int(_)]) => {
            let mut sum = 0_i64;
            for x in all.iter() {
                let Int(x) = x else {
                    return Err("cannot add this value".into());
                };
                sum = sum.wrapping_add(*x);
            }
            Int(sum)
        }
        (CollectionOp::Sum, [Seq(all) | Set(all), Float(_)]) => {
            let mut sum = 0.0_f64;
            for x in all.iter() {
                let Float(x) = x else {
                    return Err("cannot add this value".into());
                };
                sum += f64::from_bits(*x);
            }
            MonValue::float(sum)
        }
        (CollectionOp::Least | CollectionOp::Greatest, [c @ (Seq(all) | Set(all))]) => {
            let better = match op {
                CollectionOp::Least => Ordering::Less,
                _ => Ordering::Greater,
            };
            let mut all = all.iter();
            let Some(mut best) = all.next() else {
                let what = match c {
                    Set(_) => "set",
                    _ => "sequence",
                };
                return Err(format!("the {what} is empty"));
            };
            for x in all {
                if is(x, best, better)? {
                    best = x;
                }
            }
            best.clone()
        }
        (CollectionOp::Union, [Set(a), Set(b)]) => {
            MonValue::set_from_iter(a.iter().chain(b.iter()).cloned(), strings)
        }
        (CollectionOp::Intersect, [Set(a), Set(b)]) => {
            MonValue::set_from_iter(a.iter().filter(|x| b.contains(x)).cloned(), strings)
        }
        (CollectionOp::Difference, [Set(a), Set(b)]) => {
            MonValue::set_from_iter(a.iter().filter(|x| !b.contains(x)).cloned(), strings)
        }
        (CollectionOp::IsSubset, [Set(a), Set(b)]) => {
            MonValue::Bool(a.iter().all(|x| b.contains(x)))
        }
        (CollectionOp::Min, [a, b]) if is(b, a, Ordering::Less)? => b.clone(),
        (CollectionOp::Max, [a, b]) if is(b, a, Ordering::Greater)? => b.clone(),
        (CollectionOp::Min | CollectionOp::Max, [a, _]) => a.clone(),
        (CollectionOp::Abs, [Int(n)]) => Int(n.wrapping_abs()),
        (CollectionOp::Abs, [Float(x)]) => MonValue::float(f64::from_bits(*x).abs()),
        _ => return Err(format!("{op:?} cannot be applied to these values")),
    })
}

fn compare_ordered(
    lhs: &MonValue,
    rhs: &MonValue,
    strings: &StringInterner,
) -> Result<Option<Ordering>, String> {
    match (lhs, rhs) {
        (MonValue::Int(a), MonValue::Int(b)) => Ok(Some(a.cmp(b))),
        (MonValue::Float(a), MonValue::Float(b)) => {
            Ok(f64::from_bits(*a).partial_cmp(&f64::from_bits(*b)))
        }
        (MonValue::Str(a), MonValue::Str(b)) => Ok(Some(strings.get(*a).cmp(strings.get(*b)))),
        (a, b) => Err(format!(
            "invalid ordered comparison between tag {} and tag {}",
            a.tag(),
            b.tag()
        )),
    }
}

fn value_contains_machine_or_foreign(val: &MonValue) -> bool {
    match val {
        MonValue::Machine(_) | MonValue::Foreign(_) => true,
        MonValue::Seq(arc) | MonValue::Set(arc) | MonValue::Tuple(arc) => {
            arc.iter().any(value_contains_machine_or_foreign)
        }
        MonValue::NamedTuple(arc) => arc.1.iter().any(value_contains_machine_or_foreign),
        MonValue::Map(arc) => arc.iter().any(|(k, v)| {
            value_contains_machine_or_foreign(k) || value_contains_machine_or_foreign(v)
        }),
        _ => false,
    }
}

fn format_p_string(
    template: &str,
    args: &[MonValue],
    strings: &StringInterner,
    code: &Code,
) -> Result<String, String> {
    let mut out = String::with_capacity(template.len());
    let mut chars = template.chars().peekable();

    while let Some(ch) = chars.next() {
        match ch {
            '{' => {
                if chars.peek() == Some(&'{') {
                    chars.next();
                    out.push('{');
                    continue;
                }
                let mut placeholder = String::new();
                let mut closed = false;
                for c in chars.by_ref() {
                    if c == '}' {
                        closed = true;
                        break;
                    }
                    placeholder.push(c);
                }
                if !closed {
                    return Err(format!("unterminated '{{' in format string '{template}'"));
                }
                let idx_str = placeholder.split(':').next().unwrap_or("").trim();
                let idx: usize = idx_str.parse().map_err(|_| {
                    format!("invalid placeholder '{{{placeholder}}}' in format string")
                })?;
                let val = args.get(idx).ok_or_else(|| {
                    format!(
                        "format placeholder index {idx} out of range for {} arg(s)",
                        args.len()
                    )
                })?;
                out.push_str(&val.format_display(strings, code));
            }
            '}' => {
                if chars.peek() == Some(&'}') {
                    chars.next();
                    out.push('}');
                } else {
                    return Err(format!("unmatched '}}' in format string '{template}'"));
                }
            }
            other => out.push(other),
        }
    }
    Ok(out)
}

fn vm_err_to_string(err: VmError) -> String {
    match err {
        VmError::InvalidOperation(message) => message,
        err => format!("{err:?}"),
    }
}
