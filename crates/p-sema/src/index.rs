//! Side-table `SemanticIndex` populated during semantic analysis for `p-lsp` (hover, go-to-def,
//! find-references, rename) without any dependency on LSP crates.

use p_span::{FileId, Span};
use rustc_hash::FxHashMap;

use crate::hir::{
    ConstId, EnumElemId, EnumId, EventId, EventSetId, ForeignTypeId, FunId, GroupId, ImplId,
    InterfaceId, InvariantId, MachineId, ModuleId, PureId, ReachableId, SpecGroupId, StateId,
    TestId, TypeDefId, VarId,
};
use crate::ty::TypeId;

/// Identifies any named semantic entity in a P program.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)]
pub enum SymbolRef {
    TypeDef(TypeDefId),
    ForeignType(ForeignTypeId),
    Enum(EnumId),
    EnumElem(EnumId, EnumElemId),
    Event(EventId),
    EventSet(EventSetId),
    Interface(InterfaceId),
    Machine(MachineId),
    State(MachineId, StateId),
    Fun(FunId),
    Pure(PureId),
    Var(VarId),
    Module(ModuleId),
    SpecGroup(SpecGroupId),
    Const(ConstId),
    Test(TestId),
    Impl(ImplId),
    Invariant(InvariantId),
    Group(GroupId),
    Reachable(ReachableId),
}

/// Read-only index mapping source spans to resolved symbols and types.
#[derive(Debug, Default)]
pub struct SemanticIndex {
    /// Sorted by `(file_id, start, end)` after `finalize()`.
    pub span_to_symbol: Vec<(Span, SymbolRef)>,
    /// Sorted by `(file_id, start, end)` after `finalize()`.
    pub span_to_type: Vec<(Span, TypeId)>,
    pub def_spans: FxHashMap<SymbolRef, Span>,
    pub references: FxHashMap<SymbolRef, Vec<Span>>,
}

impl SemanticIndex {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record_def(&mut self, sym: SymbolRef, span: Span) {
        if span.is_dummy() {
            return;
        }
        self.def_spans.insert(sym, span);
        self.span_to_symbol.push((span, sym));
    }

    pub fn record_ref(&mut self, sym: SymbolRef, span: Span) {
        if span.is_dummy() {
            return;
        }
        self.span_to_symbol.push((span, sym));
        self.references.entry(sym).or_default().push(span);
    }

    pub fn record_type(&mut self, span: Span, ty: TypeId) {
        if span.is_dummy() {
            return;
        }
        self.span_to_type.push((span, ty));
    }

    /// Sorts span tables so `symbol_at` and `type_at` run in $O(\log N)$ time.
    pub fn finalize(&mut self) {
        self.span_to_symbol
            .sort_by_key(|(sp, _)| (sp.file.0, sp.start, sp.end));
        self.span_to_type
            .sort_by_key(|(sp, _)| (sp.file.0, sp.start, sp.end));
        for refs in self.references.values_mut() {
            refs.sort_by_key(|sp| (sp.file.0, sp.start, sp.end));
            refs.dedup();
        }
    }

    /// Finds the innermost recorded symbol covering byte `offset` in `file`.
    pub fn symbol_at(&self, file: FileId, offset: u32) -> Option<(Span, SymbolRef)> {
        find_innermost(&self.span_to_symbol, file, offset)
    }

    /// Finds the innermost recorded type covering byte `offset` in `file`.
    pub fn type_at(&self, file: FileId, offset: u32) -> Option<(Span, TypeId)> {
        find_innermost(&self.span_to_type, file, offset)
    }

    pub fn definition_of(&self, sym: SymbolRef) -> Option<Span> {
        self.def_spans.get(&sym).copied()
    }

    pub fn references_of(&self, sym: SymbolRef) -> &[Span] {
        self.references.get(&sym).map(Vec::as_slice).unwrap_or(&[])
    }
}

fn find_innermost<T: Copy>(table: &[(Span, T)], file: FileId, offset: u32) -> Option<(Span, T)> {
    // Partition point gives the first entry with (file, start) > (file, offset).
    let upper = table.partition_point(|(sp, _)| (sp.file.0, sp.start) <= (file.0, offset));
    let mut best: Option<(Span, T)> = None;
    for &(sp, val) in table[..upper].iter().rev() {
        if sp.file != file {
            break;
        }
        if offset <= sp.end {
            match best {
                None => best = Some((sp, val)),
                Some((prev, _))
                    if sp.end.saturating_sub(sp.start) < prev.end.saturating_sub(prev.start) =>
                {
                    best = Some((sp, val))
                }
                _ => {}
            }
        }
    }
    best
}
