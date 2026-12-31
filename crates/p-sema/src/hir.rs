//! Arena-indexed typed HIR for P 4.0.

use std::collections::{BTreeMap, BTreeSet};

use p_span::Span;
use p_syntax::ast::{
    BinOp, BufferKind, CastKind, Ident, InvariantGroupKind, MachineKind, QuantKind, TWise,
    Temperature, UnaryOp,
};
use rustc_hash::FxHashMap;
use smol_str::SmolStr;

use crate::assigned::UnassignedVar;
use crate::index::SemanticIndex;
use crate::projects::Projects;
use crate::ty::{PType, PermissionProvider, TypeArena};

macro_rules! define_id {
    ($name:ident) => {
        #[derive(Copy, Clone, Debug, Eq, PartialEq, Hash, Ord, PartialOrd)]
        pub struct $name(pub u32);
    };
}

define_id!(TypeDefId);
define_id!(ForeignTypeId);
define_id!(EnumId);
define_id!(EnumElemId);
define_id!(EventId);
define_id!(EventSetId);
define_id!(InterfaceId);
define_id!(MachineId);
define_id!(StateId);
define_id!(FunId);
define_id!(PureId);
define_id!(VarId);
define_id!(ModuleId);
define_id!(SpecGroupId);
define_id!(ConstId);
define_id!(TestId);
define_id!(ImplId);
define_id!(InvariantId);
define_id!(GroupId);
define_id!(AxiomId);
define_id!(InitId);
define_id!(ReachableId);
define_id!(ProofId);

/// Well-known built-in `null` and `halt` event IDs (always indices 0 and 1).
pub const EVENT_NULL: EventId = EventId(0);
pub const EVENT_HALT: EventId = EventId(1);

/// Fully type-checked arena HIR produced by `p-sema::analyze`.
#[derive(Debug, Default)]
pub struct Program {
    pub files: usize,
    pub types: TypeArena,
    pub index: SemanticIndex,

    pub typedefs: Vec<HirTypeDef>,
    pub foreign_types: Vec<HirForeignType>,
    pub enums: Vec<HirEnum>,
    pub events: Vec<HirEvent>,
    pub event_sets: Vec<HirEventSet>,
    pub interfaces: Vec<HirInterface>,
    pub machines: Vec<HirMachine>,
    pub funs: Vec<HirFun>,
    pub pures: Vec<HirPure>,
    pub vars: Vec<HirVar>,

    pub modules: Vec<HirModuleDecl>,
    pub spec_groups: Vec<HirSpecGroup>,
    pub consts: Vec<HirConst>,
    pub tests: Vec<HirTestDecl>,
    pub impls: Vec<HirImplDecl>,
    pub global_params: Vec<VarId>,

    pub verif: HirVerif,

    /// Which project each file belongs to.
    pub projects: Projects,

    /// Variables that the program may read before they have a value.
    pub unassigned: Vec<UnassignedVar>,

    // Global lookup tables (useful for downstream lowering and tests)
    pub event_by_name: FxHashMap<SmolStr, EventId>,
    pub machine_by_name: FxHashMap<SmolStr, MachineId>,
    pub interface_by_name: FxHashMap<SmolStr, InterfaceId>,
    pub enum_by_name: FxHashMap<SmolStr, EnumId>,
    pub enum_elem_by_name: FxHashMap<SmolStr, (EnumId, EnumElemId)>,
    /// The names that more than one enum has, with the enums after the first one.
    pub shared_enum_elems: FxHashMap<SmolStr, Vec<(EnumId, EnumElemId)>>,
    pub typedef_by_name: FxHashMap<SmolStr, TypeDefId>,
    pub foreign_type_by_name: FxHashMap<SmolStr, ForeignTypeId>,
    pub event_set_by_name: FxHashMap<SmolStr, EventSetId>,
    pub global_fun_by_name: FxHashMap<SmolStr, FunId>,
    pub pure_by_name: FxHashMap<SmolStr, PureId>,
    pub module_by_name: FxHashMap<SmolStr, ModuleId>,
    pub spec_group_by_name: FxHashMap<SmolStr, SpecGroupId>,
    pub const_by_name: FxHashMap<SmolStr, ConstId>,
    /// The constants without a value.
    pub open_const_by_name: FxHashMap<SmolStr, PureId>,
    pub test_by_name: FxHashMap<SmolStr, TestId>,
    pub impl_by_name: FxHashMap<SmolStr, ImplId>,
    pub global_param_by_name: FxHashMap<SmolStr, VarId>,
}

impl Program {
    /// The name in the tables below for what `name` stands for where it is written.
    pub fn full_name(&self, name: &Ident) -> SmolStr {
        self.projects.full_name(name)
    }

    /// How a handler names this event.
    pub(crate) fn handled_name(&self, event: EventId) -> &str {
        match event {
            EVENT_NULL => "idle",
            _ => &self.events[event.0 as usize].name,
        }
    }

    /// Where the constant with this name is declared, with or without a value.
    pub(crate) fn span_of_const(&self, name: &Ident) -> Option<Span> {
        let name = &self.full_name(name);
        let open = self.open_const_by_name.get(name);
        (self.const_by_name.get(name))
            .map(|id| self.consts[id.0 as usize].span)
            .or_else(|| open.map(|id| self.pures[id.0 as usize].span))
    }
}

impl PermissionProvider for Program {
    fn machine_receives(&self, id: MachineId) -> &BTreeSet<EventId> {
        &self.machines[id.0 as usize].receives
    }

    fn interface_receives(&self, id: InterfaceId) -> &BTreeSet<EventId> {
        &self.interfaces[id.0 as usize].receives
    }

    fn event_set_events(&self, id: EventSetId) -> &BTreeSet<EventId> {
        &self.event_sets[id.0 as usize].events
    }

    fn type_name_for_display(&self, ty: &PType) -> String {
        match ty {
            PType::NamedMachine(id) => self.machines[id.0 as usize].name.to_string(),
            PType::Interface(id) => self.interfaces[id.0 as usize].name.to_string(),
            PType::EventSet(id) => self.event_sets[id.0 as usize].name.to_string(),
            PType::Enum(id) => self.enums[id.0 as usize].name.to_string(),
            PType::Foreign(id) => self.foreign_types[id.0 as usize].name.to_string(),
            PType::EventInstance(id) => self.events[id.0 as usize].name.to_string(),
            _ => format!("{ty:?}"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct HirTypeDef {
    pub id: TypeDefId,
    pub name: SmolStr,
    pub ty: PType,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct HirForeignType {
    pub id: ForeignTypeId,
    pub name: SmolStr,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct HirEnum {
    pub id: EnumId,
    pub name: SmolStr,
    pub elements: Vec<HirEnumElem>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct HirEnumElem {
    pub id: EnumElemId,
    pub name: SmolStr,
    pub value: i64,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct HirEvent {
    pub id: EventId,
    pub name: SmolStr,
    pub is_ghost: bool,
    pub is_builtin: bool,
    pub payload: PType,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct HirEventSet {
    pub id: EventSetId,
    pub name: SmolStr,
    pub events: BTreeSet<EventId>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct HirInterface {
    pub id: InterfaceId,
    pub name: SmolStr,
    pub payload: PType,
    pub receives: BTreeSet<EventId>,
    pub implicit_machine: Option<MachineId>,
    pub span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VarRole {
    Field,
    Param,
    Local,
    GlobalParam,
    /// A parameter of a test with a block.
    TestParam,
    QuantBinder,
}

#[derive(Debug, Clone)]
pub struct HirVar {
    pub id: VarId,
    pub name: SmolStr,
    pub ty: PType,
    pub is_ghost: bool,
    pub role: VarRole,
    pub owner_machine: Option<MachineId>,
    /// The constant a field starts with, if not the default of its type.
    pub init: Option<HirExpr>,
    /// Set if the program cannot assign it.
    pub read_only: Option<ReadOnly>,
    pub span: Span,
}

/// What declares a variable that the program cannot assign.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadOnly {
    /// A `for` loop.
    Loop,
    /// `if (var x = e)`.
    InsideOption,
}

#[derive(Debug, Clone)]
pub struct HirMachine {
    pub id: MachineId,
    pub kind: MachineKind,
    pub name: SmolStr,
    /// The declared buffer kind; without one, the run decides.
    pub buffer: Option<BufferKind>,
    pub implicit_interface: Option<InterfaceId>,
    pub payload: PType,
    pub receives: BTreeSet<EventId>,
    /// What the machine may send or announce: its `sends` list, or every event without one.
    pub sends: BTreeSet<EventId>,
    /// What its code can send or announce, a subset of `sends`.
    pub can_send: BTreeSet<EventId>,
    pub observes: BTreeSet<EventId>,
    pub creates: BTreeSet<InterfaceId>,
    pub has_explicit_receives: bool,
    pub has_explicit_sends: bool,
    pub vars: Vec<VarId>,
    /// The first of `vars`: read-only fields that `new` sets.
    pub params: Vec<VarId>,
    pub var_by_name: FxHashMap<SmolStr, VarId>,
    pub funs: Vec<FunId>,
    pub fun_by_name: FxHashMap<SmolStr, FunId>,
    pub states: Vec<HirState>,
    pub state_by_name: FxHashMap<SmolStr, StateId>,
    pub start_state: Option<StateId>,
    pub span: Span,
}

impl HirMachine {
    pub fn is_monitor(&self) -> bool {
        matches!(self.kind, MachineKind::Spec | MachineKind::Scenario)
    }

    /// The word that declares it.
    pub fn kind_word(&self) -> &'static str {
        match self.kind {
            MachineKind::Machine => "machine",
            MachineKind::Spec => "spec",
            MachineKind::Scenario => "scenario",
        }
    }
}

#[derive(Debug, Clone)]
pub struct HirState {
    pub id: StateId,
    pub name: SmolStr,
    pub is_start: bool,
    pub temperature: Temperature,
    pub entry: Option<FunId>,
    pub exit: Option<FunId>,
    pub handlers: BTreeMap<EventId, HirStateAction>,
    pub handler_order: Vec<EventId>,
    /// In the order of the source.
    pub actions: Vec<HirAction>,
    pub span: Span,
}

impl HirState {
    /// Whether the handlers of this state stand directly in the body of the machine.
    pub fn is_unnamed(&self) -> bool {
        self.name == p_syntax::ast::UNNAMED_STATE
    }
}

/// `action name when cond { ... }`: a step that the machine may take whenever it is ready in the
/// state and the condition holds.
#[derive(Debug, Clone)]
pub struct HirAction {
    pub name: SmolStr,
    /// A fair action that stays possible has to happen at some point.
    pub is_fair: bool,
    /// Returns the condition. It reads nothing but the machine's own fields and changes nothing.
    pub when: Option<FunId>,
    pub body: FunId,
    pub span: Span,
}

impl HirState {
    /// All functions that run because of this state: its entry and exit code, its handlers, and
    /// its actions with their conditions.
    pub fn code(&self) -> impl Iterator<Item = FunId> + '_ {
        (self.entry.into_iter())
            .chain(self.exit)
            .chain(self.handlers.values().filter_map(HirStateAction::code))
            .chain(self.actions.iter().flat_map(HirAction::code))
    }
}

impl HirAction {
    pub fn code(&self) -> impl Iterator<Item = FunId> + use<> {
        self.when.into_iter().chain([self.body])
    }
}

impl HirStateAction {
    /// The function that runs when the event arrives.
    pub fn code(&self) -> Option<FunId> {
        match self {
            Self::Do { handler, .. } => Some(*handler),
            Self::Goto { transition_fn, .. } => *transition_fn,
            Self::Defer(_) | Self::Ignore(_) => None,
        }
    }
}

#[derive(Debug, Clone)]
pub enum HirStateAction {
    Defer(Span),
    Ignore(Span),
    Do {
        handler: FunId,
        span: Span,
    },
    Goto {
        target: StateId,
        transition_fn: Option<FunId>,
        span: Span,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FunRole {
    Method,
    Global,
    EntryHandler,
    ExitHandler,
    EventHandler,
    TransitionFunction,
    ReceiveHandler,
    /// The body of an [`HirAction`].
    ActionBody,
    /// The condition of an [`HirAction`].
    ActionCondition,
    /// Returns the arguments that a test gives its driver or a spec, as one named tuple.
    TestArguments,
    /// What a test or its driver defines for a [`HirPure`] without a body. The first parameters
    /// are the values that the definition took from the driver.
    Definition,
}

impl FunRole {
    /// Whether the function says what a test gives to the model, and is not part of the model.
    pub fn is_test_code(self) -> bool {
        matches!(self, Self::TestArguments | Self::Definition)
    }
}

#[derive(Debug, Clone, Default)]
pub struct FunCapabilities {
    pub can_change_state: bool,
    pub can_raise: bool,
    pub can_receive: bool,
    pub can_send: bool,
    pub can_create: bool,
    pub is_nondet: bool,
}

#[derive(Debug, Clone)]
pub struct HirFun {
    pub id: FunId,
    pub name: SmolStr,
    pub owner: Option<MachineId>,
    pub role: FunRole,
    pub is_anon: bool,
    pub is_foreign: bool,
    pub params: Vec<VarId>,
    pub ret: PType,
    pub ret_var: Option<VarId>,
    pub declared_creates: Option<InterfaceId>,
    pub creates: BTreeSet<InterfaceId>,
    pub locals: Vec<VarId>,
    pub body: Vec<HirStmt>,
    pub requires: Vec<HirExpr>,
    pub ensures: Vec<HirExpr>,
    pub caps: FunCapabilities,
    pub callees: Vec<FunId>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct HirPure {
    pub id: PureId,
    pub name: SmolStr,
    pub params: Vec<VarId>,
    pub ret: PType,
    pub body: Option<HirExpr>,
    /// Declared without a body, so tests define it. `body` says this only after its own check.
    pub is_open: bool,
    /// Declared as `const c: T;`, so it is used without parentheses.
    pub is_const: bool,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct HirLoopInvariant {
    pub name: Option<SmolStr>,
    pub body: HirExpr,
    pub span: Span,
}

/// `pure` is what `fun` computes, whose first arguments are always `captured`.
#[derive(Debug, Clone)]
pub struct HirDefinition {
    pub pure: PureId,
    pub fun: FunId,
    pub captured: Vec<HirExpr>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum HirStmt {
    Block(Vec<HirStmt>, Span),
    /// `define f(x) = e;` in the code of a driver.
    Define(HirDefinition),
    Assert {
        cond: HirExpr,
        msg: Option<HirExpr>,
        span: Span,
    },
    Assume {
        cond: HirExpr,
        msg: Option<HirExpr>,
        span: Span,
    },
    Print {
        msg: HirExpr,
        span: Span,
    },
    Return {
        value: Option<HirExpr>,
        span: Span,
    },
    Break(Span),
    Continue(Span),
    Assign {
        lhs: HirLValue,
        rhs: HirExpr,
        span: Span,
    },
    Insert {
        lhs: HirLValue,
        index: HirExpr,
        value: HirExpr,
        span: Span,
    },
    Add {
        lhs: HirLValue,
        value: HirExpr,
        span: Span,
    },
    Remove {
        lhs: HirLValue,
        key: HirExpr,
        span: Span,
    },
    While {
        cond: HirExpr,
        invariants: Vec<HirLoopInvariant>,
        done_with: Option<HirExpr>,
        decreasing: Option<HirExpr>,
        body: Box<HirStmt>,
        span: Span,
    },
    Foreach {
        item: VarId,
        collection: HirExpr,
        /// The loop of a `send all`, whose body is one `send`. If `collection` is a set, any order
        /// is possible.
        is_send_all: bool,
        invariants: Vec<HirLoopInvariant>,
        body: Box<HirStmt>,
        span: Span,
    },
    If {
        cond: HirExpr,
        then_branch: Box<HirStmt>,
        else_branch: Option<Box<HirStmt>>,
        span: Span,
    },
    Ctor {
        interface: InterfaceId,
        args: Vec<HirExpr>,
        span: Span,
    },
    FunCall {
        fun: FunId,
        args: Vec<HirExpr>,
        span: Span,
    },
    Raise {
        event: HirExpr,
        args: Vec<HirExpr>,
        span: Span,
    },
    Send {
        is_ghost: bool,
        target: HirExpr,
        event: HirExpr,
        args: Vec<HirExpr>,
        span: Span,
    },
    Announce {
        is_ghost: bool,
        event: HirExpr,
        args: Vec<HirExpr>,
        span: Span,
    },
    Goto {
        target: StateId,
        args: Vec<HirExpr>,
        span: Span,
    },
    Receive {
        cases: Vec<HirRecvCase>,
        span: Span,
    },
    Empty(Span),
    Error(Span),
}

impl HirStmt {
    /// Calls `f` for each expression in this statement and in the statements inside it, but not for
    /// the parts of an expression. The code of a `receive` is in functions of its own.
    pub fn each_expr<'a>(&'a self, f: &mut dyn FnMut(&'a HirExpr)) {
        match self {
            HirStmt::Block(stmts, _) => stmts.iter().for_each(|s| s.each_expr(f)),
            HirStmt::Define(d) => d.captured.iter().for_each(f),
            HirStmt::Assert { cond, msg, .. } | HirStmt::Assume { cond, msg, .. } => {
                f(cond);
                msg.iter().for_each(f);
            }
            HirStmt::Print { msg, .. } => f(msg),
            HirStmt::Return { value, .. } => value.iter().for_each(f),
            HirStmt::Assign { lhs, rhs, .. } => {
                lhs.each_expr(f);
                f(rhs);
            }
            HirStmt::Insert {
                lhs, index, value, ..
            } => {
                lhs.each_expr(f);
                f(index);
                f(value);
            }
            HirStmt::Add { lhs, value: e, .. } | HirStmt::Remove { lhs, key: e, .. } => {
                lhs.each_expr(f);
                f(e);
            }
            HirStmt::While {
                cond,
                invariants,
                done_with,
                decreasing,
                body,
                ..
            } => {
                f(cond);
                invariants.iter().for_each(|i| f(&i.body));
                done_with.iter().for_each(&mut *f);
                decreasing.iter().for_each(&mut *f);
                body.each_expr(f);
            }
            HirStmt::Foreach {
                collection,
                invariants,
                body,
                ..
            } => {
                f(collection);
                invariants.iter().for_each(|i| f(&i.body));
                body.each_expr(f);
            }
            HirStmt::If {
                cond,
                then_branch,
                else_branch,
                ..
            } => {
                f(cond);
                then_branch.each_expr(f);
                else_branch.iter().for_each(|s| s.each_expr(f));
            }
            HirStmt::Ctor { args, .. }
            | HirStmt::FunCall { args, .. }
            | HirStmt::Goto { args, .. } => args.iter().for_each(f),
            HirStmt::Raise { event, args, .. } | HirStmt::Announce { event, args, .. } => {
                f(event);
                args.iter().for_each(f);
            }
            HirStmt::Send {
                target,
                event,
                args,
                ..
            } => {
                f(target);
                f(event);
                args.iter().for_each(f);
            }
            HirStmt::Break(_)
            | HirStmt::Continue(_)
            | HirStmt::Receive { .. }
            | HirStmt::Empty(_)
            | HirStmt::Error(_) => {}
        }
    }
}

#[derive(Debug, Clone)]
pub struct HirRecvCase {
    pub events: Vec<EventId>,
    pub handler: FunId,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct HirLValue {
    pub kind: HirLValueKind,
    pub ty: PType,
    pub span: Span,
}

impl HirLValue {
    /// Calls `f` for each index.
    pub fn each_expr<'a>(&'a self, f: &mut dyn FnMut(&'a HirExpr)) {
        match &self.kind {
            HirLValueKind::Index(base, index) => {
                base.each_expr(f);
                f(index);
            }
            HirLValueKind::NamedField(base, _, _) | HirLValueKind::TupleIndex(base, _) => {
                base.each_expr(f);
            }
            HirLValueKind::Var(_) | HirLValueKind::Error => {}
        }
    }
}

#[derive(Debug, Clone)]
pub enum HirLValueKind {
    Var(VarId),
    NamedField(Box<HirLValue>, SmolStr, usize),
    TupleIndex(Box<HirLValue>, usize),
    Index(Box<HirLValue>, Box<HirExpr>),
    Error,
}

#[derive(Debug, Clone)]
pub struct HirExpr {
    pub kind: HirExprKind,
    pub ty: PType,
    pub span: Span,
}

/// What a query computes from the elements that it goes through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueryOp {
    /// `forall (x in s) :: body`
    All,
    /// `exists (x in s) :: body`
    Any,
    /// `{body for x in s if cond}` or `[body for x in s if cond]`, by the type of the expression.
    Build,
}

impl QueryOp {
    /// Whether one element for which the body is `value` decides the result.
    pub fn is_decided_by(self, value: bool) -> bool {
        match self {
            QueryOp::All => !value,
            QueryOp::Any => value,
            QueryOp::Build => false,
        }
    }
}

/// An expression about all elements of a collection. `cond` and `body` have no effects and make no
/// choice. They are evaluated for every element, even if the result is known earlier, so an error
/// does not depend on the order of the elements.
#[derive(Debug, Clone)]
pub struct HirQuery {
    pub op: QueryOp,
    /// An element, the key of an entry, or a number.
    pub item: VarId,
    /// The value that a map has for the key `item`.
    pub value: Option<VarId>,
    pub over: QueryOver,
    pub cond: Option<HirExpr>,
    pub body: HirExpr,
}

#[derive(Debug, Clone)]
pub enum QueryOver {
    Collection(HirExpr),
    /// From the first number up to, and not including, the second.
    Range(HirExpr, HirExpr),
}

impl QueryOver {
    pub fn parts(&self) -> Vec<&HirExpr> {
        match self {
            QueryOver::Collection(all) => vec![all],
            QueryOver::Range(lo, hi) => vec![lo, hi],
        }
    }
}

impl HirQuery {
    /// The variables that the query binds.
    pub fn vars(&self) -> impl Iterator<Item = VarId> + use<> {
        std::iter::once(self.item).chain(self.value)
    }

    fn parts(&self) -> Vec<&HirExpr> {
        let mut parts = self.over.parts();
        parts.extend(&self.cond);
        parts.push(&self.body);
        parts
    }

    fn parts_mut(&mut self) -> Vec<&mut HirExpr> {
        let mut parts = match &mut self.over {
            QueryOver::Collection(all) => vec![all],
            QueryOver::Range(lo, hi) => vec![lo, hi],
        };
        parts.extend(&mut self.cond);
        parts.push(&mut self.body);
        parts
    }
}

impl HirExpr {
    /// The parts of this expression, in the order in which they are evaluated.
    pub fn children(&self) -> Vec<&HirExpr> {
        match &self.kind {
            HirExprKind::Unary { expr, .. }
            | HirExprKind::FieldAccess { base: expr, .. }
            | HirExprKind::MachineFieldAccess { base: expr, .. }
            | HirExprKind::EventPayloadAccess { base: expr, .. }
            | HirExprKind::TupleAccess { base: expr, .. }
            | HirExprKind::Keys(expr)
            | HirExprKind::Values(expr)
            | HirExprKind::Sizeof(expr)
            | HirExprKind::Cast { expr, .. }
            | HirExprKind::Choose(Some(expr))
            | HirExprKind::Inflight(expr)
            | HirExprKind::Unsent(expr)
            | HirExprKind::Sent(expr)
            | HirExprKind::Received(expr)
            | HirExprKind::StateOf(expr)
            | HirExprKind::Is { expr, .. }
            | HirExprKind::NewSends { body: expr, .. }
            | HirExprKind::Quant { body: expr, .. } => vec![expr],
            HirExprKind::Query(q) => q.parts(),
            HirExprKind::Binary { lhs, rhs, .. }
            | HirExprKind::Index {
                base: lhs,
                index: rhs,
            }
            | HirExprKind::Targets {
                expr: lhs,
                target: rhs,
            }
            | HirExprKind::SentBy {
                expr: lhs,
                sender: rhs,
            } => vec![lhs, rhs],
            HirExprKind::Tuple(es)
            | HirExprKind::Format { args: es, .. }
            | HirExprKind::Collection { args: es, .. }
            | HirExprKind::If(es)
            | HirExprKind::New { args: es, .. }
            | HirExprKind::Call { args: es, .. }
            | HirExprKind::PureCall { args: es, .. } => es.iter().collect(),
            HirExprKind::NamedTuple(fs) => fs.iter().map(|(_, x)| x).collect(),
            HirExprKind::Var(_)
            | HirExprKind::EnumElem(_, _)
            | HirExprKind::EventRef(_)
            | HirExprKind::Bool(_)
            | HirExprKind::Int(_)
            | HirExprKind::Float(_)
            | HirExprKind::Null
            | HirExprKind::String(_)
            | HirExprKind::This(_)
            | HirExprKind::SpecRef(_)
            | HirExprKind::Nondet
            | HirExprKind::FairNondet
            | HirExprKind::Choose(None)
            | HirExprKind::Default(_)
            | HirExprKind::Error => Vec::new(),
        }
    }

    /// The same as [`children`](Self::children), to change them.
    pub fn children_mut(&mut self) -> Vec<&mut HirExpr> {
        match &mut self.kind {
            HirExprKind::Unary { expr, .. }
            | HirExprKind::FieldAccess { base: expr, .. }
            | HirExprKind::MachineFieldAccess { base: expr, .. }
            | HirExprKind::EventPayloadAccess { base: expr, .. }
            | HirExprKind::TupleAccess { base: expr, .. }
            | HirExprKind::Keys(expr)
            | HirExprKind::Values(expr)
            | HirExprKind::Sizeof(expr)
            | HirExprKind::Cast { expr, .. }
            | HirExprKind::Choose(Some(expr))
            | HirExprKind::Inflight(expr)
            | HirExprKind::Unsent(expr)
            | HirExprKind::Sent(expr)
            | HirExprKind::Received(expr)
            | HirExprKind::StateOf(expr)
            | HirExprKind::Is { expr, .. }
            | HirExprKind::NewSends { body: expr, .. }
            | HirExprKind::Quant { body: expr, .. } => vec![expr],
            HirExprKind::Query(q) => q.parts_mut(),
            HirExprKind::Binary { lhs, rhs, .. }
            | HirExprKind::Index {
                base: lhs,
                index: rhs,
            }
            | HirExprKind::Targets {
                expr: lhs,
                target: rhs,
            }
            | HirExprKind::SentBy {
                expr: lhs,
                sender: rhs,
            } => vec![lhs, rhs],
            HirExprKind::Tuple(es)
            | HirExprKind::Format { args: es, .. }
            | HirExprKind::Collection { args: es, .. }
            | HirExprKind::If(es)
            | HirExprKind::New { args: es, .. }
            | HirExprKind::Call { args: es, .. }
            | HirExprKind::PureCall { args: es, .. } => es.iter_mut().collect(),
            HirExprKind::NamedTuple(fs) => fs.iter_mut().map(|(_, x)| x).collect(),
            HirExprKind::Var(_)
            | HirExprKind::EnumElem(_, _)
            | HirExprKind::EventRef(_)
            | HirExprKind::Bool(_)
            | HirExprKind::Int(_)
            | HirExprKind::Float(_)
            | HirExprKind::Null
            | HirExprKind::String(_)
            | HirExprKind::This(_)
            | HirExprKind::SpecRef(_)
            | HirExprKind::Nondet
            | HirExprKind::FairNondet
            | HirExprKind::Choose(None)
            | HirExprKind::Default(_)
            | HirExprKind::Error => Vec::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub enum HirExprKind {
    Var(VarId),
    EnumElem(EnumId, EnumElemId),
    EventRef(EventId),
    Bool(bool),
    Int(i64),
    Float(f64),
    Null,
    String(String),
    Format {
        template: String,
        args: Vec<HirExpr>,
    },
    This(MachineId),
    SpecRef(MachineId),
    Nondet,
    FairNondet,
    Tuple(Vec<HirExpr>),
    NamedTuple(Vec<(SmolStr, HirExpr)>),
    FieldAccess {
        base: Box<HirExpr>,
        field: SmolStr,
        index: usize,
    },
    MachineFieldAccess {
        base: Box<HirExpr>,
        machine: MachineId,
        var: VarId,
    },
    EventPayloadAccess {
        base: Box<HirExpr>,
        field: SmolStr,
    },
    TupleAccess {
        base: Box<HirExpr>,
        index: usize,
    },
    Index {
        base: Box<HirExpr>,
        index: Box<HirExpr>,
    },
    Keys(Box<HirExpr>),
    Values(Box<HirExpr>),
    Sizeof(Box<HirExpr>),
    /// `if (c) a else b`: exactly the three parts `c`, `a` and `b`. Only one of the last two is
    /// evaluated.
    If(Vec<HirExpr>),
    /// Evaluates each of `args` once, from left to right.
    Collection {
        op: CollectionOp,
        args: Vec<HirExpr>,
    },
    Default(PType),
    New {
        interface: InterfaceId,
        args: Vec<HirExpr>,
    },
    Call {
        fun: FunId,
        args: Vec<HirExpr>,
    },
    PureCall {
        pure: PureId,
        args: Vec<HirExpr>,
    },
    Unary {
        op: UnaryOp,
        expr: Box<HirExpr>,
    },
    Binary {
        op: BinOp,
        lhs: Box<HirExpr>,
        rhs: Box<HirExpr>,
    },
    Cast {
        expr: Box<HirExpr>,
        kind: CastKind,
        target: PType,
    },
    Choose(Option<Box<HirExpr>>),
    // Verification / PLean expressions
    Is {
        expr: Box<HirExpr>,
        target: IsTarget,
    },
    Targets {
        expr: Box<HirExpr>,
        target: Box<HirExpr>,
    },
    SentBy {
        expr: Box<HirExpr>,
        sender: Box<HirExpr>,
    },
    Inflight(Box<HirExpr>),
    Sent(Box<HirExpr>),
    Received(Box<HirExpr>),
    /// A handler has sent this message, but the specs have not seen it yet.
    Unsent(Box<HirExpr>),
    StateOf(Box<HirExpr>),
    NewSends {
        binder: VarId,
        body: Box<HirExpr>,
    },
    Quant {
        kind: QuantKind,
        diff: bool,
        binders: Vec<VarId>,
        body: Box<HirExpr>,
    },
    Query(Box<HirQuery>),
    Error,
}

/// What the simpler nodes cannot do, as they would evaluate a part twice, or in another order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CollectionOp {
    /// `m.get(k, d)`
    Get,
    /// `m.get(k)`: an option, which is empty if the key is missing
    Find,
    /// The option that holds a value. It is written as the value itself.
    Some,
    /// `x.value()`, which fails if the option is empty
    Value,
    /// `x.getOr(d)`
    ValueOr,
    /// `m.keys()`, which is a set
    KeySet,
    /// `s.last()`
    Last,
    /// `c.contains(x)`, with `c` evaluated first
    Contains,
    /// `[a, b]`, `{a, b}` or `{k: v, l: w}`, as the type of the node says. The parts of a map are
    /// `k, v, l, w`. All of them are evaluated before the map is built, which fails if two keys
    /// are equal.
    Literal,
    /// `s + t` for two sequences
    Concat,
    /// `s.slice(from, to)`: a copy without the elements before `from` and from `to` on. It fails
    /// unless `0 <= from <= to <= s.size()`.
    Slice,
    /// `s.indexOf(x)`: the first place of `x`, as an option
    IndexOf,
    /// `c.sum()`, which is 0 for an empty sequence or set
    Sum,
    /// `c.min()`, which fails if there are no elements
    Least,
    /// `c.max()`, which fails if there are no elements
    Greatest,
    /// `a.union(b)`
    Union,
    /// `a.intersect(b)`
    Intersect,
    /// `a.difference(b)`
    Difference,
    /// `a.isSubsetOf(b)`
    IsSubset,
    /// `min(a, b)`: `b` if it is smaller, and `a` otherwise
    Min,
    /// `max(a, b)`: `b` if it is greater, and `a` otherwise
    Max,
    /// `abs(x)`
    Abs,
    /// `r with (f = x)`: a copy of `r` where the field at this place is `x`. Several fields are
    /// several of these, one inside the other.
    With(usize),
}

#[derive(Debug, Clone)]
pub enum IsTarget {
    Event(EventId),
    Machine(MachineId),
    State(MachineId, StateId),
    Unresolved(SmolStr),
}

// ---- Module System HIR ----

#[derive(Debug, Clone, Default)]
pub struct ModuleInfo {
    /// Interface -> Implementing Machine
    pub interface_def: BTreeMap<InterfaceId, MachineId>,
    /// Creator Interface -> (Target Interface -> Bound Target Interface)
    pub link_map: BTreeMap<InterfaceId, BTreeMap<InterfaceId, InterfaceId>>,
    /// Spec/Scenario Monitor -> Monitored Interfaces
    pub monitor_map: BTreeMap<MachineId, Vec<InterfaceId>>,
    pub private_events: BTreeSet<EventId>,
    pub private_interfaces: BTreeSet<InterfaceId>,
    /// Visible events that the machines may send or announce: from their `sends` lists, or from
    /// their code where there is no list.
    pub sends: BTreeSet<EventId>,
    /// Events that the code of the machines can send or announce, hidden ones included.
    pub can_send: BTreeSet<EventId>,
    pub receives: BTreeSet<EventId>,
    pub creates: BTreeSet<InterfaceId>,
    /// How many of the combined modules list each machine.
    pub listed: BTreeMap<InterfaceId, usize>,
}

/// `const N: int = 3;`
#[derive(Debug, Clone)]
pub struct HirConst {
    pub id: ConstId,
    pub name: SmolStr,
    pub ty: PType,
    /// Nothing if there was an error in it.
    pub value: Option<HirExpr>,
    pub span: Span,
}

/// `specs Safety = Agreement, Validity(3);`
#[derive(Debug, Clone)]
pub struct HirSpecGroup {
    pub id: SpecGroupId,
    pub name: SmolStr,
    pub specs: Vec<HirSpecUse>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct HirModuleDecl {
    pub id: ModuleId,
    pub name: SmolStr,
    pub info: Option<ModuleInfo>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ConstVal {
    Bool(bool),
    Int(i64),
}

#[derive(Debug, Clone)]
pub struct HirTestDecl {
    pub id: TestId,
    pub name: SmolStr,
    pub main: Option<MachineId>,
    /// Computes the arguments of `main`, if it has parameters.
    pub main_args: Option<FunId>,
    /// The specs of the `check` clauses. The other form of a test has them in `info`.
    pub checks: Vec<HirSpecUse>,
    pub info: Option<ModuleInfo>,
    /// The `define` clauses. Nothing is captured.
    pub defines: Vec<HirDefinition>,
    /// `expect violation X;`
    pub expect: Option<HirExpected>,
    /// The parameters that a test with a block declares.
    pub params: Vec<VarId>,
    pub param_assignments: Vec<BTreeMap<VarId, ConstVal>>,
    pub twise: Option<TWise>,
    pub span: Span,
}

/// What a test with `expect violation X;` has to break.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HirExpected {
    Invariant(InvariantId),
    /// One of the specs that the test checks.
    Spec(MachineId),
}

/// A spec that a test checks. One spec can be there several times, with other arguments.
#[derive(Debug, Clone)]
pub struct HirSpecUse {
    pub spec: MachineId,
    /// Computes the arguments, if the spec has parameters.
    pub args: Option<FunId>,
    /// The spec watches what the machines behind these interfaces send.
    pub interfaces: Vec<InterfaceId>,
    /// The number of the `check` clause in the test.
    pub clause: usize,
    /// For `check S in M`: how traces name `M`.
    pub within: Option<SmolStr>,
    /// Where the test names the spec, or its group.
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct HirImplDecl {
    pub id: ImplId,
    pub name: SmolStr,
    pub main: Option<MachineId>,
    pub info: Option<ModuleInfo>,
    pub span: Span,
}

// ---- Verification HIR ----

#[derive(Debug, Clone, Default)]
pub struct HirVerif {
    pub invariants: Vec<HirInvariant>,
    pub groups: Vec<HirInvariantGroup>,
    pub axioms: Vec<HirAxiom>,
    pub inits: Vec<HirInitCondition>,
    pub reachables: Vec<HirReachable>,
    pub proofs: Vec<HirProofBlock>,
    /// Recorded for Wave 2B `p-lint` (exclusive owner of `W0101`).
    pub verifiable_foreach_spans: Vec<Span>,
}

#[derive(Debug, Clone)]
pub struct HirInvariant {
    pub id: InvariantId,
    pub name: SmolStr,
    pub group: Option<GroupId>,
    pub body: HirExpr,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct HirInvariantGroup {
    pub id: GroupId,
    pub kind: InvariantGroupKind,
    pub name: SmolStr,
    pub invariants: Vec<InvariantId>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct HirAxiom {
    pub id: AxiomId,
    pub name: Option<SmolStr>,
    pub body: HirExpr,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct HirInitCondition {
    pub id: InitId,
    pub body: HirExpr,
    pub span: Span,
}

/// `reachable name: e;`: some state between handlers satisfies `e`.
#[derive(Debug, Clone)]
pub struct HirReachable {
    pub id: ReachableId,
    pub name: SmolStr,
    /// The test that has it in its block. It is about that test only.
    pub test: Option<TestId>,
    pub body: HirExpr,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct HirProofBlock {
    pub id: ProofId,
    pub name: Option<SmolStr>,
    pub items: Vec<HirProofItem>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct HirProofItem {
    pub targets: Vec<SmolStr>,
    pub prove_all: bool,
    pub prove_default: bool,
    pub premises: Vec<SmolStr>,
    pub premises_all: bool,
    pub excludes: Vec<SmolStr>,
    pub span: Span,
}
