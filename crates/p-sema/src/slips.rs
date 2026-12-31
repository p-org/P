//! What to write instead of a name, a type or a call that comes from another language, and instead
//! of a value with a type that does not fit. The hints of the parser are in `p-syntax`.

use p_syntax::ast::{Expr, Ident};

use crate::check::BodyChecker;
use crate::ty::{PType, is_assignable_from};

/// For an unknown variable.
pub(crate) fn hint_for_name(name: &str) -> Option<&'static str> {
    Some(match name {
        "True" | "TRUE" => "write `true`",
        "False" | "FALSE" => "write `false`",
        "None" | "nil" | "NULL" | "Null" | "nullptr" | "undefined" | "Nothing" => {
            "write `none`, in a variable of a type such as `option[int]`"
        }
        "self" | "Self" | "me" => "the machine itself is `this`",
        "console" | "System" | "fmt" => PRINT,
        _ => return None,
    })
}

/// For an unknown type. The parser has reported those with brackets, such as `list[int]`.
pub(crate) fn hint_for_type_name(name: &str) -> Option<&'static str> {
    Some(match name {
        "boolean" | "Boolean" | "Bool" => "write `bool`",
        "integer" | "Integer" | "Int" | "long" | "Long" | "short" | "byte" | "uint" | "nat"
        | "Nat" | "number" | "i32" | "i64" | "u32" | "u64" | "int32" | "int64" => "write `int`",
        "double" | "Double" | "real" | "Real" | "f32" | "f64" => "write `float`",
        "str" | "char" | "text" | "Text" => "write `string`",
        "void" | "unit" | "Unit" => "leave it out: a function without a result has no type",
        "list" | "List" | "array" | "Array" | "vector" | "Vec" => "write `seq[int]`, for example",
        "Set" => "write `set[int]`, for example",
        "Map" | "dict" | "Dict" | "HashMap" => "write `map[int, string]`, for example",
        "Option" | "Optional" | "Maybe" => "write `option[int]`, for example",
        _ => return None,
    })
}

const PRINT: &str = "write `print \"..\";` or `print f\"x is {x}\";`";
pub(crate) const TEXT: &str = "write `f\"{x}\"` to get the text of a value";

impl BodyChecker<'_> {
    /// For a call of an unknown function.
    pub(crate) fn hint_for_call(&self, name: &Ident) -> Option<String> {
        let word = name.as_str();
        if let Some(event) = self.prog.event_by_name.get(&self.prog.full_name(name)) {
            let payload = match self.prog.events[event.0 as usize].payload {
                PType::Null => "",
                _ => ", ..",
            };
            return Some(format!(
                "write `send target, {word}{payload};` or `raise {word}{payload};`"
            ));
        }
        if self
            .prog
            .machine_by_name
            .contains_key(&self.prog.full_name(name))
        {
            return Some(format!("write `new {word}(..)`"));
        }
        let hint = match word {
            "len" | "length" | "size" | "count" => "write `s.size()`",
            "append" | "push" | "add" => {
                "write `s.append(x);` for a list and `s.add(x);` for a set"
            }
            "contains" | "includes" => "write `x in s` or `s.contains(x)`",
            "range" => "write `0 ..< n`",
            "println" | "printf" | "puts" | "echo" | "log" => PRINT,
            "random" | "rand" | "randint" | "nondet" => {
                "write `choose(n)` for a number from 0 to n, and `$` for true or false"
            }
            "str" | "String" | "toString" | "to_string" => TEXT,
            "not" => "write `!`",
            _ => return None,
        };
        Some(hint.to_string())
    }

    /// For `base.field`, where the type of `base` has no fields.
    pub(crate) fn hint_for_field(&self, base: &Expr, ty: &PType, field: &str) -> Option<String> {
        match ty {
            PType::NamedMachine(_) | PType::Machine if matches!(base, Expr::This(_)) => {
                Some(format!("write `{field}`, without `this`"))
            }
            PType::NamedMachine(_) | PType::Machine => Some(
                "a machine cannot read a variable of another one; ask for the value with an event"
                    .to_string(),
            ),
            _ => self.hint_for_missing_parentheses(ty, field),
        }
    }

    /// For `target.name(..)`, where `target` is a machine.
    pub(crate) fn hint_for_machine_call(&self, name: &Ident) -> String {
        match self
            .prog
            .event_by_name
            .contains_key(&self.prog.full_name(name))
        {
            true => format!(
                "write `send target, {};`, with the payload after another comma",
                name.name
            ),
            false => {
                "a machine cannot call a function of another one; send it an event".to_string()
            }
        }
    }

    /// For a value of type `actual` where the program needs an `expected`.
    pub(crate) fn hint_for_value(&self, expected: &PType, actual: &PType) -> Option<String> {
        let hint = match (expected, actual) {
            (_, PType::Option(t)) if is_assignable_from(expected, t, self.prog) => {
                "`if (var x = ..) { .. }` gives the value inside an option"
            }
            (PType::NamedTuple(..), _) => return hint_for_record(expected),
            (PType::String, _) => TEXT,
            (PType::Float, PType::Int) => "write `1.0` instead of `1`, and `x to float` for others",
            (PType::Int, PType::Float) => "write `x to int` to drop the part after the point",
            (PType::Machine | PType::NamedMachine(_), PType::Event) => {
                "`send` has the target first: `send target, event;`"
            }
            _ => return None,
        };
        Some(hint.to_string())
    }
}

/// How to write a value of a type with named fields.
pub(crate) fn hint_for_record(ty: &PType) -> Option<String> {
    let PType::NamedTuple(fields) = ty else {
        return None;
    };
    let fields: Vec<String> = fields
        .iter()
        .map(|(name, _)| format!("{name} = .."))
        .collect();
    Some(format!("write `({})`", fields.join(", ")))
}

/// For a wrong field of a value with named fields, or an index into it.
pub(crate) fn hint_for_fields(ty: &PType) -> Option<String> {
    let PType::NamedTuple(fields) = ty else {
        return None;
    };
    let fields: Vec<String> = fields
        .iter()
        .map(|(name, _)| format!("`.{name}`"))
        .collect();
    Some(match &fields[..] {
        [field] => format!("its only field is {field}"),
        _ => format!("its fields are {}", fields.join(", ")),
    })
}
