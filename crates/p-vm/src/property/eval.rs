//! Evaluates one property in one state.

use std::borrow::Cow;
use std::cmp::Ordering;

use p_ir::p_sema::hir::{CollectionOp, QueryOp};
use p_ir::p_sema::ty::PType;
use p_ir::p_sema::{BinOp, CastKind};
use smol_str::SmolStr;

use super::record::Place;
use super::{
    Binder, Domain, Ex, Over, Plan, Properties, Property, PropertyKind, Quant, Query, Range,
    Violation, explain,
};
use crate::builtins::{self, compare_ordered};
use crate::code::FuncId;
use crate::meta::{MachineInstanceId, VmError};
use crate::runtime::{MachineInstance, MonitorInstance, Runtime, format_p_string};
use crate::value::{StringInterner, Value};

/// Largest number of machines (or other values) whose subsets are all tried.
const MAX_SUBSET_OF: usize = 12;
/// Values that the variables of one property may take in one state, over all of them together.
const MAX_CASES: usize = 1_000_000;
/// How deep expressions may be nested, through calls of pure functions. An operator counts as one
/// level. The threads of the checker have 2 MB of stack, and a debug build needs about 1.5 KB for
/// each level.
const MAX_DEPTH: usize = 900;
const LEVELS_OF_A_CALL: usize = 4;
const LEVELS_OF_A_VARIABLE: usize = 3;

pub(super) struct Outcome {
    pub verdict: Verdict,
    pub without_some_machine: bool,
    /// How much work it was.
    pub cases: usize,
}

pub(super) enum Verdict {
    Holds,
    Violated(Violation),
    /// There are too many cases to try.
    TooLarge,
}

pub(super) fn evaluate<'a>(
    rt: &'a Runtime,
    properties: &'a Properties,
    property: &'a Property,
) -> Outcome {
    let body = &property.body;
    let mut eval = Eval::new(rt, properties, &body.slots);
    let mut env = vec![Val::null(); body.slots.len()];
    let violated = |failure, values| {
        Verdict::Violated(Violation {
            kind: property.kind,
            name: property.name.to_string(),
            span: property.span,
            failure,
            values,
        })
    };
    let is_missing = |open: &&FuncId| rt.definition_of(**open).is_err();
    if let Some(&open) = property.needs.iter().find(is_missing) {
        let name = &rt.code.funs[open as usize].name;
        let failure = format!("the driver of the test did not define '{name}'");
        return Outcome {
            verdict: violated(Some(failure), Vec::new()),
            without_some_machine: false,
            cases: 0,
        };
    }
    // One combination that satisfies a `reachable` is enough, whatever the others do.
    let one_is_enough = property.kind == PropertyKind::Reachable;
    let mut verdict = Verdict::Holds;
    let mut cases = 0;
    for instances in instances_of(rt, &property.specs) {
        eval.instances = instances;
        let truth = eval.truth(&body.ex, &mut env);
        cases = MAX_CASES - eval.cases_left + eval.messages.as_ref().map_or(0, Vec::len);
        let failure = match truth {
            Ok(true) => continue,
            Ok(false) => None,
            Err(Stop::Failed(why)) => Some(why),
            Err(Stop::TooLarge) => {
                verdict = Verdict::TooLarge;
                break;
            }
        };
        if one_is_enough {
            let satisfied = failure.is_none();
            verdict = violated(failure, Vec::new());
            if satisfied {
                break;
            }
            continue;
        }
        let values = explain::why(&mut eval, body, &mut env);
        verdict = violated(failure, values);
        break;
    }
    Outcome {
        verdict,
        without_some_machine: eval.without_some_machine,
        cases,
    }
}

/// Each choice of one monitor for each of `specs`, by index.
fn instances_of(rt: &Runtime, specs: &[u32]) -> Vec<Vec<usize>> {
    let mut choices = vec![Vec::new()];
    for &spec in specs {
        let of_spec = (rt.monitors.iter().enumerate())
            .filter(|(_, m)| m.machine_id == spec)
            .map(|(at, _)| at);
        choices = (choices.iter())
            .flat_map(|chosen: &Vec<usize>| {
                of_spec.clone().map(|at| {
                    let mut chosen = chosen.clone();
                    chosen.push(at);
                    chosen
                })
            })
            .collect();
    }
    choices
}

pub(super) enum Stop {
    /// Some part has no value, such as a map entry that is missing.
    Failed(String),
    TooLarge,
}

impl From<VmError> for Stop {
    fn from(err: VmError) -> Self {
        Self::Failed(match err {
            VmError::InvalidOperation(why) => why,
            other => format!("{other:?}"),
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Val {
    Value(Value),
    /// Index into [`Eval::messages`].
    Message(usize),
}

impl Val {
    pub(super) fn null() -> Self {
        Self::Value(Value::Null)
    }
}

/// A message that was sent.
pub(super) struct Message {
    pub event: u32,
    pub payload: Value,
    pub target: MachineInstanceId,
    /// Known if a property asks for it.
    pub sender: Option<MachineInstanceId>,
    pub place: Place,
}

pub(super) type Env = Vec<Val>;

/// What a query goes through.
enum Elements {
    Of(Value),
    From(i64, i64),
}

pub(super) struct Eval<'a> {
    pub rt: &'a Runtime,
    pub properties: &'a Properties,
    pub strings: Cow<'a, StringInterner>,
    /// All messages that some property can ask about. Those of an event whose order matters are
    /// in that order.
    pub messages: Option<Vec<Message>>,
    /// The names of the variables of the property or function being evaluated.
    pub names: &'a [SmolStr],
    /// The monitors to read, one for each spec of the property.
    pub instances: Vec<usize>,
    cases_left: usize,
    /// How many calls of pure functions are active.
    pub calls: usize,
    /// Compared with [`MAX_DEPTH`].
    depth: usize,
    without_some_machine: bool,
}

impl<'a> Eval<'a> {
    fn new(rt: &'a Runtime, properties: &'a Properties, names: &'a [SmolStr]) -> Self {
        Self {
            rt,
            properties,
            strings: Cow::Borrowed(rt.strings()),
            messages: None,
            names,
            instances: Vec::new(),
            cases_left: MAX_CASES,
            calls: 0,
            depth: 0,
            without_some_machine: false,
        }
    }

    /// Prepares for looking at the same state again.
    pub(super) fn restart(&mut self, names: &'a [SmolStr]) {
        self.names = names;
        self.cases_left = MAX_CASES;
        self.calls = 0;
        self.depth = 0;
    }

    pub(super) fn text(&self, ex: &Ex) -> String {
        explain::text(self, ex)
    }

    /// The instance of `spec` that the property reads now.
    pub(super) fn monitor(&self, spec: u32) -> Option<&'a MonitorInstance> {
        (self.instances.iter())
            .map(|&at| &self.rt.monitors[at])
            .find(|m| m.machine_id == spec)
    }

    /// The name of `spec`, with the number that traces use if the test checks it several times.
    pub(super) fn spec_name(&self, spec: u32) -> String {
        let name = self.kind_name(spec);
        let of_spec = (self.rt.monitors.iter()).filter(|m| m.machine_id == spec);
        match self.monitor(spec) {
            Some(m) if of_spec.count() > 1 => format!("{name}({})", m.id.0),
            _ => name,
        }
    }

    pub(super) fn kind_name(&self, kind: u32) -> String {
        self.rt.code.machines[kind as usize].name.to_string()
    }

    pub(super) fn truth(&mut self, ex: &Ex, env: &mut Env) -> Result<bool, Stop> {
        Ok(self.value(ex, env)?.as_bool()?)
    }

    /// Stays small, and so does its stack frame: pure functions may call each other many times.
    pub(super) fn value(&mut self, ex: &Ex, env: &mut Env) -> Result<Value, Stop> {
        self.depth += 1;
        let result = match ex {
            Ex::Quant(q) => self.quant(q, env),
            Ex::Query(q) => self.query(q, env),
            Ex::Not(a) => self.not(a, env),
            Ex::Bin(op, a, b) => self.binary(*op, a, b, env),
            Ex::Call(f, args) => self.call(*f, args, env),
            Ex::If(parts) => self.one_of(parts, env),
            _ => self.other_value(ex, env),
        };
        self.depth -= 1;
        result
    }

    fn not(&mut self, a: &Ex, env: &mut Env) -> Result<Value, Stop> {
        Ok(Value::Bool(!self.truth(a, env)?))
    }

    fn one_of(&mut self, [c, a, b]: &[Ex; 3], env: &mut Env) -> Result<Value, Stop> {
        let chosen = if self.truth(c, env)? { a } else { b };
        self.value(chosen, env)
    }

    fn binary(&mut self, op: BinOp, a: &Ex, b: &Ex, env: &mut Env) -> Result<Value, Stop> {
        let decided_by_first = match op {
            BinOp::And => Some(false),
            BinOp::Or => Some(true),
            BinOp::Implies => None,
            _ => return self.calculate(op, a, b, env),
        };
        let first = self.truth(a, env)?;
        match decided_by_first {
            Some(decided) if first == decided => Ok(Value::Bool(decided)),
            None if !first => Ok(Value::Bool(true)),
            _ => Ok(Value::Bool(self.truth(b, env)?)),
        }
    }

    fn calculate(&mut self, op: BinOp, a: &Ex, b: &Ex, env: &mut Env) -> Result<Value, Stop> {
        let a = self.value(a, env)?;
        let b = self.value(b, env)?;
        self.operator(op, &a, &b)
    }

    fn call(&mut self, f: usize, args: &[Ex], env: &mut Env) -> Result<Value, Stop> {
        if self.depth > MAX_DEPTH {
            return Err(self.too_deep(f));
        }
        let mut inner = self.frame_of(f, args.iter().map(Some), env)?;
        self.inside(f, |me, body| me.value(body, &mut inner))
    }

    #[inline(never)]
    fn too_deep(&self, f: usize) -> Stop {
        Stop::Failed(format!(
            "the calls of pure function `{}` are nested too deep; does its recursion end?",
            self.properties.pures[f].name
        ))
    }

    fn other_value(&mut self, ex: &Ex, env: &mut Env) -> Result<Value, Stop> {
        let bool = |b| Ok(Value::Bool(b));
        Ok(match ex {
            Ex::Const(c) => c.to_value(),
            Ex::Str(s) => Value::Str(self.intern(s)),
            Ex::Default(ty) => self.rt.default_value_for_type(ty),
            Ex::Local(slot) => match &env[*slot] {
                Val::Value(v) => v.clone(),
                Val::Message(_) => {
                    return Err(Stop::Failed("a message is used as a value".to_string()));
                }
            },
            Ex::Captured(open, place, _) => {
                self.rt.definition_of(*open)?.1[*place as usize].clone()
            }
            Ex::DefinedBy(open, fun) => Value::Bool(self.rt.definition_of(*open)?.0 == *fun),
            Ex::Param(slot) => (self.rt.code.plans[self.rt.plan_idx].param_values)
                .get(*slot as usize)
                .map_or(Value::Null, |c| c.to_value()),
            Ex::MachineField {
                base, kind, field, ..
            } => {
                let of = self.value(base, env)?;
                match self.machine(&of) {
                    Some(m) if m.machine_id == *kind => m.fields[*field as usize].clone(),
                    _ => {
                        return Err(Stop::Failed(format!(
                            "it reads `{}`, but `{}` is {}, which is no `{}`",
                            self.text(ex),
                            self.text(base),
                            self.show_value(&of),
                            self.kind_name(*kind)
                        )));
                    }
                }
            }
            Ex::SpecField { spec, field } => {
                let monitor = self.monitor(*spec);
                monitor.map_or(Value::Null, |m| m.fields[*field as usize].clone())
            }
            Ex::Payload(m) => {
                let at = self.message(m, env)?;
                self.messages()[at].payload.clone()
            }
            Ex::Item(base, at, _) => self.value(base, env)?.tuple_get(*at)?.clone(),
            Ex::Index(base, at) => {
                let (of, key) = (self.value(base, env)?, self.value(at, env)?);
                match of.index_get(&key, &self.strings) {
                    Ok(v) => v,
                    Err(_) => {
                        let key = self.show_value(&key);
                        let what = match of {
                            Value::Map(_) => format!("has no key {key}"),
                            // `s.last()` can stand for `s[s.size() - 1]`.
                            Value::Seq(all) if all.is_empty() => "is empty".to_string(),
                            _ => format!("has no index {key}"),
                        };
                        return Err(Stop::Failed(format!("`{}` {what}", self.text(base))));
                    }
                }
            }
            Ex::Keys(m) => self.value(m, env)?.map_keys()?,
            Ex::Values(m) => self.value(m, env)?.map_values()?,
            Ex::Size(c) => Value::Int(self.value(c, env)?.container_len()? as i64),
            Ex::Tuple(es) => Value::tuple(self.values(es, env)?),
            Ex::NamedTuple(schema, es) => Value::named_tuple(*schema, self.values(es, env)?),
            Ex::Format(template, es) => {
                let args = self.values(es, env)?;
                let text = format_p_string(template, &args, &self.strings, &self.rt.code)?;
                Value::Str(self.intern(&text))
            }
            Ex::Collection(op, ty, parts) => {
                let values = self.values(parts, env)?;
                self.collection(*op, ty, parts, values)?
            }
            Ex::Neg(a) => match self.value(a, env)? {
                Value::Int(i) => Value::Int(i.wrapping_neg()),
                Value::Float(bits) => Value::float(-f64::from_bits(bits)),
                _ => return Err(Stop::Failed("cannot negate this value".into())),
            },
            Ex::SameMessage(a, b) => Value::Bool(self.message(a, env)? == self.message(b, env)?),
            Ex::Before(a, b) => Value::Bool(self.message(a, env)? < self.message(b, env)?),
            Ex::SameState(a, b) => {
                let (a, b) = (self.value(a, env)?, self.value(b, env)?);
                let state = |v: &Value| self.machine(v).map(|m| (m.machine_id, m.state));
                Value::Bool(state(&a) == state(&b))
            }
            Ex::Cast(a, kind, ty) => {
                let v = self.value(a, env)?;
                match kind {
                    CastKind::As if self.rt.value_matches_type(&v, ty) => v,
                    CastKind::As => {
                        return Err(Stop::Failed(format!(
                            "{} does not have the type of the cast",
                            self.show_value(&v)
                        )));
                    }
                    CastKind::To => self.rt.coerce_value(v, ty)?,
                }
            }
            Ex::IsEvent(a, event) => {
                if let Ex::Local(slot) = &**a
                    && let Val::Message(at) = env[*slot]
                {
                    return bool(self.messages()[at].event == *event);
                }
                Value::Bool(self.value(a, env)? == Value::Event(*event))
            }
            Ex::IsKind(a, kind) => {
                let v = self.value(a, env)?;
                Value::Bool(self.machine(&v).is_some_and(|m| m.machine_id == *kind))
            }
            Ex::InState(a, kind, state) => {
                let v = self.value(a, env)?;
                let there = |m: &MachineInstance| m.machine_id == *kind && m.state == *state;
                Value::Bool(self.machine(&v).is_some_and(there))
            }
            Ex::SpecInState(spec, state) => {
                Value::Bool(self.monitor(*spec).is_some_and(|m| m.state == *state))
            }
            Ex::Targets(m, to) => {
                let at = self.message(m, env)?;
                let to = self.value(to, env)?;
                Value::Bool(Value::Machine(self.messages()[at].target) == to)
            }
            Ex::SentBy(m, by) => {
                let at = self.message(m, env)?;
                let by = self.value(by, env)?;
                Value::Bool(self.messages()[at].sender.map(Value::Machine) == Some(by))
            }
            Ex::Sent(m) => {
                self.message(m, env)?;
                Value::Bool(true)
            }
            // Between segments, everything that was sent has left its handler (SEMANTICS 6.3).
            Ex::Unsent(m) => {
                self.message(m, env)?;
                Value::Bool(false)
            }
            Ex::Inflight(m) => {
                let at = self.message(m, env)?;
                Value::Bool(self.messages()[at].place == Place::Waits)
            }
            Ex::Received(m) => {
                let at = self.message(m, env)?;
                Value::Bool(self.messages()[at].place == Place::Taken)
            }
            Ex::Quant(_) | Ex::Query(_) | Ex::Not(_) | Ex::Bin(..) | Ex::Call(..) | Ex::If(_) => {
                self.value(ex, env)?
            }
        })
    }

    fn collection(
        &self,
        op: CollectionOp,
        ty: &PType,
        parts: &[Ex],
        values: Vec<Value>,
    ) -> Result<Value, Stop> {
        let strings = &*self.strings;
        Ok(match (op, values.as_slice()) {
            (CollectionOp::Get, [map, key, other]) => match map.container_contains(key, strings)? {
                true => map.index_get(key, strings)?,
                false => other.clone(),
            },
            (CollectionOp::KeySet, [map]) => match map.map_keys()? {
                Value::Seq(keys) => Value::set_from_iter_with(keys.iter().cloned(), strings),
                keys => keys,
            },
            (CollectionOp::Last, [Value::Seq(all)]) => {
                let last = all.last().cloned();
                last.ok_or_else(|| Stop::Failed(format!("`{}` is empty", self.text(&parts[0]))))?
            }
            (CollectionOp::With(place), [record, value]) => {
                let mut changed = record.clone();
                changed.tuple_set(place, value.clone())?;
                changed
            }
            (CollectionOp::Literal, _) => match ty {
                PType::Map(_, _) => {
                    let mut map = self.rt.default_value_for_type(ty);
                    for [key, value] in values.as_chunks::<2>().0 {
                        if map.container_contains(key, strings)? {
                            let key = self.show_value(key);
                            return Err(Stop::Failed(format!(
                                "a map literal has the key {key} twice"
                            )));
                        }
                        map.map_insert_or_update(key.clone(), value.clone(), strings)?;
                    }
                    map
                }
                PType::Set(_) => Value::set_from_iter_with(values, strings),
                _ => Value::seq(values),
            },
            (CollectionOp::Find, [map, key]) => match map.container_contains(key, strings)? {
                true => map.index_get(key, strings)?,
                false => Value::Null,
            },
            // An option is the value in it, or `null`.
            (CollectionOp::Some, [value]) => value.clone(),
            (CollectionOp::ValueOr, [Value::Null, other]) => other.clone(),
            (CollectionOp::ValueOr, [option, _]) => option.clone(),
            (CollectionOp::Value, [Value::Null]) => {
                let option = self.text(&parts[0]);
                return Err(Stop::Failed(format!("`{option}` is none")));
            }
            (CollectionOp::Value, [option]) => option.clone(),
            (CollectionOp::Sum, [all]) => {
                let zero = self.rt.default_value_for_type(ty);
                builtins::apply(op, &[all.clone(), zero], strings)?
            }
            (_, args) => builtins::apply(op, args, strings)?,
        })
    }

    fn values(&mut self, es: &[Ex], env: &mut Env) -> Result<Vec<Value>, Stop> {
        es.iter().map(|e| self.value(e, env)).collect()
    }

    fn operator(&mut self, op: BinOp, a: &Value, b: &Value) -> Result<Value, Stop> {
        if let (BinOp::Add, Value::Str(a), Value::Str(b)) = (op, a, b) {
            let joined = format!("{}{}", self.strings.get(*a), self.strings.get(*b));
            return Ok(Value::Str(self.intern(&joined)));
        }
        let order = |is: fn(Ordering) -> bool| -> Result<Value, Stop> {
            Ok(Value::Bool(
                compare_ordered(a, b, &self.strings)?.is_some_and(is),
            ))
        };
        Ok(match op {
            BinOp::Eq | BinOp::Iff => Value::Bool(a == b),
            BinOp::Ne => Value::Bool(a != b),
            BinOp::Lt => order(Ordering::is_lt)?,
            BinOp::Le => order(Ordering::is_le)?,
            BinOp::Gt => order(Ordering::is_gt)?,
            BinOp::Ge => order(Ordering::is_ge)?,
            BinOp::In => Value::Bool(b.container_contains(a, &self.strings)?),
            _ => match (a, b) {
                (Value::Int(a), Value::Int(b)) => Value::Int(match op {
                    BinOp::Add => a.wrapping_add(*b),
                    BinOp::Sub => a.wrapping_sub(*b),
                    BinOp::Mul => a.wrapping_mul(*b),
                    BinOp::Div | BinOp::Mod if *b == 0 => {
                        return Err(Stop::Failed("division by zero".into()));
                    }
                    BinOp::Div => a.wrapping_div(*b),
                    _ => a.wrapping_rem(*b),
                }),
                (Value::Float(a), Value::Float(b)) => {
                    let (a, b) = (f64::from_bits(*a), f64::from_bits(*b));
                    Value::float(match op {
                        BinOp::Add => a + b,
                        BinOp::Sub => a - b,
                        BinOp::Mul => a * b,
                        BinOp::Div => a / b,
                        _ => a % b,
                    })
                }
                _ => return Err(Stop::Failed("cannot calculate with these values".into())),
            },
        })
    }

    fn intern(&mut self, s: &str) -> crate::value::StrId {
        match self.strings.find(s) {
            Some(id) => id,
            None => self.strings.to_mut().intern(s),
        }
    }

    pub(super) fn machine(&self, v: &Value) -> Option<&'a MachineInstance> {
        match v {
            Value::Machine(id) => self.rt.machines.get(self.rt.actor_index(*id)?),
            _ => None,
        }
    }

    /// Runs `work` with the names of function `f`.
    pub(super) fn inside<T>(&mut self, f: usize, work: impl FnOnce(&mut Self, &'a Ex) -> T) -> T {
        let body = &self.properties.pures[f];
        let names = std::mem::replace(&mut self.names, &body.slots);
        self.calls += 1;
        self.depth += LEVELS_OF_A_CALL;
        let result = work(self, &body.ex);
        self.depth -= LEVELS_OF_A_CALL;
        self.calls -= 1;
        self.names = names;
        result
    }

    /// The variables of function `f` for these arguments. A missing one gets no value.
    pub(super) fn frame_of<'e>(
        &mut self,
        f: usize,
        args: impl Iterator<Item = Option<&'e Ex>>,
        env: &mut Env,
    ) -> Result<Env, Stop> {
        let mut inner = Vec::with_capacity(self.properties.pures[f].slots.len());
        for arg in args {
            inner.push(match arg {
                Some(Ex::Local(slot)) => env[*slot].clone(),
                Some(ex) => Val::Value(self.value(ex, env)?),
                None => Val::null(),
            });
        }
        inner.resize(self.properties.pures[f].slots.len(), Val::null());
        Ok(inner)
    }

    // ---- Messages ----

    fn message(&self, ex: &Ex, env: &Env) -> Result<usize, Stop> {
        match ex {
            Ex::Local(slot) => match env[*slot] {
                Val::Message(at) => Ok(at),
                Val::Value(_) => Err(Stop::Failed("an event is not a message".into())),
            },
            _ => Err(Stop::Failed("an event is not a message".into())),
        }
    }

    pub(super) fn messages(&mut self) -> &[Message] {
        let (rt, properties) = (self.rt, self.properties);
        self.messages.get_or_insert_with(|| {
            let mut all = Vec::new();
            for m in &rt.machines {
                for waits in &m.queue {
                    let history = properties.history_of(waits.event_id);
                    if !history.ordered {
                        all.push(Message {
                            event: waits.event_id,
                            payload: waits.payload.clone(),
                            target: m.id,
                            sender: waits.sender.filter(|_| history.sender),
                            place: Place::Waits,
                        });
                    }
                }
            }
            for kept in rt.record.left.iter().chain(&rt.record.in_order) {
                let asks = properties.history_of(kept.event).sender;
                for _ in 0..kept.count {
                    all.push(Message {
                        event: kept.event,
                        payload: kept.payload.clone(),
                        target: kept.target,
                        sender: kept.sender.filter(|_| asks),
                        place: kept.place,
                    });
                }
            }
            all
        })
    }

    // ---- Quantifiers ----

    pub(super) fn plan(&self, q: &Quant) -> Result<&'a Plan, Stop> {
        let plan = self.properties.plans[q.id].as_ref();
        plan.ok_or_else(|| Stop::Failed("a variable has no values".into()))
    }

    fn quant(&mut self, q: &Quant, env: &mut Env) -> Result<Value, Stop> {
        let plan = self.plan(q)?;
        let mut decided = false;
        self.each(&plan.binders, env, &mut |me, env| {
            if me.truth(&q.body, env)? != q.forall {
                decided = true;
            }
            // If the body fails for any value, so does the whole, whatever the order.
            Ok(decided && !plan.can_fail)
        })?;
        Ok(Value::Bool(decided != q.forall))
    }

    /// Looks at every element, as the code of a machine does.
    fn query(&mut self, q: &Query, env: &mut Env) -> Result<Value, Stop> {
        let all = q.op == QueryOp::All;
        let (mut decided, mut built) = (false, Vec::new());
        self.each_element(q, env, &mut |me, env| {
            if let Some(cond) = &q.cond
                && !me.truth(cond, env)?
            {
                return Ok(false);
            }
            if q.op == QueryOp::Build {
                built.push(me.value(&q.body, env)?);
            } else if me.truth(&q.body, env)? != all {
                decided = true;
            }
            Ok(false)
        })?;
        Ok(match (q.op, &q.ty) {
            (QueryOp::All | QueryOp::Any, _) => Value::Bool(decided != all),
            (QueryOp::Build, PType::Seq(_)) => Value::seq(built),
            (QueryOp::Build, _) => Value::set_from_iter_with(built, &self.strings),
        })
    }

    /// Calls `f` for all elements that `q` goes through, until it returns `true`.
    pub(super) fn each_element(
        &mut self,
        q: &Query,
        env: &mut Env,
        f: &mut dyn FnMut(&mut Self, &mut Env) -> Result<bool, Stop>,
    ) -> Result<bool, Stop> {
        let over = match &q.over {
            Over::Elements(all) => Elements::Of(self.value(all, env)?),
            Over::Range(low, high) => {
                let low = self.value(low, env)?.as_i64()?;
                Elements::From(low, self.value(high, env)?.as_i64()?)
            }
        };
        let mut visit = |me: &mut Self, item: Value, value: Option<Value>| {
            me.spend(1)?;
            env[q.item] = Val::Value(item);
            if let (Some(slot), Some(value)) = (q.value, value) {
                env[slot] = Val::Value(value);
            }
            me.depth += LEVELS_OF_A_VARIABLE;
            let result = f(me, env);
            me.depth -= LEVELS_OF_A_VARIABLE;
            result
        };
        match over {
            Elements::Of(Value::Seq(all) | Value::Set(all)) => {
                for x in all.iter() {
                    if visit(self, x.clone(), None)? {
                        return Ok(true);
                    }
                }
            }
            Elements::Of(Value::Map(all)) => {
                for (key, value) in all.iter() {
                    if visit(self, key.clone(), Some(value.clone()))? {
                        return Ok(true);
                    }
                }
            }
            Elements::Of(_) => return Err(Stop::Failed("this is not a collection".into())),
            Elements::From(low, high) => {
                for x in low..high {
                    if visit(self, Value::Int(x), None)? {
                        return Ok(true);
                    }
                }
            }
        }
        Ok(false)
    }

    /// Calls `f` for all values of the variables, until it returns `true`.
    pub(super) fn each(
        &mut self,
        binders: &[Binder],
        env: &mut Env,
        f: &mut dyn FnMut(&mut Self, &mut Env) -> Result<bool, Stop>,
    ) -> Result<bool, Stop> {
        let Some((first, rest)) = binders.split_first() else {
            return f(self, env);
        };
        let values = self.domain(&first.domain, env)?;
        self.depth += LEVELS_OF_A_VARIABLE;
        let mut result = Ok(false);
        for val in values {
            result = self.spend(1).and_then(|()| {
                env[first.slot] = val;
                self.each(rest, env, f)
            });
            if !matches!(result, Ok(false)) {
                break;
            }
        }
        self.depth -= LEVELS_OF_A_VARIABLE;
        result
    }

    fn spend(&mut self, cases: usize) -> Result<(), Stop> {
        self.cases_left = self.cases_left.checked_sub(cases).ok_or(Stop::TooLarge)?;
        Ok(())
    }

    fn domain(&mut self, domain: &Domain, env: &mut Env) -> Result<Vec<Val>, Stop> {
        Ok(match domain {
            Domain::Machines { kind, needs } => {
                let mut found = Vec::new();
                for m in &self.rt.machines {
                    if kind.is_some_and(|k| k != m.machine_id) {
                        continue;
                    }
                    if (needs.iter()).all(|&f| self.rt.record.assigned.contains(&(m.id, f))) {
                        found.push(Val::Value(Value::Machine(m.id)));
                    } else {
                        self.without_some_machine = true;
                    }
                }
                found
            }
            Domain::Messages(events) => {
                let wanted = |m: &Message| {
                    (events.iter()).any(|&(event, waiting_only)| {
                        event == m.event && (!waiting_only || m.place == Place::Waits)
                    })
                };
                (self.messages().iter().enumerate())
                    .filter(|(_, m)| wanted(m))
                    .map(|(at, _)| Val::Message(at))
                    .collect()
            }
            Domain::Listed(values) => (values.iter()).map(|c| Val::Value(c.to_value())).collect(),
            Domain::Subsets(of) => {
                let of: Vec<Value> = (self.domain(of, env)?.into_iter())
                    .filter_map(|v| match v {
                        Val::Value(v) => Some(v),
                        Val::Message(_) => None,
                    })
                    .collect();
                if of.len() > MAX_SUBSET_OF {
                    return Err(Stop::TooLarge);
                }
                (0..1usize << of.len())
                    .map(|chosen| {
                        let some = (of.iter().enumerate())
                            .filter(|(i, _)| chosen >> i & 1 == 1)
                            .map(|(_, v)| v.clone());
                        Val::Value(Value::set_from_iter_with(some, &self.strings))
                    })
                    .collect()
            }
            Domain::Limited(range) => {
                let mut found = Vec::new();
                self.range(range, env, &mut found)?;
                found.sort_by(|a, b| a.cmp_by_content(b, &self.strings));
                found.dedup();
                found.into_iter().map(Val::Value).collect()
            }
        })
    }

    fn range(&mut self, range: &Range, env: &mut Env, out: &mut Vec<Value>) -> Result<(), Stop> {
        match range {
            Range::Nothing => {}
            Range::ElementsOf(ex) => match self.value(ex, env)? {
                Value::Seq(all) | Value::Set(all) => out.extend(all.iter().cloned()),
                Value::Map(all) => out.extend(all.iter().map(|(k, _)| k.clone())),
                _ => return Err(Stop::Failed("`in` needs a container".into())),
            },
            Range::Only(ex) => out.push(self.value(ex, env)?),
            Range::Between(low, high) => {
                let mut limit = |side: &[(Ex, i64)], pick: fn(i64, i64) -> i64| {
                    let mut best: Option<i64> = None;
                    for (ex, add) in side {
                        let value = self.value(ex, env)?.as_i64()?.saturating_add(*add);
                        best = Some(best.map_or(value, |b| pick(b, value)));
                    }
                    best.ok_or(Stop::TooLarge)
                };
                let (low, high) = (limit(low, i64::max)?, limit(high, i64::min)?);
                if low <= high {
                    let cases = high.abs_diff(low).saturating_add(1);
                    self.spend(usize::try_from(cases).unwrap_or(usize::MAX))?;
                    out.extend((low..=high).map(Value::Int));
                }
            }
            Range::AnyOf(all) => {
                for one in all {
                    self.range(one, env, out)?;
                }
            }
            Range::If(guard, want, inner) => {
                if self.truth(guard, env)? == *want {
                    self.range(inner, env, out)?;
                }
            }
            Range::InCall(f, args, inner) => {
                let mut frame = self.frame_of(*f, args.iter().map(Option::as_ref), env)?;
                self.inside(*f, |me, _| me.range(inner, &mut frame, out))?;
            }
            Range::Over(binders, inner) => {
                self.each(binders, env, &mut |me, env| {
                    me.range(inner, env, out)?;
                    Ok(false)
                })?;
            }
        }
        Ok(())
    }

    // ---- Texts ----

    pub(super) fn show(&mut self, val: &Val) -> String {
        match val {
            Val::Value(v) => self.show_value(v),
            Val::Message(at) => {
                let at = *at;
                let m = &self.messages()[at];
                let (event, payload, target, sender, place) =
                    (m.event, m.payload.clone(), m.target, m.sender, m.place);
                let mut text = self.rt.code.event_name(event).to_string();
                if payload != Value::Null {
                    let payload = self.show_value(&payload);
                    if payload.starts_with('(') {
                        text.push_str(&payload);
                    } else {
                        text.push_str(&format!("({payload})"));
                    }
                }
                if let Some(sender) = sender {
                    text.push_str(&format!(" from {}", self.show_machine(sender)));
                }
                text.push_str(&format!(" to {}", self.show_machine(target)));
                text.push_str(match place {
                    Place::Waits => " (in flight)",
                    Place::Taken => " (received)",
                    Place::Gone => " (dropped)",
                });
                text
            }
        }
    }

    fn show_machine(&self, id: MachineInstanceId) -> String {
        format!(
            "{}({})",
            self.rt.machine_name(id).unwrap_or("machine"),
            id.0
        )
    }

    /// Like [`Value::format_display`], with machines named as in traces.
    fn show_value(&self, v: &Value) -> String {
        let list = |vs: &[Value]| {
            let items: Vec<String> = vs.iter().map(|v| self.show_value(v)).collect();
            items.join(", ")
        };
        match v {
            Value::Machine(id) => self.show_machine(*id),
            Value::Str(id) => format!("\"{}\"", self.strings.get(*id)),
            Value::Seq(vs) => format!("[{}]", list(vs)),
            Value::Set(vs) => format!("{{{}}}", list(vs)),
            Value::Tuple(vs) => format!("({})", list(vs)),
            Value::Map(vs) => {
                let items: Vec<String> = (vs.iter())
                    .map(|(k, v)| format!("{}: {}", self.show_value(k), self.show_value(v)))
                    .collect();
                format!("{{{}}}", items.join(", "))
            }
            Value::NamedTuple(rc) => {
                let names = self.rt.code.named_tuple_schemas.get(rc.0 as usize);
                let items: Vec<String> = (rc.1.iter().enumerate())
                    .map(|(i, v)| {
                        let name = names.and_then(|n| self.rt.code.resolve_str(*n.get(i)?));
                        format!("{} = {}", name.unwrap_or("?"), self.show_value(v))
                    })
                    .collect();
                format!("({})", items.join(", "))
            }
            _ => v.format_display(&self.strings, &self.rt.code),
        }
    }
}
