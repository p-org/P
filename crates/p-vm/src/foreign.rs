//! Rust-only foreign value traits and registry (Rule #2 & Contract 4).

use std::any::Any;
use std::fmt::Debug;
use std::hash::{Hash, Hasher};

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

/// Registry of Rust foreign type constructors and foreign functions (expanded in Wave 2B/4).
#[derive(Default, Debug)]
pub struct ForeignRegistry;
