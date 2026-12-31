//! Immutable `Arc<Code>` 3-address register bytecode definitions (Wave 2B `W2B-1`).
//!
//! `Code` is strictly `Send + Sync` so a single `Arc<Code>` can be shared across all
//! parallel checker worker threads (`-j N`) with zero duplication.
//!
//! # Calling Convention
//! - Registers are indexed `0 .. CodeFun::num_regs`.
//! - Function arguments (including the single payload argument of `entry`, `on e do`,
//!   and `on e goto` transition handlers when `num_params == 1`) are placed directly into
//!   registers `0 .. CodeFun::num_params` of the callee frame before starting at `pc = 0`.
//! - Non-ghost local variables occupy subsequent registers and are initialized to their
//!   P defaults via `LoadDefault` in the function prologue.
//! - `receive` case bodies are compiled inline into their enclosing function's frame so
//!   enclosing locals, parameters, `return`, `break`, and `continue` require zero closures.

use std::collections::{BTreeMap, BTreeSet};

use p_ir::p_sema::hir::{CollectionOp, EventId, FunRole};
use p_ir::p_sema::ty::PType;
use p_ir::p_sema::{MachineKind, Temperature};
use p_ir::{BufferKind, Expected};
use p_span::{FileId, Span};
use smol_str::SmolStr;

use crate::value::{StrId, StringInterner, Value};

/// Register index inside a function activation frame.
pub type Reg = u16;
/// Program counter (index into `CodeFun::instructions`).
pub type Pc = u32;
/// Compiled function identifier (index into `Code::funs`).
pub type FuncId = u32;
/// Constant pool index (index into `Code::consts`).
pub type ConstIdx = u32;
/// Type pool index (index into `Code::types`).
pub type TypeIdx = u32;

/// Dense runtime event ID for P's built-in `null` event (always index 0).
pub const CODE_EVENT_NULL: u32 = 0;
/// Dense runtime event ID for P's built-in `halt` event (always index 1).
pub const CODE_EVENT_HALT: u32 = 1;

/// Thread-safe (`Send + Sync`) scalar constant stored in `Code::consts` and `CodePlan::param_values`.
///
/// Converts in O(1) without heap allocation to a runtime [`Value`].
#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash, Ord, PartialOrd)]
pub enum CodeConst {
    Null,
    Bool(bool),
    Int(i64),
    Float(u64),
    Str(StrId),
    Event(u32),
    Enum(u32, i32),
}

impl CodeConst {
    /// Materializes this constant as a 16-byte runtime [`Value`].
    #[inline]
    pub fn to_value(self) -> Value {
        match self {
            CodeConst::Null => Value::Null,
            CodeConst::Bool(b) => Value::Bool(b),
            CodeConst::Int(i) => Value::Int(i),
            CodeConst::Float(bits) => Value::Float(bits),
            CodeConst::Str(id) => Value::Str(id),
            CodeConst::Event(id) => Value::Event(id),
            CodeConst::Enum(eid, val) => Value::Enum(eid, val),
        }
    }
}

/// Single `case` arm of an [`Instr::Receive`] statement, compiled inline into its enclosing frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecvCaseCode {
    /// Dense non-ghost event IDs matched by this `case` arm.
    pub events: Vec<u32>,
    /// Optional register in the enclosing frame that receives the event's payload `Value`.
    pub payload_reg: Option<Reg>,
    /// PC inside the enclosing `CodeFun` where this case body begins.
    pub target_pc: Pc,
}

/// Orthogonal 3-address register ISA covering 100% of executable P semantics (`ghost` stripped).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Instr {
    // ---- Constants & moves ----
    /// `regs[dst] = code.consts[idx].to_value()`
    LoadConst(Reg, ConstIdx),
    /// `regs[dst] = Value::default_for_type(&code.types[ty_idx], code)` (or foreign default).
    LoadDefault(Reg, TypeIdx),
    /// `regs[dst] = regs[src].clone()`
    Move(Reg, Reg),
    /// `regs[dst] = current_machine.fields[field_slot].clone()`
    LoadField(Reg, u16),
    /// `current_machine.fields[field_slot] = regs[src].clone()` (marks machine dirty)
    StoreField(u16, Reg),
    /// `regs[dst] = Value::Machine(current_machine_id)`
    LoadThis(Reg),
    /// `regs[dst] = active_plan.param_values[param_slot].to_value()` (global `param` constant)
    LoadParam(Reg, u16),

    // ---- Arithmetic & logic ----
    /// `regs[dst] = -regs[src]` (`Int` or `Float`)
    Neg(Reg, Reg),
    /// `regs[dst] = !regs[src]` (`Bool`)
    Not(Reg, Reg),
    /// `regs[dst] = regs[lhs] + regs[rhs]` (`Int`, `Float`, or `Str` concatenation)
    Add(Reg, Reg, Reg),
    /// `regs[dst] = regs[lhs] - regs[rhs]` (`Int` or `Float`)
    Sub(Reg, Reg, Reg),
    /// `regs[dst] = regs[lhs] * regs[rhs]` (`Int` or `Float`)
    Mul(Reg, Reg, Reg),
    /// `regs[dst] = regs[lhs] / regs[rhs]` (`Int` or `Float`)
    Div(Reg, Reg, Reg),
    /// `regs[dst] = regs[lhs] % regs[rhs]` (`Int` or `Float`)
    Mod(Reg, Reg, Reg),
    /// `regs[dst] = regs[lhs] < regs[rhs]` (`Int`, `Float`, or `Str`)
    Lt(Reg, Reg, Reg),
    /// `regs[dst] = regs[lhs] <= regs[rhs]` (`Int`, `Float`, or `Str`)
    Le(Reg, Reg, Reg),
    /// `regs[dst] = regs[lhs] > regs[rhs]` (`Int`, `Float`, or `Str`)
    Gt(Reg, Reg, Reg),
    /// `regs[dst] = regs[lhs] >= regs[rhs]` (`Int`, `Float`, or `Str`)
    Ge(Reg, Reg, Reg),
    /// `regs[dst] = regs[lhs] == regs[rhs]`
    Eq(Reg, Reg, Reg),
    /// `regs[dst] = regs[lhs] != regs[rhs]`
    Ne(Reg, Reg, Reg),
    /// `regs[dst] = regs[elem] in regs[collection]` (`Seq`, `Set`, or `Map` key membership)
    In(Reg, Reg, Reg),

    // ---- Casts & coercions ----
    /// `regs[dst] = regs[src] as code.types[ty_idx]` (runtime-checked P `as` cast)
    CastAs(Reg, Reg, TypeIdx),
    /// `regs[dst] = regs[src] to code.types[ty_idx]` (P `to` coercion: int/float/enum/permission)
    CoerceTo(Reg, Reg, TypeIdx),

    // ---- Tuples & CoW containers ----
    /// `regs[dst] = Value::tuple(regs[args_base .. args_base + args_count])`
    MakeTuple(Reg, u16, u16),
    /// `regs[dst] = Value::named_tuple(schema, regs[base .. base + count])`
    MakeNamedTuple {
        dst: Reg,
        schema: u32,
        base: u16,
        count: u16,
    },
    /// `regs[dst] = regs[tuple].tuple_get(field_idx)`
    TupleGet(Reg, Reg, u16),
    /// CoW in-place `regs[tuple].tuple_set(field_idx, regs[val])`
    TupleSet(Reg, u16, Reg),
    /// `regs[dst] = regs[coll][regs[idx]]` (`Seq`, `Set`, or `Map`)
    IndexGet(Reg, Reg, Reg),
    /// `dst = the value in option src`, which fails if there is none
    OptionValue(Reg, Reg),
    /// CoW in-place `regs[coll][regs[idx]] = regs[val]` (`Seq` set or `Map` insert/update)
    IndexSet(Reg, Reg, Reg),
    /// CoW in-place `regs[seq].seq_insert(regs[idx], regs[val])` (`seq += (idx, val)`)
    SeqInsert(Reg, Reg, Reg),
    /// CoW in-place `regs[set].set_add(regs[val])` (`set += val`)
    SetAdd(Reg, Reg),
    /// CoW in-place `regs[map].map_insert_new(regs[key], regs[val])` (`map += (key, val)`)
    MapInsert(Reg, Reg, Reg),
    /// CoW in-place `regs[coll].container_remove(regs[key_or_idx])` (`coll -= k`)
    Remove(Reg, Reg),
    /// `regs[dst] = regs[map].map_keys()`
    Keys(Reg, Reg),
    /// `regs[dst] = ` a sequence of the elements of `regs[coll]`, or of its keys, for code that
    /// treats all of them alike, so that their order does not matter. The flag tells whether an
    /// element can hold a set or a map.
    Elements(Reg, Reg, bool),
    /// `regs[dst] = ` element `regs[i]` of `regs[seq]`, a sequence that `Elements` made.
    ElementAt(Reg, Reg, Reg),
    /// `regs[dst] = regs[map].map_values()`
    Values(Reg, Reg),
    /// `regs[dst] = Value::Int(regs[coll].container_len() as i64)`
    Sizeof(Reg, Reg),
    /// `regs[dst] = op(regs[args_base .. args_base + args_count])`, an operation of the library
    BuiltIn(Reg, CollectionOp, u16, u16),
    /// `regs[dst] = format(template_str_id, regs[args_base .. args_base + args_count])`
    Format(Reg, StrId, u16, u16),

    // ---- Control flow ----
    /// Unconditional branch to `target_pc`.
    Jump(Pc),
    /// Branch to `target_pc` if `regs[cond] == Bool(false)`.
    JumpIfFalse(Reg, Pc),
    /// Branch to `target_pc` if `regs[cond] == Bool(true)`.
    JumpIfTrue(Reg, Pc),
    /// Invoke `func_id` with `regs[args_base .. args_base + args_count]`, storing result in `dst`.
    Call(Reg, FuncId, u16, u16),
    /// From now on, a call of the first function, which [is open](CodeFun::is_open), calls the
    /// second one, with the values of `regs[base .. base + count]` before its other arguments.
    Define(FuncId, FuncId, u16, u16),
    /// Return optional value from the active function frame.
    Return(Option<Reg>),

    // ---- P actor, monitor & nondet operations ----
    /// `regs[dst] = new iface_id(payload?)` (resolved through active plan's `link_map` & `interface_def`)
    Create(Reg, u32, Option<Reg>),
    /// `send regs[target], regs[event], payload?`
    Send(Reg, Reg, Option<Reg>),
    /// `announce regs[event], payload?`
    Announce(Reg, Option<Reg>),
    /// Fails unless the payload has the type that event `regs[event]` declares. Emitted before a
    /// `send`, `raise` or `announce` whose event is not a constant: the compiler cannot check it.
    CheckPayload(Reg, Option<Reg>),
    /// `raise regs[event], payload?` (unwinds frame stack in current machine and dispatches locally)
    Raise(Reg, Option<Reg>),
    /// `goto state_id, payload?` (unwinds frame stack, runs current exit, enters `state_id`)
    Goto(u32, Option<Reg>),
    /// Suspends current machine waiting for any event in `cases`, then writes payload & jumps to `target_pc`.
    Receive(Vec<RecvCaseCode>),
    /// `regs[dst] = $` (`fair = false`) or `$$` (`fair = true`) nondeterministic boolean.
    Nondet(Reg, bool),
    /// `regs[dst] = choose()` (`None` -> bool) or `choose(regs[arg])` (`Int` `n`: `[0, n]`, `Seq`, `Set`, `Map`).
    Choose(Reg, Option<Reg>),
    /// `PickTarget(dst, set, event)`: the machine in `regs[set]` to which a `send all` sends next.
    /// This is a choice only among sends whose order can matter. The others come first.
    PickTarget(Reg, Reg, Reg),
    /// Fails with `VmError::AssertionFailed` if `regs[cond] == Bool(false)` with optional message reg.
    Assert(Reg, Option<Reg>),
    /// Prunes current schedule (infeasible path) if `regs[cond] == Bool(false)` with optional message reg.
    Assume(Reg, Option<Reg>),
    /// Emits diagnostic text from `regs[msg]` (no-op on hot search path; captured during replay).
    Print(Reg),
}

/// Compiled enum metadata (used for `default(Enum)` and value display formatting).
#[derive(Clone, Debug)]
pub struct CodeEnum {
    pub id: u32,
    pub name: SmolStr,
    pub elements: Vec<(SmolStr, i32)>,
    /// Minimum numeric element value (P's `default(Enum)` semantics).
    pub default_value: i32,
}

impl CodeEnum {
    /// Looks up the P identifier name for numeric enum value `val`.
    pub fn element_name(&self, val: i32) -> Option<&str> {
        self.elements
            .iter()
            .find(|(_, v)| *v == val)
            .map(|(n, _)| n.as_str())
    }

    /// Returns `true` if `val` is a valid numeric value of this enum.
    pub fn contains_value(&self, val: i32) -> bool {
        self.elements.iter().any(|(_, v)| *v == val)
    }
}

/// Compiled non-ghost event metadata (`0 = null`, `1 = halt`, `2.. = user events`).
#[derive(Clone, Debug)]
pub struct CodeEvent {
    pub id: u32,
    pub name: SmolStr,
    pub is_builtin: bool,
    pub payload_ty: TypeIdx,
}

/// Compiled interface metadata (for `Create` resolution and runtime permission casts).
#[derive(Clone, Debug)]
pub struct CodeInterface {
    pub id: u32,
    pub name: SmolStr,
    pub payload_ty: TypeIdx,
    /// Dense non-ghost event IDs receivable by this interface.
    pub receives: BTreeSet<u32>,
    pub implicit_machine: Option<u32>,
}

/// Compiled global `param` declaration metadata.
#[derive(Clone, Debug)]
pub struct CodeGlobalParam {
    pub slot: u16,
    pub var_id: u32,
    pub name: SmolStr,
    pub ty: TypeIdx,
    pub default_val: CodeConst,
}

/// Compiled non-ghost machine field metadata.
#[derive(Clone, Debug)]
pub struct CodeField {
    pub name: SmolStr,
    pub ty: TypeIdx,
    /// The value it starts with, if not the default of its type.
    pub init: Option<FieldInit>,
}

/// A constant that can hold other constants.
#[derive(Clone, Debug)]
pub enum FieldInit {
    Scalar(CodeConst),
    /// A tuple or collection of this type. The parts of a map are keys and values in turn.
    Parts(TypeIdx, Vec<FieldInit>),
}

impl FieldInit {
    pub fn to_value(&self, code: &Code, strings: &StringInterner) -> Value {
        match self {
            FieldInit::Scalar(c) => c.to_value(),
            FieldInit::Parts(ty, elems) => {
                let mut elems = elems.iter().map(|e| e.to_value(code, strings));
                match &code.types[*ty as usize] {
                    PType::Seq(_) => Value::seq(elems.collect()),
                    PType::Set(_) => Value::set_from_iter_with(elems, strings),
                    PType::Map(..) => {
                        let pairs = std::iter::from_fn(|| Some((elems.next()?, elems.next()?)));
                        Value::map_from_iter_with(pairs, strings)
                    }
                    PType::NamedTuple(fields) => match code.named_tuple_schema_for_fields(fields) {
                        Some(schema) => Value::named_tuple(schema, elems.collect()),
                        None => Value::tuple(elems.collect()),
                    },
                    _ => Value::tuple(elems.collect()),
                }
            }
        }
    }
}

/// Compiled state event handler action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StateActionCode {
    Defer,
    Ignore,
    Do {
        handler: FuncId,
    },
    Goto {
        target: u32,
        transition_fn: Option<FuncId>,
    },
}

/// Compiled state metadata inside a [`CodeMachine`].
#[derive(Clone, Debug)]
pub struct CodeState {
    pub id: u32,
    pub name: SmolStr,
    pub is_start: bool,
    pub temperature: Temperature,
    pub entry: Option<FuncId>,
    pub exit: Option<FuncId>,
    /// `true` if the entry code, after a `goto`, is a step of its own because it can lead back to
    /// this state (see [`p_ir::looping_entry_states`]). Never set for specs: their code does not
    /// pause.
    pub entry_is_own_step: bool,
    /// Handlers keyed by dense non-ghost event ID (`0 = null`, `1 = halt`).
    pub handlers: BTreeMap<u32, StateActionCode>,
    pub actions: Vec<CodeAction>,
    pub span: Span,
}

/// `fair action name when cond { ... }` of a [`CodeState`].
#[derive(Clone, Debug)]
pub struct CodeAction {
    pub name: SmolStr,
    pub is_fair: bool,
    /// Returns whether the action is possible, and changes nothing.
    pub when: Option<FuncId>,
    pub body: FuncId,
    pub span: Span,
}

impl CodeMachine {
    /// Whether any state of the machine has an action.
    pub fn has_actions(&self) -> bool {
        self.states.iter().any(|s| !s.actions.is_empty())
    }
}

impl CodeState {
    /// All functions that run because of this state: its entry and exit code, its handlers, and
    /// its actions with their conditions.
    pub fn code(&self) -> impl Iterator<Item = FuncId> + '_ {
        let handlers = self.handlers.values().filter_map(|action| match action {
            StateActionCode::Do { handler } => Some(*handler),
            StateActionCode::Goto { transition_fn, .. } => *transition_fn,
            StateActionCode::Defer | StateActionCode::Ignore => None,
        });
        let actions = (self.actions.iter()).flat_map(|a| a.when.into_iter().chain([a.body]));
        (self.entry.into_iter())
            .chain(self.exit)
            .chain(handlers)
            .chain(actions)
    }
}

/// Compiled machine, spec monitor, or scenario monitor metadata.
#[derive(Clone, Debug)]
pub struct CodeMachine {
    pub id: u32,
    pub kind: MachineKind,
    pub name: SmolStr,
    /// The declared buffer kind; without one, [`RuntimeConfig::default_buffer`] applies.
    ///
    /// [`RuntimeConfig::default_buffer`]: crate::runtime::RuntimeConfig::default_buffer
    pub buffer: Option<BufferKind>,
    pub implicit_interface: Option<u32>,
    pub payload_ty: TypeIdx,
    /// Non-ghost fields in declaration order (`is_ghost == true` completely stripped).
    pub fields: Vec<CodeField>,
    /// The first `param_count` fields are parameters: `new` sets them from the fields of its
    /// argument, a named tuple.
    pub param_count: usize,
    pub states: Vec<CodeState>,
    pub start_state: u32,
    /// Dense non-ghost event IDs observed by this spec/scenario monitor.
    pub observes: BTreeSet<u32>,
    /// Dense non-ghost event IDs receivable by this machine.
    pub receives: BTreeSet<u32>,
    /// Dense non-ghost event IDs this machine may send (all events without a `sends` list).
    pub sends: BTreeSet<u32>,
    /// `true` if a state has an `on null` handler or code of this machine has a `case null` in a
    /// `receive`: such a machine can observe that no message has arrived yet.
    pub polls_null: bool,
    pub span: Span,
}

impl CodeMachine {
    /// Returns `true` if this machine is a `spec` or `scenario` monitor.
    #[inline]
    pub fn is_monitor(&self) -> bool {
        matches!(self.kind, MachineKind::Spec | MachineKind::Scenario)
    }
}

/// Compiled register-bytecode function (method, global function, pure function, or state handler).
#[derive(Clone, Debug)]
pub struct CodeFun {
    pub id: FuncId,
    pub name: SmolStr,
    pub owner: Option<u32>,
    pub role: FunRole,
    pub is_foreign: bool,
    /// It has no body. The test defines it ([`CodePlan::defines`]) or its driver does
    /// ([`Instr::Define`]).
    pub is_open: bool,
    pub num_params: u16,
    pub num_regs: u16,
    pub ret_ty: TypeIdx,
    pub instructions: Vec<Instr>,
    /// 1:1 with `instructions` for source-mapped traces, bug diagnostics, and structural coverage.
    pub spans: Vec<Span>,
    pub span: Span,
}

/// See [`p_ir::PlanMonitor`].
#[derive(Clone, Debug)]
pub struct CodePlanMonitor {
    pub machine_id: u32,
    pub args: Option<FuncId>,
    pub interfaces: Vec<u32>,
    pub within: Option<SmolStr>,
}

/// Concrete module-flattened execution plan for a single P test case (or parametric instance).
#[derive(Clone, Debug)]
pub struct CodePlan {
    pub name: SmolStr,
    pub base_test: Option<SmolStr>,
    pub main: Option<u32>,
    /// Bound interface ID for `main` (prefers `main`'s implicit interface if bound in
    /// `interface_def`, falling back to a bound interface only when renamed away).
    pub main_interface: Option<u32>,
    /// InterfaceId -> Implementing MachineId
    pub interface_def: BTreeMap<u32, u32>,
    /// Creator InterfaceId -> (Target InterfaceId -> Bound Target InterfaceId)
    pub link_map: BTreeMap<u32, BTreeMap<u32, u32>>,
    /// Computes the arguments of `main`, if it has parameters.
    pub main_args: Option<FuncId>,
    /// Open functions, each with the one that the test defines for it.
    pub defines: Vec<(FuncId, FuncId)>,
    /// The violation that this test is there to show. Every engine looks for it and nothing else.
    pub expect: Option<Expected>,
    pub monitors: Vec<CodePlanMonitor>,
    /// Dense non-ghost hidden event IDs
    pub private_events: BTreeSet<u32>,
    pub private_interfaces: BTreeSet<u32>,
    /// Global `param` values indexed by `CodeGlobalParam::slot`.
    pub param_values: Vec<CodeConst>,
    pub span: Span,
}

/// Immutable compiled bytecode image shared as `Arc<Code>` across all VM workers.
#[derive(Clone, Debug)]
pub struct Code {
    /// Interned compile-time string pool (`StrId(0)` is always `""`).
    pub strings: Vec<SmolStr>,
    /// Deduplicated thread-safe scalar constant pool.
    pub consts: Vec<CodeConst>,
    /// Deduplicated P type table referenced by `LoadDefault`, `CastAs`, `CoerceTo`.
    pub types: Vec<PType>,
    /// Interned named-tuple field-name schemas indexed by schema ID (`Value::NamedTuple`).
    pub named_tuple_schemas: Vec<Vec<StrId>>,
    /// Foreign type names indexed by `ForeignTypeId.0`.
    pub foreign_types: Vec<SmolStr>,
    /// Compiled enum metadata indexed by `EnumId.0`.
    pub enums: Vec<CodeEnum>,
    /// Dense non-ghost events (`0 = null`, `1 = halt`, `2.. = non-ghost user events`).
    pub events: Vec<CodeEvent>,
    /// Mapping from HIR `EventId.0` to dense non-ghost `CodeEvent::id` (`None` for stripped ghost events).
    pub hir_event_map: Vec<Option<u32>>,
    /// Compiled event sets indexed by `EventSetId.0` (dense non-ghost event IDs).
    pub event_sets: Vec<BTreeSet<u32>>,
    /// Compiled interface metadata indexed by `InterfaceId.0`.
    pub interfaces: Vec<CodeInterface>,
    /// Compiled global `param` declarations indexed by `slot`.
    pub global_params: Vec<CodeGlobalParam>,
    /// Compiled machines & monitors indexed by `MachineId.0`.
    pub machines: Vec<CodeMachine>,
    /// Compiled functions & handlers indexed by `FuncId`.
    pub funs: Vec<CodeFun>,
    /// Flattened executable system plans.
    pub plans: Vec<CodePlan>,
    /// Per-machine non-ghost field write-only/unhashed mask projected from `CoreProgram::unhashed`.
    pub unhashed: Vec<Vec<bool>>,
    /// The files of other projects and of the library.
    pub files_of_others: Vec<FileId>,
}

impl Code {
    /// Whether something at this place is of the project itself. How well its tests cover the code
    /// is only asked for that part.
    pub fn is_own(&self, place: Span) -> bool {
        !self.files_of_others.contains(&place.file)
    }

    /// Resolves a compile-time interned string ID.
    #[inline]
    pub fn resolve_str(&self, id: StrId) -> Option<&str> {
        self.strings.get(id.0 as usize).map(SmolStr::as_str)
    }

    /// The definitions in the code of the driver: the open function, the function that defines it
    /// and how many values it takes from the driver.
    pub fn definitions_of_driver(&self, plan_idx: usize) -> Vec<(FuncId, FuncId, u16)> {
        let mut found = Vec::new();
        let driver = self.plans[plan_idx].main;
        let states = driver
            .iter()
            .flat_map(|&m| &self.machines[m as usize].states);
        let mut pending: Vec<FuncId> = states.flat_map(CodeState::code).collect();
        let mut seen: BTreeSet<FuncId> = pending.iter().copied().collect();
        while let Some(fun) = pending.pop() {
            for i in &self.funs[fun as usize].instructions {
                match *i {
                    Instr::Define(open, fun, _, captured) => found.push((open, fun, captured)),
                    Instr::Call(_, callee, _, _) if seen.insert(callee) => pending.push(callee),
                    _ => {}
                }
            }
        }
        found.sort_unstable();
        found
    }

    /// An open function that the code of machine `mid` can call and that `defines` does not define.
    pub fn undefined_name(&self, mid: u32, defines: &[(FuncId, FuncId)]) -> Option<&CodeFun> {
        let states = &self.machines[mid as usize].states;
        let mut pending: Vec<FuncId> = states.iter().flat_map(CodeState::code).collect();
        let mut seen: BTreeSet<FuncId> = pending.iter().copied().collect();
        while let Some(id) = pending.pop() {
            let fun = &self.funs[id as usize];
            if fun.is_open {
                let Some(&(_, definition)) = defines.iter().find(|(open, _)| *open == id) else {
                    return Some(fun);
                };
                pending.extend(seen.insert(definition).then_some(definition));
            }
            for i in &fun.instructions {
                if let Instr::Call(_, callee, _, _) = *i {
                    pending.extend(seen.insert(callee).then_some(callee));
                }
            }
        }
        None
    }

    /// Creates a runtime dynamic [`StringInterner`] pre-seeded with `self.strings`.
    #[inline]
    pub fn make_interner(&self) -> StringInterner {
        StringInterner::from_slice(&self.strings)
    }

    /// Materializes constant pool entry `idx` as a 16-byte runtime [`Value`].
    #[inline]
    pub fn const_value(&self, idx: ConstIdx) -> Value {
        self.consts[idx as usize].to_value()
    }

    /// Returns the name of dense event `event_id` (or `"<unknown>"` if out of range).
    #[inline]
    pub fn event_name(&self, event_id: u32) -> &str {
        self.events
            .get(event_id as usize)
            .map(|e| e.name.as_str())
            .unwrap_or("<unknown>")
    }

    /// Maps an HIR [`EventId`] to its dense non-ghost runtime event ID (`None` if ghost/unknown).
    #[inline]
    pub fn map_hir_event(&self, eid: EventId) -> Option<u32> {
        self.hir_event_map.get(eid.0 as usize).copied().flatten()
    }

    /// Looks up the interned schema ID for a `PType::NamedTuple` field list, if registered.
    pub fn named_tuple_schema_for_fields(&self, fields: &[(SmolStr, PType)]) -> Option<u32> {
        self.named_tuple_schemas
            .iter()
            .position(|schema| {
                schema.len() == fields.len()
                    && schema
                        .iter()
                        .zip(fields.iter())
                        .all(|(&sid, (name, _))| self.resolve_str(sid) == Some(name.as_str()))
            })
            .map(|idx| idx as u32)
    }

    /// Looks up a machine definition by name.
    pub fn machine_by_name(&self, name: &str) -> Option<&CodeMachine> {
        self.machines.iter().find(|m| m.name == name)
    }

    /// Looks up a test plan (and its index) by exact plan name.
    pub fn plan_by_name(&self, name: &str) -> Option<(usize, &CodePlan)> {
        self.plans.iter().enumerate().find(|(_, p)| p.name == name)
    }

    /// Returns `true` if non-ghost `field_slot` of `machine_id` is write-only / safe to skip in hashing.
    #[inline]
    pub fn is_field_unhashed(&self, machine_id: u32, field_slot: usize) -> bool {
        self.unhashed
            .get(machine_id as usize)
            .and_then(|v| v.get(field_slot))
            .copied()
            .unwrap_or(false)
    }
}

const _: () = {
    fn assert_send_sync<T: Send + Sync>() {}
    let _ = assert_send_sync::<Code>;
};
