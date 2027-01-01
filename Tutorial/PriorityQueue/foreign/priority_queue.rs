//! The type `tPriorityQueue` of the model and its functions, in Rust.
//!
//! `p check --allow-foreign` compiles this file and calls it. The model is explored many times, so
//! every function returns a new queue and leaves the old one as it is.

use p_foreign_abi::{ForeignSdkBuilder, PForeignValue, PortableValue, VmError, args, canonical};

/// The entries are always sorted by priority and value. So two queues with the same entries are
/// equal, in whatever order they were added.
#[derive(Clone, Debug, Default, Eq, PartialEq, Hash)]
struct PriorityQueueForeign {
    entries: Vec<(i64, PortableValue)>,
}

impl PriorityQueueForeign {
    fn with_added(&self, elem: PortableValue, priority: i64) -> Self {
        let mut next = self.clone();
        next.entries.push((priority, elem));
        next.entries.sort();
        next
    }

    fn pop_highest_priority(&self) -> Result<(PortableValue, Self), VmError> {
        if self.entries.is_empty() {
            return Err(VmError::InvalidOperation(
                "RemoveElement called on empty tPriorityQueue".into(),
            ));
        }
        let mut next = self.clone();
        let (_, elem) = next.entries.remove(0);
        Ok((elem, next))
    }

    fn choose_deterministic(&self) -> Result<PortableValue, VmError> {
        let (_, elem) = self.entries.first().ok_or_else(|| {
            VmError::InvalidOperation("ChooseElement called on empty tPriorityQueue".into())
        })?;
        Ok(elem.clone())
    }

    fn len(&self) -> i64 {
        self.entries.len() as i64
    }
}

impl PForeignValue for PriorityQueueForeign {
    fn encode_canonical(&self, out: &mut Vec<u8>) {
        canonical::encode_u64(out, self.entries.len() as u64);
        for (priority, elem) in &self.entries {
            canonical::encode_i64(out, *priority);
            elem.encode_canonical(out);
        }
    }

    fn type_name(&self) -> &'static str {
        "tPriorityQueue"
    }
}

/// Gives each foreign function of the model its code.
pub fn register_foreign(builder: ForeignSdkBuilder) -> ForeignSdkBuilder {
    builder
        .register_type::<PriorityQueueForeign>()
        .register_fn("CreatePriorityQueue", |a| {
            args::expect_arity(a, 0, "CreatePriorityQueue")?;
            Ok(args::wrap_foreign(PriorityQueueForeign::default()))
        })
        .register_fn("AddElement", |a| {
            args::expect_arity(a, 3, "AddElement")?;
            let q = args::arg_foreign::<PriorityQueueForeign>(a, 0)?;
            let elem = PortableValue::from_value(args::arg_at(a, 1)?);
            let priority = args::arg_int(a, 2)?;
            Ok(args::wrap_foreign(q.with_added(elem, priority)))
        })
        .register_fn("ChooseElement", |a| {
            args::expect_arity(a, 1, "ChooseElement")?;
            let q = args::arg_foreign::<PriorityQueueForeign>(a, 0)?;
            Ok(q.choose_deterministic()?.to_value())
        })
        .register_fn("RemoveElement", |a| {
            args::expect_arity(a, 1, "RemoveElement")?;
            let q = args::arg_foreign::<PriorityQueueForeign>(a, 0)?;
            let (elem, updated) = q.pop_highest_priority()?;
            Ok(args::wrap_tuple(vec![
                elem.to_value(),
                args::wrap_foreign(updated),
            ]))
        })
        .register_fn("CountElement", |a| {
            args::expect_arity(a, 1, "CountElement")?;
            let q = args::arg_foreign::<PriorityQueueForeign>(a, 0)?;
            Ok(args::wrap_int(q.len()))
        })
        .register_fn("AddIntToQueue", |a| {
            args::expect_arity(a, 3, "AddIntToQueue")?;
            let q = args::arg_foreign::<PriorityQueueForeign>(a, 0)?;
            let elem_int = args::arg_int(a, 1)?;
            let priority = args::arg_int(a, 2)?;
            Ok(args::wrap_foreign(
                q.with_added(PortableValue::Int(elem_int), priority),
            ))
        })
}
