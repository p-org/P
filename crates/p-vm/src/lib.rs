#![forbid(unsafe_code)]
//! Threadless 3-address register bytecode VM, 16-byte [`Value`], incremental `u128` hashing,
//! canonical `Box<[u8]>` state codec, and [`VmStepper`] interface (Contract 4).

pub mod buffer;
pub(crate) mod builtins;
pub mod code;
pub mod codec;
pub mod compile;
pub mod foreign;
pub mod hash;
pub mod meta;
pub mod property;
pub mod replay;
pub mod runtime;
pub mod value;

pub use crate::buffer::BufferKind;
pub use crate::foreign::{ForeignRegistry, ForeignType, PForeignValue};
pub use crate::meta::{
    ActionKind, FairStep, MachineInstanceId, SendTarget, StepAction, TemperatureSummary,
    TransitionMeta, VmError,
};
pub use crate::value::{ForeignBox, StrId, Value};

/// Frozen execution contract implemented by `p_vm::runtime::Runtime` and deterministic mock
/// steppers in `p-checker` tests.
pub trait VmStepper {
    fn enabled_actions(&self) -> Vec<StepAction>;
    fn step(&mut self, action: StepAction) -> Result<TransitionMeta, VmError>;
    fn state_hash_u128(&mut self) -> u128;
    fn encode_canonical(&self) -> Box<[u8]>;
    fn is_accepting_or_hot(&self) -> TemperatureSummary;
}
