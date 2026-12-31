//! Span-rich, error-recovering AST for the P modeling language.

use p_span::{FileId, Span};
use smol_str::SmolStr;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ident {
    pub name: SmolStr,
    pub span: Span,
}

impl Ident {
    pub fn new(name: impl Into<SmolStr>, span: Span) -> Self {
        Self {
            name: name.into(),
            span,
        }
    }

    pub fn as_str(&self) -> &str {
        self.name.as_str()
    }
}

/// Event reference in event lists/sets (`null`, `halt`, or an event identifier).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventRef {
    Null(Span),
    Halt(Span),
    Named(Ident),
}

impl EventRef {
    pub fn span(&self) -> Span {
        match self {
            EventRef::Null(s) | EventRef::Halt(s) => *s,
            EventRef::Named(id) => id.span,
        }
    }

    pub fn name(&self) -> &str {
        match self {
            EventRef::Null(_) => "null",
            EventRef::Halt(_) => "halt",
            EventRef::Named(id) => id.as_str(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ProgramFile {
    pub file: FileId,
    pub decls: Vec<TopDecl>,
}

#[derive(Debug, Clone)]
pub enum TopDecl {
    /// `import common.{Timer};`
    Import(ImportDecl),
    TypeDef(TypeDefDecl),
    Enum(EnumDecl),
    Event(EventDecl),
    EventSet(EventSetDecl),
    Interface(InterfaceDecl),
    Machine(MachineDecl),
    Fun(FunDecl),
    Pure(PureDecl),
    NamedModule(NamedModuleDecl),
    SpecGroup(SpecGroupDecl),
    Test(TestDecl),
    Implementation(ImplDecl),
    GlobalParam(GlobalParamDecl),
    Const(ConstDecl),
    Invariant(InvariantDecl),
    InvariantGroup(InvariantGroupDecl),
    Axiom(AxiomDecl),
    InitCondition(InitConditionDecl),
    /// `reachable name: e;`
    Reachable(InvariantDecl),
    ProofBlock(ProofBlockDecl),
    Error(Span),
}

impl TopDecl {
    pub fn span(&self) -> Span {
        match self {
            TopDecl::Import(d) => d.span,
            TopDecl::TypeDef(d) => d.span,
            TopDecl::Enum(d) => d.span,
            TopDecl::Event(d) => d.span,
            TopDecl::EventSet(d) => d.span,
            TopDecl::Interface(d) => d.span,
            TopDecl::Machine(d) => d.span,
            TopDecl::Fun(d) => d.span,
            TopDecl::Pure(d) => d.span,
            TopDecl::NamedModule(d) => d.span,
            TopDecl::SpecGroup(d) => d.span,
            TopDecl::Test(d) => d.span,
            TopDecl::Implementation(d) => d.span,
            TopDecl::GlobalParam(d) => d.span,
            TopDecl::Const(d) => d.span,
            TopDecl::Invariant(d) => d.span,
            TopDecl::InvariantGroup(d) => d.span,
            TopDecl::Axiom(d) => d.span,
            TopDecl::InitCondition(d) => d.span,
            TopDecl::Reachable(d) => d.span,
            TopDecl::ProofBlock(d) => d.span,
            TopDecl::Error(sp) => *sp,
        }
    }
}

/// Short names for what another project declares, in this file.
#[derive(Debug, Clone)]
pub struct ImportDecl {
    pub project: Ident,
    pub names: Vec<Ident>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct TypeDefDecl {
    pub name: Ident,
    /// `None` for foreign type declaration `type T;`.
    pub ty: Option<TypeExpr>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct EnumDecl {
    pub name: Ident,
    pub variants: Vec<EnumVariant>,
    pub numbered: bool,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct EnumVariant {
    pub name: Ident,
    pub value: Option<i64>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct EventDecl {
    pub is_ghost: bool,
    pub name: Ident,
    pub payload: Option<TypeExpr>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct EventSetDecl {
    pub name: Ident,
    pub events: Vec<EventRef>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct InterfaceDecl {
    pub name: Ident,
    pub payload: Option<TypeExpr>,
    pub receives: Option<Vec<EventRef>>,
    pub span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MachineKind {
    Machine,
    Spec,
    Scenario,
}

/// Which message a machine can take next (SEMANTICS 3.2). Each kind allows more than the one before.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum BufferKind {
    /// The oldest message.
    Queue,
    /// The oldest message of any one sender.
    PerSender,
    /// Any message.
    Bag,
}

impl BufferKind {
    pub const ALL: [Self; 3] = [Self::Queue, Self::PerSender, Self::Bag];

    /// The word for this kind in models, options and reports.
    pub fn name(self) -> &'static str {
        match self {
            Self::Queue => "queue",
            Self::PerSender => "perSender",
            Self::Bag => "bag",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.name() == name)
    }
}

#[derive(Debug, Clone)]
pub struct MachineDecl {
    pub kind: MachineKind,
    pub name: Ident,
    /// Read-only fields that `new` sets.
    pub params: Vec<Param>,
    /// `[buffer = queue]` after the name.
    pub buffer: Option<BufferKind>,
    pub receives: Vec<Vec<EventRef>>,
    pub sends: Vec<Vec<EventRef>>,
    pub observes: Vec<EventRef>,
    pub vars: Vec<VarDecl>,
    pub funs: Vec<FunDecl>,
    pub states: Vec<StateDecl>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct VarDecl {
    pub is_ghost: bool,
    pub names: Vec<Ident>,
    /// `None` when the type is that of `init`.
    pub ty: Option<TypeExpr>,
    /// Only a declaration of one name has a value.
    pub init: Option<Expr>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct Param {
    pub name: Ident,
    pub ty: TypeExpr,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct FunDecl {
    pub name: Ident,
    pub params: Vec<Param>,
    pub ret: Option<TypeExpr>,
    pub ret_param: Option<Param>,
    pub creates: Option<Ident>,
    pub requires: Vec<Expr>,
    pub ensures: Vec<Expr>,
    /// `None` for foreign / abstract function declarations.
    pub body: Option<FunBody>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct FunBody {
    /// The declarations without a value at the start. Any other one is a statement.
    pub vars: Vec<VarDecl>,
    pub stmts: Vec<Stmt>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct PureDecl {
    pub name: Ident,
    pub params: Vec<Param>,
    pub ret: TypeExpr,
    pub body: Option<Expr>,
    pub span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Temperature {
    Warm,
    Hot,
    Cold,
}

/// The name of the state that handlers directly in the body of a machine belong to. `start` is a
/// keyword, so no declared state has this name, and no `goto` can lead there.
pub const UNNAMED_STATE: &str = "start";

#[derive(Debug, Clone)]
pub struct StateDecl {
    /// The machine has no `state` blocks: `items` stand directly in its body. The name is then
    /// [`UNNAMED_STATE`], and has the place of the machine's name.
    pub is_unnamed: bool,
    pub is_start: bool,
    pub temperature: Temperature,
    pub name: Ident,
    pub items: Vec<StateItem>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum StateItem {
    Entry(HandlerRef, Span),
    Exit(HandlerRef, Span),
    Defer(Vec<EventRef>, Span),
    Ignore(Vec<EventRef>, Span),
    OnDo {
        events: Vec<EventRef>,
        handler: HandlerRef,
        span: Span,
    },
    OnGoto {
        events: Vec<EventRef>,
        target: Ident,
        handler: Option<HandlerRef>,
        span: Span,
    },
    Action(ActionDecl),
}

impl StateItem {
    pub fn span(&self) -> Span {
        match self {
            Self::Entry(_, sp)
            | Self::Exit(_, sp)
            | Self::Defer(_, sp)
            | Self::Ignore(_, sp)
            | Self::OnDo { span: sp, .. }
            | Self::OnGoto { span: sp, .. } => *sp,
            Self::Action(action) => action.span,
        }
    }
}

/// `fair action retry when n < 3 { ... }`: something the machine may do at any time in this state.
#[derive(Debug, Clone)]
pub struct ActionDecl {
    pub is_fair: bool,
    pub name: Ident,
    pub when: Option<Expr>,
    /// Never has a parameter.
    pub handler: AnonHandler,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum HandlerRef {
    Named(Ident),
    Anon(AnonHandler),
}

/// `(x: T)` or `(x)` of a handler. Without a type, it has that of the event.
#[derive(Debug, Clone)]
pub struct HandlerParam {
    pub name: Ident,
    pub ty: Option<TypeExpr>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct AnonHandler {
    pub param: Option<HandlerParam>,
    pub body: FunBody,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum TypeExpr {
    Bool(Span),
    Int(Span),
    Float(Span),
    String(Span),
    Event(Span),
    Machine(Span),
    Data(Span),
    Any(Span),
    Named(Ident),
    Seq(Box<TypeExpr>, Span),
    Set(Box<TypeExpr>, Span),
    Option(Box<TypeExpr>, Span),
    Map(Box<TypeExpr>, Box<TypeExpr>, Span),
    Tuple(Vec<TypeExpr>, Span),
    NamedTuple(Vec<(Ident, TypeExpr)>, Span),
    Error(Span),
}

impl TypeExpr {
    pub fn span(&self) -> Span {
        match self {
            TypeExpr::Bool(s)
            | TypeExpr::Int(s)
            | TypeExpr::Float(s)
            | TypeExpr::String(s)
            | TypeExpr::Event(s)
            | TypeExpr::Machine(s)
            | TypeExpr::Data(s)
            | TypeExpr::Any(s)
            | TypeExpr::Seq(_, s)
            | TypeExpr::Set(_, s)
            | TypeExpr::Option(_, s)
            | TypeExpr::Map(_, _, s)
            | TypeExpr::Tuple(_, s)
            | TypeExpr::NamedTuple(_, s)
            | TypeExpr::Error(s) => *s,
            TypeExpr::Named(id) => id.span,
        }
    }
}

#[derive(Debug, Clone)]
pub struct LoopInvariant {
    pub name: Option<Ident>,
    pub body: Expr,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum Stmt {
    Block(Vec<Stmt>, Span),
    Var(VarDecl),
    Define(Box<Definition>),
    Assert {
        cond: Expr,
        msg: Option<Expr>,
        span: Span,
    },
    Assume {
        cond: Expr,
        msg: Option<Expr>,
        span: Span,
    },
    Print {
        msg: Expr,
        span: Span,
    },
    Return {
        value: Option<Expr>,
        span: Span,
    },
    Break(Span),
    Continue(Span),
    Assign {
        lhs: LValue,
        rhs: Expr,
        span: Span,
    },
    /// `x += e`, `x *= e`, `x /= e` or `x %= e`.
    OpAssign {
        op: BinOp,
        lhs: LValue,
        rhs: Expr,
        span: Span,
    },
    Insert {
        lhs: LValue,
        index: Expr,
        value: Expr,
        span: Span,
    },
    /// `x += (e)`: adds to a set, or to a number or string.
    Add {
        lhs: LValue,
        value: Expr,
        span: Span,
    },
    /// `x -= e`: removes from a collection, or subtracts from a number.
    Remove {
        lhs: LValue,
        key: Expr,
        span: Span,
    },
    While {
        cond: Expr,
        invariants: Vec<LoopInvariant>,
        done_with: Option<Expr>,
        decreasing: Option<Expr>,
        body: Box<Stmt>,
        span: Span,
    },
    Foreach {
        item: Ident,
        collection: Expr,
        invariants: Vec<LoopInvariant>,
        body: Box<Stmt>,
        span: Span,
    },
    /// `s.append(x);`
    MethodCall {
        base: LValue,
        method: Ident,
        args: Vec<Expr>,
        span: Span,
    },
    /// `for (x in c)`, `for (k, v in m)` or `for (i in lo ..< hi)`. It declares its variables.
    For {
        vars: Vec<Ident>,
        over: ForOver,
        invariants: Vec<LoopInvariant>,
        body: Box<Stmt>,
        span: Span,
    },
    If {
        cond: Expr,
        then_branch: Box<Stmt>,
        else_branch: Option<Box<Stmt>>,
        span: Span,
    },
    /// `if (var x = e) a else b`: runs `a`, where `x` is the value inside the option `e`, or runs
    /// `b` if `e` is `none`.
    IfVar {
        name: Ident,
        value: Expr,
        then_branch: Box<Stmt>,
        else_branch: Option<Box<Stmt>>,
        span: Span,
    },
    /// `switch (e) { case A, B { } default { } }`
    Switch {
        value: Expr,
        cases: Vec<SwitchCase>,
        /// The block after `default`.
        default: Option<Box<Stmt>>,
        span: Span,
    },
    Ctor {
        interface: Ident,
        /// The names of the arguments, or nothing if they are given in order.
        names: Vec<Ident>,
        args: Vec<Expr>,
        span: Span,
    },
    FunCall {
        name: Ident,
        args: Vec<Expr>,
        span: Span,
    },
    Raise {
        event: Expr,
        args: Vec<Expr>,
        span: Span,
    },
    Send {
        is_ghost: bool,
        /// The word `all` in `send all acceptors, e;`: the target is a collection of machines.
        all: Option<Span>,
        target: Expr,
        event: Expr,
        args: Vec<Expr>,
        span: Span,
    },
    Announce {
        is_ghost: bool,
        event: Expr,
        args: Vec<Expr>,
        span: Span,
    },
    Goto {
        target: Ident,
        args: Vec<Expr>,
        span: Span,
    },
    Receive {
        cases: Vec<RecvCase>,
        span: Span,
    },
    Empty(Span),
    Error(Span),
}

/// `x in s`, `k, v in m` or `i in 0 ..< n`.
#[derive(Debug, Clone)]
pub struct InBinder {
    /// One variable, or two.
    pub vars: Vec<Ident>,
    pub over: ForOver,
    pub span: Span,
}

/// What `forall` and `exists` go through.
#[derive(Debug, Clone)]
pub enum QuantBinder {
    /// All values of a type.
    Typed(Param),
    /// The elements of a collection.
    In(InBinder),
}

impl QuantBinder {
    pub fn span(&self) -> Span {
        match self {
            QuantBinder::Typed(p) => p.span,
            QuantBinder::In(b) => b.span,
        }
    }
}

/// What a `for` loop or a query goes through.
#[derive(Debug, Clone)]
pub enum ForOver {
    Collection(Expr),
    /// From the first number up to, and not including, the second.
    Range(Expr, Expr),
}

impl ForOver {
    pub fn span(&self) -> Span {
        match self {
            ForOver::Collection(e) => e.span(),
            ForOver::Range(lo, hi) => lo.span().merge(hi.span()),
        }
    }
}

/// `case A, B { }` in a `switch`
#[derive(Debug, Clone)]
pub struct SwitchCase {
    pub values: Vec<Expr>,
    pub body: Stmt,
    pub span: Span,
}

impl Stmt {
    pub fn span(&self) -> Span {
        match self {
            Stmt::Block(_, s)
            | Stmt::Var(VarDecl { span: s, .. })
            | Stmt::Assert { span: s, .. }
            | Stmt::Assume { span: s, .. }
            | Stmt::Print { span: s, .. }
            | Stmt::Return { span: s, .. }
            | Stmt::Break(s)
            | Stmt::Continue(s)
            | Stmt::Assign { span: s, .. }
            | Stmt::OpAssign { span: s, .. }
            | Stmt::Insert { span: s, .. }
            | Stmt::Add { span: s, .. }
            | Stmt::Remove { span: s, .. }
            | Stmt::MethodCall { span: s, .. }
            | Stmt::While { span: s, .. }
            | Stmt::Foreach { span: s, .. }
            | Stmt::For { span: s, .. }
            | Stmt::Switch { span: s, .. }
            | Stmt::If { span: s, .. }
            | Stmt::IfVar { span: s, .. }
            | Stmt::Ctor { span: s, .. }
            | Stmt::FunCall { span: s, .. }
            | Stmt::Raise { span: s, .. }
            | Stmt::Send { span: s, .. }
            | Stmt::Announce { span: s, .. }
            | Stmt::Goto { span: s, .. }
            | Stmt::Receive { span: s, .. }
            | Stmt::Empty(s)
            | Stmt::Error(s) => *s,
            Stmt::Define(d) => d.span,
        }
    }
}

#[derive(Debug, Clone)]
pub struct RecvCase {
    pub events: Vec<EventRef>,
    pub handler: AnonHandler,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum LValue {
    Var(Ident),
    NamedField(Box<LValue>, Ident, Span),
    TupleIndex(Box<LValue>, u32, Span),
    Index(Box<LValue>, Box<Expr>, Span),
}

impl LValue {
    pub fn span(&self) -> Span {
        match self {
            LValue::Var(id) => id.span,
            LValue::NamedField(_, _, s) | LValue::TupleIndex(_, _, s) | LValue::Index(_, _, s) => {
                *s
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOp {
    Neg,
    /// `x !in s` is `!(x in s)` with the span of `x in s`.
    Not,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    Mul,
    Div,
    Mod,
    Add,
    Sub,
    Lt,
    Gt,
    Le,
    Ge,
    In,
    Precedes,
    Eq,
    Ne,
    And,
    Or,
    Implies,
    Iff,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CastKind {
    As,
    To,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuantKind {
    Forall,
    Exists,
}

#[derive(Debug, Clone)]
pub enum Expr {
    Ident(Ident),
    Bool(bool, Span),
    Int(i64, Span),
    Float(f64, Span),
    Null(Span),
    String(String, Span),
    Format {
        template: String,
        args: Vec<Expr>,
        /// Written as `f"a {x}"`.
        is_fstring: bool,
        span: Span,
    },
    /// `if (c) a else b`
    If {
        cond: Box<Expr>,
        then: Box<Expr>,
        other: Box<Expr>,
        span: Span,
    },
    /// `r with (f = x)`
    With {
        base: Box<Expr>,
        fields: Vec<(Ident, Expr)>,
        span: Span,
    },
    This(Span),
    Halt(Span),
    Nondet(Span),
    FairNondet(Span),
    Tuple(Vec<Expr>, Span),
    NamedTuple(Vec<(Ident, Expr)>, Span),
    /// `[1, 2]`
    Seq(Vec<Expr>, Span),
    /// `{a, b}`, and also `{}`, which can be a set or a map
    Set(Vec<Expr>, Span),
    /// `{1: a, 2: b}`
    Map(Vec<(Expr, Expr)>, Span),
    FieldAccess {
        base: Box<Expr>,
        field: Ident,
        span: Span,
    },
    /// `s.last()`, `m.get(k, d)`
    MethodCall {
        base: Box<Expr>,
        method: Ident,
        args: Vec<Expr>,
        span: Span,
    },
    TupleAccess {
        base: Box<Expr>,
        index: u32,
        span: Span,
    },
    Index {
        base: Box<Expr>,
        index: Box<Expr>,
        span: Span,
    },
    Keys(Box<Expr>, Span),
    Values(Box<Expr>, Span),
    Sizeof(Box<Expr>, Span),
    Default(TypeExpr, Span),
    New {
        interface: Ident,
        /// The names of the arguments, or nothing if they are given in order.
        names: Vec<Ident>,
        args: Vec<Expr>,
        span: Span,
    },
    Call {
        name: Ident,
        args: Vec<Expr>,
        span: Span,
    },
    Unary {
        op: UnaryOp,
        expr: Box<Expr>,
        span: Span,
    },
    Binary {
        op: BinOp,
        lhs: Box<Expr>,
        rhs: Box<Expr>,
        span: Span,
    },
    Cast {
        expr: Box<Expr>,
        kind: CastKind,
        ty: TypeExpr,
        span: Span,
    },
    Choose {
        arg: Option<Box<Expr>>,
        span: Span,
    },
    // Verification / PLean expressions
    Is {
        expr: Box<Expr>,
        kind: Ident,
        span: Span,
    },
    Targets {
        expr: Box<Expr>,
        target: Box<Expr>,
        span: Span,
    },
    SentBy {
        expr: Box<Expr>,
        sender: Box<Expr>,
        span: Span,
    },
    Inflight(Box<Expr>, Span),
    Sent(Box<Expr>, Span),
    Received(Box<Expr>, Span),
    Unsent(Box<Expr>, Span),
    StateOf(Box<Expr>, Span),
    NewSends {
        binder: Ident,
        body: Box<Expr>,
        span: Span,
    },
    Quant {
        kind: QuantKind,
        diff: bool,
        binders: Vec<QuantBinder>,
        body: Box<Expr>,
        span: Span,
    },
    /// `[element for x in s if cond]`, or the same in `{ }` for a set.
    Build {
        is_seq: bool,
        element: Box<Expr>,
        binder: Box<InBinder>,
        cond: Option<Box<Expr>>,
        span: Span,
    },
    Error(Span),
}

impl Expr {
    pub fn span(&self) -> Span {
        match self {
            Expr::Ident(id) => id.span,
            Expr::Bool(_, s)
            | Expr::Int(_, s)
            | Expr::Float(_, s)
            | Expr::Null(s)
            | Expr::String(_, s)
            | Expr::Format { span: s, .. }
            | Expr::If { span: s, .. }
            | Expr::With { span: s, .. }
            | Expr::This(s)
            | Expr::Halt(s)
            | Expr::Nondet(s)
            | Expr::FairNondet(s)
            | Expr::Tuple(_, s)
            | Expr::NamedTuple(_, s)
            | Expr::Seq(_, s)
            | Expr::Set(_, s)
            | Expr::Map(_, s)
            | Expr::FieldAccess { span: s, .. }
            | Expr::MethodCall { span: s, .. }
            | Expr::TupleAccess { span: s, .. }
            | Expr::Index { span: s, .. }
            | Expr::Keys(_, s)
            | Expr::Values(_, s)
            | Expr::Sizeof(_, s)
            | Expr::Default(_, s)
            | Expr::New { span: s, .. }
            | Expr::Call { span: s, .. }
            | Expr::Unary { span: s, .. }
            | Expr::Binary { span: s, .. }
            | Expr::Cast { span: s, .. }
            | Expr::Choose { span: s, .. }
            | Expr::Is { span: s, .. }
            | Expr::Targets { span: s, .. }
            | Expr::SentBy { span: s, .. }
            | Expr::Inflight(_, s)
            | Expr::Sent(_, s)
            | Expr::Received(_, s)
            | Expr::Unsent(_, s)
            | Expr::StateOf(_, s)
            | Expr::NewSends { span: s, .. }
            | Expr::Quant { span: s, .. }
            | Expr::Build { span: s, .. }
            | Expr::Error(s) => *s,
        }
    }
}

// ---- Module system & tests ----

#[derive(Debug, Clone)]
pub struct NamedModuleDecl {
    pub name: Ident,
    pub expr: ModExpr,
    pub span: Span,
}

/// `specs Safety = Agreement, Validity(3);`
#[derive(Debug, Clone)]
pub struct SpecGroupDecl {
    pub name: Ident,
    pub specs: Vec<TestUse>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct BindExpr {
    pub machine: Ident,
    pub interface: Option<Ident>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum ModExpr {
    Primitive(Vec<BindExpr>, Span),
    Named(Ident),
    Compose(Vec<ModExpr>, Span),
    Union(Vec<ModExpr>, Span),
    HideEvents(Vec<EventRef>, Box<ModExpr>, Span),
    HideInterfaces(Vec<Ident>, Box<ModExpr>, Span),
    Assert(Vec<Ident>, Box<ModExpr>, Span),
    Rename {
        old: Ident,
        new: Ident,
        inner: Box<ModExpr>,
        span: Span,
    },
    /// `replace Server with TestServer in System`
    Replace {
        old: Ident,
        new: Ident,
        inner: Box<ModExpr>,
        span: Span,
    },
    Main {
        main: Ident,
        inner: Box<ModExpr>,
        span: Span,
    },
    Error(Span),
}

impl ModExpr {
    pub fn span(&self) -> Span {
        match self {
            ModExpr::Primitive(_, s)
            | ModExpr::Compose(_, s)
            | ModExpr::Union(_, s)
            | ModExpr::HideEvents(_, _, s)
            | ModExpr::HideInterfaces(_, _, s)
            | ModExpr::Assert(_, _, s)
            | ModExpr::Rename { span: s, .. }
            | ModExpr::Replace { span: s, .. }
            | ModExpr::Main { span: s, .. }
            | ModExpr::Error(s) => *s,
            ModExpr::Named(id) => id.span,
        }
    }
}

#[derive(Debug, Clone)]
pub struct GlobalParamDecl {
    pub names: Vec<Ident>,
    pub ty: TypeExpr,
    pub span: Span,
}

/// `const N: int = 3;`
#[derive(Debug, Clone)]
pub struct ConstDecl {
    pub name: Ident,
    pub ty: Option<TypeExpr>,
    /// `None` if each test gives it a value: `const members: set[machine];`.
    pub value: Option<Expr>,
    pub span: Span,
}

/// `define f(x) = e;`: what a test uses for a `pure` function or a constant that the model leaves
/// open.
#[derive(Debug, Clone)]
pub struct Definition {
    pub name: Ident,
    /// `None` without parentheses, for a constant.
    pub params: Option<Vec<HandlerParam>>,
    pub value: Expr,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum ParamVal {
    Bool(bool, Span),
    Int(i64, Span),
    /// The name of a constant.
    Const(Ident),
}

#[derive(Debug, Clone)]
pub struct ParamBinding {
    pub name: Ident,
    /// A test with a block declares its parameters. The other form gives values to global ones.
    pub ty: Option<TypeExpr>,
    pub values: Vec<ParamVal>,
    pub span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TWise {
    Pairwise,
    Wise(u32),
}

/// `test T(n: int in [1, 2]) where n > 1 cover 2 { system M; main D(n); check S(n); }`, or the old
/// form `test param (n in [1, 2]) assume n > 1 pairwise T [main = D]: assert S in M;`.
#[derive(Debug, Clone)]
pub struct TestDecl {
    pub name: Ident,
    pub params: Vec<ParamBinding>,
    pub assume: Option<Expr>,
    pub twise: Option<TWise>,
    pub main: Ident,
    pub expr: ModExpr,
    pub block: Option<TestBlock>,
    pub span: Span,
}

/// What only a test with a block has.
#[derive(Debug, Clone)]
pub struct TestBlock {
    /// The machine `TestDecl::main` with its arguments.
    pub main: TestUse,
    pub checks: Vec<CheckClause>,
    pub defines: Vec<Definition>,
    /// The name in `expect violation X;`: an invariant or a spec that the test breaks.
    pub expect: Option<Ident>,
    /// Each `reachable name: e;`, for this test only.
    pub reachables: Vec<InvariantDecl>,
    /// The words in the order written, for the formatter.
    pub order: Vec<TestItem>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TestItem {
    System(Span),
    Main(Span),
    /// The next clause of `TestBlock::checks`.
    Check(Span),
    /// The next one of `TestBlock::defines`.
    Define(Span),
    Expect(Span),
    /// The next one of `TestBlock::reachables`.
    Reachable(Span),
}

impl TestItem {
    pub fn span(self) -> Span {
        match self {
            TestItem::System(s)
            | TestItem::Main(s)
            | TestItem::Check(s)
            | TestItem::Define(s)
            | TestItem::Expect(s)
            | TestItem::Reachable(s) => s,
        }
    }
}

/// `check S(1), T;` or `check S in Clients;`
#[derive(Debug, Clone)]
pub struct CheckClause {
    pub specs: Vec<TestUse>,
    /// The specs watch only what the machines of this module send.
    pub within: Option<ModExpr>,
    pub span: Span,
}

/// The driver or a spec of a test, with values for its parameters: all with their names, or none.
#[derive(Debug, Clone)]
pub struct TestUse {
    pub machine: Ident,
    pub names: Vec<Ident>,
    pub args: Vec<Expr>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct ImplDecl {
    pub name: Ident,
    pub main: Option<Ident>,
    pub expr: ModExpr,
    pub span: Span,
}

// ---- Verification / PLean declarations ----

#[derive(Debug, Clone)]
pub struct InvariantDecl {
    pub name: Ident,
    pub body: Expr,
    pub span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InvariantGroupKind {
    Lemma,
    Theorem,
}

#[derive(Debug, Clone)]
pub struct InvariantGroupDecl {
    pub kind: InvariantGroupKind,
    pub name: Ident,
    pub invariants: Vec<InvariantDecl>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct AxiomDecl {
    pub name: Option<Ident>,
    pub body: Expr,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct InitConditionDecl {
    pub body: Expr,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct ProofBlockDecl {
    pub name: Option<Ident>,
    pub items: Vec<ProofItem>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum ProofTarget {
    Exprs(Vec<Expr>),
    All,
    Default,
}

#[derive(Debug, Clone)]
pub enum ProofPremises {
    Exprs(Vec<Expr>),
    All,
}

#[derive(Debug, Clone)]
pub struct ProofItem {
    pub targets: ProofTarget,
    pub premises: Option<ProofPremises>,
    pub excludes: Vec<Expr>,
    pub span: Span,
}
