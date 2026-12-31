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

    /// Constructs a deduplicated `Value::Set` from an iterator.
    ///
    /// Without the interner, strings cannot be ordered by content, so the elements are in a
    /// provisional order if they contain strings. The runtime calls [`Value::normalize`] on
    /// everything that foreign code returns; other callers must do the same.
    pub fn set_from_iter(iter: impl IntoIterator<Item = Value>) -> Self {
        let mut v: Vec<Value> = iter.into_iter().collect();
        v.sort_by(|a, b| cmp_values(a, b, &|x: StrId, y: StrId| x.cmp(&y)));
        v.dedup();
        Self::Set(Rc::new(v))
    }

    /// Constructs a canonically UTF-8-ordered, deduplicated `Value::Set` using `strings`.
    pub fn set_from_iter_with(
        iter: impl IntoIterator<Item = Value>,
        strings: &StringInterner,
    ) -> Self {
        let mut v: Vec<Value> = iter.into_iter().collect();
        v.sort_by(|a, b| a.cmp_by_content(b, strings));
        v.dedup();
        Self::Set(Rc::new(v))
    }

    /// Constructs an empty `Value::Map`.
    #[inline]
    pub fn empty_map() -> Self {
        Self::Map(Rc::new(Vec::new()))
    }

    /// Constructs a `Value::Map` from key-value pairs (last write wins on duplicates). See
    /// [`Value::set_from_iter`] about the order of string keys.
    pub fn map_from_iter(iter: impl IntoIterator<Item = (Value, Value)>) -> Self {
        let mut pairs: Vec<(Value, Value)> = iter.into_iter().collect();
        pairs.sort_by(|a, b| cmp_values(&a.0, &b.0, &|x: StrId, y: StrId| x.cmp(&y)));
        pairs.dedup_by(|later, earlier| {
            let same = later.0 == earlier.0;
            if same {
                std::mem::swap(later, earlier);
            }
            same
        });
        Self::Map(Rc::new(pairs))
    }

    /// Orders two values by content: numbers by size, strings by their characters, containers
    /// element by element. Values of different types are ordered by type.
    #[inline]
    pub fn cmp_by_content(&self, other: &Self, strings: &StringInterner) -> Ordering {
        cmp_values(self, other, &|a: StrId, b: StrId| {
            strings.get(a).cmp(strings.get(b))
        })
    }

    /// Puts every set and map inside `self` into content order.
    pub fn normalize(&mut self, strings: &StringInterner) {
        match self {
            Value::Seq(rc) | Value::Tuple(rc) => {
                if rc.iter().any(Value::has_container) {
                    for v in Rc::make_mut(rc) {
                        v.normalize(strings);
                    }
                }
            }
            Value::NamedTuple(rc) => {
                if rc.1.iter().any(Value::has_container) {
                    for v in &mut Rc::make_mut(rc).1 {
                        v.normalize(strings);
                    }
                }
            }
            Value::Set(rc) => {
                let elems = Rc::make_mut(rc);
                for v in elems.iter_mut() {
                    v.normalize(strings);
                }
                elems.sort_by(|a, b| a.cmp_by_content(b, strings));
                elems.dedup();
            }
            Value::Map(rc) => {
                let pairs = Rc::make_mut(rc);
                for (k, v) in pairs.iter_mut() {
                    k.normalize(strings);
                    v.normalize(strings);
                }
                pairs.sort_by(|a, b| a.0.cmp_by_content(&b.0, strings));
            }
            _ => {}
        }
    }

    fn has_container(&self) -> bool {
        matches!(
            self,
            Value::Seq(_) | Value::Set(_) | Value::Map(_) | Value::Tuple(_) | Value::NamedTuple(_)
        )
    }

    /// Constructs a canonically UTF-8-ordered `Value::Map` from key-value pairs using `strings`.
    pub fn map_from_iter_with(
        iter: impl IntoIterator<Item = (Value, Value)>,
        strings: &StringInterner,
    ) -> Self {
        let mut map = Self::empty_map();
        for (k, v) in iter {
            let _ = map.map_insert_or_update(k, v, strings);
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

    pub fn set_add(&mut self, val: Value, strings: &StringInterner) -> Result<(), VmError> {
        let Value::Set(rc) = self else {
            return Err(VmError::InvalidOperation("expected set".into()));
        };
        if rc
            .last()
            .is_none_or(|last| last.cmp_by_content(&val, strings).is_lt())
        {
            Rc::make_mut(rc).push(val);
            return Ok(());
        }
        if let Err(pos) = find_in_sorted_set(rc, &val, strings) {
            Rc::make_mut(rc).insert(pos, val);
        }
        Ok(())
    }

    pub fn set_remove(&mut self, val: &Value, strings: &StringInterner) -> Result<bool, VmError> {
        let Value::Set(rc) = self else {
            return Err(VmError::InvalidOperation("expected set".into()));
        };
        if let Ok(pos) = find_in_sorted_set(rc, val, strings) {
            Rc::make_mut(rc).remove(pos);
            Ok(true)
        } else {
            Ok(false)
        }
    }

    pub fn set_contains(&self, val: &Value, strings: &StringInterner) -> Result<bool, VmError> {
        let Value::Set(rc) = self else {
            return Err(VmError::InvalidOperation("expected set".into()));
        };
        Ok(find_in_sorted_set(rc, val, strings).is_ok())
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

    pub fn map_get(&self, key: &Value, strings: &StringInterner) -> Result<&Value, VmError> {
        let Value::Map(rc) = self else {
            return Err(VmError::InvalidOperation("expected map".into()));
        };
        match find_in_sorted_map(rc, key, strings) {
            Ok(pos) => Ok(&rc[pos].1),
            Err(_) => Err(VmError::InvalidOperation("key not found in map".into())),
        }
    }

    /// Inserts `(key, val)` or updates the existing value if `key` is already present (`m[k] = v`).
    pub fn map_insert_or_update(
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
            .is_none_or(|(last_k, _)| last_k.cmp_by_content(&key, strings).is_lt())
        {
            Rc::make_mut(rc).push((key, val));
            return Ok(());
        }
        match find_in_sorted_map(rc, &key, strings) {
            Ok(pos) => Rc::make_mut(rc)[pos].1 = val,
            Err(pos) => Rc::make_mut(rc).insert(pos, (key, val)),
        }
        Ok(())
    }

    /// Inserts `(key, val)` strictly, returning an error if `key` already exists (`m += (k, v)`).
    pub fn map_insert_new(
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
            .is_none_or(|(last_k, _)| last_k.cmp_by_content(&key, strings).is_lt())
        {
            Rc::make_mut(rc).push((key, val));
            return Ok(());
        }
        match find_in_sorted_map(rc, &key, strings) {
            Ok(_) => Err(VmError::InvalidOperation(
                "duplicate key inserted into map".into(),
            )),
            Err(pos) => {
                Rc::make_mut(rc).insert(pos, (key, val));
                Ok(())
            }
        }
    }

    pub fn map_remove(&mut self, key: &Value, strings: &StringInterner) -> Result<bool, VmError> {
        let Value::Map(rc) = self else {
            return Err(VmError::InvalidOperation("expected map".into()));
        };
        if let Ok(pos) = find_in_sorted_map(rc, key, strings) {
            Rc::make_mut(rc).remove(pos);
            Ok(true)
        } else {
            Ok(false)
        }
    }

    pub fn map_contains_key(&self, key: &Value, strings: &StringInterner) -> Result<bool, VmError> {
        let Value::Map(rc) = self else {
            return Err(VmError::InvalidOperation("expected map".into()));
        };
        Ok(find_in_sorted_map(rc, key, strings).is_ok())
    }

    /// Returns a `Value::Seq` containing all keys of the map in canonical sorted order.
    pub fn map_keys(&self) -> Result<Value, VmError> {
        let Value::Map(rc) = self else {
            return Err(VmError::InvalidOperation("expected map".into()));
        };
        Ok(Value::seq(rc.iter().map(|(k, _)| k.clone()).collect()))
    }

    /// The elements of a sequence or set, or the keys of a map, as a `Value::Seq`.
    pub fn elements(&self) -> Result<Value, VmError> {
        match self {
            Value::Seq(rc) | Value::Set(rc) => Ok(Value::Seq(rc.clone())),
            _ => self.map_keys(),
        }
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
    pub fn container_contains(
        &self,
        elem: &Value,
        strings: &StringInterner,
    ) -> Result<bool, VmError> {
        match self {
            Value::Seq(_) => self.seq_contains(elem),
            Value::Set(_) => self.set_contains(elem, strings),
            Value::Map(_) => self.map_contains_key(elem, strings),
            _ => Err(VmError::InvalidOperation(
                "'in' requires seq, set, or map".into(),
            )),
        }
    }

    /// Evaluates P's `coll[idx]` index read across `Seq`, `Set`, and `Map`.
    pub fn index_get(&self, idx: &Value, strings: &StringInterner) -> Result<Value, VmError> {
        match self {
            Value::Seq(_) => Ok(self.seq_get(idx.as_i64()?)?.clone()),
            Value::Set(_) => Ok(self.set_get(idx.as_i64()?)?.clone()),
            Value::Map(_) => Ok(self.map_get(idx, strings)?.clone()),
            _ => Err(VmError::InvalidOperation(
                "indexing requires seq, set, or map".into(),
            )),
        }
    }

    /// Evaluates P's `coll[idx] = val` index write across `Seq` and `Map`.
    pub fn index_set(
        &mut self,
        idx: Value,
        val: Value,
        strings: &StringInterner,
    ) -> Result<(), VmError> {
        match self {
            Value::Seq(_) => self.seq_set(idx.as_i64()?, val),
            Value::Map(_) => self.map_insert_or_update(idx, val, strings),
            _ => Err(VmError::InvalidOperation(
                "index assignment requires seq or map".into(),
            )),
        }
    }

    /// Evaluates P's `coll -= key_or_idx` across `Seq`, `Set`, and `Map`.
    pub fn container_remove(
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
                self.set_remove(key, strings)?;
                Ok(())
            }
            Value::Map(_) => {
                self.map_remove(key, strings)?;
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

/// Orders two values by content, comparing strings with `str_cmp`.
///
/// `Value` deliberately has no `Ord` implementation: a [`StrId`] reflects when a string was first
/// created, so ordering by it would make the iteration order of sets and maps depend on the
/// history of the run.
fn cmp_values<F>(lhs: &Value, rhs: &Value, str_cmp: &F) -> Ordering
where
    F: Fn(StrId, StrId) -> Ordering,
{
    match (lhs, rhs) {
        (Value::Null, Value::Null) => Ordering::Equal,
        (Value::Bool(a), Value::Bool(b)) => a.cmp(b),
        (Value::Int(a), Value::Int(b)) => a.cmp(b),
        (Value::Float(a), Value::Float(b)) => {
            let fa = f64::from_bits(norm_float_bits(*a));
            let fb = f64::from_bits(norm_float_bits(*b));
            fa.total_cmp(&fb)
        }
        (Value::Str(a), Value::Str(b)) => {
            if a == b {
                Ordering::Equal
            } else {
                str_cmp(*a, *b)
            }
        }
        (Value::Event(a), Value::Event(b)) => a.cmp(b),
        (Value::Enum(ea, va), Value::Enum(eb, vb)) => ea.cmp(eb).then_with(|| va.cmp(vb)),
        (Value::Machine(a), Value::Machine(b)) => a.cmp(b),
        (Value::Seq(a), Value::Seq(b))
        | (Value::Set(a), Value::Set(b))
        | (Value::Tuple(a), Value::Tuple(b)) => {
            if Rc::ptr_eq(a, b) {
                return Ordering::Equal;
            }
            a.iter()
                .zip(b.iter())
                .map(|(x, y)| cmp_values(x, y, str_cmp))
                .find(|ord| ord.is_ne())
                .unwrap_or_else(|| a.len().cmp(&b.len()))
        }
        (Value::NamedTuple(a), Value::NamedTuple(b)) => {
            if Rc::ptr_eq(a, b) {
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
        (Value::Map(a), Value::Map(b)) => {
            if Rc::ptr_eq(a, b) {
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
        (Value::Foreign(a), Value::Foreign(b)) => {
            if Rc::ptr_eq(a, b) {
                Ordering::Equal
            } else {
                a.cmp(b)
            }
        }
        _ => lhs.tag().cmp(&rhs.tag()),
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
fn find_in_sorted_set(
    slice: &[Value],
    key: &Value,
    strings: &StringInterner,
) -> Result<usize, usize> {
    find_sorted(slice, |item| item.cmp_by_content(key, strings))
}

#[inline]
fn find_in_sorted_map(
    slice: &[(Value, Value)],
    key: &Value,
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

    /// The id of `s`, if it is already interned.
    #[inline]
    pub fn find(&self, s: &str) -> Option<StrId> {
        self.index.get(s).copied()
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
        let strings = StringInterner::new();
        let pos_zero = Value::float(0.0);
        let neg_zero = Value::float(-0.0);
        let raw_neg_zero = Value::Float((-0.0_f64).to_bits());
        assert_eq!(pos_zero, neg_zero);
        assert_eq!(pos_zero, raw_neg_zero);
        assert_eq!(hash_of(&pos_zero), hash_of(&neg_zero));
        assert_eq!(hash_of(&pos_zero), hash_of(&raw_neg_zero));
        assert_eq!(
            pos_zero.cmp_by_content(&raw_neg_zero, &strings),
            Ordering::Equal
        );

        let nan1 = Value::float(f64::NAN);
        let nan2 = Value::Float(0x7ff8_0000_0000_0042);
        assert_eq!(nan1, nan2);
        assert_eq!(hash_of(&nan1), hash_of(&nan2));
        assert_eq!(nan1.cmp_by_content(&nan2, &strings), Ordering::Equal);

        assert!(
            Value::float(-1.5)
                .cmp_by_content(&pos_zero, &strings)
                .is_lt()
        );
        assert!(
            pos_zero
                .cmp_by_content(&Value::float(2.5), &strings)
                .is_lt()
        );
        assert!(Value::float(2.5).cmp_by_content(&nan1, &strings).is_lt());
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
        let strings = StringInterner::new();
        // Test <= 8 (linear scan) and > 8 (binary search)
        let mut set = Value::empty_set();
        for i in [5, 1, 9, 3, 7, 2, 8, 4, 6, 12, 10, 11, 5, 1] {
            set.set_add(Value::Int(i), &strings).unwrap();
        }
        assert_eq!(set.set_len().unwrap(), 12);
        for i in 1..=12 {
            assert!(set.set_contains(&Value::Int(i), &strings).unwrap());
            assert_eq!(set.set_get(i - 1).unwrap(), &Value::Int(i));
        }
        assert!(!set.set_contains(&Value::Int(0), &strings).unwrap());
        assert!(!set.set_contains(&Value::Int(13), &strings).unwrap());

        let snap = set.clone();
        assert!(set.set_remove(&Value::Int(6), &strings).unwrap());
        assert!(!set.set_remove(&Value::Int(6), &strings).unwrap());
        assert_eq!(set.set_len().unwrap(), 11);
        assert_eq!(snap.set_len().unwrap(), 12);

        // Remove down into linear-scan regime (<= 8)
        for i in 7..=12 {
            assert!(set.set_remove(&Value::Int(i), &strings).unwrap());
        }
        assert_eq!(set.set_len().unwrap(), 5);
        assert!(set.set_contains(&Value::Int(3), &strings).unwrap());
        assert!(!set.set_contains(&Value::Int(8), &strings).unwrap());
    }

    #[test]
    fn cow_map_operations_linear_and_binary_search() {
        let strings = StringInterner::new();
        let mut map = Value::empty_map();
        for i in (0..15).rev() {
            map.map_insert_or_update(Value::Int(i), Value::Int(i * 10), &strings)
                .unwrap();
        }
        assert_eq!(map.map_len().unwrap(), 15);
        for i in 0..15 {
            assert!(map.map_contains_key(&Value::Int(i), &strings).unwrap());
            assert_eq!(
                map.map_get(&Value::Int(i), &strings).unwrap(),
                &Value::Int(i * 10)
            );
        }

        // Strict insert rejects duplicates
        assert!(
            map.map_insert_new(Value::Int(3), Value::Int(999), &strings)
                .is_err()
        );
        map.map_insert_new(Value::Int(20), Value::Int(200), &strings)
            .unwrap();
        assert_eq!(
            map.map_get(&Value::Int(20), &strings).unwrap(),
            &Value::Int(200)
        );

        // CoW snapshot isolation
        let snap = map.clone();
        map.map_insert_or_update(Value::Int(3), Value::Int(333), &strings)
            .unwrap();
        assert_eq!(
            map.map_get(&Value::Int(3), &strings).unwrap(),
            &Value::Int(333)
        );
        assert_eq!(
            snap.map_get(&Value::Int(3), &strings).unwrap(),
            &Value::Int(30)
        );

        // Keys & values are canonically ordered
        let keys = map.map_keys().unwrap();
        let vals = map.map_values().unwrap();
        assert_eq!(keys.seq_get(0).unwrap(), &Value::Int(0));
        assert_eq!(keys.seq_get(15).unwrap(), &Value::Int(20));
        assert_eq!(vals.seq_get(3).unwrap(), &Value::Int(333));

        // Shrink back below threshold (<= 8)
        for i in 5..15 {
            assert!(map.map_remove(&Value::Int(i), &strings).unwrap());
        }
        assert!(!map.map_remove(&Value::Int(999), &strings).unwrap());
        assert_eq!(map.map_len().unwrap(), 6);
        assert_eq!(
            map.map_get(&Value::Int(20), &strings).unwrap(),
            &Value::Int(200)
        );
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

    #[test]
    fn strings_are_ordered_by_content_not_by_creation() {
        let mut strings = StringInterner::new();
        let b = Value::Str(strings.intern("b"));
        let a = Value::Str(strings.intern("a"));
        let pair = |x: &Value, n| Value::tuple(vec![x.clone(), Value::Int(n)]);

        let mut set = Value::empty_set();
        let mut map = Value::empty_map();
        for v in [&b, &a] {
            set.set_add(pair(v, 0), &strings).unwrap();
            map.map_insert_new(v.clone(), Value::Int(0), &strings)
                .unwrap();
        }
        assert_eq!(set.set_get(0).unwrap(), &pair(&a, 0));
        assert_eq!(
            map.map_keys().unwrap(),
            Value::seq(vec![a.clone(), b.clone()])
        );
        assert!(set.set_contains(&pair(&b, 0), &strings).unwrap());

        // Containers built without the interner are put in order by `normalize`.
        let mut nested = Value::seq(vec![
            Value::set_from_iter([b.clone(), a.clone(), b.clone()]),
            Value::map_from_iter([
                (b.clone(), Value::Int(1)),
                (a.clone(), Value::Int(2)),
                (b.clone(), Value::Int(3)),
            ]),
        ]);
        nested.normalize(&strings);
        let mut sorted_set = Value::empty_set();
        sorted_set.set_add(a.clone(), &strings).unwrap();
        sorted_set.set_add(b.clone(), &strings).unwrap();
        let mut sorted_map = Value::empty_map();
        sorted_map
            .map_insert_new(a, Value::Int(2), &strings)
            .unwrap();
        sorted_map
            .map_insert_new(b, Value::Int(3), &strings)
            .unwrap();
        assert_eq!(nested, Value::seq(vec![sorted_set, sorted_map]));
    }
}
