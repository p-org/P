//! Ergonomic Rust Foreign SDK for embedding Rust foreign types and functions into `p-vm` and `p-checker`.
//!
//! Provides:
//! - [`ForeignSdkBuilder`]: fluent builder over [`ForeignRegistry`]
//! - [`args`]: typed argument extraction & return value wrapping helpers
//! - [`canonical`]: deterministic canonical byte encoding helpers for [`PForeignValue::encode_canonical`]
//! - [`PortableValue`]: `Send + Sync` owned P value representation for storing P `any` inside foreign types
//! - [`ForeignCheckHarness`]: one-line `cargo test` harness compiling `.pproj` / `.p` projects
//!   with `ignore_foreign_files: true` and checking via [`BugFindingEngine`] or [`ExplicitEngine`]

use std::cmp::Ordering;
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use p_checker::explicit::engine::ExplicitEngine;
use p_checker::{
    BugFindingEngine, CheckConfig, CheckOutcome, CheckReport, ExplicitConfig, ExplicitOutcome,
    NotEvaluated,
};
use p_diag::Severity;
use p_driver::{CompileOptions, CompileOutput, Host, MemHost, compile};
use p_ir::CoreProgram;
use p_vm::code::Code;
use p_vm::compile::compile_program;
use p_vm::hash::hash_full;
use p_vm::runtime::Runtime;
use p_vm::value::{EMPTY_STR_ID, ForeignBox, StrId, StringInterner};
use p_vm::{
    ForeignRegistry, ForeignType, MachineInstanceId, PForeignValue, Value, VmError, VmStepper,
};

/// Fluent builder for constructing a thread-safe [`Arc<ForeignRegistry>`].
#[derive(Default, Debug)]
pub struct ForeignSdkBuilder {
    registry: ForeignRegistry,
}

impl ForeignSdkBuilder {
    /// Creates an empty builder.
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a Rust foreign type implementing [`PForeignValue`] + [`Default`]
    /// under `T::default().type_name()`.
    pub fn register_type<T: PForeignValue + Default>(mut self) -> Self {
        self.registry.register_default_type::<T>();
        self
    }

    /// Registers a Rust foreign type implementing [`PForeignValue`] + [`Default`]
    /// under an explicit P type name (`type <p_type_name>;`).
    pub fn register_named_type<T: PForeignValue + Default>(
        mut self,
        p_type_name: impl Into<String>,
    ) -> Self {
        self.registry
            .register_type(p_type_name, || Box::new(T::default()));
        self
    }

    /// Registers a custom constructor closure for a foreign type `p_type_name`.
    pub fn register_type_ctor<F>(mut self, p_type_name: impl Into<String>, ctor: F) -> Self
    where
        F: Fn() -> Box<dyn ForeignType> + Send + Sync + 'static,
    {
        self.registry.register_type(p_type_name, ctor);
        self
    }

    /// Registers a Rust foreign function callable from P (`fun <name>(...) : ...;`).
    pub fn register_fn<F>(mut self, name: impl Into<String>, f: F) -> Self
    where
        F: Fn(&[Value]) -> Result<Value, VmError> + Send + Sync + 'static,
    {
        self.registry.register_fn(name, f);
        self
    }

    /// Finalizes the builder into an immutable, thread-safe [`Arc<ForeignRegistry>`].
    pub fn build(self) -> Arc<ForeignRegistry> {
        Arc::new(self.registry)
    }

    /// Consumes the builder and returns the inner [`ForeignRegistry`].
    pub fn into_registry(self) -> ForeignRegistry {
        self.registry
    }
}

/// Typed argument extraction and return value wrapping helpers for Rust foreign functions.
pub mod args {
    use std::rc::Rc;

    use p_vm::value::{ForeignBox, StrId};
    use p_vm::{PForeignValue, Value, VmError};

    /// Validates that `args` has exact length `expected` for foreign function `fn_name`.
    pub fn expect_arity(args: &[Value], expected: usize, fn_name: &str) -> Result<(), VmError> {
        if args.len() == expected {
            Ok(())
        } else {
            Err(VmError::InvalidOperation(format!(
                "foreign function '{fn_name}' expects {expected} argument(s), got {}",
                args.len()
            )))
        }
    }

    /// Returns a reference to argument `idx`, returning [`VmError::InvalidOperation`] if out of range.
    pub fn arg_at(args: &[Value], idx: usize) -> Result<&Value, VmError> {
        args.get(idx).ok_or_else(|| {
            VmError::InvalidOperation(format!(
                "missing foreign argument at index {idx} (only {} provided)",
                args.len()
            ))
        })
    }

    /// Extracts an `int` (`i64`) argument at `idx`.
    pub fn arg_int(args: &[Value], idx: usize) -> Result<i64, VmError> {
        arg_at(args, idx)?.as_i64()
    }

    /// Extracts a `bool` argument at `idx`.
    pub fn arg_bool(args: &[Value], idx: usize) -> Result<bool, VmError> {
        arg_at(args, idx)?.as_bool()
    }

    /// Extracts a `float` (`f64`) argument at `idx`.
    pub fn arg_float(args: &[Value], idx: usize) -> Result<f64, VmError> {
        arg_at(args, idx)?.as_f64()
    }

    /// Extracts an interned `string` (`StrId`) argument at `idx`.
    pub fn arg_str_id(args: &[Value], idx: usize) -> Result<StrId, VmError> {
        arg_at(args, idx)?.as_str_id()
    }

    /// Extracts a borrowed foreign value of concrete Rust type `T` at `idx`.
    pub fn arg_foreign<T: PForeignValue>(args: &[Value], idx: usize) -> Result<&T, VmError> {
        match arg_at(args, idx)? {
            Value::Foreign(fb) => fb.0.as_any().downcast_ref::<T>().ok_or_else(|| {
                VmError::InvalidOperation(format!(
                    "argument {idx}: expected foreign type '{}', found '{}'",
                    std::any::type_name::<T>(),
                    fb.0.type_name()
                ))
            }),
            other => Err(VmError::InvalidOperation(format!(
                "argument {idx}: expected foreign value, found value tag {}",
                other.tag()
            ))),
        }
    }

    /// Extracts a tuple slice `&[Value]` at `idx` (supports both positional and named tuples).
    pub fn arg_tuple(args: &[Value], idx: usize) -> Result<&[Value], VmError> {
        match arg_at(args, idx)? {
            Value::Tuple(rc) => Ok(rc.as_slice()),
            Value::NamedTuple(rc) => Ok(rc.1.as_slice()),
            other => Err(VmError::InvalidOperation(format!(
                "argument {idx}: expected tuple value, found value tag {}",
                other.tag()
            ))),
        }
    }

    /// Extracts a sequence slice `&[Value]` at `idx`.
    pub fn arg_seq(args: &[Value], idx: usize) -> Result<&[Value], VmError> {
        match arg_at(args, idx)? {
            Value::Seq(rc) => Ok(rc.as_slice()),
            other => Err(VmError::InvalidOperation(format!(
                "argument {idx}: expected seq value, found value tag {}",
                other.tag()
            ))),
        }
    }

    /// Extracts a sorted set slice `&[Value]` at `idx`.
    pub fn arg_set(args: &[Value], idx: usize) -> Result<&[Value], VmError> {
        match arg_at(args, idx)? {
            Value::Set(rc) => Ok(rc.as_slice()),
            other => Err(VmError::InvalidOperation(format!(
                "argument {idx}: expected set value, found value tag {}",
                other.tag()
            ))),
        }
    }

    /// Extracts a canonically sorted map slice `&[(Value, Value)]` at `idx`.
    pub fn arg_map(args: &[Value], idx: usize) -> Result<&[(Value, Value)], VmError> {
        match arg_at(args, idx)? {
            Value::Map(rc) => Ok(rc.as_slice()),
            other => Err(VmError::InvalidOperation(format!(
                "argument {idx}: expected map value, found value tag {}",
                other.tag()
            ))),
        }
    }

    /// Wraps a Rust foreign value `T` into a thin-boxed `Value::Foreign`.
    pub fn wrap_foreign<T: PForeignValue>(val: T) -> Value {
        Value::Foreign(Rc::new(ForeignBox(Box::new(val))))
    }

    /// Wraps an `i64` into `Value::Int`.
    pub fn wrap_int(v: i64) -> Value {
        Value::Int(v)
    }

    /// Wraps a `bool` into `Value::Bool`.
    pub fn wrap_bool(v: bool) -> Value {
        Value::Bool(v)
    }

    /// Wraps an `f64` into canonicalized `Value::Float`.
    pub fn wrap_float(v: f64) -> Value {
        Value::float(v)
    }

    /// Wraps positional elements into `Value::Tuple`.
    pub fn wrap_tuple(elems: Vec<Value>) -> Value {
        Value::tuple(elems)
    }

    /// Wraps elements into `Value::Seq`.
    pub fn wrap_seq(elems: Vec<Value>) -> Value {
        Value::seq(elems)
    }

    /// Wraps elements into a canonically sorted, deduplicated `Value::Set`.
    pub fn wrap_set(elems: impl IntoIterator<Item = Value>) -> Value {
        Value::set_from_iter(elems)
    }

    /// Wraps key-value pairs into a canonically sorted `Value::Map`.
    pub fn wrap_map(entries: impl IntoIterator<Item = (Value, Value)>) -> Value {
        Value::map_from_iter(entries)
    }

    /// Returns `Value::Null` (used by `void` foreign functions).
    pub fn wrap_null() -> Value {
        Value::Null
    }
}

/// Deterministic canonical byte-encoding helpers for [`PForeignValue::encode_canonical`].
pub mod canonical {
    use p_vm::Value;

    /// Encodes a signed 64-bit integer in little-endian byte order.
    pub fn encode_i64(out: &mut Vec<u8>, v: i64) {
        out.extend_from_slice(&v.to_le_bytes());
    }

    /// Encodes an unsigned 64-bit integer in little-endian byte order.
    pub fn encode_u64(out: &mut Vec<u8>, v: u64) {
        out.extend_from_slice(&v.to_le_bytes());
    }

    /// Encodes a signed 32-bit integer in little-endian byte order.
    pub fn encode_i32(out: &mut Vec<u8>, v: i32) {
        out.extend_from_slice(&v.to_le_bytes());
    }

    /// Encodes an unsigned 32-bit integer in little-endian byte order.
    pub fn encode_u32(out: &mut Vec<u8>, v: u32) {
        out.extend_from_slice(&v.to_le_bytes());
    }

    /// Encodes a boolean as a single canonical byte (`0` or `1`).
    pub fn encode_bool(out: &mut Vec<u8>, v: bool) {
        out.push(u8::from(v));
    }

    /// Encodes an `f64` using canonicalized bits (`-0.0 -> +0.0`, NaN -> canonical qNaN).
    pub fn encode_f64(out: &mut Vec<u8>, v: f64) {
        encode_u64(out, Value::canonical_f64_bits(v));
    }

    /// Encodes an arbitrary byte slice with a little-endian `u64` length prefix.
    pub fn encode_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
        encode_u64(out, bytes.len() as u64);
        out.extend_from_slice(bytes);
    }

    /// Encodes a UTF-8 string with a little-endian `u64` byte-length prefix.
    pub fn encode_str(out: &mut Vec<u8>, s: &str) {
        encode_bytes(out, s.as_bytes());
    }
}

/// Thread-safe (`Send + Sync`) wrapper around a boxed [`ForeignType`] for use inside [`PortableValue`].
#[derive(Clone, Debug)]
pub struct PortableForeign(Arc<dyn ForeignType>);

impl PortableForeign {
    /// Clones a `p-vm` [`ForeignBox`] into a `Send + Sync` [`PortableForeign`].
    pub fn from_foreign_box(fb: &ForeignBox) -> Self {
        Self(Arc::from(fb.0.clone_box()))
    }

    /// Converts back into a `p-vm` `Value::Foreign`.
    pub fn to_value(&self) -> Value {
        Value::Foreign(Rc::new(ForeignBox(self.0.clone_box())))
    }

    /// Encodes this foreign value deterministically into `out`.
    pub fn encode_canonical(&self, out: &mut Vec<u8>) {
        canonical::encode_str(out, self.0.type_name());
        let mut payload = Vec::new();
        self.0.encode_canonical(&mut payload);
        canonical::encode_bytes(out, &payload);
    }
}

impl PartialEq for PortableForeign {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || self.0.eq_dyn(&*other.0)
    }
}

impl Eq for PortableForeign {}

impl Hash for PortableForeign {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.type_name().hash(state);
        self.0.hash_dyn(state);
    }
}

impl PartialOrd for PortableForeign {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for PortableForeign {
    fn cmp(&self, other: &Self) -> Ordering {
        if self == other {
            return Ordering::Equal;
        }
        match self.0.type_name().cmp(other.0.type_name()) {
            Ordering::Equal => {
                let mut lhs = Vec::new();
                let mut rhs = Vec::new();
                self.0.encode_canonical(&mut lhs);
                other.0.encode_canonical(&mut rhs);
                lhs.cmp(&rhs)
            }
            ord => ord,
        }
    }
}

/// Owned, `Send + Sync` representation of any P runtime [`Value`].
///
/// Because `p_vm::Value` uses `Rc` internally (for fast single-threaded copy-on-write),
/// `Value` is `!Send`. Rust foreign types implementing [`PForeignValue`] (which requires
/// `Send + Sync`) can store arbitrary P `any` values cleanly by converting via
/// [`PortableValue::from_value_with_strings`] / [`PortableValue::to_value_with_strings`]
/// (preferred whenever a [`StringInterner`] is available so strings are stored by UTF-8 content,
/// independent of `StrId` allocation order) or [`PortableValue::from_value`] /
/// [`PortableValue::to_value`].
#[derive(Clone, Debug)]
pub enum PortableValue {
    Null,
    Bool(bool),
    Int(i64),
    FloatBits(u64),
    /// Canonical UTF-8 string value (independent of `StrId` allocation order).
    Str(String),
    /// Legacy interner-local `StrId` fallback produced by [`Self::from_value`] when no
    /// [`StringInterner`] is supplied for a non-empty string.
    InternedStr(StrId),
    Event(u32),
    Enum(u32, i32),
    Machine(MachineInstanceId),
    Seq(Vec<PortableValue>),
    Set(Vec<PortableValue>),
    Map(Vec<(PortableValue, PortableValue)>),
    Tuple(Vec<PortableValue>),
    Foreign(PortableForeign),
    NamedTuple(u32, Vec<PortableValue>),
}

#[inline]
fn canonical_float_bits(bits: u64) -> u64 {
    Value::canonical_f64_bits(f64::from_bits(bits))
}

impl PortableValue {
    /// Constructs a canonicalized `PortableValue::FloatBits` from an `f64`.
    #[inline]
    pub fn float(f: f64) -> Self {
        Self::FloatBits(Value::canonical_f64_bits(f))
    }

    #[inline]
    fn tag(&self) -> u8 {
        match self {
            Self::Null => 0,
            Self::Bool(_) => 1,
            Self::Int(_) => 2,
            Self::FloatBits(_) => 3,
            Self::Str(_) => 4,
            Self::Event(_) => 5,
            Self::Enum(_, _) => 6,
            Self::Machine(_) => 7,
            Self::Seq(_) => 8,
            Self::Set(_) => 9,
            Self::Map(_) => 10,
            Self::Tuple(_) => 11,
            Self::Foreign(_) => 12,
            Self::NamedTuple(_, _) => 13,
            Self::InternedStr(_) => 14,
        }
    }

    /// Losslessly converts a `p-vm` [`Value`] into a `Send + Sync` [`PortableValue`],
    /// resolving every `Value::Str(StrId)` into canonical UTF-8 `PortableValue::Str(String)`
    /// via `strings` so hashing, equality, and ordering are 100% independent of `StrId`
    /// allocation order.
    pub fn from_value_with_strings(v: &Value, strings: &StringInterner) -> Self {
        match v {
            Value::Null => Self::Null,
            Value::Bool(b) => Self::Bool(*b),
            Value::Int(i) => Self::Int(*i),
            Value::Float(bits) => Self::FloatBits(canonical_float_bits(*bits)),
            Value::Str(id) => Self::Str(strings.get(*id).to_string()),
            Value::Event(id) => Self::Event(*id),
            Value::Enum(eid, val) => Self::Enum(*eid, *val),
            Value::Machine(mid) => Self::Machine(*mid),
            Value::Seq(rc) => Self::Seq(
                rc.iter()
                    .map(|e| Self::from_value_with_strings(e, strings))
                    .collect(),
            ),
            Value::Set(rc) => {
                let mut elems: Vec<Self> = rc
                    .iter()
                    .map(|e| Self::from_value_with_strings(e, strings))
                    .collect();
                elems.sort();
                elems.dedup();
                Self::Set(elems)
            }
            Value::Map(rc) => {
                let mut entries: Vec<(Self, Self)> = rc
                    .iter()
                    .map(|(k, v)| {
                        (
                            Self::from_value_with_strings(k, strings),
                            Self::from_value_with_strings(v, strings),
                        )
                    })
                    .collect();
                entries.sort_by(|(ka, _), (kb, _)| ka.cmp(kb));
                entries.dedup_by(|(ka, _), (kb, _)| ka == kb);
                Self::Map(entries)
            }
            Value::Tuple(rc) => Self::Tuple(
                rc.iter()
                    .map(|e| Self::from_value_with_strings(e, strings))
                    .collect(),
            ),
            Value::NamedTuple(rc) => Self::NamedTuple(
                rc.0,
                rc.1.iter()
                    .map(|e| Self::from_value_with_strings(e, strings))
                    .collect(),
            ),
            Value::Foreign(fb) => Self::Foreign(PortableForeign::from_foreign_box(fb)),
        }
    }

    /// Converts this [`PortableValue`] back into a `p-vm` [`Value`], interning every
    /// `PortableValue::Str(String)` into `strings` and ordering sets/maps canonically by UTF-8.
    pub fn to_value_with_strings(&self, strings: &mut StringInterner) -> Value {
        match self {
            Self::Null => Value::Null,
            Self::Bool(b) => Value::Bool(*b),
            Self::Int(i) => Value::Int(*i),
            Self::FloatBits(bits) => Value::Float(canonical_float_bits(*bits)),
            Self::Str(s) => Value::Str(strings.intern(s)),
            Self::InternedStr(id) => Value::Str(*id),
            Self::Event(id) => Value::Event(*id),
            Self::Enum(eid, val) => Value::Enum(*eid, *val),
            Self::Machine(mid) => Value::Machine(*mid),
            Self::Seq(elems) => Value::seq(
                elems
                    .iter()
                    .map(|e| e.to_value_with_strings(strings))
                    .collect(),
            ),
            Self::Set(elems) => {
                let vals: Vec<Value> = elems
                    .iter()
                    .map(|e| e.to_value_with_strings(strings))
                    .collect();
                Value::set_from_iter_with(vals, strings)
            }
            Self::Map(entries) => {
                let pairs: Vec<(Value, Value)> = entries
                    .iter()
                    .map(|(k, v)| {
                        (
                            k.to_value_with_strings(strings),
                            v.to_value_with_strings(strings),
                        )
                    })
                    .collect();
                Value::map_from_iter_with(pairs, strings)
            }
            Self::Tuple(elems) => Value::tuple(
                elems
                    .iter()
                    .map(|e| e.to_value_with_strings(strings))
                    .collect(),
            ),
            Self::NamedTuple(schema, elems) => Value::named_tuple(
                *schema,
                elems
                    .iter()
                    .map(|e| e.to_value_with_strings(strings))
                    .collect(),
            ),
            Self::Foreign(pf) => pf.to_value(),
        }
    }

    /// Losslessly converts a `p-vm` [`Value`] into a `Send + Sync` [`PortableValue`] without a
    /// [`StringInterner`].
    ///
    /// Empty strings (`EMPTY_STR_ID`) are stored canonically as `PortableValue::Str("")`; non-empty
    /// interned strings are preserved via `PortableValue::InternedStr(id)`. Prefer
    /// [`Self::from_value_with_strings`] whenever a [`StringInterner`] is available.
    pub fn from_value(v: &Value) -> Self {
        match v {
            Value::Null => Self::Null,
            Value::Bool(b) => Self::Bool(*b),
            Value::Int(i) => Self::Int(*i),
            Value::Float(bits) => Self::FloatBits(canonical_float_bits(*bits)),
            Value::Str(id) => {
                if *id == EMPTY_STR_ID {
                    Self::Str(String::new())
                } else {
                    Self::InternedStr(*id)
                }
            }
            Value::Event(id) => Self::Event(*id),
            Value::Enum(eid, val) => Self::Enum(*eid, *val),
            Value::Machine(mid) => Self::Machine(*mid),
            Value::Seq(rc) => Self::Seq(rc.iter().map(Self::from_value).collect()),
            Value::Set(rc) => {
                let mut elems: Vec<Self> = rc.iter().map(Self::from_value).collect();
                elems.sort();
                elems.dedup();
                Self::Set(elems)
            }
            Value::Map(rc) => {
                let mut entries: Vec<(Self, Self)> = rc
                    .iter()
                    .map(|(k, v)| (Self::from_value(k), Self::from_value(v)))
                    .collect();
                entries.sort_by(|(ka, _), (kb, _)| ka.cmp(kb));
                entries.dedup_by(|(ka, _), (kb, _)| ka == kb);
                Self::Map(entries)
            }
            Value::Tuple(rc) => Self::Tuple(rc.iter().map(Self::from_value).collect()),
            Value::NamedTuple(rc) => {
                Self::NamedTuple(rc.0, rc.1.iter().map(Self::from_value).collect())
            }
            Value::Foreign(fb) => Self::Foreign(PortableForeign::from_foreign_box(fb)),
        }
    }

    /// Converts this [`PortableValue`] back into a `p-vm` [`Value`] without a [`StringInterner`].
    ///
    /// Canonicalizes `FloatBits` (`-0.0 -> +0.0`, NaN -> canonical qNaN). Note that non-empty
    /// `PortableValue::Str(String)` values require [`Self::to_value_with_strings`] to intern into
    /// a runtime's string table.
    pub fn to_value(&self) -> Value {
        match self {
            Self::Null => Value::Null,
            Self::Bool(b) => Value::Bool(*b),
            Self::Int(i) => Value::Int(*i),
            Self::FloatBits(bits) => Value::Float(canonical_float_bits(*bits)),
            Self::Str(_) => Value::Str(EMPTY_STR_ID),
            Self::InternedStr(id) => Value::Str(*id),
            Self::Event(id) => Value::Event(*id),
            Self::Enum(eid, val) => Value::Enum(*eid, *val),
            Self::Machine(mid) => Value::Machine(*mid),
            Self::Seq(elems) => Value::seq(elems.iter().map(Self::to_value).collect()),
            Self::Set(elems) => Value::set_from_iter(elems.iter().map(Self::to_value)),
            Self::Map(entries) => {
                Value::map_from_iter(entries.iter().map(|(k, v)| (k.to_value(), v.to_value())))
            }
            Self::Tuple(elems) => Value::tuple(elems.iter().map(Self::to_value).collect()),
            Self::NamedTuple(schema, elems) => {
                Value::named_tuple(*schema, elems.iter().map(Self::to_value).collect())
            }
            Self::Foreign(pf) => pf.to_value(),
        }
    }

    /// Deterministically encodes this value into `out` for [`PForeignValue::encode_canonical`].
    pub fn encode_canonical(&self, out: &mut Vec<u8>) {
        match self {
            Self::Null => out.push(0),
            Self::Bool(b) => {
                out.push(1);
                canonical::encode_bool(out, *b);
            }
            Self::Int(i) => {
                out.push(2);
                canonical::encode_i64(out, *i);
            }
            Self::FloatBits(bits) => {
                out.push(3);
                canonical::encode_u64(out, canonical_float_bits(*bits));
            }
            Self::Str(s) => {
                out.push(4);
                canonical::encode_str(out, s);
            }
            Self::Event(id) => {
                out.push(5);
                canonical::encode_u32(out, *id);
            }
            Self::Enum(eid, val) => {
                out.push(6);
                canonical::encode_u32(out, *eid);
                canonical::encode_i32(out, *val);
            }
            Self::Machine(mid) => {
                out.push(7);
                canonical::encode_u32(out, mid.0);
            }
            Self::Seq(elems) => {
                out.push(8);
                canonical::encode_u64(out, elems.len() as u64);
                for e in elems {
                    e.encode_canonical(out);
                }
            }
            Self::Set(elems) => {
                out.push(9);
                canonical::encode_u64(out, elems.len() as u64);
                for e in elems {
                    e.encode_canonical(out);
                }
            }
            Self::Map(entries) => {
                out.push(10);
                canonical::encode_u64(out, entries.len() as u64);
                for (k, v) in entries {
                    k.encode_canonical(out);
                    v.encode_canonical(out);
                }
            }
            Self::Tuple(elems) => {
                out.push(11);
                canonical::encode_u64(out, elems.len() as u64);
                for e in elems {
                    e.encode_canonical(out);
                }
            }
            Self::Foreign(pf) => {
                out.push(12);
                pf.encode_canonical(out);
            }
            Self::NamedTuple(schema, elems) => {
                out.push(13);
                canonical::encode_u32(out, *schema);
                canonical::encode_u64(out, elems.len() as u64);
                for e in elems {
                    e.encode_canonical(out);
                }
            }
            Self::InternedStr(id) => {
                out.push(14);
                canonical::encode_u32(out, id.0);
            }
        }
    }
}

impl PartialEq for PortableValue {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Null, Self::Null) => true,
            (Self::Bool(a), Self::Bool(b)) => a == b,
            (Self::Int(a), Self::Int(b)) => a == b,
            (Self::FloatBits(a), Self::FloatBits(b)) => {
                canonical_float_bits(*a) == canonical_float_bits(*b)
            }
            (Self::Str(a), Self::Str(b)) => a == b,
            (Self::InternedStr(a), Self::InternedStr(b)) => a == b,
            (Self::Event(a), Self::Event(b)) => a == b,
            (Self::Enum(ea, va), Self::Enum(eb, vb)) => ea == eb && va == vb,
            (Self::Machine(a), Self::Machine(b)) => a == b,
            (Self::Seq(a), Self::Seq(b))
            | (Self::Set(a), Self::Set(b))
            | (Self::Tuple(a), Self::Tuple(b)) => a == b,
            (Self::Map(a), Self::Map(b)) => a == b,
            (Self::Foreign(a), Self::Foreign(b)) => a == b,
            (Self::NamedTuple(sa, a), Self::NamedTuple(sb, b)) => sa == sb && a == b,
            _ => false,
        }
    }
}

impl Eq for PortableValue {}

impl Hash for PortableValue {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.tag().hash(state);
        match self {
            Self::Null => {}
            Self::Bool(b) => b.hash(state),
            Self::Int(i) => i.hash(state),
            Self::FloatBits(bits) => canonical_float_bits(*bits).hash(state),
            Self::Str(s) => s.hash(state),
            Self::InternedStr(id) => id.hash(state),
            Self::Event(id) => id.hash(state),
            Self::Enum(eid, val) => {
                eid.hash(state);
                val.hash(state);
            }
            Self::Machine(mid) => mid.hash(state),
            Self::Seq(elems) | Self::Set(elems) | Self::Tuple(elems) => elems.hash(state),
            Self::Map(entries) => entries.hash(state),
            Self::Foreign(pf) => pf.hash(state),
            Self::NamedTuple(schema, elems) => {
                schema.hash(state);
                elems.hash(state);
            }
        }
    }
}

impl PartialOrd for PortableValue {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for PortableValue {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Self::Null, Self::Null) => Ordering::Equal,
            (Self::Bool(a), Self::Bool(b)) => a.cmp(b),
            (Self::Int(a), Self::Int(b)) => a.cmp(b),
            (Self::FloatBits(a), Self::FloatBits(b)) => {
                let fa = f64::from_bits(canonical_float_bits(*a));
                let fb = f64::from_bits(canonical_float_bits(*b));
                fa.total_cmp(&fb)
            }
            (Self::Str(a), Self::Str(b)) => a.cmp(b),
            (Self::InternedStr(a), Self::InternedStr(b)) => a.cmp(b),
            (Self::Event(a), Self::Event(b)) => a.cmp(b),
            (Self::Enum(ea, va), Self::Enum(eb, vb)) => ea.cmp(eb).then_with(|| va.cmp(vb)),
            (Self::Machine(a), Self::Machine(b)) => a.cmp(b),
            (Self::Seq(a), Self::Seq(b))
            | (Self::Set(a), Self::Set(b))
            | (Self::Tuple(a), Self::Tuple(b)) => a.cmp(b),
            (Self::Map(a), Self::Map(b)) => a.cmp(b),
            (Self::Foreign(a), Self::Foreign(b)) => a.cmp(b),
            (Self::NamedTuple(sa, a), Self::NamedTuple(sb, b)) => sa.cmp(sb).then_with(|| a.cmp(b)),
            _ => self.tag().cmp(&other.tag()),
        }
    }
}

const _: () = {
    fn assert_send_sync<T: Send + Sync>() {}
    let _ = assert_send_sync::<PortableValue>;
};

/// Local OS filesystem [`Host`] adapter used by [`ForeignCheckHarness`].
struct FsHost;

impl Host for FsHost {
    fn read_to_string(&self, path: &str) -> Result<String, String> {
        std::fs::read_to_string(path).map_err(|e| e.to_string())
    }

    fn exists(&self, path: &str) -> bool {
        Path::new(path).exists()
    }

    fn is_dir(&self, path: &str) -> bool {
        Path::new(path).is_dir()
    }

    fn read_dir(&self, dir: &str) -> Result<Vec<String>, String> {
        let mut entries = Vec::new();
        for entry in std::fs::read_dir(dir).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            entries.push(entry.path().to_string_lossy().into_owned());
        }
        entries.sort();
        Ok(entries)
    }

    fn canonicalize(&self, path: &str) -> Result<String, String> {
        std::fs::canonicalize(path)
            .map(|p| p.to_string_lossy().into_owned())
            .map_err(|e| e.to_string())
    }

    fn write_file(&mut self, path: &str, contents: &str) -> Result<(), String> {
        let p = Path::new(path);
        if let Some(parent) = p.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(p, contents).map_err(|e| e.to_string())
    }

    fn write_stdout(&mut self, _text: &str) {}

    fn write_stderr(&mut self, _text: &str) {}
}

/// One-line `cargo test` harness compiling a `.pproj` or `.p` files (with
/// `ignore_foreign_files: true`) and executing `p-checker` with a Rust [`ForeignRegistry`].
pub struct ForeignCheckHarness {
    compile_output: CompileOutput,
    code: Arc<Code>,
    registry: Arc<ForeignRegistry>,
}

impl ForeignCheckHarness {
    /// Compiles a `.pproj` file on disk with `ignore_foreign_files: true` (ignoring legacy
    /// `.cs`/`.java` files in tutorial `.pproj`s) and attaches `registry`.
    pub fn from_pproj(
        pproj_path: impl AsRef<Path>,
        registry: Arc<ForeignRegistry>,
    ) -> Result<Self, String> {
        let opts = CompileOptions {
            pproj: Some(pproj_path.as_ref().to_string_lossy().into_owned()),
            ignore_foreign_files: true,
            ..CompileOptions::default()
        };
        Self::compile_with_host(&FsHost, &opts, registry)
    }

    /// Compiles one or more `.p` files (or directories) on disk with `ignore_foreign_files: true`
    /// and attaches `registry`.
    pub fn from_pfiles<I, P>(pfiles: I, registry: Arc<ForeignRegistry>) -> Result<Self, String>
    where
        I: IntoIterator<Item = P>,
        P: AsRef<Path>,
    {
        let opts = CompileOptions {
            pfiles: pfiles
                .into_iter()
                .map(|p| p.as_ref().to_string_lossy().into_owned())
                .collect(),
            ignore_foreign_files: true,
            ..CompileOptions::default()
        };
        Self::compile_with_host(&FsHost, &opts, registry)
    }

    /// Compiles an in-memory `.p` source string via [`MemHost`] and attaches `registry`.
    pub fn from_inline_p(
        file_name: &str,
        source: &str,
        registry: Arc<ForeignRegistry>,
    ) -> Result<Self, String> {
        let mut host = MemHost::new();
        let vpath = if file_name.starts_with('/') {
            file_name.to_string()
        } else {
            format!("/virtual/{file_name}")
        };
        host.add_file(&vpath, source);
        let opts = CompileOptions {
            pfiles: vec![vpath],
            ignore_foreign_files: true,
            ..CompileOptions::default()
        };
        Self::compile_with_host(&host, &opts, registry)
    }

    /// Compiles multiple in-memory `.p` files via [`MemHost`] and attaches `registry`.
    pub fn from_inline_files<I, K, V>(
        files: I,
        registry: Arc<ForeignRegistry>,
    ) -> Result<Self, String>
    where
        I: IntoIterator<Item = (K, V)>,
        K: AsRef<str>,
        V: Into<String>,
    {
        let mut host = MemHost::new();
        let mut pfiles = Vec::new();
        for (name, src) in files {
            let name = name.as_ref();
            let vpath = if name.starts_with('/') {
                name.to_string()
            } else {
                format!("/virtual/{name}")
            };
            host.add_file(&vpath, src.into());
            pfiles.push(vpath);
        }
        let opts = CompileOptions {
            pfiles,
            ignore_foreign_files: true,
            ..CompileOptions::default()
        };
        Self::compile_with_host(&host, &opts, registry)
    }

    fn compile_with_host(
        host: &dyn Host,
        opts: &CompileOptions,
        registry: Arc<ForeignRegistry>,
    ) -> Result<Self, String> {
        let out = compile(host, opts);
        if !out.ok || out.core_ir.is_none() {
            let rendered: Vec<String> = out
                .diagnostics
                .iter()
                .filter(|d| d.severity == Severity::Error)
                .map(|d| d.render_pretty(&out.source_map))
                .collect();
            return Err(format!("P compilation failed:\n{}", rendered.join("\n")));
        }

        let core = out.core_ir.as_ref().unwrap();
        let code = compile_program(core).map_err(|diags| {
            let rendered: Vec<String> = diags
                .iter()
                .map(|d| d.render_pretty(&out.source_map))
                .collect();
            format!("VM bytecode compilation failed:\n{}", rendered.join("\n"))
        })?;

        Ok(Self {
            compile_output: out,
            code,
            registry,
        })
    }

    /// Returns the compiled VM bytecode [`Code`].
    pub fn code(&self) -> &Arc<Code> {
        &self.code
    }

    /// Returns the lowered [`CoreProgram`].
    pub fn core_ir(&self) -> &CoreProgram {
        self.compile_output
            .core_ir
            .as_ref()
            .expect("ForeignCheckHarness always holds valid CoreProgram")
    }

    /// Returns the attached [`ForeignRegistry`].
    pub fn registry(&self) -> &Arc<ForeignRegistry> {
        &self.registry
    }

    /// Lists all compiled test plan names.
    pub fn plan_names(&self) -> Vec<&str> {
        self.code.plans.iter().map(|p| p.name.as_str()).collect()
    }

    /// Resolves a test case name (or defaults to plan 0 when `None`).
    pub fn resolve_plan_index(&self, test_case: Option<&str>) -> Result<usize, String> {
        if self.code.plans.iter().all(|p| p.main.is_none()) {
            return Err("compiled P project declares no test".to_string());
        }
        match test_case {
            None => Ok(0),
            Some(name) => self
                .code
                .plans
                .iter()
                .position(|p| p.name.as_str() == name)
                .ok_or_else(|| {
                    format!(
                        "test case '{name}' not found; available plans: [{}]",
                        self.plan_names().join(", ")
                    )
                }),
        }
    }

    /// Constructs a fresh `p-vm` [`Runtime`] for `test_case` with the attached foreign registry.
    pub fn new_runtime(&self, test_case: Option<&str>) -> Result<Runtime, String> {
        let plan_idx = self.resolve_plan_index(test_case)?;
        Runtime::new(Arc::clone(&self.code), plan_idx, Arc::clone(&self.registry))
            .map_err(|e| format!("failed to initialize VM runtime: {e:?}"))
    }

    /// Runs randomized [`BugFindingEngine`] on `test_case` (or plan 0 if `None`).
    pub fn check_bugfinding(
        &self,
        test_case: Option<&str>,
        config: &CheckConfig,
    ) -> Result<CheckOutcome, String> {
        let plan_idx = self.resolve_plan_index(test_case)?;
        Ok(BugFindingEngine::check_with_context(
            Arc::clone(&self.code),
            plan_idx,
            Arc::clone(&self.registry),
            Some(self.core_ir()),
            Some(&self.compile_output.source_map),
            config,
            None,
        ))
    }

    /// Runs [`BugFindingEngine`] on the plans that `p check -tc <test_case>` selects: the test of
    /// that name, all variants of a parametric test, or every test if `None`. A model without tests
    /// gives one report that says so.
    pub fn check_selected_bugfinding(
        &self,
        test_case: Option<&str>,
        config: &CheckConfig,
    ) -> Result<Vec<CheckReport>, String> {
        let plans = p_driver::select_plans(&self.code, test_case)?;
        let mut reports: Vec<CheckReport> = plans
            .into_iter()
            .map(|plan_idx| {
                BugFindingEngine::check_with_context(
                    Arc::clone(&self.code),
                    plan_idx,
                    Arc::clone(&self.registry),
                    Some(self.core_ir()),
                    Some(&self.compile_output.source_map),
                    config,
                    None,
                )
                .report
            })
            .collect();
        if reports.is_empty() {
            reports.push(CheckReport::no_tests("bugfinding"));
        }
        for report in &mut reports {
            report.not_evaluated = NotEvaluated::of(self.core_ir());
        }
        Ok(reports)
    }

    /// Runs unified `PEx` [`ExplicitEngine`] on `test_case` (or plan 0 if `None`).
    pub fn check_explicit(
        &self,
        test_case: Option<&str>,
        config: &ExplicitConfig,
    ) -> Result<ExplicitOutcome, String> {
        let plan_idx = self.resolve_plan_index(test_case)?;
        Ok(ExplicitEngine::run(
            self.core_ir(),
            Arc::clone(&self.code),
            plan_idx,
            Arc::clone(&self.registry),
            config,
        ))
    }

    /// Steps a live [`Runtime`] with deterministic PRNG selection and verifies after
    /// initialization and after every single step that `p-vm`'s O(k) incremental `u128` hash
    /// equals full from-scratch [`hash_full`].
    ///
    /// Returns the number of VM steps executed and verified.
    pub fn verify_incremental_hash_invariants(
        &self,
        test_case: Option<&str>,
        max_steps: usize,
        seed: u64,
    ) -> Result<usize, String> {
        let mut rt = self.new_runtime(test_case)?;
        let inc0 = rt.state_hash_u128();
        let full0 = hash_full(&rt);
        if inc0 != full0 {
            return Err(format!(
                "initial incremental state hash mismatch: incremental={inc0:#034x} != full={full0:#034x}"
            ));
        }

        let mut rng = seed ^ 0x9e37_79b9_7f4a_7c15;
        let mut steps = 0usize;
        for step in 0..max_steps {
            let enabled = rt.enabled_actions();
            if enabled.is_empty() {
                break;
            }
            // Deterministic SplitMix64 step.
            rng = rng.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = rng;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            z ^= z >> 31;
            let action = enabled[(z as usize) % enabled.len()];

            rt.step(action)
                .map_err(|e| format!("VM error at step {step}: {e:?}"))?;
            steps += 1;

            let inc = rt.state_hash_u128();
            let full = hash_full(&rt);
            if inc != full {
                return Err(format!(
                    "incremental state hash mismatch at step {steps}: incremental={inc:#034x} != full={full:#034x}"
                ));
            }
        }

        Ok(steps)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use p_vm::value::EMPTY_STR_ID;

    #[derive(Clone, Debug, Default, Eq, PartialEq, Hash)]
    struct DummyForeign {
        tag: String,
        val: i64,
    }

    impl PForeignValue for DummyForeign {
        fn encode_canonical(&self, out: &mut Vec<u8>) {
            canonical::encode_str(out, &self.tag);
            canonical::encode_i64(out, self.val);
        }

        fn type_name(&self) -> &'static str {
            "DummyForeign"
        }
    }

    #[test]
    fn builder_registers_default_and_named_types_and_functions() {
        let reg = ForeignSdkBuilder::new()
            .register_type::<DummyForeign>()
            .register_named_type::<DummyForeign>("tCustomAlias")
            .register_fn("AddPair", |a| {
                args::expect_arity(a, 2, "AddPair")?;
                Ok(args::wrap_int(args::arg_int(a, 0)? + args::arg_int(a, 1)?))
            })
            .build();

        assert!(reg.has_type("DummyForeign"));
        assert!(reg.has_type("tCustomAlias"));
        assert!(reg.has_fn("AddPair"));
        assert!(reg.default_value("tCustomAlias").is_some());
        assert_eq!(
            reg.call_fn("AddPair", &[args::wrap_int(10), args::wrap_int(32)])
                .unwrap(),
            Value::Int(42)
        );
    }

    #[test]
    fn args_helpers_extract_and_validate_all_types() {
        let f_val = args::wrap_foreign(DummyForeign {
            tag: "ok".into(),
            val: 7,
        });
        let tup = args::wrap_tuple(vec![args::wrap_int(1), args::wrap_bool(true)]);
        let seq = args::wrap_seq(vec![args::wrap_int(2), args::wrap_int(3)]);
        let set = args::wrap_set([args::wrap_int(5), args::wrap_int(4)]);
        let map = args::wrap_map([(args::wrap_int(1), args::wrap_bool(false))]);

        let all = [
            args::wrap_int(-9),
            args::wrap_bool(true),
            args::wrap_float(2.5),
            f_val,
            tup,
            seq,
            set,
            map,
        ];

        assert!(args::expect_arity(&all, 8, "TestFn").is_ok());
        assert!(args::expect_arity(&all, 2, "TestFn").is_err());

        assert_eq!(args::arg_int(&all, 0).unwrap(), -9);
        assert!(args::arg_bool(&all, 1).unwrap());
        assert!((args::arg_float(&all, 2).unwrap() - 2.5).abs() < f64::EPSILON);
        let df = args::arg_foreign::<DummyForeign>(&all, 3).unwrap();
        assert_eq!(df.val, 7);
        assert_eq!(args::arg_tuple(&all, 4).unwrap().len(), 2);
        assert_eq!(args::arg_seq(&all, 5).unwrap().len(), 2);
        assert_eq!(args::arg_set(&all, 6).unwrap().len(), 2);
        assert_eq!(args::arg_map(&all, 7).unwrap().len(), 1);

        // Type mismatch errors are clean VmError::InvalidOperation.
        assert!(args::arg_int(&all, 1).is_err());
        assert!(args::arg_bool(&all, 0).is_err());
        assert!(args::arg_float(&all, 0).is_err());
        assert!(args::arg_foreign::<DummyForeign>(&all, 0).is_err());
        assert!(args::arg_tuple(&all, 0).is_err());
        assert!(args::arg_seq(&all, 0).is_err());
        assert!(args::arg_set(&all, 0).is_err());
        assert!(args::arg_map(&all, 0).is_err());
        assert!(args::arg_at(&all, 99).is_err());
    }

    #[test]
    fn canonical_encoding_and_portable_value_round_trip() {
        let mut a = Vec::new();
        canonical::encode_i64(&mut a, -42);
        canonical::encode_u64(&mut a, 99);
        canonical::encode_bool(&mut a, true);
        canonical::encode_str(&mut a, "hello");
        canonical::encode_bytes(&mut a, &[1, 2, 3]);
        canonical::encode_f64(&mut a, -0.0);

        let mut b = Vec::new();
        canonical::encode_i64(&mut b, -42);
        canonical::encode_u64(&mut b, 99);
        canonical::encode_bool(&mut b, true);
        canonical::encode_str(&mut b, "hello");
        canonical::encode_bytes(&mut b, &[1, 2, 3]);
        canonical::encode_f64(&mut b, 0.0);
        assert_eq!(a, b, "-0.0 and +0.0 must encode identically");

        let complex = Value::tuple(vec![
            Value::Null,
            Value::Bool(true),
            Value::Int(123),
            Value::float(1.5),
            Value::Str(EMPTY_STR_ID),
            Value::Event(2),
            Value::Enum(0, 1),
            Value::Machine(MachineInstanceId(4)),
            Value::seq(vec![Value::Int(1)]),
            Value::set_from_iter([Value::Int(3), Value::Int(1)]),
            Value::map_from_iter([(Value::Int(1), Value::Bool(false))]),
            args::wrap_foreign(DummyForeign {
                tag: "nested".into(),
                val: 9,
            }),
        ]);
        let portable = PortableValue::from_value(&complex);
        let round_tripped = portable.to_value();
        assert_eq!(complex, round_tripped);

        let mut enc1 = Vec::new();
        let mut enc2 = Vec::new();
        portable.encode_canonical(&mut enc1);
        PortableValue::from_value(&round_tripped).encode_canonical(&mut enc2);
        assert_eq!(enc1, enc2);
    }
}
