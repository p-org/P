//! The operations of the library that work on whole values, such as `s.slice(1, 3)`.

use std::cmp::Ordering;

use p_ir::p_sema::hir::CollectionOp;

use crate::meta::VmError;
use crate::value::{StringInterner, Value};

/// How two numbers or strings compare. Nothing can be said about a float that is not a number.
pub(crate) fn compare_ordered(
    lhs: &Value,
    rhs: &Value,
    strings: &StringInterner,
) -> Result<Option<Ordering>, VmError> {
    match (lhs, rhs) {
        (Value::Int(a), Value::Int(b)) => Ok(Some(a.cmp(b))),
        (Value::Float(a), Value::Float(b)) => {
            Ok(f64::from_bits(*a).partial_cmp(&f64::from_bits(*b)))
        }
        (Value::Str(a), Value::Str(b)) => Ok(Some(strings.get(*a).cmp(strings.get(*b)))),
        (a, b) => Err(VmError::InvalidOperation(format!(
            "invalid ordered comparison between tag {} and tag {}",
            a.tag(),
            b.tag()
        ))),
    }
}

fn failed<T>(text: String) -> Result<T, VmError> {
    Err(VmError::InvalidOperation(text))
}

/// The value of `op` for `args`, for the operations that [`is_built_in`] names.
pub(crate) fn apply(
    op: CollectionOp,
    args: &[Value],
    strings: &StringInterner,
) -> Result<Value, VmError> {
    let elements = |v: &Value| match v {
        Value::Seq(all) | Value::Set(all) => Ok(all.clone()),
        other => failed(format!("expected a collection, found tag {}", other.tag())),
    };
    // The one that comes first in the order `wanted`, and the earlier one if they are equal.
    let better = |best: Value, x: &Value, wanted: Ordering| {
        let order = compare_ordered(x, &best, strings)?;
        Ok(if order == Some(wanted) {
            x.clone()
        } else {
            best
        })
    };
    match (op, args) {
        (CollectionOp::Concat, [s, t]) => {
            let mut all = elements(s)?.to_vec();
            all.extend(elements(t)?.iter().cloned());
            Ok(Value::seq(all))
        }
        (CollectionOp::Slice, [s, from, to]) => {
            let (all, from, to) = (elements(s)?, from.as_i64()?, to.as_i64()?);
            let size = all.len() as i64;
            if !(0 <= from && from <= to && to <= size) {
                return failed(format!(
                    "slice({from}, {to}) of a sequence with {size} elements"
                ));
            }
            Ok(Value::seq(all[from as usize..to as usize].to_vec()))
        }
        (CollectionOp::IndexOf, [s, x]) => Ok((elements(s)?.iter().position(|y| y == x))
            .map_or(Value::Null, |at| Value::Int(at as i64))),
        // The compiler adds the zero of the right type.
        (CollectionOp::Sum, [c, zero]) => {
            (elements(c)?.iter()).try_fold(zero.clone(), |sum, x| match (&sum, x) {
                (Value::Int(a), Value::Int(b)) => Ok(Value::Int(a.wrapping_add(*b))),
                (Value::Float(a), Value::Float(b)) => {
                    Ok(Value::float(f64::from_bits(*a) + f64::from_bits(*b)))
                }
                (_, other) => failed(format!("cannot add tag {}", other.tag())),
            })
        }
        (CollectionOp::Least | CollectionOp::Greatest, [c]) => {
            let all = elements(c)?;
            let Some((first, rest)) = all.split_first() else {
                return failed(match c {
                    Value::Set(_) => "the set is empty".into(),
                    _ => "the sequence is empty".into(),
                });
            };
            let wanted = match op {
                CollectionOp::Least => Ordering::Less,
                _ => Ordering::Greater,
            };
            (rest.iter()).try_fold(first.clone(), |best, x| better(best, x, wanted))
        }
        (CollectionOp::Union, [a, b]) => {
            let (a, b) = (elements(a)?, elements(b)?);
            Ok(Value::set_from_iter_with(
                a.iter().chain(b.iter()).cloned(),
                strings,
            ))
        }
        (CollectionOp::Intersect | CollectionOp::Difference, [a, b]) => {
            let keep = op == CollectionOp::Intersect;
            let mut out = Vec::new();
            for x in elements(a)?.iter() {
                if b.set_contains(x, strings)? == keep {
                    out.push(x.clone());
                }
            }
            // What is left is still in order.
            Ok(Value::Set(out.into()))
        }
        (CollectionOp::IsSubset, [a, b]) => {
            for x in elements(a)?.iter() {
                if !b.set_contains(x, strings)? {
                    return Ok(Value::Bool(false));
                }
            }
            Ok(Value::Bool(true))
        }
        (CollectionOp::Min, [a, b]) => better(a.clone(), b, Ordering::Less),
        (CollectionOp::Max, [a, b]) => better(a.clone(), b, Ordering::Greater),
        (CollectionOp::Abs, [Value::Int(n)]) => Ok(Value::Int(n.wrapping_abs())),
        (CollectionOp::Abs, [Value::Float(x)]) => Ok(Value::float(f64::from_bits(*x).abs())),
        _ => failed(format!("{op:?} cannot be applied to these values")),
    }
}

/// Whether [`apply`] computes `op`.
pub(crate) fn is_built_in(op: CollectionOp) -> bool {
    match op {
        CollectionOp::Concat
        | CollectionOp::Slice
        | CollectionOp::IndexOf
        | CollectionOp::Sum
        | CollectionOp::Least
        | CollectionOp::Greatest
        | CollectionOp::Union
        | CollectionOp::Intersect
        | CollectionOp::Difference
        | CollectionOp::IsSubset
        | CollectionOp::Min
        | CollectionOp::Max
        | CollectionOp::Abs => true,
        CollectionOp::Get
        | CollectionOp::Find
        | CollectionOp::Some
        | CollectionOp::Value
        | CollectionOp::ValueOr
        | CollectionOp::KeySet
        | CollectionOp::Last
        | CollectionOp::Contains
        | CollectionOp::Literal
        | CollectionOp::With(_) => false,
    }
}
