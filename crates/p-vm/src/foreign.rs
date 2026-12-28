//! Rust-only foreign value traits and registry (Rule #2 & Contract 4).

use std::any::Any;
use std::collections::BTreeMap;
use std::fmt::{self, Debug};
use std::hash::{Hash, Hasher};
use std::rc::Rc;

use crate::meta::VmError;
use crate::value::{ForeignBox, Value};

/// Ergonomic user trait for Rust foreign types embedded in P (`p-vm`).
pub trait PForeignValue: Clone + Eq + PartialEq + Hash + Debug + Send + Sync + 'static {
    fn encode_canonical(&self, out: &mut Vec<u8>);
    fn type_name(&self) -> &'static str;
}

/// Object-safe wrapper trait stored inside a thin-boxed `Value::Foreign(Rc<ForeignBox>)`.
pub trait ForeignType: Any + Debug + Send + Sync {
    fn as_any(&self) -> &dyn Any;
    fn clone_box(&self) -> Box<dyn ForeignType>;
    fn eq_dyn(&self, other: &dyn ForeignType) -> bool;
    fn hash_dyn(&self, state: &mut dyn Hasher);
    fn encode_canonical(&self, out: &mut Vec<u8>);
    fn type_name(&self) -> &'static str;
}

impl<T: PForeignValue> ForeignType for T {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn clone_box(&self) -> Box<dyn ForeignType> {
        Box::new(self.clone())
    }

    fn eq_dyn(&self, other: &dyn ForeignType) -> bool {
        other
            .as_any()
            .downcast_ref::<T>()
            .is_some_and(|rhs| self == rhs)
    }

    fn hash_dyn(&self, mut state: &mut dyn Hasher) {
        self.hash(&mut state);
    }

    fn encode_canonical(&self, out: &mut Vec<u8>) {
        PForeignValue::encode_canonical(self, out);
    }

    fn type_name(&self) -> &'static str {
        PForeignValue::type_name(self)
    }
}

/// Constructor producing the default value for a registered Rust foreign type.
pub type ForeignTypeCtor = Box<dyn Fn() -> Box<dyn ForeignType> + Send + Sync>;

/// Rust foreign function invoked from `p-vm` bytecode (`fun foo(...) : T;` without body).
pub type ForeignFn = Box<dyn Fn(&[Value]) -> Result<Value, VmError> + Send + Sync>;

/// Registry of Rust foreign type constructors and foreign functions.
///
/// `ForeignRegistry` is `Send + Sync` so a single `Arc<ForeignRegistry>` can be shared
/// across parallel checker worker threads.
#[derive(Default)]
pub struct ForeignRegistry {
    types: BTreeMap<String, ForeignTypeCtor>,
    fns: BTreeMap<String, ForeignFn>,
}

impl ForeignRegistry {
    /// Creates an empty foreign registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a constructor producing the default value for foreign type `name`.
    pub fn register_type<F>(&mut self, name: impl Into<String>, ctor: F) -> &mut Self
    where
        F: Fn() -> Box<dyn ForeignType> + Send + Sync + 'static,
    {
        self.types.insert(name.into(), Box::new(ctor));
        self
    }

    /// Convenience registration for a [`PForeignValue`] that implements [`Default`],
    /// keyed under `T::default().type_name()`.
    pub fn register_default_type<T: PForeignValue + Default>(&mut self) -> &mut Self {
        let name = T::default().type_name().to_string();
        self.register_type(name, || Box::new(T::default()))
    }

    /// Returns `true` if a constructor is registered for foreign type `name`.
    pub fn has_type(&self, name: &str) -> bool {
        self.types.contains_key(name)
    }

    /// Constructs the default [`Value::Foreign`] for `name`, if registered.
    pub fn default_value(&self, name: &str) -> Option<Value> {
        self.types
            .get(name)
            .map(|ctor| Value::Foreign(Rc::new(ForeignBox(ctor()))))
    }

    /// Registers a foreign function `name` callable from P bytecode.
    pub fn register_fn<F>(&mut self, name: impl Into<String>, f: F) -> &mut Self
    where
        F: Fn(&[Value]) -> Result<Value, VmError> + Send + Sync + 'static,
    {
        self.fns.insert(name.into(), Box::new(f));
        self
    }

    /// Returns `true` if a foreign function named `name` is registered.
    pub fn has_fn(&self, name: &str) -> bool {
        self.fns.contains_key(name)
    }

    /// Invokes registered foreign function `name` with `args`.
    pub fn call_fn(&self, name: &str, args: &[Value]) -> Result<Value, VmError> {
        let f = self.fns.get(name).ok_or_else(|| {
            VmError::InvalidOperation(format!("unregistered foreign function '{name}'"))
        })?;
        f(args)
    }

    /// Returns the names of all registered foreign types (sorted).
    pub fn type_names(&self) -> impl Iterator<Item = &str> {
        self.types.keys().map(String::as_str)
    }

    /// Returns the names of all registered foreign functions (sorted).
    pub fn fn_names(&self) -> impl Iterator<Item = &str> {
        self.fns.keys().map(String::as_str)
    }
}

impl Debug for ForeignRegistry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ForeignRegistry")
            .field("types", &self.types.keys().collect::<Vec<_>>())
            .field("fns", &self.fns.keys().collect::<Vec<_>>())
            .finish()
    }
}

const _: () = {
    fn assert_send_sync<T: Send + Sync>() {}
    let _ = assert_send_sync::<ForeignRegistry>;
};

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Debug, Default, Eq, PartialEq, Hash)]
    struct CounterForeign(i64);

    impl PForeignValue for CounterForeign {
        fn encode_canonical(&self, out: &mut Vec<u8>) {
            out.extend_from_slice(&self.0.to_le_bytes());
        }

        fn type_name(&self) -> &'static str {
            "CounterForeign"
        }
    }

    #[test]
    fn foreign_registry_registers_types_and_functions() {
        let mut reg = ForeignRegistry::new();
        reg.register_default_type::<CounterForeign>();
        reg.register_fn("BumpCounter", |args| match args {
            [Value::Foreign(fb), Value::Int(delta)] => {
                let cur = fb
                    .0
                    .as_any()
                    .downcast_ref::<CounterForeign>()
                    .ok_or_else(|| VmError::InvalidOperation("expected CounterForeign".into()))?;
                Ok(Value::Foreign(Rc::new(ForeignBox(Box::new(
                    CounterForeign(cur.0 + *delta),
                )))))
            }
            _ => Err(VmError::InvalidOperation("bad args".into())),
        });

        assert!(reg.has_type("CounterForeign"));
        assert!(reg.has_fn("BumpCounter"));
        assert!(!reg.has_fn("Missing"));

        let v0 = reg.default_value("CounterForeign").expect("default value");
        let v1 = reg
            .call_fn("BumpCounter", &[v0.clone(), Value::Int(5)])
            .expect("bump");
        assert_ne!(v0, v1);

        let err = reg.call_fn("Missing", &[]).unwrap_err();
        assert!(matches!(err, VmError::InvalidOperation(_)));
    }
}
