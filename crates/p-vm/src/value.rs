//! Compact 16-byte `Value` representation (Contract 4), canonical total ordering,
//! copy-on-write (`Rc::make_mut`) container operations, and [`StringInterner`].
//!
//! Compile-time invariant: `size_of::<Value>() == 16` on 64-bit targets (`<= 16` on `wasm32`).

use std::cmp::Ordering;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

use p_ir::p_sema::ty::PType;
use rustc_hash::FxHashMap;
use smol_str::SmolStr;

use crate::code::Code;
use crate::foreign::ForeignType;
use crate::meta::{MachineInstanceId, VmError};

/// Canonical quiet NaN bit pattern used so float `Eq`/`Hash`/`Ord` are 100% consistent.
pub const CANONICAL_NAN_BITS: u64 = 0x7ff8_0000_0000_0000;

/// Threshold at or below which sorted `Set`/`Map` lookups use linear scan rather than binary search.
pub const LINEAR_SCAN_THRESHOLD: usize = 8;

/// Interned string identifier. `StrId(0)` is always the empty string `""`.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash, Ord, PartialOrd)]
pub struct StrId(pub u32);

/// Well-known [`StrId`] for the empty string `""`.
pub const EMPTY_STR_ID: StrId = StrId(0);

/// Thin-boxed foreign value wrapper (single pointer inside `Value`).
#[derive(Debug)]
pub struct ForeignBox(pub Box<dyn ForeignType>);

impl Clone for ForeignBox {
    fn clone(&self) -> Self {
        Self(self.0.clone_box())
    }
}

impl PartialEq for ForeignBox {
    fn eq(&self, other: &Self) -> bool {
        self.0.eq_dyn(&*other.0)
    }
}

impl Eq for ForeignBox {}

impl Hash for ForeignBox {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.type_name().hash(state);
        self.0.hash_dyn(state);
    }
}

impl PartialOrd for ForeignBox {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for ForeignBox {
    fn cmp(&self, other: &Self) -> Ordering {
        if self == other {
            return Ordering::Equal;
        }
        match self.0.type_name().cmp(other.0.type_name()) {
            Ordering::Equal => {
                let mut lhs_bytes = Vec::new();
                let mut rhs_bytes = Vec::new();
                self.0.encode_canonical(&mut lhs_bytes);
                other.0.encode_canonical(&mut rhs_bytes);
                lhs_bytes.cmp(&rhs_bytes)
            }
            ord => ord,
        }
    }
}

/// Compact 16-byte P runtime value (containers & foreigns stored behind thin `Rc` pointers).
#[derive(Clone, Debug)]
pub enum Value {
    Null,
    Bool(bool),
    Int(i64),
    Float(u64),
    Str(StrId),
    Event(u32),
    Enum(u32, i32),
    Machine(MachineInstanceId),
    Seq(Rc<Vec<Value>>),
    Set(Rc<Vec<Value>>),
    Map(Rc<Vec<(Value, Value)>>),
    Tuple(Rc<Vec<Value>>),
    Foreign(Rc<ForeignBox>),
    NamedTuple(Rc<(u32, Vec<Value>)>),
}

#[cfg(target_pointer_width = "64")]
const _: () = assert!(std::mem::size_of::<Value>() == 16);
const _: () = assert!(std::mem::size_of::<Value>() <= 16);

#[inline]
fn norm_float_bits(bits: u64) -> u64 {
    let f = f64::from_bits(bits);
    if f.is_nan() {
        CANONICAL_NAN_BITS
    } else if f == 0.0 {
        0 // normalizes -0.0 -> +0.0
    } else {
        bits
    }
}

/// Canonical total order over [`Value`] comparing `Value::Str` by UTF-8 content via `strings`
/// (independent of dynamic `StrId` allocation order).
pub fn cmp_values_canonical(a: &Value, b: &Value, strings: &StringInterner) -> Ordering {
    match (a, b) {
        (Value::Null, Value::Null) => Ordering::Equal,
        (Value::Bool(x), Value::Bool(y)) => x.cmp(y),
        (Value::Int(x), Value::Int(y)) => x.cmp(y),
        (Value::Float(x), Value::Float(y)) => {
            let fx = f64::from_bits(norm_float_bits(*x));
            let fy = f64::from_bits(norm_float_bits(*y));
            fx.total_cmp(&fy)
        }
        (Value::Str(x), Value::Str(y)) => {
            if x == y {
                Ordering::Equal
            } else {
                strings.get(*x).cmp(strings.get(*y))
            }
        }
        (Value::Event(x), Value::Event(y)) => x.cmp(y),
        (Value::Enum(ex, vx), Value::Enum(ey, vy)) => ex.cmp(ey).then_with(|| vx.cmp(vy)),
        (Value::Machine(x), Value::Machine(y)) => x.cmp(y),
        (Value::Seq(x), Value::Seq(y))
        | (Value::Set(x), Value::Set(y))
        | (Value::Tuple(x), Value::Tuple(y)) => {
            if Rc::ptr_eq(x, y) {
                Ordering::Equal
            } else {
                cmp_value_slices_canonical(x, y, strings)
            }
        }
        (Value::NamedTuple(x), Value::NamedTuple(y)) => {
            if Rc::ptr_eq(x, y) {
                Ordering::Equal
            } else {
                x.0.cmp(&y.0)
                    .then_with(|| cmp_value_slices_canonical(&x.1, &y.1, strings))
            }
        }
        (Value::Map(x), Value::Map(y)) => {
            if Rc::ptr_eq(x, y) {
                Ordering::Equal
            } else {
                for ((kx, vx), (ky, vy)) in x.iter().zip(y.iter()) {
                    let ord = cmp_values_canonical(kx, ky, strings)
                        .then_with(|| cmp_values_canonical(vx, vy, strings));
                    if ord != Ordering::Equal {
                        return ord;
                    }
                }
                x.len().cmp(&y.len())
            }
        }
        (Value::Foreign(x), Value::Foreign(y)) => {
            if Rc::ptr_eq(x, y) {
                Ordering::Equal
            } else {
                x.cmp(y)
            }
        }
        _ => a.tag().cmp(&b.tag()),
    }
}

fn cmp_value_slices_canonical(a: &[Value], b: &[Value], strings: &StringInterner) -> Ordering {
    for (x, y) in a.iter().zip(b.iter()) {
        let ord = cmp_values_canonical(x, y, strings);
        if ord != Ordering::Equal {
            return ord;
        }
    }
    a.len().cmp(&b.len())
}

impl Value {
    /// Canonicalizes an `f64` into deterministic `u64` bits (`-0.0 -> +0.0`, NaN -> canonical qNaN).
    #[inline]
    pub fn canonical_f64_bits(f: f64) -> u64 {
        if f.is_nan() {
            CANONICAL_NAN_BITS
        } else if f == 0.0 {
            0.0_f64.to_bits()
        } else {
            f.to_bits()
        }
    }

    /// Constructs a canonicalized `Value::Float`.
    #[inline]
    pub fn float(f: f64) -> Self {
        Self::Float(Self::canonical_f64_bits(f))
    }

    /// Constructs an empty `Value::Seq`.
    #[inline]
    pub fn empty_seq() -> Self {
        Self::Seq(Rc::new(Vec::new()))
    }

    /// Constructs a `Value::Seq` from elements.
    #[inline]
    pub fn seq(elems: Vec<Value>) -> Self {
        Self::Seq(Rc::new(elems))
    }

    /// Constructs an empty `Value::Set`.
    #[inline]
    pub fn empty_set() -> Self {
        Self::Set(Rc::new(Vec::new()))
    }

    /// Constructs a sorted, deduplicated `Value::Set` from an iterator (raw `Ord`).
    pub fn set_from_iter(iter: impl IntoIterator<Item = Value>) -> Self {
        let mut v: Vec<Value> = iter.into_iter().collect();
        v.sort();
        v.dedup();
        Self::Set(Rc::new(v))
    }

    /// Constructs a canonically UTF-8-ordered, deduplicated `Value::Set` using `strings`.
    pub fn set_from_iter_with(
        iter: impl IntoIterator<Item = Value>,
        strings: &StringInterner,
    ) -> Self {
        let mut v: Vec<Value> = iter.into_iter().collect();
        v.sort_by(|a, b| cmp_values_canonical(a, b, strings));
        v.dedup_by(|a, b| cmp_values_canonical(a, b, strings) == Ordering::Equal);
        Self::Set(Rc::new(v))
    }

    /// Constructs an empty `Value::Map`.
    #[inline]
    pub fn empty_map() -> Self {
        Self::Map(Rc::new(Vec::new()))
    }

    /// Constructs a sorted `Value::Map` from key-value pairs (last write wins on duplicates).
    pub fn map_from_iter(iter: impl IntoIterator<Item = (Value, Value)>) -> Self {
        let mut map = Self::empty_map();
        for (k, v) in iter {
            let _ = map.map_insert_or_update(k, v);
        }
        map
    }

    /// Constructs a canonically UTF-8-ordered `Value::Map` from key-value pairs using `strings`.
    pub fn map_from_iter_with(
        iter: impl IntoIterator<Item = (Value, Value)>,
        strings: &StringInterner,
    ) -> Self {
        let mut map = Self::empty_map();
        for (k, v) in iter {
            let _ = map.map_insert_or_update_with(k, v, strings);
        }
        map
    }

    /// Constructs a positional `Value::Tuple`.
    #[inline]
    pub fn tuple(elems: Vec<Value>) -> Self {
        Self::Tuple(Rc::new(elems))
    }

    /// Constructs a schema-tagged `Value::NamedTuple`.
    #[inline]
    pub fn named_tuple(schema: u32, elems: Vec<Value>) -> Self {
        Self::NamedTuple(Rc::new((schema, elems)))
    }

    /// Recursively canonicalizes all nested `Value::Set` and `Value::Map` ordering under
    /// UTF-8 content order via `strings`.
    pub fn canonicalize_containers(&mut self, strings: &StringInterner) {
        match self {
            Value::Seq(rc) | Value::Tuple(rc) => {
                if rc.iter().any(value_has_set_or_map) {
                    for elem in Rc::make_mut(rc) {
                        elem.canonicalize_containers(strings);
                    }
                }
            }
            Value::NamedTuple(rc) => {
                if rc.1.iter().any(value_has_set_or_map) {
                    for elem in &mut Rc::make_mut(rc).1 {
                        elem.canonicalize_containers(strings);
                    }
                }
            }
            Value::Set(rc) => {
                let elems = Rc::make_mut(rc);
                for elem in elems.iter_mut() {
                    elem.canonicalize_containers(strings);
                }
                elems.sort_by(|a, b| cmp_values_canonical(a, b, strings));
                elems.dedup_by(|a, b| cmp_values_canonical(a, b, strings) == Ordering::Equal);
            }
            Value::Map(rc) => {
                let pairs = Rc::make_mut(rc);
                for (k, v) in pairs.iter_mut() {
                    k.canonicalize_containers(strings);
                    v.canonicalize_containers(strings);
                }
                pairs.sort_by(|(ka, _), (kb, _)| cmp_values_canonical(ka, kb, strings));
            }
            _ => {}
        }
    }

    /// Stable discriminant tag used for canonical ordering and hashing.
    #[inline]
    pub fn tag(&self) -> u8 {
        match self {
            Value::Null => 0,
            Value::Bool(_) => 1,
            Value::Int(_) => 2,
            Value::Float(_) => 3,
            Value::Str(_) => 4,
            Value::Event(_) => 5,
            Value::Enum(_, _) => 6,
            Value::Machine(_) => 7,
            Value::Seq(_) => 8,
            Value::Set(_) => 9,
            Value::Map(_) => 10,
            Value::Tuple(_) => 11,
            Value::Foreign(_) => 12,
            Value::NamedTuple(_) => 13,
        }
    }

    /// Computes P's default runtime value for `ty`.
    pub fn default_for_type(ty: &PType, code: &Code) -> Value {
        match ty {
            PType::Bool => Value::Bool(false),
            PType::Int => Value::Int(0),
            PType::Float => Value::float(0.0),
            PType::String => Value::Str(EMPTY_STR_ID),
            PType::Enum(eid) => {
                let default_val = code
                    .enums
                    .get(eid.0 as usize)
                    .map(|e| e.default_value)
                    .unwrap_or(0);
                Value::Enum(eid.0, default_val)
            }
            PType::Seq(_) => Value::empty_seq(),
            PType::Set(_) => Value::empty_set(),
            PType::Map(_, _) => Value::empty_map(),
            PType::Tuple(elems) => Value::tuple(
                elems
                    .iter()
                    .map(|t| Value::default_for_type(t, code))
                    .collect(),
            ),
            PType::NamedTuple(fields) => {
                let elems = fields
                    .iter()
                    .map(|(_, t)| Value::default_for_type(t, code))
                    .collect();
                if let Some(schema) = code.named_tuple_schema_for_fields(fields) {
                    Value::named_tuple(schema, elems)
                } else {
                    Value::tuple(elems)
                }
            }
            PType::Null
            | PType::Any
            | PType::Event
            | PType::Machine
            | PType::Data
            | PType::NamedMachine(_)
            | PType::Interface(_)
            | PType::EventSet(_)
            | PType::Foreign(_)
            | PType::Option(_)
            | PType::EventInstance(_)
            | PType::Error => Value::Null,
        }
    }

    // ---- Scalar accessors ----

    #[inline]
    pub fn as_bool(&self) -> Result<bool, VmError> {
        match self {
            Value::Bool(b) => Ok(*b),
            other => Err(VmError::InvalidOperation(format!(
                "expected bool value, found {:?}",
                other.tag()
            ))),
        }
    }

    #[inline]
    pub fn as_i64(&self) -> Result<i64, VmError> {
        match self {
            Value::Int(i) => Ok(*i),
            other => Err(VmError::InvalidOperation(format!(
                "expected int value, found {:?}",
                other.tag()
            ))),
        }
    }

    #[inline]
    pub fn as_f64(&self) -> Result<f64, VmError> {
        match self {
            Value::Float(bits) => Ok(f64::from_bits(norm_float_bits(*bits))),
            other => Err(VmError::InvalidOperation(format!(
                "expected float value, found {:?}",
                other.tag()
            ))),
        }
    }

    #[inline]
    pub fn as_str_id(&self) -> Result<StrId, VmError> {
        match self {
            Value::Str(id) => Ok(*id),
            other => Err(VmError::InvalidOperation(format!(
                "expected string value, found {:?}",
                other.tag()
            ))),
        }
    }

    #[inline]
    pub fn as_event(&self) -> Result<u32, VmError> {
        match self {
            Value::Event(id) => Ok(*id),
            other => Err(VmError::InvalidOperation(format!(
                "expected event value, found {:?}",
                other.tag()
            ))),
        }
    }

    #[inline]
    pub fn as_machine(&self) -> Result<MachineInstanceId, VmError> {
        match self {
            Value::Machine(id) => Ok(*id),
            other => Err(VmError::InvalidOperation(format!(
                "expected machine value, found {:?}",
                other.tag()
            ))),
        }
    }

    // ---- Seq CoW helpers ----

    pub fn seq_get(&self, idx: i64) -> Result<&Value, VmError> {
        let Value::Seq(rc) = self else {
            return Err(VmError::InvalidOperation("expected seq".into()));
        };
        let u = checked_index(idx, rc.len(), "seq")?;
        Ok(&rc[u])
    }

    pub fn seq_set(&mut self, idx: i64, val: Value) -> Result<(), VmError> {
        let Value::Seq(rc) = self else {
            return Err(VmError::InvalidOperation("expected seq".into()));
        };
        let u = checked_index(idx, rc.len(), "seq")?;
        Rc::make_mut(rc)[u] = val;
        Ok(())
    }

    pub fn seq_insert(&mut self, idx: i64, val: Value) -> Result<(), VmError> {
        let Value::Seq(rc) = self else {
            return Err(VmError::InvalidOperation("expected seq".into()));
        };
        let Ok(u) = usize::try_from(idx) else {
            return Err(VmError::InvalidOperation(format!(
                "seq insert index {idx} out of bounds for len {}",
                rc.len()
            )));
        };
        if u > rc.len() {
            return Err(VmError::InvalidOperation(format!(
                "seq insert index {idx} out of bounds for len {}",
                rc.len()
            )));
        }
        Rc::make_mut(rc).insert(u, val);
        Ok(())
    }

    pub fn seq_remove(&mut self, idx: i64) -> Result<Value, VmError> {
        let Value::Seq(rc) = self else {
            return Err(VmError::InvalidOperation("expected seq".into()));
        };
        let u = checked_index(idx, rc.len(), "seq")?;
        Ok(Rc::make_mut(rc).remove(u))
    }

    pub fn seq_contains(&self, val: &Value) -> Result<bool, VmError> {
        let Value::Seq(rc) = self else {
            return Err(VmError::InvalidOperation("expected seq".into()));
        };
        Ok(rc.contains(val))
    }

    pub fn seq_len(&self) -> Result<usize, VmError> {
        let Value::Seq(rc) = self else {
            return Err(VmError::InvalidOperation("expected seq".into()));
        };
        Ok(rc.len())
    }

    // ---- Set CoW helpers (sorted/deduplicated; linear scan <= 8, binary search > 8) ----

    pub fn set_add(&mut self, val: Value) -> Result<(), VmError> {
        let Value::Set(rc) = self else {
            return Err(VmError::InvalidOperation("expected set".into()));
        };
        if rc.last().is_none_or(|last| *last < val) {
            Rc::make_mut(rc).push(val);
            return Ok(());
        }
        if let Err(pos) = find_in_sorted_set(rc, &val) {
            Rc::make_mut(rc).insert(pos, val);
        }
        Ok(())
    }

    /// Canonical UTF-8-ordered set insertion (`strings` resolves `Value::Str` by content).
    pub fn set_add_with(&mut self, val: Value, strings: &StringInterner) -> Result<(), VmError> {
        let Value::Set(rc) = self else {
            return Err(VmError::InvalidOperation("expected set".into()));
        };
        if rc
            .last()
            .is_none_or(|last| cmp_values_canonical(last, &val, strings) == Ordering::Less)
        {
            Rc::make_mut(rc).push(val);
            return Ok(());
        }
        if let Err(pos) = find_in_sorted_set_with(rc, &val, strings) {
            Rc::make_mut(rc).insert(pos, val);
        }
        Ok(())
    }

    pub fn set_remove(&mut self, val: &Value) -> Result<bool, VmError> {
        let Value::Set(rc) = self else {
            return Err(VmError::InvalidOperation("expected set".into()));
        };
        if let Ok(pos) = find_in_sorted_set(rc, val) {
            Rc::make_mut(rc).remove(pos);
            Ok(true)
        } else {
            Ok(false)
        }
    }

    /// Canonical UTF-8-ordered set removal (`strings` resolves `Value::Str` by content).
    pub fn set_remove_with(
        &mut self,
        val: &Value,
        strings: &StringInterner,
    ) -> Result<bool, VmError> {
        let Value::Set(rc) = self else {
            return Err(VmError::InvalidOperation("expected set".into()));
        };
        if let Ok(pos) = find_in_sorted_set_with(rc, val, strings) {
            Rc::make_mut(rc).remove(pos);
            Ok(true)
        } else {
            Ok(false)
        }
    }

    pub fn set_contains(&self, val: &Value) -> Result<bool, VmError> {
        let Value::Set(rc) = self else {
            return Err(VmError::InvalidOperation("expected set".into()));
        };
        Ok(find_in_sorted_set(rc, val).is_ok())
    }

    /// Canonical UTF-8-ordered set membership (`strings` resolves `Value::Str` by content).
    pub fn set_contains_with(
        &self,
        val: &Value,
        strings: &StringInterner,
    ) -> Result<bool, VmError> {
        let Value::Set(rc) = self else {
            return Err(VmError::InvalidOperation("expected set".into()));
        };
        Ok(find_in_sorted_set_with(rc, val, strings).is_ok())
    }

    pub fn set_len(&self) -> Result<usize, VmError> {
        let Value::Set(rc) = self else {
            return Err(VmError::InvalidOperation("expected set".into()));
        };
        Ok(rc.len())
    }

    pub fn set_get(&self, idx: i64) -> Result<&Value, VmError> {
        let Value::Set(rc) = self else {
            return Err(VmError::InvalidOperation("expected set".into()));
        };
        let u = checked_index(idx, rc.len(), "set")?;
        Ok(&rc[u])
    }

    // ---- Map CoW helpers (sorted by key; linear scan <= 8, binary search > 8) ----

    pub fn map_get(&self, key: &Value) -> Result<&Value, VmError> {
        let Value::Map(rc) = self else {
            return Err(VmError::InvalidOperation("expected map".into()));
        };
        match find_in_sorted_map(rc, key) {
            Ok(pos) => Ok(&rc[pos].1),
            Err(_) => Err(VmError::InvalidOperation("key not found in map".into())),
        }
    }

    /// Canonical UTF-8-ordered map lookup (`strings` resolves `Value::Str` by content).
    pub fn map_get_with(&self, key: &Value, strings: &StringInterner) -> Result<&Value, VmError> {
        let Value::Map(rc) = self else {
            return Err(VmError::InvalidOperation("expected map".into()));
        };
        match find_in_sorted_map_with(rc, key, strings) {
            Ok(pos) => Ok(&rc[pos].1),
            Err(_) => Err(VmError::InvalidOperation("key not found in map".into())),
        }
    }

    /// Inserts `(key, val)` or updates the existing value if `key` is already present (`m[k] = v`).
    pub fn map_insert_or_update(&mut self, key: Value, val: Value) -> Result<(), VmError> {
        let Value::Map(rc) = self else {
            return Err(VmError::InvalidOperation("expected map".into()));
        };
        if rc.last().is_none_or(|(last_k, _)| *last_k < key) {
            Rc::make_mut(rc).push((key, val));
            return Ok(());
        }
        match find_in_sorted_map(rc, &key) {
            Ok(pos) => Rc::make_mut(rc)[pos].1 = val,
            Err(pos) => Rc::make_mut(rc).insert(pos, (key, val)),
        }
        Ok(())
    }

    /// Canonical UTF-8-ordered map upsert (`m[k] = v`).
    pub fn map_insert_or_update_with(
        &mut self,
        key: Value,
        val: Value,
        strings: &StringInterner,
    ) -> Result<(), VmError> {
        let Value::Map(rc) = self else {
            return Err(VmError::InvalidOperation("expected map".into()));
        };
        if rc
            .last()
            .is_none_or(|(last_k, _)| cmp_values_canonical(last_k, &key, strings) == Ordering::Less)
        {
            Rc::make_mut(rc).push((key, val));
            return Ok(());
        }
        match find_in_sorted_map_with(rc, &key, strings) {
            Ok(pos) => Rc::make_mut(rc)[pos].1 = val,
            Err(pos) => Rc::make_mut(rc).insert(pos, (key, val)),
        }
        Ok(())
    }

    /// Inserts `(key, val)` strictly, returning an error if `key` already exists (`m += (k, v)`).
    pub fn map_insert_new(&mut self, key: Value, val: Value) -> Result<(), VmError> {
        let Value::Map(rc) = self else {
            return Err(VmError::InvalidOperation("expected map".into()));
        };
        if rc.last().is_none_or(|(last_k, _)| *last_k < key) {
            Rc::make_mut(rc).push((key, val));
            return Ok(());
        }
        match find_in_sorted_map(rc, &key) {
            Ok(_) => Err(VmError::InvalidOperation(
                "duplicate key inserted into map".into(),
            )),
            Err(pos) => {
                Rc::make_mut(rc).insert(pos, (key, val));
                Ok(())
            }
        }
    }

    /// Canonical UTF-8-ordered strict map insert (`m += (k, v)`).
    pub fn map_insert_new_with(
        &mut self,
        key: Value,
        val: Value,
        strings: &StringInterner,
    ) -> Result<(), VmError> {
        let Value::Map(rc) = self else {
            return Err(VmError::InvalidOperation("expected map".into()));
        };
        if rc
            .last()
            .is_none_or(|(last_k, _)| cmp_values_canonical(last_k, &key, strings) == Ordering::Less)
        {
            Rc::make_mut(rc).push((key, val));
            return Ok(());
        }
        match find_in_sorted_map_with(rc, &key, strings) {
            Ok(_) => Err(VmError::InvalidOperation(
                "duplicate key inserted into map".into(),
            )),
            Err(pos) => {
                Rc::make_mut(rc).insert(pos, (key, val));
                Ok(())
            }
        }
    }

    pub fn map_remove(&mut self, key: &Value) -> Result<bool, VmError> {
        let Value::Map(rc) = self else {
            return Err(VmError::InvalidOperation("expected map".into()));
        };
        if let Ok(pos) = find_in_sorted_map(rc, key) {
            Rc::make_mut(rc).remove(pos);
            Ok(true)
        } else {
            Ok(false)
        }
    }

    /// Canonical UTF-8-ordered map removal (`m -= k`).
    pub fn map_remove_with(
        &mut self,
        key: &Value,
        strings: &StringInterner,
    ) -> Result<bool, VmError> {
        let Value::Map(rc) = self else {
            return Err(VmError::InvalidOperation("expected map".into()));
        };
        if let Ok(pos) = find_in_sorted_map_with(rc, key, strings) {
            Rc::make_mut(rc).remove(pos);
            Ok(true)
        } else {
            Ok(false)
        }
    }

    pub fn map_contains_key(&self, key: &Value) -> Result<bool, VmError> {
        let Value::Map(rc) = self else {
            return Err(VmError::InvalidOperation("expected map".into()));
        };
        Ok(find_in_sorted_map(rc, key).is_ok())
    }

    /// Canonical UTF-8-ordered map key membership (`k in m`).
    pub fn map_contains_key_with(
        &self,
        key: &Value,
        strings: &StringInterner,
    ) -> Result<bool, VmError> {
        let Value::Map(rc) = self else {
            return Err(VmError::InvalidOperation("expected map".into()));
        };
        Ok(find_in_sorted_map_with(rc, key, strings).is_ok())
    }

    /// Returns a `Value::Seq` containing all keys of the map in canonical sorted order.
    pub fn map_keys(&self) -> Result<Value, VmError> {
        let Value::Map(rc) = self else {
            return Err(VmError::InvalidOperation("expected map".into()));
        };
        Ok(Value::seq(rc.iter().map(|(k, _)| k.clone()).collect()))
    }

    /// Returns a `Value::Seq` containing all values of the map in canonical key order.
    pub fn map_values(&self) -> Result<Value, VmError> {
        let Value::Map(rc) = self else {
            return Err(VmError::InvalidOperation("expected map".into()));
        };
        Ok(Value::seq(rc.iter().map(|(_, v)| v.clone()).collect()))
    }

    pub fn map_len(&self) -> Result<usize, VmError> {
        let Value::Map(rc) = self else {
            return Err(VmError::InvalidOperation("expected map".into()));
        };
        Ok(rc.len())
    }

    // ---- Tuple CoW helpers (supports both positional Tuple and schema-tagged NamedTuple) ----

    pub fn tuple_get(&self, idx: usize) -> Result<&Value, VmError> {
        let slice: &[Value] = match self {
            Value::Tuple(rc) => rc.as_slice(),
            Value::NamedTuple(rc) => rc.1.as_slice(),
            _ => return Err(VmError::InvalidOperation("expected tuple".into())),
        };
        slice.get(idx).ok_or_else(|| {
            VmError::InvalidOperation(format!(
                "tuple index {idx} out of bounds for arity {}",
                slice.len()
            ))
        })
    }

    pub fn tuple_set(&mut self, idx: usize, val: Value) -> Result<(), VmError> {
        match self {
            Value::Tuple(rc) => {
                if idx >= rc.len() {
                    return Err(VmError::InvalidOperation(format!(
                        "tuple index {idx} out of bounds for arity {}",
                        rc.len()
                    )));
                }
                Rc::make_mut(rc)[idx] = val;
                Ok(())
            }
            Value::NamedTuple(rc) => {
                if idx >= rc.1.len() {
                    return Err(VmError::InvalidOperation(format!(
                        "tuple index {idx} out of bounds for arity {}",
                        rc.1.len()
                    )));
                }
                Rc::make_mut(rc).1[idx] = val;
                Ok(())
            }
            _ => Err(VmError::InvalidOperation("expected tuple".into())),
        }
    }

    pub fn tuple_len(&self) -> Result<usize, VmError> {
        match self {
            Value::Tuple(rc) => Ok(rc.len()),
            Value::NamedTuple(rc) => Ok(rc.1.len()),
            _ => Err(VmError::InvalidOperation("expected tuple".into())),
        }
    }

    // ---- Polymorphic container helpers ----

    /// Returns the element count of a `Seq`, `Set`, or `Map` (`sizeof(coll)`).
    pub fn container_len(&self) -> Result<usize, VmError> {
        match self {
            Value::Seq(rc) | Value::Set(rc) => Ok(rc.len()),
            Value::Map(rc) => Ok(rc.len()),
            _ => Err(VmError::InvalidOperation(
                "sizeof requires seq, set, or map".into(),
            )),
        }
    }

    /// Evaluates P's `elem in coll` operator across `Seq`, `Set`, and `Map`.
    pub fn container_contains(&self, elem: &Value) -> Result<bool, VmError> {
        match self {
            Value::Seq(_) => self.seq_contains(elem),
            Value::Set(_) => self.set_contains(elem),
            Value::Map(_) => self.map_contains_key(elem),
            _ => Err(VmError::InvalidOperation(
                "'in' requires seq, set, or map".into(),
            )),
        }
    }

    /// Canonical UTF-8-ordered `elem in coll` across `Seq`, `Set`, and `Map`.
    pub fn container_contains_with(
        &self,
        elem: &Value,
        strings: &StringInterner,
    ) -> Result<bool, VmError> {
        match self {
            Value::Seq(_) => self.seq_contains(elem),
            Value::Set(_) => self.set_contains_with(elem, strings),
            Value::Map(_) => self.map_contains_key_with(elem, strings),
            _ => Err(VmError::InvalidOperation(
                "'in' requires seq, set, or map".into(),
            )),
        }
    }

    /// Evaluates P's `coll[idx]` index read across `Seq`, `Set`, and `Map`.
    pub fn index_get(&self, idx: &Value) -> Result<Value, VmError> {
        match self {
            Value::Seq(_) => Ok(self.seq_get(idx.as_i64()?)?.clone()),
            Value::Set(_) => Ok(self.set_get(idx.as_i64()?)?.clone()),
            Value::Map(_) => Ok(self.map_get(idx)?.clone()),
            _ => Err(VmError::InvalidOperation(
                "indexing requires seq, set, or map".into(),
            )),
        }
    }

    /// Canonical UTF-8-ordered `coll[idx]` index read across `Seq`, `Set`, and `Map`.
    pub fn index_get_with(&self, idx: &Value, strings: &StringInterner) -> Result<Value, VmError> {
        match self {
            Value::Seq(_) => Ok(self.seq_get(idx.as_i64()?)?.clone()),
            Value::Set(_) => Ok(self.set_get(idx.as_i64()?)?.clone()),
            Value::Map(_) => Ok(self.map_get_with(idx, strings)?.clone()),
            _ => Err(VmError::InvalidOperation(
                "indexing requires seq, set, or map".into(),
            )),
        }
    }

    /// Evaluates P's `coll[idx] = val` index write across `Seq` and `Map`.
    pub fn index_set(&mut self, idx: Value, val: Value) -> Result<(), VmError> {
        match self {
            Value::Seq(_) => self.seq_set(idx.as_i64()?, val),
            Value::Map(_) => self.map_insert_or_update(idx, val),
            _ => Err(VmError::InvalidOperation(
                "index assignment requires seq or map".into(),
            )),
        }
    }

    /// Canonical UTF-8-ordered `coll[idx] = val` index write across `Seq` and `Map`.
    pub fn index_set_with(
        &mut self,
        idx: Value,
        val: Value,
        strings: &StringInterner,
    ) -> Result<(), VmError> {
        match self {
            Value::Seq(_) => self.seq_set(idx.as_i64()?, val),
            Value::Map(_) => self.map_insert_or_update_with(idx, val, strings),
            _ => Err(VmError::InvalidOperation(
                "index assignment requires seq or map".into(),
            )),
        }
    }

    /// Evaluates P's `coll -= key_or_idx` across `Seq`, `Set`, and `Map`.
    pub fn container_remove(&mut self, key: &Value) -> Result<(), VmError> {
        match self {
            Value::Seq(_) => {
                self.seq_remove(key.as_i64()?)?;
                Ok(())
            }
            Value::Set(_) => {
                self.set_remove(key)?;
                Ok(())
            }
            Value::Map(_) => {
                self.map_remove(key)?;
                Ok(())
            }
            _ => Err(VmError::InvalidOperation(
                "remove '-=' requires seq, set, or map".into(),
            )),
        }
    }

    /// Canonical UTF-8-ordered `coll -= key_or_idx` across `Seq`, `Set`, and `Map`.
    pub fn container_remove_with(
        &mut self,
        key: &Value,
        strings: &StringInterner,
    ) -> Result<(), VmError> {
        match self {
            Value::Seq(_) => {
                self.seq_remove(key.as_i64()?)?;
                Ok(())
            }
            Value::Set(_) => {
                self.set_remove_with(key, strings)?;
                Ok(())
            }
            Value::Map(_) => {
                self.map_remove_with(key, strings)?;
                Ok(())
            }
            _ => Err(VmError::InvalidOperation(
                "remove '-=' requires seq, set, or map".into(),
            )),
        }
    }

    /// Formats a runtime value for P `format(...)`, `print`, and trace rendering.
    pub fn format_display(&self, interner: &StringInterner, code: &Code) -> String {
        match self {
            Value::Null => "null".to_string(),
            Value::Bool(b) => b.to_string(),
            Value::Int(i) => i.to_string(),
            Value::Float(bits) => f64::from_bits(norm_float_bits(*bits)).to_string(),
            Value::Str(id) => interner.get(*id).to_string(),
            Value::Event(id) => code.event_name(*id).to_string(),
            Value::Enum(eid, val) => code
                .enums
                .get(*eid as usize)
                .and_then(|e| e.element_name(*val))
                .map(str::to_string)
                .unwrap_or_else(|| val.to_string()),
            Value::Machine(mid) => format!("machine({})", mid.0),
            Value::Seq(rc) => {
                let items: Vec<String> = rc
                    .iter()
                    .map(|v| v.format_display(interner, code))
                    .collect();
                format!("[{}]", items.join(", "))
            }
            Value::Set(rc) => {
                let items: Vec<String> = rc
                    .iter()
                    .map(|v| v.format_display(interner, code))
                    .collect();
                format!("{{{}}}", items.join(", "))
            }
            Value::Map(rc) => {
                let items: Vec<String> = rc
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
            Value::Tuple(rc) => {
                let items: Vec<String> = rc
                    .iter()
                    .map(|v| v.format_display(interner, code))
                    .collect();
                format!("({})", items.join(", "))
            }
            Value::NamedTuple(rc) => {
                if let Some(schema) = code.named_tuple_schemas.get(rc.0 as usize)
                    && schema.len() == rc.1.len()
                {
                    let items: Vec<String> = schema
                        .iter()
                        .zip(rc.1.iter())
                        .map(|(&sid, v)| {
                            format!(
                                "{} = {}",
                                interner.get(sid),
                                v.format_display(interner, code)
                            )
                        })
                        .collect();
                    format!("({})", items.join(", "))
                } else {
                    let items: Vec<String> =
                        rc.1.iter()
                            .map(|v| v.format_display(interner, code))
                            .collect();
                    format!("({})", items.join(", "))
                }
            }
            Value::Foreign(fb) => format!("{:?}", fb.0),
        }
    }
}

fn value_has_set_or_map(v: &Value) -> bool {
    match v {
        Value::Set(_) | Value::Map(_) => true,
        Value::Seq(rc) | Value::Tuple(rc) => rc.iter().any(value_has_set_or_map),
        Value::NamedTuple(rc) => rc.1.iter().any(value_has_set_or_map),
        _ => false,
    }
}

impl PartialEq for Value {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Value::Null, Value::Null) => true,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Int(a), Value::Int(b)) => a == b,
            (Value::Float(a), Value::Float(b)) => norm_float_bits(*a) == norm_float_bits(*b),
            (Value::Str(a), Value::Str(b)) => a == b,
            (Value::Event(a), Value::Event(b)) => a == b,
            (Value::Enum(ea, va), Value::Enum(eb, vb)) => ea == eb && va == vb,
            (Value::Machine(a), Value::Machine(b)) => a == b,
            (Value::Seq(a), Value::Seq(b)) => Rc::ptr_eq(a, b) || a == b,
            (Value::Set(a), Value::Set(b)) => Rc::ptr_eq(a, b) || a == b,
            (Value::Map(a), Value::Map(b)) => Rc::ptr_eq(a, b) || a == b,
            (Value::Tuple(a), Value::Tuple(b)) => Rc::ptr_eq(a, b) || a == b,
            (Value::NamedTuple(a), Value::NamedTuple(b)) => Rc::ptr_eq(a, b) || a == b,
            (Value::Foreign(a), Value::Foreign(b)) => Rc::ptr_eq(a, b) || a == b,
            _ => false,
        }
    }
}

impl Eq for Value {}

impl Hash for Value {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.tag().hash(state);
        match self {
            Value::Null => {}
            Value::Bool(b) => b.hash(state),
            Value::Int(i) => i.hash(state),
            Value::Float(bits) => norm_float_bits(*bits).hash(state),
            Value::Str(id) => id.hash(state),
            Value::Event(id) => id.hash(state),
            Value::Enum(eid, v) => {
                eid.hash(state);
                v.hash(state);
            }
            Value::Machine(id) => id.hash(state),
            Value::Seq(rc) | Value::Set(rc) | Value::Tuple(rc) => rc.hash(state),
            Value::NamedTuple(rc) => rc.hash(state),
            Value::Map(rc) => rc.hash(state),
            Value::Foreign(rc) => rc.hash(state),
        }
    }
}

impl PartialOrd for Value {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Value {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Value::Null, Value::Null) => Ordering::Equal,
            (Value::Bool(a), Value::Bool(b)) => a.cmp(b),
            (Value::Int(a), Value::Int(b)) => a.cmp(b),
            (Value::Float(a), Value::Float(b)) => {
                let fa = f64::from_bits(norm_float_bits(*a));
                let fb = f64::from_bits(norm_float_bits(*b));
                fa.total_cmp(&fb)
            }
            (Value::Str(a), Value::Str(b)) => a.cmp(b),
            (Value::Event(a), Value::Event(b)) => a.cmp(b),
            (Value::Enum(ea, va), Value::Enum(eb, vb)) => ea.cmp(eb).then_with(|| va.cmp(vb)),
            (Value::Machine(a), Value::Machine(b)) => a.cmp(b),
            (Value::Seq(a), Value::Seq(b))
            | (Value::Set(a), Value::Set(b))
            | (Value::Tuple(a), Value::Tuple(b)) => {
                if Rc::ptr_eq(a, b) {
                    Ordering::Equal
                } else {
                    a.cmp(b)
                }
            }
            (Value::NamedTuple(a), Value::NamedTuple(b)) => {
                if Rc::ptr_eq(a, b) {
                    Ordering::Equal
                } else {
                    a.cmp(b)
                }
            }
            (Value::Map(a), Value::Map(b)) => {
                if Rc::ptr_eq(a, b) {
                    Ordering::Equal
                } else {
                    a.cmp(b)
                }
            }
            (Value::Foreign(a), Value::Foreign(b)) => {
                if Rc::ptr_eq(a, b) {
                    Ordering::Equal
                } else {
                    a.cmp(b)
                }
            }
            _ => self.tag().cmp(&other.tag()),
        }
    }
}

#[inline]
fn checked_index(idx: i64, len: usize, kind: &str) -> Result<usize, VmError> {
    match usize::try_from(idx) {
        Ok(u) if u < len => Ok(u),
        _ => Err(VmError::InvalidOperation(format!(
            "{kind} index {idx} out of bounds for len {len}"
        ))),
    }
}

#[inline]
fn find_in_sorted_set(slice: &[Value], key: &Value) -> Result<usize, usize> {
    if slice.len() <= LINEAR_SCAN_THRESHOLD {
        for (i, item) in slice.iter().enumerate() {
            match item.cmp(key) {
                Ordering::Equal => return Ok(i),
                Ordering::Greater => return Err(i),
                Ordering::Less => {}
            }
        }
        Err(slice.len())
    } else {
        slice.binary_search(key)
    }
}

#[inline]
fn find_in_sorted_set_with(
    slice: &[Value],
    key: &Value,
    strings: &StringInterner,
) -> Result<usize, usize> {
    if slice.len() <= LINEAR_SCAN_THRESHOLD {
        for (i, item) in slice.iter().enumerate() {
            match cmp_values_canonical(item, key, strings) {
                Ordering::Equal => return Ok(i),
                Ordering::Greater => return Err(i),
                Ordering::Less => {}
            }
        }
        Err(slice.len())
    } else {
        slice.binary_search_by(|item| cmp_values_canonical(item, key, strings))
    }
}

#[inline]
fn find_in_sorted_map(slice: &[(Value, Value)], key: &Value) -> Result<usize, usize> {
    if slice.len() <= LINEAR_SCAN_THRESHOLD {
        for (i, (k, _)) in slice.iter().enumerate() {
            match k.cmp(key) {
                Ordering::Equal => return Ok(i),
                Ordering::Greater => return Err(i),
                Ordering::Less => {}
            }
        }
        Err(slice.len())
    } else {
        slice.binary_search_by(|(k, _)| k.cmp(key))
    }
}

#[inline]
fn find_in_sorted_map_with(
    slice: &[(Value, Value)],
    key: &Value,
    strings: &StringInterner,
) -> Result<usize, usize> {
    if slice.len() <= LINEAR_SCAN_THRESHOLD {
        for (i, (k, _)) in slice.iter().enumerate() {
            match cmp_values_canonical(k, key, strings) {
                Ordering::Equal => return Ok(i),
                Ordering::Greater => return Err(i),
                Ordering::Less => {}
            }
        }
        Err(slice.len())
    } else {
        slice.binary_search_by(|(k, _)| cmp_values_canonical(k, key, strings))
    }
}

/// Bidirectional string interner mapping strings <-> compact [`StrId`].
///
/// `StrId(0)` is always reserved for `""` ([`EMPTY_STR_ID`]).
/// Used at compile time to build `Code::strings`, and at runtime to intern dynamically
/// formatted or concatenated strings while keeping all compile-time `StrId`s valid.
#[derive(Clone, Debug)]
pub struct StringInterner {
    strings: Vec<SmolStr>,
    index: FxHashMap<SmolStr, StrId>,
}

impl Default for StringInterner {
    fn default() -> Self {
        Self::new()
    }
}

impl StringInterner {
    /// Creates a new interner pre-seeded with `StrId(0) = ""`.
    pub fn new() -> Self {
        let mut s = Self {
            strings: Vec::with_capacity(16),
            index: FxHashMap::default(),
        };
        let empty = SmolStr::new_static("");
        s.strings.push(empty.clone());
        s.index.insert(empty, EMPTY_STR_ID);
        s
    }

    /// Initializes a runtime interner from a compiled `Code::strings` slice.
    pub fn from_slice(pool: &[SmolStr]) -> Self {
        if pool.is_empty() {
            return Self::new();
        }
        let mut strings = Vec::with_capacity(pool.len());
        let mut index = FxHashMap::with_capacity_and_hasher(pool.len(), Default::default());
        for (i, s) in pool.iter().enumerate() {
            let id = StrId(i as u32);
            strings.push(s.clone());
            index.insert(s.clone(), id);
        }
        Self { strings, index }
    }

    /// Interns `s`, returning its existing [`StrId`] if already present or allocating a new one.
    pub fn intern(&mut self, s: &str) -> StrId {
        if let Some(&id) = self.index.get(s) {
            return id;
        }
        let id = StrId(self.strings.len() as u32);
        let smol = SmolStr::new(s);
        self.strings.push(smol.clone());
        self.index.insert(smol, id);
        id
    }

    /// Resolves `id` to its string slice, or `None` if out of range.
    #[inline]
    pub fn resolve(&self, id: StrId) -> Option<&str> {
        self.strings.get(id.0 as usize).map(SmolStr::as_str)
    }

    /// Resolves `id` to its string slice (returns `""` if out of range).
    #[inline]
    pub fn get(&self, id: StrId) -> &str {
        self.resolve(id).unwrap_or("")
    }

    /// Number of interned strings (including `""`).
    #[inline]
    pub fn len(&self) -> usize {
        self.strings.len()
    }

    /// Always `false` since `StrId(0) = ""` is pre-seeded.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.strings.is_empty()
    }

    /// Returns the underlying string slice indexed by `StrId.0`.
    #[inline]
    pub fn as_slice(&self) -> &[SmolStr] {
        &self.strings
    }

    /// Consumes the interner and returns its backing `Vec<SmolStr>`.
    #[inline]
    pub fn into_vec(self) -> Vec<SmolStr> {
        self.strings
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::hash_map::DefaultHasher;

    fn hash_of<T: Hash>(v: &T) -> u64 {
        let mut h = DefaultHasher::new();
        v.hash(&mut h);
        h.finish()
    }

    #[test]
    fn value_size_is_16_bytes_on_64bit() {
        #[cfg(target_pointer_width = "64")]
        assert_eq!(std::mem::size_of::<Value>(), 16);
        assert!(std::mem::size_of::<Value>() <= 16);
    }

    #[test]
    fn float_canonical_equality_hashing_and_ordering() {
        let pos_zero = Value::float(0.0);
        let neg_zero = Value::float(-0.0);
        let raw_neg_zero = Value::Float((-0.0_f64).to_bits());
        assert_eq!(pos_zero, neg_zero);
        assert_eq!(pos_zero, raw_neg_zero);
        assert_eq!(hash_of(&pos_zero), hash_of(&neg_zero));
        assert_eq!(hash_of(&pos_zero), hash_of(&raw_neg_zero));
        assert_eq!(pos_zero.cmp(&raw_neg_zero), Ordering::Equal);

        let nan1 = Value::float(f64::NAN);
        let nan2 = Value::Float(0x7ff8_0000_0000_0042);
        assert_eq!(nan1, nan2);
        assert_eq!(hash_of(&nan1), hash_of(&nan2));
        assert_eq!(nan1.cmp(&nan2), Ordering::Equal);

        assert!(Value::float(-1.5) < pos_zero);
        assert!(pos_zero < Value::float(2.5));
        assert!(Value::float(2.5) < nan1);
    }

    #[test]
    fn cow_seq_operations_preserve_shared_snapshots() {
        let mut s1 = Value::empty_seq();
        s1.seq_insert(0, Value::Int(10)).unwrap();
        s1.seq_insert(1, Value::Int(20)).unwrap();
        s1.seq_insert(1, Value::Int(15)).unwrap();
        assert_eq!(s1.seq_len().unwrap(), 3);
        assert_eq!(s1.seq_get(1).unwrap(), &Value::Int(15));
        assert!(s1.seq_contains(&Value::Int(20)).unwrap());

        let s2 = s1.clone();
        s1.seq_set(1, Value::Int(99)).unwrap();
        assert_eq!(s1.seq_get(1).unwrap(), &Value::Int(99));
        assert_eq!(s2.seq_get(1).unwrap(), &Value::Int(15));

        let removed = s1.seq_remove(0).unwrap();
        assert_eq!(removed, Value::Int(10));
        assert_eq!(s1.seq_len().unwrap(), 2);
        assert_eq!(s2.seq_len().unwrap(), 3);
        assert!(s1.seq_get(-1).is_err());
        assert!(s1.seq_get(2).is_err());
        assert!(s1.seq_insert(3, Value::Int(0)).is_err());
    }

    #[test]
    fn cow_set_operations_linear_and_binary_search() {
        // Test <= 8 (linear scan) and > 8 (binary search)
        let mut set = Value::empty_set();
        for i in [5, 1, 9, 3, 7, 2, 8, 4, 6, 12, 10, 11, 5, 1] {
            set.set_add(Value::Int(i)).unwrap();
        }
        assert_eq!(set.set_len().unwrap(), 12);
        for i in 1..=12 {
            assert!(set.set_contains(&Value::Int(i)).unwrap());
            assert_eq!(set.set_get(i - 1).unwrap(), &Value::Int(i));
        }
        assert!(!set.set_contains(&Value::Int(0)).unwrap());
        assert!(!set.set_contains(&Value::Int(13)).unwrap());

        let snap = set.clone();
        assert!(set.set_remove(&Value::Int(6)).unwrap());
        assert!(!set.set_remove(&Value::Int(6)).unwrap());
        assert_eq!(set.set_len().unwrap(), 11);
        assert_eq!(snap.set_len().unwrap(), 12);

        // Remove down into linear-scan regime (<= 8)
        for i in 7..=12 {
            assert!(set.set_remove(&Value::Int(i)).unwrap());
        }
        assert_eq!(set.set_len().unwrap(), 5);
        assert!(set.set_contains(&Value::Int(3)).unwrap());
        assert!(!set.set_contains(&Value::Int(8)).unwrap());
    }

    #[test]
    fn cow_map_operations_linear_and_binary_search() {
        let mut map = Value::empty_map();
        for i in (0..15).rev() {
            map.map_insert_or_update(Value::Int(i), Value::Int(i * 10))
                .unwrap();
        }
        assert_eq!(map.map_len().unwrap(), 15);
        for i in 0..15 {
            assert!(map.map_contains_key(&Value::Int(i)).unwrap());
            assert_eq!(map.map_get(&Value::Int(i)).unwrap(), &Value::Int(i * 10));
        }

        // Strict insert rejects duplicates
        assert!(map.map_insert_new(Value::Int(3), Value::Int(999)).is_err());
        map.map_insert_new(Value::Int(20), Value::Int(200)).unwrap();
        assert_eq!(map.map_get(&Value::Int(20)).unwrap(), &Value::Int(200));

        // CoW snapshot isolation
        let snap = map.clone();
        map.map_insert_or_update(Value::Int(3), Value::Int(333))
            .unwrap();
        assert_eq!(map.map_get(&Value::Int(3)).unwrap(), &Value::Int(333));
        assert_eq!(snap.map_get(&Value::Int(3)).unwrap(), &Value::Int(30));

        // Keys & values are canonically ordered
        let keys = map.map_keys().unwrap();
        let vals = map.map_values().unwrap();
        assert_eq!(keys.seq_get(0).unwrap(), &Value::Int(0));
        assert_eq!(keys.seq_get(15).unwrap(), &Value::Int(20));
        assert_eq!(vals.seq_get(3).unwrap(), &Value::Int(333));

        // Shrink back below threshold (<= 8)
        for i in 5..15 {
            assert!(map.map_remove(&Value::Int(i)).unwrap());
        }
        assert!(!map.map_remove(&Value::Int(999)).unwrap());
        assert_eq!(map.map_len().unwrap(), 6);
        assert_eq!(map.map_get(&Value::Int(20)).unwrap(), &Value::Int(200));
    }

    #[test]
    fn cow_tuple_operations() {
        let mut t = Value::tuple(vec![Value::Int(1), Value::Bool(false)]);
        let snap = t.clone();
        t.tuple_set(1, Value::Bool(true)).unwrap();
        assert_eq!(t.tuple_get(1).unwrap(), &Value::Bool(true));
        assert_eq!(snap.tuple_get(1).unwrap(), &Value::Bool(false));
        assert!(t.tuple_get(2).is_err());
    }

    #[test]
    fn string_interner_preserves_empty_and_deduplicates() {
        let mut interner = StringInterner::new();
        assert_eq!(interner.intern(""), EMPTY_STR_ID);
        let a = interner.intern("hello");
        let b = interner.intern("world");
        let a2 = interner.intern("hello");
        assert_eq!(a, a2);
        assert_ne!(a, b);
        assert_eq!(interner.get(a), "hello");
        assert_eq!(interner.get(b), "world");

        let mut rt = StringInterner::from_slice(interner.as_slice());
        assert_eq!(rt.get(a), "hello");
        let c = rt.intern("dynamic");
        assert_eq!(rt.get(c), "dynamic");
        assert_eq!(rt.intern("hello"), a);
    }
}
