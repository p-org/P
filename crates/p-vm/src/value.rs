//! Compact 16-byte `Value` representation (Contract 4).
//!
//! Compile-time invariant: `size_of::<Value>() == 16` on 64-bit targets (`<= 16` on `wasm32`).

use std::rc::Rc;

use crate::foreign::ForeignType;
use crate::meta::MachineInstanceId;

/// Interned string identifier.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash, Ord, PartialOrd)]
pub struct StrId(pub u32);

/// Thin-boxed foreign value wrapper (single pointer inside `Value`).
#[derive(Debug)]
pub struct ForeignBox(pub Box<dyn ForeignType>);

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
}

#[cfg(target_pointer_width = "64")]
const _: () = assert!(std::mem::size_of::<Value>() == 16);
const _: () = assert!(std::mem::size_of::<Value>() <= 16);
