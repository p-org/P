//! Evaluates `invariant`, `init-condition`, `axiom` and `reachable` declarations on the states of
//! a run (`Docs/p4-rust/SEMANTICS.md`, section 6), for `p check --invariants`.
//!
//! [`Properties::compile`] turns the declarations of a model into [`Ex`] trees for one test and
//! names those that cannot be checked. A [`Runtime`] whose
//! [`RuntimeConfig::properties`](crate::runtime::RuntimeConfig::properties) is set evaluates them
//! itself, so that every engine that takes steps finds a violation like any other error.

mod eval;
mod explain;
mod lower;
mod range;
mod record;

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use p_ir::p_sema::hir::{CollectionOp, QueryOp};
use p_ir::p_sema::ty::PType;
use p_ir::p_sema::{BinOp, CastKind};
use p_span::Span;
use smol_str::SmolStr;

use crate::code::{CodeConst, FuncId};
use crate::meta::{MachineInstanceId, VmError};
use crate::runtime::{MachineStage, QueuedEvent, Runtime, RuntimeConfig};
use crate::value::Value;

pub(crate) use record::{Kept, Place, Record};

/// What kind of declaration a property is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PropertyKind {
    /// Holds whenever no machine is in the middle of a segment, from the end of the setup on.
    Invariant,
    /// Holds at the end of the setup.
    InitCondition,
    /// A fact about constants and pure functions.
    Axiom,
    /// Holds in some state in which invariants are evaluated.
    Reachable,
}

impl PropertyKind {
    /// The keyword that declares it.
    pub fn keyword(self) -> &'static str {
        match self {
            Self::Invariant => "invariant",
            Self::InitCondition => "init-condition",
            Self::Axiom => "axiom",
            Self::Reachable => "reachable",
        }
    }
}

/// A declaration that can be evaluated.
#[derive(Clone, Debug)]
pub struct Property {
    pub name: SmolStr,
    pub kind: PropertyKind,
    pub span: Span,
    /// A `reachable` of the test itself, which no other test can reach for it.
    pub of_this_test: bool,
    body: Body,
    /// The specs that it reads. It has to hold for each choice of one instance of each.
    specs: Vec<u32>,
    /// What the driver has to define for it.
    needs: Vec<FuncId>,
}

/// A declaration that cannot be evaluated in this test, and why.
#[derive(Clone, Debug)]
pub struct UncheckedProperty {
    pub name: SmolStr,
    pub kind: PropertyKind,
    pub span: Span,
    pub reason: String,
    /// It reads a spec that this test does not check, so another test may evaluate it.
    pub needs_other_test: bool,
}

/// The declarations of a model, prepared for one test.
#[derive(Clone, Debug, Default)]
pub struct Properties {
    list: Vec<Property>,
    unchecked: Vec<UncheckedProperty>,
    pures: Vec<Body>,
    /// By [`Quant::id`]. `None` only in functions that no property in the list uses.
    plans: Vec<Option<Plan>>,
    /// By event id: what has to be remembered about its messages.
    history: Vec<History>,
    /// Fields (machine kind, slot) of a type without a default value whose first assignment has
    /// to be noted.
    watched: BTreeSet<(u32, u16)>,
    by_name: bool,
}

/// What a property needs to know about the messages of one event, beyond those in the buffers.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct History {
    /// The messages that left a buffer.
    left: bool,
    /// How many equal ones there were.
    counted: bool,
    /// Who sent them.
    sender: bool,
    /// The order in which they were sent.
    ordered: bool,
}

/// An expression with its variables: the first slots are the parameters of a pure function, the
/// others are bound by quantifiers.
#[derive(Clone, Debug)]
struct Body {
    name: SmolStr,
    /// A constant that the test or its driver defines.
    is_const: bool,
    /// The open function that the driver defines with this.
    open: Option<FuncId>,
    ex: Ex,
    slots: Vec<SmolStr>,
}

/// An expression whose names are resolved.
#[derive(Clone, Debug)]
enum Ex {
    Const(CodeConst),
    Str(SmolStr),
    Default(PType),
    Local(usize),
    Param(u16),
    /// A value that the definition of an open function took from the driver, by its place.
    Captured(FuncId, u16, SmolStr),
    /// Whether the driver used the second function to define the first one.
    DefinedBy(FuncId, FuncId),
    MachineField {
        base: Box<Ex>,
        kind: u32,
        field: u16,
        /// It has a value from the start: a parameter, a field with a value in its declaration, or
        /// one whose type has a default.
        always_set: bool,
    },
    SpecField {
        spec: u32,
        field: u16,
    },
    Payload(Box<Ex>),
    /// A part of a tuple, with its name.
    Item(Box<Ex>, usize, SmolStr),
    Index(Box<Ex>, Box<Ex>),
    Keys(Box<Ex>),
    Values(Box<Ex>),
    Size(Box<Ex>),
    Tuple(Vec<Ex>),
    NamedTuple(u32, Vec<Ex>),
    Format(SmolStr, Vec<Ex>),
    /// The type is that of the result.
    Collection(CollectionOp, PType, Vec<Ex>),
    Call(usize, Vec<Ex>),
    /// The condition, its value if that is true, and the other one.
    If(Box<[Ex; 3]>),
    Not(Box<Ex>),
    Neg(Box<Ex>),
    Bin(BinOp, Box<Ex>, Box<Ex>),
    /// `a == b` on messages: the same message, not an equal one.
    SameMessage(Box<Ex>, Box<Ex>),
    /// `a` was sent before `b`.
    Before(Box<Ex>, Box<Ex>),
    /// `stateOf(a) == stateOf(b)`.
    SameState(Box<Ex>, Box<Ex>),
    Cast(Box<Ex>, CastKind, PType),
    IsEvent(Box<Ex>, u32),
    IsKind(Box<Ex>, u32),
    InState(Box<Ex>, u32, u32),
    SpecInState(u32, u32),
    Targets(Box<Ex>, Box<Ex>),
    SentBy(Box<Ex>, Box<Ex>),
    Sent(Box<Ex>),
    Unsent(Box<Ex>),
    Inflight(Box<Ex>),
    Received(Box<Ex>),
    Quant(Box<Quant>),
    Query(Box<Query>),
}

/// An expression about all elements of a collection.
#[derive(Clone, Debug)]
struct Query {
    op: QueryOp,
    /// The type of the result.
    ty: PType,
    item: usize,
    /// The value that a map has for `item`.
    value: Option<usize>,
    over: Over,
    cond: Option<Ex>,
    body: Ex,
}

#[derive(Clone, Debug)]
enum Over {
    /// A sequence, a set, or the keys of a map.
    Elements(Ex),
    /// From the first number up to, and not including, the second.
    Range(Ex, Ex),
}

impl Over {
    fn each<'a>(&'a self, f: &mut dyn FnMut(&'a Ex)) {
        match self {
            Over::Elements(all) => f(all),
            Over::Range(low, high) => {
                f(low);
                f(high);
            }
        }
    }
}

#[derive(Clone, Debug)]
struct Quant {
    /// Index into [`Properties::plans`]. A copy of the expression has the same one.
    id: usize,
    forall: bool,
    vars: Vec<QuantVar>,
    body: Ex,
}

#[derive(Clone, Debug)]
struct QuantVar {
    slot: usize,
    ty: QuantType,
}

#[derive(Clone, Debug)]
enum QuantType {
    /// Machines, of one kind if it is given.
    Machine(Option<u32>),
    /// Messages, of one event if it is given.
    Message(Option<u32>),
    Value(PType),
}

/// How to evaluate a [`Quant`].
#[derive(Clone, Debug)]
struct Plan {
    /// In the order of evaluation, which can differ from the order in the source.
    binders: Vec<Binder>,
    /// The body can fail, so every instance has to be evaluated even once the result is known.
    can_fail: bool,
}

#[derive(Clone, Debug)]
struct Binder {
    slot: usize,
    domain: Domain,
}

/// The values that a variable takes.
#[derive(Clone, Debug)]
enum Domain {
    /// The machines created so far, without those whose field in `needs` was never assigned.
    Machines {
        kind: Option<u32>,
        needs: Vec<u16>,
    },
    /// For each event, whether only the messages that wait in a buffer count.
    Messages(Vec<(u32, bool)>),
    Listed(Vec<CodeConst>),
    /// All subsets of the values.
    Subsets(Box<Domain>),
    /// The values for which the body can be other than vacuous.
    Limited(Range),
}

/// The values of a variable that an expression leaves open; see [`range`].
#[derive(Clone, Debug)]
enum Range {
    Nothing,
    ElementsOf(Ex),
    Only(Ex),
    /// Integers, both ends included. The number is added to the value of the expression.
    Between(Vec<(Ex, i64)>, Vec<(Ex, i64)>),
    AnyOf(Vec<Range>),
    /// Nothing unless the expression has the given value.
    If(Ex, bool, Box<Range>),
    /// The range inside a pure function. The argument that is the variable itself is `None`.
    InCall(usize, Vec<Option<Ex>>, Box<Range>),
    /// The ranges for all values of other variables together.
    Over(Vec<Binder>, Box<Range>),
}

impl Ex {
    fn each_child<'a>(&'a self, f: &mut dyn FnMut(&'a Ex)) {
        match self {
            Ex::Const(_)
            | Ex::Str(_)
            | Ex::Default(_)
            | Ex::Local(_)
            | Ex::Param(_)
            | Ex::Captured(..)
            | Ex::DefinedBy(..)
            | Ex::SpecField { .. }
            | Ex::SpecInState(_, _) => {}
            Ex::MachineField { base: a, .. }
            | Ex::Payload(a)
            | Ex::Item(a, _, _)
            | Ex::Keys(a)
            | Ex::Values(a)
            | Ex::Size(a)
            | Ex::Not(a)
            | Ex::Neg(a)
            | Ex::Cast(a, _, _)
            | Ex::IsEvent(a, _)
            | Ex::IsKind(a, _)
            | Ex::InState(a, _, _)
            | Ex::Sent(a)
            | Ex::Unsent(a)
            | Ex::Inflight(a)
            | Ex::Received(a) => f(a),
            Ex::Index(a, b)
            | Ex::Bin(_, a, b)
            | Ex::SameMessage(a, b)
            | Ex::Before(a, b)
            | Ex::SameState(a, b)
            | Ex::Targets(a, b)
            | Ex::SentBy(a, b) => {
                f(a);
                f(b);
            }
            Ex::Tuple(es)
            | Ex::NamedTuple(_, es)
            | Ex::Format(_, es)
            | Ex::Collection(_, _, es)
            | Ex::Call(_, es) => {
                es.iter().for_each(f);
            }
            Ex::If(parts) => parts.iter().for_each(f),
            Ex::Quant(q) => f(&q.body),
            Ex::Query(q) => {
                q.over.each(f);
                q.cond.iter().for_each(&mut *f);
                f(&q.body);
            }
        }
    }
}

impl Properties {
    pub fn list(&self) -> &[Property] {
        &self.list
    }

    pub fn unchecked(&self) -> &[UncheckedProperty] {
        &self.unchecked
    }

    /// The result can depend on which of several equal machines is which, for example through the
    /// order of `keys(m)`. Then states that differ only in that are not interchangeable.
    pub fn depends_on_machine_names(&self) -> bool {
        self.by_name
    }

    /// There is something to evaluate in every state between handlers.
    pub fn look_at_every_state(&self) -> bool {
        self.list.iter().any(Property::looks_at_every_state)
    }

    /// Without the properties that `keep` rejects. Runs with the result take the same steps.
    #[must_use]
    pub fn only(&self, keep: impl Fn(&Property) -> bool) -> Self {
        let mut out = self.clone();
        out.unchecked.clear();
        out.list.retain(keep);
        out
    }

    fn history_of(&self, event: u32) -> History {
        self.history
            .get(event as usize)
            .copied()
            .unwrap_or_default()
    }
}

/// How often one property was evaluated, over all runs.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PropertyCounts {
    pub evaluated: u64,
    /// States in which it was left out, because it has too many cases there.
    pub left_out: u64,
    /// Evaluations that left out a machine, because a field that the property reads had no value.
    pub without_some_machine: u64,
    /// It was false. If it had no value, [`PropertyWatch::failure`] says why.
    pub violated: bool,
    /// For a `reachable`: it was true.
    pub reached: bool,
}

#[derive(Debug, Default)]
struct Counter {
    evaluated: AtomicU64,
    left_out: AtomicU64,
    without_some_machine: AtomicU64,
    violated: AtomicBool,
    reached: AtomicBool,
    /// Why it had no value in some state.
    failure: OnceLock<String>,
}

/// The properties to evaluate during a check, with a count for each. Clones of a
/// [`Runtime`] share the counts.
#[derive(Debug)]
pub struct PropertyWatch {
    properties: Arc<Properties>,
    counters: Vec<Counter>,
    evaluate_in: States,
}

/// The states in which to evaluate invariants.
#[derive(Clone, Copy, Debug)]
enum States {
    All,
    /// All that are not too expensive.
    Affordable,
    /// The same, and the one after this step.
    AffordableAndAfter(u64),
}

/// How many cases (values of its variables) an invariant may try in one run with
/// [`PropertyWatch::sampling`], before it is left out in some states: at first, and for each state.
const CREDIT_AT_START: i64 = 100_000;
const CREDIT_PER_STATE: i64 = 200;

impl RuntimeConfig {
    /// For a run that repeats a bug in this many steps. The invariants are evaluated at its end,
    /// and before that as in random testing.
    #[must_use]
    pub fn for_replay(mut self, steps: usize) -> Self {
        if let Some(watch) = &self.properties {
            let states = States::AffordableAndAfter(steps as u64);
            self.properties = Some(PropertyWatch::with(Arc::clone(&watch.properties), states));
        }
        self
    }
}

impl PropertyWatch {
    /// Evaluates each invariant in each state in which it has to hold.
    pub fn new(properties: Arc<Properties>) -> Arc<Self> {
        Self::with(properties, States::All)
    }

    /// For random testing, whose runs can be very long: an invariant that takes much time is left
    /// out in some states of a run. Which ones depends only on the run.
    pub fn sampling(properties: Arc<Properties>) -> Arc<Self> {
        Self::with(properties, States::Affordable)
    }

    fn with(properties: Arc<Properties>, evaluate_in: States) -> Arc<Self> {
        let counters = properties.list.iter().map(|_| Counter::default()).collect();
        Arc::new(Self {
            properties,
            counters,
            evaluate_in,
        })
    }

    pub fn properties(&self) -> &Arc<Properties> {
        &self.properties
    }

    /// The counts of the property at `index` of [`Properties::list`].
    pub fn counts(&self, index: usize) -> PropertyCounts {
        let c = &self.counters[index];
        PropertyCounts {
            evaluated: c.evaluated.load(Ordering::Relaxed),
            left_out: c.left_out.load(Ordering::Relaxed),
            without_some_machine: c.without_some_machine.load(Ordering::Relaxed),
            violated: c.violated.load(Ordering::Relaxed),
            reached: c.reached.load(Ordering::Relaxed),
        }
    }

    /// Why the property at `index` had no value in some state.
    pub fn failure(&self, index: usize) -> Option<&str> {
        self.counters[index].failure.get().map(String::as_str)
    }
}

/// A property that does not hold in a state.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Violation {
    pub kind: PropertyKind,
    pub name: String,
    pub span: Span,
    /// Set if the property could not be evaluated: what failed.
    pub failure: Option<String>,
    /// The values that show it, such as those of the quantified variables, by name.
    pub values: Vec<(String, String)>,
}

/// How messages name a property. A name with a space, such as `axiom 2`, is a made-up one.
fn title(kind: PropertyKind, name: &str) -> String {
    let kind = match kind {
        PropertyKind::Invariant => "Invariant",
        PropertyKind::InitCondition => "Init-condition",
        PropertyKind::Axiom => "Axiom",
        PropertyKind::Reachable => "Reachable",
    };
    match name.split_once(' ') {
        Some((_, number)) => format!("{kind} {number}"),
        None => format!("{kind} '{name}'"),
    }
}

impl Property {
    fn looks_at_every_state(&self) -> bool {
        matches!(self.kind, PropertyKind::Invariant | PropertyKind::Reachable)
    }

    /// Whether `message` is that of a [`Violation`] of this property.
    pub fn is_named_by(&self, message: &str) -> bool {
        (message.strip_prefix(title(self.kind, &self.name).as_str()))
            .is_some_and(|rest| rest.starts_with(" is false") || rest.starts_with(" cannot be"))
    }
}

impl Violation {
    /// One sentence for the bug report.
    pub fn message(&self) -> String {
        let what = title(self.kind, &self.name);
        let mut text = match self.failure {
            None => format!("{what} is false"),
            Some(_) => format!("{what} cannot be evaluated"),
        };
        if !self.values.is_empty() {
            let values: Vec<String> = (self.values.iter())
                .map(|(name, value)| format!("{name} = {value}"))
                .collect();
            text.push_str(&format!(" for {}", values.join(", ")));
        }
        if let Some(why) = &self.failure {
            text.push_str(&format!(": {why}"));
        }
        if self.kind != PropertyKind::Invariant {
            text.push_str(
                ". This test sets up a system that `p verify` does not cover, because the proof \
                 assumes this fact",
            );
        }
        text
    }
}

impl Runtime {
    /// The machines that are in the middle of a segment. Invariants may be broken as long as
    /// there are any (SEMANTICS 6.1).
    pub fn machines_in_a_segment(&self) -> impl Iterator<Item = MachineInstanceId> + '_ {
        (self.machines.iter())
            .filter(|m| {
                !m.halted
                    && matches!(
                        m.stage,
                        MachineStage::Yielded { .. }
                            | MachineStage::SendInFlight { .. }
                            | MachineStage::WaitingChoose { .. }
                    )
            })
            .map(|m| m.id)
    }

    /// Ends the setup, if it has not ended yet, in the state that the init conditions describe. All
    /// machines that an axiom can speak of exist by then. A false `assume` ends the setup without
    /// this, because that run is not one of the test.
    pub(crate) fn end_setup(&mut self) -> Result<(), VmError> {
        if std::mem::take(&mut self.in_setup) {
            self.evaluate(&[PropertyKind::Axiom, PropertyKind::InitCondition])
        } else {
            Ok(())
        }
    }

    /// Evaluates the invariants if this is a state in which they have to hold.
    pub(crate) fn check_invariants(&mut self) -> Result<(), VmError> {
        if self.config.properties.is_none() || self.machines_in_a_segment().next().is_some() {
            return Ok(());
        }
        self.evaluate(&[PropertyKind::Invariant, PropertyKind::Reachable])
    }

    fn evaluate(&mut self, kinds: &[PropertyKind]) -> Result<(), VmError> {
        let Some(watch) = self.config.properties.clone() else {
            return Ok(());
        };
        let count = |c: &AtomicU64| c.fetch_add(1, Ordering::Relaxed);
        self.credit
            .resize(watch.properties.list.len(), CREDIT_AT_START);
        let mut first = None;
        for &kind in kinds {
            let all = watch.properties.list.iter().zip(&watch.counters);
            for (i, (property, counter)) in all.enumerate() {
                if property.kind != kind {
                    continue;
                }
                // In random testing, going on keeps a run independent of the others.
                if matches!(watch.evaluate_in, States::All)
                    && counter.reached.load(Ordering::Relaxed)
                {
                    continue;
                }
                let sampling = match watch.evaluate_in {
                    States::All => false,
                    States::Affordable => true,
                    States::AffordableAndAfter(step) => self.step_count < step,
                };
                if sampling {
                    self.credit[i] = (self.credit[i] + CREDIT_PER_STATE).min(CREDIT_AT_START);
                    if self.credit[i] <= 0 {
                        count(&counter.left_out);
                        continue;
                    }
                }
                let outcome = eval::evaluate(self, &watch.properties, property);
                self.credit[i] -= outcome.cases as i64;
                if outcome.without_some_machine {
                    count(&counter.without_some_machine);
                }
                match outcome.verdict {
                    eval::Verdict::TooLarge => {
                        count(&counter.left_out);
                    }
                    eval::Verdict::Holds => {
                        count(&counter.evaluated);
                    }
                    // Its negation is what was evaluated; see `Properties::compile`.
                    eval::Verdict::Violated(found) if kind == PropertyKind::Reachable => {
                        count(&counter.evaluated);
                        match found.failure {
                            None => counter.reached.store(true, Ordering::Relaxed),
                            Some(why) => drop(counter.failure.set(why)),
                        }
                    }
                    eval::Verdict::Violated(violation) => {
                        count(&counter.evaluated);
                        match &violation.failure {
                            None => counter.violated.store(true, Ordering::Relaxed),
                            Some(why) => drop(counter.failure.set(why.clone())),
                        }
                        first.get_or_insert(violation);
                    }
                }
            }
        }
        match first {
            None => Ok(()),
            Some(violation) => Err(VmError::PropertyViolated(Box::new(violation))),
        }
    }

    /// If all invariants are to be left out in the next state in which they have to hold, counts
    /// that state and returns `true`.
    pub fn leaves_out_invariants(&mut self) -> bool {
        let Some(watch) = &self.config.properties else {
            return true;
        };
        let due = (watch.properties.list.iter().enumerate())
            .filter(|(_, p)| p.looks_at_every_state())
            .any(|(i, _)| self.credit.get(i).is_none_or(|c| c + CREDIT_PER_STATE > 0));
        if due || !matches!(watch.evaluate_in, States::Affordable) {
            return false;
        }
        // This only counts, because none is due.
        let _ = self.evaluate(&[PropertyKind::Invariant, PropertyKind::Reachable]);
        true
    }

    /// Charges this run for `cases` more, and for what was evaluated in `copy`, a run that began
    /// as a copy of this one.
    pub fn charge_for(&mut self, copy: &Self, cases: usize) {
        self.credit.clone_from(&copy.credit);
        for credit in &mut self.credit {
            *credit -= cases as i64;
        }
    }

    /// The order of the messages of `event` is remembered, so it matters when they are sent.
    pub(crate) fn remembers_order(&self, event: u32) -> bool {
        (self.config.properties.as_ref()).is_some_and(|w| w.properties.history_of(event).ordered)
    }

    /// Sets [`RuntimeConfig::properties`](crate::runtime::RuntimeConfig::properties), which a
    /// decoded runtime does not have.
    #[must_use]
    pub fn with_properties(mut self, watch: Option<Arc<PropertyWatch>>) -> Self {
        self.config.properties = watch;
        self
    }

    fn history_of(&self, event: u32) -> History {
        (self.config.properties.as_ref())
            .map(|w| w.properties.history_of(event))
            .unwrap_or_default()
    }

    /// Notes a `send`, at the moment when specs see it.
    pub(crate) fn note_sent(
        &mut self,
        sender: MachineInstanceId,
        target: MachineInstanceId,
        event: u32,
        payload: &Value,
    ) {
        if self.history_of(event).ordered {
            self.record.sent(sender, target, event, payload.clone());
        }
    }

    /// Notes a message that its target can never take, because it has halted.
    pub(crate) fn note_dropped(&mut self, target: MachineInstanceId, message: &QueuedEvent) {
        self.note_left(target, message, 0, false);
    }

    fn note_left(
        &mut self,
        target: MachineInstanceId,
        message: &QueuedEvent,
        equal_ones_before: usize,
        taken: bool,
    ) {
        let history = self.history_of(message.event_id);
        if history.ordered {
            (self.record).left_in_order(target, message, equal_ones_before, taken);
        } else if history.left {
            (self.record).left(target, message, taken, history, &self.strings);
        }
    }

    /// Takes the message at `index` out of the buffer of a machine.
    pub(crate) fn take_message(&mut self, actor: usize, index: usize) -> QueuedEvent {
        let machine = &mut self.machines[actor];
        let target = machine.id;
        let message = (machine.queue.remove(index)).expect("the caller found a message here");
        let equal_ones_before = (machine.queue.iter().take(index))
            .filter(|m| **m == message)
            .count();
        self.note_left(target, &message, equal_ones_before, true);
        message
    }

    /// Discards the buffer of a machine that halts.
    pub(crate) fn discard_messages(&mut self, actor: usize) {
        let target = self.machines[actor].id;
        for message in std::mem::take(&mut self.machines[actor].queue) {
            self.note_dropped(target, &message);
        }
    }

    /// Notes an assignment to a field of a machine.
    pub(crate) fn note_assigned(&mut self, actor: usize, field: u16) {
        if let Some(watch) = &self.config.properties
            && (watch.properties.watched).contains(&(self.machines[actor].machine_id, field))
        {
            self.record.assigned(self.machines[actor].id, field);
        }
    }

    /// The bytes that `value` writes for each part of the recorded history and of the definitions,
    /// in an order that does not depend on the names of the machines. `rename` gives the name to
    /// use for a machine.
    pub fn history_bytes(
        &self,
        rename: &dyn Fn(MachineInstanceId) -> u32,
        value: &dyn Fn(&mut Vec<u8>, &Value),
    ) -> Vec<u8> {
        let mut out = Vec::new();
        if self.record.is_empty() && self.definitions.is_empty() {
            return out;
        }
        out.extend_from_slice(&(self.definitions.len() as u32).to_le_bytes());
        for d in &self.definitions {
            // Each of these functions defines one name only.
            out.extend_from_slice(&d.fun.to_le_bytes());
            d.captured.iter().for_each(|v| value(&mut out, v));
        }
        out.extend(self.record.bytes(rename, value));
        out
    }
}
