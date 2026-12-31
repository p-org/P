//! Canonical P types (`PType`), type interning (`TypeArena`), and P subtyping / assignability.

use std::collections::BTreeSet;

use p_span::Span;
use rustc_hash::FxHashMap;
use smol_str::SmolStr;

use crate::hir::{EnumId, EventId, EventSetId, ForeignTypeId, InterfaceId, MachineId};

/// Interned handle into [`TypeArena`].
#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash, Ord, PartialOrd)]
pub struct TypeId(pub u32);

/// Canonicalized P language type.
#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub enum PType {
    Null,
    Bool,
    Int,
    Float,
    String,
    Any,
    Event,
    Machine,
    Data,
    NamedMachine(MachineId),
    Interface(InterfaceId),
    EventSet(EventSetId),
    Enum(EnumId),
    Foreign(ForeignTypeId),
    Option(Box<PType>),
    Seq(Box<PType>),
    Set(Box<PType>),
    Map(Box<PType>, Box<PType>),
    Tuple(Vec<PType>),
    NamedTuple(Vec<(SmolStr, PType)>),
    /// Event instance type used in PLean verification quantifiers (`forall (e: ePing) :: ...`).
    EventInstance(EventId),
    /// Symmetric cascade-suppression poison type.
    Error,
}

impl PType {
    pub fn is_error(&self) -> bool {
        matches!(self, PType::Error)
    }

    pub fn is_permission(&self) -> bool {
        matches!(
            self,
            PType::NamedMachine(_) | PType::Interface(_) | PType::EventSet(_)
        )
    }

    /// Whether values of this type are machines.
    pub fn is_machine(&self) -> bool {
        *self == PType::Machine || self.is_permission()
    }

    /// What a value next to one of this type can be. Machines of any type can stand together, as in
    /// `[server, client]` or `server == client`.
    pub(crate) fn beside(&self) -> PType {
        match self {
            t if t.is_machine() => PType::Machine,
            PType::Option(t) => PType::Option(Box::new(t.beside())),
            t => t.clone(),
        }
    }

    pub fn is_numeric(&self) -> bool {
        matches!(self, PType::Int | PType::Float)
    }

    pub fn is_container(&self) -> bool {
        matches!(self, PType::Seq(_) | PType::Set(_) | PType::Map(_, _))
    }
}

/// Callback view of permission sets (receivable event sets) for subtyping checks.
pub trait PermissionProvider {
    fn machine_receives(&self, id: MachineId) -> &BTreeSet<EventId>;
    fn interface_receives(&self, id: InterfaceId) -> &BTreeSet<EventId>;
    fn event_set_events(&self, id: EventSetId) -> &BTreeSet<EventId>;

    fn type_name_for_display(&self, ty: &PType) -> String;
}

/// Returns `None` if `ty` has unbounded permissions (`any`, `machine`, `foreign`, or a container
/// containing one), or `Some(set)` for the exact finite set of embedded event permissions.
pub fn allowed_permissions(
    ty: &PType,
    perms: &dyn PermissionProvider,
) -> Option<BTreeSet<EventId>> {
    match ty {
        PType::Any | PType::Machine | PType::Foreign(_) => None,
        PType::Null
        | PType::Bool
        | PType::Int
        | PType::Float
        | PType::String
        | PType::Event
        | PType::Data
        | PType::Enum(_)
        | PType::EventInstance(_)
        | PType::Error => Some(BTreeSet::new()),
        PType::NamedMachine(id) => Some(perms.machine_receives(*id).clone()),
        PType::Interface(id) => Some(perms.interface_receives(*id).clone()),
        PType::EventSet(id) => Some(perms.event_set_events(*id).clone()),
        PType::Option(inner) | PType::Seq(inner) | PType::Set(inner) => {
            allowed_permissions(inner, perms)
        }
        PType::Map(k, v) => {
            let mut set = allowed_permissions(k, perms)?;
            set.extend(allowed_permissions(v, perms)?);
            Some(set)
        }
        PType::Tuple(elems) => {
            let mut set = BTreeSet::new();
            for e in elems {
                set.extend(allowed_permissions(e, perms)?);
            }
            Some(set)
        }
        PType::NamedTuple(fields) => {
            let mut set = BTreeSet::new();
            for (_, t) in fields {
                set.extend(allowed_permissions(t, perms)?);
            }
            Some(set)
        }
    }
}

/// P assignability (`target` can hold a value of `source`).
///
/// Mirrors P 3.0+ semantics including symmetric `PType::Error` cascade suppression.
pub fn is_assignable_from(target: &PType, source: &PType, perms: &dyn PermissionProvider) -> bool {
    if target.is_error() || source.is_error() {
        return true;
    }
    match target {
        // An empty option has no value that 'any' could hold.
        PType::Any | PType::Data if matches!(source, PType::Option(_)) => false,
        PType::Any => true,
        PType::Data => allowed_permissions(source, perms).is_some_and(|s| s.is_empty()),
        PType::Machine => matches!(source, PType::Machine | PType::Null) || source.is_permission(),
        PType::Event => matches!(source, PType::Event | PType::Null | PType::EventInstance(_)),
        PType::Null => matches!(source, PType::Null),
        PType::Bool => matches!(source, PType::Bool),
        PType::Int => matches!(source, PType::Int),
        PType::Float => matches!(source, PType::Float),
        PType::String => matches!(source, PType::String),
        PType::Enum(a) => matches!(source, PType::Enum(b) if a == b),
        PType::Foreign(a) => matches!(source, PType::Foreign(b) if a == b),
        PType::EventInstance(a) => matches!(source, PType::EventInstance(b) if a == b),
        PType::NamedMachine(_) | PType::Interface(_) | PType::EventSet(_) => {
            // Two machines are two types, even if they take the same events.
            if let (PType::NamedMachine(a), PType::NamedMachine(b)) = (target, source) {
                return a == b;
            }
            if !source.is_permission() {
                return false;
            }
            allowed_permissions(target, perms) == allowed_permissions(source, perms)
        }
        PType::Option(t_inner) => match source {
            PType::Option(s_inner) => is_assignable_from(t_inner, s_inner, perms),
            PType::Null => true,
            _ => false,
        },
        PType::Seq(t_inner) => match source {
            PType::Seq(s_inner) => is_assignable_from(t_inner, s_inner, perms),
            _ => false,
        },
        PType::Set(t_inner) => match source {
            PType::Set(s_inner) => is_assignable_from(t_inner, s_inner, perms),
            _ => false,
        },
        PType::Map(tk, tv) => match source {
            PType::Map(sk, sv) => {
                is_assignable_from(tk, sk, perms) && is_assignable_from(tv, sv, perms)
            }
            _ => false,
        },
        PType::Tuple(t_elems) => match source {
            PType::Tuple(s_elems) => {
                t_elems.len() == s_elems.len()
                    && t_elems
                        .iter()
                        .zip(s_elems.iter())
                        .all(|(t, s)| is_assignable_from(t, s, perms))
            }
            _ => false,
        },
        PType::NamedTuple(t_fields) => match source {
            PType::NamedTuple(s_fields) => {
                t_fields.len() == s_fields.len()
                    && t_fields
                        .iter()
                        .zip(s_fields.iter())
                        .all(|((tn, tt), (sn, st))| tn == sn && is_assignable_from(tt, st, perms))
            }
            _ => false,
        },
        PType::Error => true,
    }
}

/// Mutual assignability (with symmetric `PType::Error` short-circuit).
pub fn is_same_type(a: &PType, b: &PType, perms: &dyn PermissionProvider) -> bool {
    if a.is_error() || b.is_error() {
        return true;
    }
    is_assignable_from(a, b, perms) && is_assignable_from(b, a, perms)
}

/// Deduplicated type arena used by `Program` and `SemanticIndex`.
#[derive(Debug, Default)]
pub struct TypeArena {
    types: Vec<PType>,
    index: FxHashMap<PType, TypeId>,
}

impl TypeArena {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn intern(&mut self, ty: PType) -> TypeId {
        if let Some(&id) = self.index.get(&ty) {
            return id;
        }
        let id = TypeId(self.types.len() as u32);
        self.types.push(ty.clone());
        self.index.insert(ty, id);
        id
    }

    pub fn get(&self, id: TypeId) -> &PType {
        &self.types[id.0 as usize]
    }

    pub fn len(&self) -> usize {
        self.types.len()
    }

    pub fn is_empty(&self) -> bool {
        self.types.is_empty()
    }
}

/// Helper for rendering human-friendly type names in diagnostics.
pub fn format_type(ty: &PType, perms: &dyn PermissionProvider) -> String {
    match ty {
        PType::Null => "null".to_string(),
        PType::Bool => "bool".to_string(),
        PType::Int => "int".to_string(),
        PType::Float => "float".to_string(),
        PType::String => "string".to_string(),
        PType::Any => "any".to_string(),
        PType::Event => "event".to_string(),
        PType::Machine => "machine".to_string(),
        PType::Data => "data".to_string(),
        PType::Error => "<error>".to_string(),
        PType::Option(inner) => format!("option[{}]", format_type(inner, perms)),
        PType::Seq(inner) => format!("seq[{}]", format_type(inner, perms)),
        PType::Set(inner) => format!("set[{}]", format_type(inner, perms)),
        PType::Map(k, v) => format!("map[{}, {}]", format_type(k, perms), format_type(v, perms)),
        PType::Tuple(elems) => {
            let parts: Vec<String> = elems.iter().map(|t| format_type(t, perms)).collect();
            format!("({})", parts.join(", "))
        }
        PType::NamedTuple(fields) => {
            let parts: Vec<String> = fields
                .iter()
                .map(|(n, t)| format!("{n}: {}", format_type(t, perms)))
                .collect();
            format!("({})", parts.join(", "))
        }
        PType::NamedMachine(_)
        | PType::Interface(_)
        | PType::EventSet(_)
        | PType::Enum(_)
        | PType::Foreign(_)
        | PType::EventInstance(_) => perms.type_name_for_display(ty),
    }
}

/// Optional helper carrying a resolved span alongside a type.
#[derive(Debug, Clone)]
pub struct SpannedType {
    pub ty: PType,
    pub span: Span,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hir::Program;

    #[test]
    fn error_type_suppresses_cascades_symmetrically() {
        let prog = Program::default();
        for other in [PType::Int, PType::Bool, PType::String, PType::Machine] {
            assert!(is_assignable_from(&PType::Error, &other, &prog));
            assert!(is_assignable_from(&other, &PType::Error, &prog));
            assert!(is_same_type(&PType::Error, &other, &prog));
            assert!(is_same_type(&other, &PType::Error, &prog));
        }
        assert!(is_same_type(&PType::Error, &PType::Error, &prog));
    }
}
