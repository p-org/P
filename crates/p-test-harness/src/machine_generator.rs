//! Random deterministic machines for the comparison of `p-vm` with generated Rust.
//!
//! The programs are typed, so that they compile, and mix what a handler can do: values of every
//! type, updates inside nested collections, calls with side effects inside expressions, `raise`,
//! `goto`, `new`, events held in variables, casts from `any`, and steps that fail.

use std::fmt::Write as _;

use crate::diff_rust::{LockstepCase, LockstepEvent, LockstepVal};
use crate::generator::SplitMix64;

const COLORS: [(&str, i32); 3] = [("RED", 4), ("GREEN", 0), ("BLUE", 9)];
const FIELD_NAMES: [&str; 3] = ["id", "tag", "val"];
const STRINGS: [&str; 4] = ["", "a", "b", "zz"];

/// The part of P's types that the generator uses.
#[derive(Debug, Clone, PartialEq)]
enum Ty {
    Bool,
    Int,
    Float,
    Str,
    Color,
    Event,
    Machine,
    Any,
    /// Never of an `Any`, or of another option.
    Opt(Box<Ty>),
    Seq(Box<Ty>),
    Set(Box<Ty>),
    Map(Box<Ty>, Box<Ty>),
    Tuple(Vec<Ty>),
    Named(Vec<(&'static str, Ty)>),
}

/// Without the keys that the compiler could see to be equal to an earlier one.
fn different_keys(ty: &Ty, mut keys: Vec<String>) -> Vec<String> {
    let is_simple = ty.is_scalar();
    if keys.iter().any(|key| key.contains("CONST")) {
        keys.truncate(1);
    }
    let mut seen = Vec::new();
    keys.retain(|key| {
        let key = key.replace("Color.", "");
        let key = key.replace("(-0)", "0");
        let key = if key.starts_with("default(") {
            "none".to_string()
        } else {
            key
        };
        let is_new = seen.is_empty() || is_simple && !seen.contains(&key);
        seen.push(key);
        is_new
    });
    keys
}

impl Ty {
    fn syntax(&self) -> String {
        match self {
            Ty::Bool => "bool".to_string(),
            Ty::Int => "int".to_string(),
            Ty::Float => "float".to_string(),
            Ty::Str => "string".to_string(),
            Ty::Color => "Color".to_string(),
            Ty::Event => "event".to_string(),
            Ty::Machine => "machine".to_string(),
            Ty::Any => "any".to_string(),
            Ty::Opt(t) => format!("option[{}]", t.syntax()),
            Ty::Seq(t) => format!("seq[{}]", t.syntax()),
            Ty::Set(t) => format!("set[{}]", t.syntax()),
            Ty::Map(k, v) => format!("map[{}, {}]", k.syntax(), v.syntax()),
            Ty::Tuple(ts) => {
                let parts: Vec<String> = ts.iter().map(Ty::syntax).collect();
                format!("({})", parts.join(", "))
            }
            Ty::Named(fs) => {
                let parts: Vec<String> = fs
                    .iter()
                    .map(|(n, t)| format!("{n}: {}", t.syntax()))
                    .collect();
                format!("({})", parts.join(", "))
            }
        }
    }

    fn is_scalar(&self) -> bool {
        match self {
            Ty::Opt(t) => t.is_scalar(),
            Ty::Seq(_) | Ty::Set(_) | Ty::Map(_, _) | Ty::Tuple(_) | Ty::Named(_) => false,
            _ => true,
        }
    }

    fn has_option(&self) -> bool {
        match self {
            Ty::Opt(_) => true,
            Ty::Seq(t) | Ty::Set(t) => t.has_option(),
            Ty::Map(k, v) => k.has_option() || v.has_option(),
            Ty::Tuple(ts) => ts.iter().any(Ty::has_option),
            Ty::Named(fs) => fs.iter().any(|(_, t)| t.has_option()),
            _ => false,
        }
    }

    /// Whether this type is one of `leaves` or has one of them inside.
    fn holds(&self, leaves: &[Ty]) -> bool {
        match self {
            Ty::Opt(t) | Ty::Seq(t) | Ty::Set(t) => t.holds(leaves),
            Ty::Map(k, v) => k.holds(leaves) || v.holds(leaves),
            Ty::Tuple(ts) => ts.iter().any(|t| t.holds(leaves)),
            Ty::Named(fs) => fs.iter().any(|(_, t)| t.holds(leaves)),
            _ => leaves.contains(self),
        }
    }

    /// Whether an expression where this type is expected can have a narrower one: anything goes
    /// into `any`, and `this` has the type of its own machine.
    fn has_subtypes(&self) -> bool {
        self.holds(&[Ty::Any, Ty::Machine])
    }

    /// Whether a variable of type `other` can be used where this type is expected.
    ///
    /// P also takes one that has an `any` inside where `any` is expected. If programs did that, a
    /// loop with `x += (y); y += (x);` would soon make a value that is too large to print.
    fn accepts(&self, other: &Ty) -> bool {
        match (self, other) {
            (Ty::Any, Ty::Any) => true,
            (Ty::Any, t) => !matches!(t, Ty::Opt(_)) && !t.holds(&[Ty::Any]),
            (Ty::Opt(a), Ty::Opt(b)) | (Ty::Seq(a), Ty::Seq(b)) | (Ty::Set(a), Ty::Set(b)) => {
                a.accepts(b)
            }
            (Ty::Map(a, b), Ty::Map(c, d)) => a.accepts(c) && b.accepts(d),
            (Ty::Tuple(a), Ty::Tuple(b)) => {
                a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.accepts(y))
            }
            (Ty::Named(a), Ty::Named(b)) => {
                a.len() == b.len()
                    && a.iter()
                        .zip(b)
                        .all(|((n, x), (m, y))| n == m && x.accepts(y))
            }
            _ => self == other,
        }
    }
}

/// What `new` needs for a machine without behavior.
#[derive(Clone)]
enum Helper {
    Plain,
    /// The entry code takes an argument.
    Entry(Ty),
    Params(Vec<(String, Ty)>),
}

/// `(a: int, b: bool)`, or nothing.
fn param_list(params: &[(String, Ty)]) -> String {
    if params.is_empty() {
        return String::new();
    }
    let params: Vec<String> = (params.iter())
        .map(|(name, ty)| format!("{name}: {}", ty.syntax()))
        .collect();
    format!("({})", params.join(", "))
}

struct Var {
    name: String,
    ty: Ty,
    /// Loop counters and the like are not assigned to.
    read_only: bool,
    /// Declared in the middle of a block, so it is gone after the block.
    in_block: bool,
}

struct Fun {
    name: String,
    params: Vec<Ty>,
    ret: Option<Ty>,
    /// It may `raise` or `goto`.
    leaves: bool,
    /// Whether it can be called for the elements of a collection.
    only_reads: bool,
}

struct EventDecl {
    name: String,
    payload: Option<Ty>,
}

/// A generated program with the machines to run and their messages.
pub struct GeneratedMachines {
    pub source: String,
    pub cases: Vec<LockstepCase>,
}

const STATES: usize = 3;

struct Gen {
    rng: SplitMix64,
    pool: Vec<Ty>,
    events: Vec<EventDecl>,
    /// The machines `Helper0`, `Helper1`, ...
    helpers: Vec<Helper>,
    fields: Vec<Var>,
    scope: Vec<Var>,
    funs: Vec<Fun>,
    consts: Vec<(String, Ty)>,
    /// How many of `funs` are the global functions that build collections.
    makers: usize,
    /// Whether the fields `count` and the function `Next` are there.
    has_next: bool,
    /// Entry payloads of the states of the current machine.
    state_payloads: Vec<Option<Ty>>,
    locals: Vec<(String, Ty)>,
    next_name: usize,
    /// Whether the current body may `raise` or `goto`, and returns what.
    may_leave: bool,
    ret: Option<Ty>,
    in_loop: bool,
    /// Whether the current expression is only printed, and not kept in a variable.
    printed: bool,
    /// Whether a query evaluates the current expression for its elements, so that it only reads.
    in_query: bool,
    /// Whether `value` makes a constructor argument.
    constructing: bool,
    /// Whether the current declaration is a `spec`, which cannot send or create.
    spec: bool,
}

/// A generated program with a `spec` and the events that it observes.
pub struct GeneratedSpec {
    pub source: String,
    pub name: String,
    pub events: Vec<LockstepEvent>,
}

/// Generates a program with one `spec`.
pub fn generate_spec(seed: u64) -> GeneratedSpec {
    let mut g = Gen::new(seed);
    g.constructing = true;
    g.spec = true;
    let mut source = g.declarations();
    source.push_str(&g.machine("Watcher", None, &[]));
    GeneratedSpec {
        source,
        name: "Watcher".to_string(),
        events: g.messages(12),
    }
}

/// Generates a program with some deterministic machines, and two message sequences for each.
pub fn generate_machines(seed: u64, n_machines: usize) -> GeneratedMachines {
    Gen::new(seed).program(n_machines)
}

impl Gen {
    fn new(seed: u64) -> Self {
        Self {
            rng: SplitMix64::new(seed),
            pool: Vec::new(),
            events: Vec::new(),
            helpers: Vec::new(),
            fields: Vec::new(),
            scope: Vec::new(),
            funs: Vec::new(),
            consts: Vec::new(),
            makers: 0,
            has_next: false,
            state_payloads: Vec::new(),
            locals: Vec::new(),
            next_name: 0,
            may_leave: false,
            ret: None,
            in_loop: false,
            printed: false,
            in_query: false,
            constructing: false,
            spec: false,
        }
    }

    fn pick<'a, T>(&mut self, xs: &'a [T]) -> &'a T {
        &xs[self.rng.gen_range(xs.len())]
    }

    /// True in `percent` of 100 cases.
    fn chance(&mut self, percent: usize) -> bool {
        self.rng.gen_bool(percent, 100)
    }

    fn fresh(&mut self, prefix: &str) -> String {
        self.next_name += 1;
        format!("{prefix}{}", self.next_name)
    }

    fn scalar_ty(&mut self) -> Ty {
        self.pick(&[
            Ty::Bool,
            Ty::Int,
            Ty::Int,
            Ty::Float,
            Ty::Str,
            Ty::Color,
            Ty::Event,
            Ty::Machine,
            Ty::Any,
        ])
        .clone()
    }

    fn composite_ty(&mut self, depth: usize) -> Ty {
        let inner = |g: &mut Self| {
            if depth > 0 && g.chance(35) {
                g.composite_ty(depth - 1)
            } else {
                g.scalar_ty()
            }
        };
        if self.chance(18) {
            let ty = inner(self);
            return if ty == Ty::Any || matches!(ty, Ty::Opt(_)) {
                Ty::Opt(Box::new(Ty::Machine))
            } else {
                Ty::Opt(Box::new(ty))
            };
        }
        match self.rng.gen_range(6) {
            0 | 1 => Ty::Seq(Box::new(inner(self))),
            2 => Ty::Set(Box::new(inner(self))),
            3 => Ty::Map(Box::new(self.scalar_ty()), Box::new(inner(self))),
            4 => {
                let n = 2 + self.rng.gen_range(2);
                Ty::Tuple((0..n).map(|_| inner(self)).collect())
            }
            _ => {
                let n = 2 + self.rng.gen_range(2);
                let first = self.rng.gen_range(FIELD_NAMES.len());
                Ty::Named(
                    (0..n)
                        .map(|i| (FIELD_NAMES[(first + i) % FIELD_NAMES.len()], inner(self)))
                        .collect(),
                )
            }
        }
    }

    fn pool_ty(&mut self) -> Ty {
        let pool = std::mem::take(&mut self.pool);
        let ty = self.pick(&pool).clone();
        self.pool = pool;
        ty
    }

    // ---- Values that a test sends ----

    fn value(&mut self, ty: &Ty, depth: usize) -> LockstepVal {
        let len = if depth == 0 { 0 } else { self.rng.gen_range(3) };
        let below = depth.saturating_sub(1);
        match ty {
            Ty::Bool => LockstepVal::Bool(self.chance(50)),
            Ty::Int => LockstepVal::Int(self.rng.gen_range(6) as i64 - 1),
            Ty::Float => LockstepVal::Float((self.rng.gen_range(9) as f64 / 4.0 - 0.5).to_bits()),
            Ty::Str => LockstepVal::String(self.pick(&STRINGS).to_string()),
            Ty::Color => LockstepVal::Enum {
                enum_name: "Color".to_string(),
                variant: self.pick(&COLORS).0.to_string(),
            },
            Ty::Event => {
                let i = self.rng.gen_range(self.events.len());
                LockstepVal::Event(self.events[i].name.clone())
            }
            Ty::Machine => match self.rng.gen_range(4) {
                // A machine cannot get itself as its constructor argument.
                0 if !self.constructing => LockstepVal::MachineSelf,
                0 => LockstepVal::MachineSink,
                1 => LockstepVal::MachineSink,
                n => LockstepVal::MachinePeer(n - 2),
            },
            Ty::Any => {
                let inner = self.pool_ty();
                if inner == Ty::Any {
                    LockstepVal::Unit
                } else {
                    self.value(&inner, below)
                }
            }
            Ty::Opt(_) if self.chance(35) => LockstepVal::Unit,
            Ty::Opt(t) => self.value(t, depth),
            Ty::Seq(t) => LockstepVal::Seq((0..len).map(|_| self.value(t, below)).collect()),
            Ty::Set(t) => LockstepVal::Set((0..len).map(|_| self.value(t, below)).collect()),
            Ty::Map(k, v) => LockstepVal::Map(
                (0..len)
                    .map(|_| (self.value(k, below), self.value(v, below)))
                    .collect(),
            ),
            Ty::Tuple(ts) => LockstepVal::Tuple(ts.iter().map(|t| self.value(t, below)).collect()),
            Ty::Named(fs) => LockstepVal::NamedTuple(
                fs.iter()
                    .map(|(n, t)| (n.to_string(), self.value(t, below)))
                    .collect(),
            ),
        }
    }

    // ---- Expressions ----

    fn literal(&mut self, ty: &Ty, depth: usize) -> String {
        match ty {
            Ty::Bool => self.pick(&["true", "false"]).to_string(),
            Ty::Int => self.rng.gen_range(5).to_string(),
            Ty::Float => self.pick(&["0.5", "1.0", "-2.25", "3.0"]).to_string(),
            Ty::Str => format!("{:?}", self.pick(&STRINGS)),
            Ty::Color => {
                let of = self.pick(&["", "Color."]).to_string();
                of + self.pick(&COLORS).0
            }
            Ty::Event => {
                let i = self.rng.gen_range(self.events.len());
                self.events[i].name.clone()
            }
            Ty::Machine if self.makers == 0 || self.spec => "null".to_string(),
            Ty::Machine => "this".to_string(),
            Ty::Any => {
                let inner = self.scalar_ty();
                if inner == Ty::Any {
                    "null".to_string()
                } else {
                    self.literal(&inner, depth)
                }
            }
            Ty::Opt(_) | Ty::Seq(_) | Ty::Set(_) | Ty::Map(_, _) => {
                format!("default({})", ty.syntax())
            }
            Ty::Tuple(ts) => {
                let parts: Vec<String> = ts.iter().map(|t| self.expr(t, depth)).collect();
                format!("({})", parts.join(", "))
            }
            Ty::Named(fs) => {
                let parts: Vec<String> = fs
                    .iter()
                    .map(|(n, t)| format!("{n} = {}", self.expr(t, depth)))
                    .collect();
                format!("({})", parts.join(", "))
            }
        }
    }

    /// A value for a place that asks for a `ty`, so that a collection can be written out there.
    fn typed(&mut self, ty: &Ty, depth: usize) -> String {
        if !self.chance(35) {
            return self.expr(ty, depth);
        }
        let n = self.rng.gen_range(depth.min(2) + 1);
        let d = depth.saturating_sub(1);
        if depth > 0 && self.chance(20) {
            let (cond, then) = (self.expr(&Ty::Bool, 1), self.typed(ty, d));
            return format!("(if ({cond}) {then} else {})", self.typed(ty, d));
        }
        match ty {
            Ty::Opt(_) if self.chance(30) => "none".to_string(),
            Ty::Opt(t) => self.typed(t, d),
            Ty::Seq(t) => {
                let parts: Vec<String> = (0..n).map(|_| self.typed(t, d)).collect();
                format!("[{}]", parts.join(", "))
            }
            Ty::Set(t) => {
                let parts: Vec<String> = (0..n).map(|_| self.typed(t, d)).collect();
                format!("{{{}}}", parts.join(", "))
            }
            Ty::Map(k, v) => {
                let mut keys: Vec<String> = Vec::new();
                for i in 0..n {
                    let key = match i {
                        0 => self.typed(k, d),
                        _ => self.literal(k, 0),
                    };
                    keys.push(key);
                }
                let pairs: Vec<String> = different_keys(k, keys)
                    .into_iter()
                    .map(|key| format!("{key}: {}", self.typed(v, d)))
                    .collect();
                format!("{{{}}}", pairs.join(", "))
            }
            Ty::Tuple(ts) => {
                let parts: Vec<String> = ts.iter().map(|t| self.typed(t, d)).collect();
                format!("({})", parts.join(", "))
            }
            Ty::Named(fs) => {
                let records = self.places(ty, true);
                if !records.is_empty() && self.chance(60) {
                    let record = self.pick(&records).clone();
                    return self.with(record, fs, d);
                }
                let parts: Vec<String> = fs
                    .iter()
                    .map(|(n, t)| format!("{n} = {}", self.typed(t, d)))
                    .collect();
                format!("({})", parts.join(", "))
            }
            _ => self.expr(ty, depth),
        }
    }

    /// `record` with new values for some of its fields, in any order.
    fn with(&mut self, record: String, fields: &[(&'static str, Ty)], depth: usize) -> String {
        let first = self.rng.gen_range(fields.len());
        let n = 1 + self.rng.gen_range(fields.len());
        let parts: Vec<String> = (0..n)
            .map(|i| &fields[(first + i) % fields.len()])
            .map(|(name, ty)| format!("{name} = {}", self.typed(ty, depth)))
            .collect();
        format!("({record} with ({}))", parts.join(", "))
    }

    /// Paths to values of type `ty` that are always there: a variable, or a tuple field in one.
    fn places(&self, ty: &Ty, exact: bool) -> Vec<String> {
        fn walk(path: String, have: &Ty, want: &Ty, exact: bool, out: &mut Vec<String>) {
            if (exact && have == want) || (!exact && want.accepts(have)) {
                out.push(path.clone());
            }
            match have {
                Ty::Tuple(ts) => {
                    for (i, t) in ts.iter().enumerate() {
                        walk(format!("{path}.{i}"), t, want, exact, out);
                    }
                }
                Ty::Named(fs) => {
                    for (n, t) in fs {
                        walk(format!("{path}.{n}"), t, want, exact, out);
                    }
                }
                _ => {}
            }
        }
        let mut out = Vec::new();
        for v in self.fields.iter().chain(&self.scope) {
            if !(exact && v.read_only) {
                walk(v.name.clone(), &v.ty, ty, exact, &mut out);
            }
        }
        out
    }

    /// Variables and tuple fields for which `f` holds, with their types.
    fn places_where(&self, f: impl Fn(&Ty) -> bool, writable: bool) -> Vec<(String, Ty)> {
        let mut out = Vec::new();
        let mut todo: Vec<(String, Ty)> = self
            .fields
            .iter()
            .chain(&self.scope)
            .filter(|v| !(writable && v.read_only))
            .map(|v| (v.name.clone(), v.ty.clone()))
            .collect();
        while let Some((path, ty)) = todo.pop() {
            match &ty {
                Ty::Tuple(ts) => {
                    for (i, t) in ts.iter().enumerate() {
                        todo.push((format!("{path}.{i}"), t.clone()));
                    }
                }
                Ty::Named(fs) => {
                    for (n, t) in fs {
                        todo.push((format!("{path}.{n}"), t.clone()));
                    }
                }
                _ => {}
            }
            if f(&ty) {
                out.push((path, ty));
            }
        }
        out
    }

    fn call(&mut self, ty: &Ty, depth: usize) -> Option<String> {
        let candidates: Vec<usize> = (0..self.funs.len())
            .filter(|&i| {
                let f = &self.funs[i];
                f.ret.as_ref().is_some_and(|r| ty.accepts(r))
                    && (self.may_leave || !f.leaves)
                    && (f.only_reads || !self.in_query)
            })
            .collect();
        if candidates.is_empty() {
            return None;
        }
        let i = *self.pick(&candidates);
        Some(self.call_fun(i, depth))
    }

    fn call_fun(&mut self, i: usize, depth: usize) -> String {
        let params = self.funs[i].params.clone();
        let printed = std::mem::replace(&mut self.printed, false);
        let args: Vec<String> = params
            .iter()
            .map(|p| self.typed(p, depth.saturating_sub(1)))
            .collect();
        self.printed = printed;
        format!("{}({})", self.funs[i].name, args.join(", "))
    }

    /// A value that does not depend on any variable.
    fn constant(&mut self, ty: &Ty) -> String {
        let maker = self.funs[..self.makers]
            .iter()
            .find(|f| f.ret.as_ref() == Some(ty) && (f.only_reads || !self.in_query));
        match maker {
            Some(f) => format!("{}()", f.name),
            None => format!("default({})", ty.syntax()),
        }
    }

    /// The name of a `const` with this type.
    fn declared_constant(&mut self, ty: &Ty) -> Option<String> {
        let names: Vec<String> = (self.consts.iter())
            .filter(|(_, have)| have == ty)
            .map(|(name, _)| name.clone())
            .collect();
        (!names.is_empty()).then(|| self.pick(&names).clone())
    }

    /// An argument of `format`. Text that is kept is made from at most one variable with text, as
    /// `s = format("{0}{1}", s, s)` doubles its length each time.
    fn format_arg(&mut self, depth: usize) -> String {
        let ty = self.pool_ty();
        if !self.printed && ty.holds(&[Ty::Str, Ty::Any]) {
            self.constant(&ty)
        } else {
            self.expr(&ty, depth)
        }
    }

    /// The message of an `assert` or `assume`.
    fn message(&mut self) -> String {
        self.printed = true;
        let text = self.expr(&Ty::Str, 2);
        self.printed = false;
        text
    }

    fn expr(&mut self, ty: &Ty, depth: usize) -> String {
        if depth == 0 || self.chance(35) {
            if self.chance(10)
                && let Some(name) = self.declared_constant(ty)
            {
                return name;
            }
            let places = self.places(ty, false);
            let literals = if ty.is_scalar() { 25 } else { 5 };
            return if places.is_empty() || self.chance(literals) {
                if !ty.is_scalar()
                    && let Some(f) = self.funs[..self.makers].iter().find(|f| {
                        f.ret.as_ref().is_some_and(|r| ty.accepts(r))
                            && (f.only_reads || !self.in_query)
                    })
                {
                    return format!("{}()", f.name);
                }
                self.literal(ty, 0)
            } else {
                self.pick(&places).clone()
            };
        }
        if self.chance(25)
            && let Some(call) = self.call(ty, depth)
        {
            return call;
        }
        if self.chance(6) {
            let maps = self.places_where(|t| matches!(t, Ty::Map(_, v) if ty.accepts(v)), false);
            if !maps.is_empty() {
                let (place, have) = self.pick(&maps).clone();
                let Ty::Map(k, v) = &have else { unreachable!() };
                let key = self.expr(k, depth - 1);
                let other = self.typed(v, depth - 1);
                return format!("{place}.get({key}, {other})");
            }
        }
        if self.chance(8) {
            let options = self.places_where(|t| matches!(t, Ty::Opt(v) if ty.accepts(v)), false);
            if !options.is_empty() {
                let (place, have) = self.pick(&options).clone();
                let Ty::Opt(t) = &have else { unreachable!() };
                // This can fail, so it is rare.
                if self.chance(8) {
                    return format!("{place}.value()");
                }
                return format!("{place}.getOr({})", self.typed(t, depth - 1));
            }
        }
        if self.chance(12)
            && let Some(e) = self.library(ty, depth - 1)
        {
            return e;
        }
        if self.chance(10)
            && let Some(e) = self.query(ty, depth - 1)
        {
            return e;
        }
        // An element of a collection. This can fail, so it is rare.
        if self.chance(1) {
            let maps = self.places_where(
                |t| {
                    matches!(t, Ty::Map(_, v) if ty.accepts(v))
                        || matches!(t, Ty::Seq(v) if ty.accepts(v))
                },
                false,
            );
            if !maps.is_empty() {
                let (place, have) = self.pick(&maps).clone();
                let key = match &have {
                    Ty::Map(k, _) => (**k).clone(),
                    _ => Ty::Int,
                };
                if matches!(have, Ty::Seq(_)) && self.chance(50) {
                    let end = self.pick(&["first", "last"]);
                    return format!("{place}.{end}()");
                }
                return format!("{place}[{}]", self.expr(&key, depth - 1));
            }
        }
        if self.chance(1) && !matches!(ty, Ty::Any | Ty::Opt(_)) {
            let any = self.places(&Ty::Any, true);
            if !any.is_empty() {
                return format!("({} as {})", self.pick(&any), ty.syntax());
            }
        }
        let d = depth - 1;
        // Both values have the same type, as nothing else may say which one is meant.
        if !ty.has_subtypes() && self.chance(8) {
            let (cond, then) = (self.expr(&Ty::Bool, d), self.expr(ty, d));
            return format!("(if ({cond}) {then} else {})", self.expr(ty, d));
        }
        match ty {
            Ty::Opt(t) => {
                let maps = self.places_where(|m| matches!(m, Ty::Map(_, v) if v == t), false);
                if maps.is_empty() || self.chance(20) {
                    return self.literal(ty, d);
                }
                let (place, have) = self.pick(&maps).clone();
                let Ty::Map(k, _) = &have else { unreachable!() };
                format!("{place}.get({})", self.typed(k, d))
            }
            Ty::Bool => self.bool_expr(d),
            // The call changes the field on its left.
            Ty::Int if self.has_next && !self.in_query && self.chance(12) => {
                format!("(count {} Next())", self.pick(&["+", "-", "*"]))
            }
            Ty::Int => match self.rng.gen_range(7) {
                0 => {
                    let ty = self.container_ty();
                    let all = self.expr(&ty, d);
                    if self.chance(50) {
                        format!("{all}.size()")
                    } else {
                        format!("sizeof({all})")
                    }
                }
                1 => format!("({} to int)", self.expr(&Ty::Color, d)),
                2 => format!("({} to int)", self.expr(&Ty::Float, d)),
                3 => format!(
                    "({} {} {})",
                    self.expr(&Ty::Int, d),
                    self.pick(&["/", "%"]),
                    self.pick(&["2", "3", "-3", "7"])
                ),
                4 => format!("(-{})", self.expr(&Ty::Int, 0)),
                _ => format!(
                    "({} {} {})",
                    self.expr(&Ty::Int, d),
                    self.pick(&["+", "-", "*"]),
                    self.expr(&Ty::Int, d)
                ),
            },
            Ty::Float => {
                if self.chance(30) {
                    format!("({} to float)", self.expr(&Ty::Int, d))
                } else {
                    format!(
                        "({} {} {})",
                        self.expr(&Ty::Float, d),
                        self.pick(&["+", "-", "*", "/"]),
                        self.expr(&Ty::Float, d)
                    )
                }
            }
            Ty::Str => {
                if self.chance(35) {
                    let lhs = self.expr(&Ty::Str, d);
                    let rhs = if self.printed {
                        self.expr(&Ty::Str, d)
                    } else {
                        self.literal(&Ty::Str, 0)
                    };
                    format!("({lhs} + {rhs})")
                } else {
                    let (a, b) = (self.format_arg(d), self.format_arg(d));
                    if self.chance(50) {
                        // `{{` is a brace in the text, so a value never comes right after a `{`.
                        format!("f\"{{{{ {{ {a} }}|{{ {b} }}\"")
                    } else {
                        format!("format(\"{{0}}|{{1}}\", {a}, {b})")
                    }
                }
            }
            Ty::Color => {
                if self.chance(30) {
                    format!("({} to Color)", self.pick(&COLORS).1)
                } else {
                    self.literal(ty, d)
                }
            }
            Ty::Machine if !self.spec && !self.in_query && self.chance(40) => self.new_expr(d),
            Ty::Any => {
                // Machine variables are often null.
                let inner = if self.chance(15) {
                    Ty::Machine
                } else {
                    self.pool_ty()
                };
                // An option is no `any`.
                if matches!(inner, Ty::Any | Ty::Opt(_)) {
                    self.literal(ty, d)
                } else if inner.holds(&[Ty::Any]) {
                    self.constant(&inner)
                } else {
                    self.expr(&inner, d)
                }
            }
            Ty::Seq(t) => {
                let maps = self.places_where(
                    |m| matches!(m, Ty::Map(k, v) if t.accepts(k) || t.accepts(v)),
                    false,
                );
                if maps.is_empty() {
                    return self.literal(ty, d);
                }
                let (place, have) = self.pick(&maps).clone();
                let Ty::Map(k, _) = &have else { unreachable!() };
                match (t.accepts(k), self.chance(50)) {
                    (true, _) => format!("keys({place})"),
                    (false, true) => format!("{place}.values()"),
                    (false, false) => format!("values({place})"),
                }
            }
            Ty::Set(t) => {
                let maps = self.places_where(|m| matches!(m, Ty::Map(k, _) if t.accepts(k)), false);
                if maps.is_empty() {
                    return self.literal(ty, d);
                }
                format!("{}.keys()", self.pick(&maps).0)
            }
            _ => self.literal(ty, d),
        }
    }

    /// A call of a function or method of the library that gives a `ty`.
    fn library(&mut self, ty: &Ty, d: usize) -> Option<String> {
        let least = self.pick(&["min", "max"]).to_string();
        let seq = |t: &Ty| Ty::Seq(Box::new(t.clone()));
        let set = |t: &Ty| Ty::Set(Box::new(t.clone()));
        match ty {
            Ty::Int | Ty::Float | Ty::Str => {
                let is_number = *ty != Ty::Str;
                let mut all = self.places(&seq(ty), true);
                all.extend(self.places(&set(ty), true));
                if !all.is_empty() && self.chance(60) {
                    let c = self.pick(&all).clone();
                    if is_number && self.chance(50) {
                        return Some(format!("{c}.sum()"));
                    }
                    // This can fail, so it is rare.
                    if self.chance(5) {
                        return Some(format!("{c}.{least}()"));
                    }
                    let other = self.literal(ty, 0);
                    return Some(format!("(if ({c}.size() > 0) {c}.{least}() else {other})"));
                }
                if is_number && self.chance(25) {
                    return Some(format!("abs({})", self.expr(ty, d)));
                }
                let n = 2 + self.rng.gen_range(2);
                let values: Vec<String> = (0..n).map(|_| self.expr(ty, d)).collect();
                Some(format!("{least}({})", values.join(", ")))
            }
            Ty::Bool => {
                let sets = self.places_where(|t| matches!(t, Ty::Set(_)), false);
                if sets.is_empty() {
                    return None;
                }
                let (a, have) = self.pick(&sets).clone();
                Some(format!("{a}.isSubsetOf({})", self.typed(&have, d)))
            }
            Ty::Opt(t) if **t == Ty::Int => {
                let seqs = self.places_where(|t| matches!(t, Ty::Seq(_)), false);
                if seqs.is_empty() {
                    return None;
                }
                let (s, have) = self.pick(&seqs).clone();
                let Ty::Seq(t) = &have else { unreachable!() };
                Some(format!("{s}.indexOf({})", self.typed(t, d)))
            }
            Ty::Seq(_) => {
                let places = self.places(ty, true);
                if places.is_empty() {
                    return None;
                }
                let (s, t) = (self.pick(&places).clone(), self.pick(&places).clone());
                // These can fail, so they are rare.
                if self.chance(4) {
                    let (from, to) = (self.expr(&Ty::Int, d), self.expr(&Ty::Int, d));
                    return Some(format!("{s}.slice({from}, {to})"));
                }
                let start = |s: &str| format!("{s}.slice(0, min({s}.size(), 2))");
                Some(match self.rng.gen_range(4) {
                    0 => format!("{s}.slice(min({s}.size(), 1), {s}.size())"),
                    1 => format!("({} + {})", start(&s), self.typed_part(ty, d)),
                    2 => format!("({} + {})", self.typed_part(ty, d), start(&s)),
                    // `s + t` alone could double the length each time.
                    _ => format!("({} + {})", start(&s), start(&t)),
                })
            }
            Ty::Set(_) => {
                let places = self.places(ty, true);
                if places.is_empty() {
                    return None;
                }
                let a = self.pick(&places).clone();
                let op = self.pick(&["union", "intersect", "difference"]).to_string();
                Some(format!("{a}.{op}({})", self.typed(ty, d)))
            }
            _ => None,
        }
    }

    /// A query that gives a `ty`.
    fn query(&mut self, ty: &Ty, d: usize) -> Option<String> {
        let scope = self.scope.len();
        let e = self.query_in_scope(ty, d);
        self.scope.truncate(scope);
        e
    }

    fn query_in_scope(&mut self, ty: &Ty, d: usize) -> Option<String> {
        match ty {
            Ty::Bool => {
                let mut binders = Vec::new();
                while binders.is_empty() || self.chance(20) {
                    // A variable can be in what the next one goes through.
                    let outer = self.in_query;
                    self.in_query |= !binders.is_empty();
                    let all = (!self.chance(30)).then(|| self.container_ty());
                    let binder = self.binder(all, d);
                    self.in_query = outer;
                    binders.push(binder?);
                }
                let outer = std::mem::replace(&mut self.in_query, true);
                let body = self.expr(&Ty::Bool, d);
                self.in_query = outer;
                let word = self.pick(&["forall", "exists"]);
                Some(format!("({word} ({}) :: {body})", binders.join(", ")))
            }
            Ty::Seq(t) | Ty::Set(t) => {
                let is_seq = matches!(ty, Ty::Seq(_));
                let all = Some(self.container_ty())
                    .filter(|all| !is_seq || matches!(all, Ty::Seq(_)))
                    .filter(|_| self.rng.gen_bool(7, 10));
                let binder = self.binder(all, d)?;
                let outer = std::mem::replace(&mut self.in_query, true);
                let cond = match self.chance(50) {
                    true => format!(" if {}", self.expr(&Ty::Bool, d)),
                    false => String::new(),
                };
                // `null` does not say what type the elements have.
                let element = self.exact_expr(t, d).filter(|e| !e.contains("null"));
                self.in_query = outer;
                element.map(|element| match is_seq {
                    true => format!("[{element} for {binder}{cond}]"),
                    false => format!("{{{element} for {binder}{cond}}}"),
                })
            }
            _ => None,
        }
    }

    /// `x in s`, `x, y in m` or `x in lo ..< hi`, with variables that are now in scope. `all` is
    /// the type of the collection.
    fn binder(&mut self, all: Option<Ty>, depth: usize) -> Option<String> {
        let x = self.fresh("x");
        let (vars, over) = match all {
            None => {
                let lo = self.pick(&["0", "-1", "2"]).to_string();
                // A range can be long, so this one has an end near its start.
                let over = format!("{lo} ..< ({}) % 4", self.expr(&Ty::Int, depth));
                (vec![(x, Ty::Int)], over)
            }
            Some(ty) => {
                let over = self.exact_expr(&ty, depth)?;
                let vars = match &ty {
                    Ty::Map(k, v) if self.chance(70) => {
                        vec![(x, (**k).clone()), (self.fresh("y"), (**v).clone())]
                    }
                    Ty::Seq(t) | Ty::Set(t) | Ty::Map(t, _) => vec![(x, (**t).clone())],
                    _ => unreachable!(),
                };
                (vars, over)
            }
        };
        let names: Vec<&str> = vars.iter().map(|(n, _)| n.as_str()).collect();
        let text = format!("{} in {over}", names.join(", "));
        self.scope.extend(vars.into_iter().map(|(name, ty)| Var {
            name,
            ty,
            read_only: true,
            in_block: true,
        }));
        Some(text)
    }

    /// A short sequence that is written out.
    fn typed_part(&mut self, ty: &Ty, d: usize) -> String {
        let Ty::Seq(t) = ty else { unreachable!() };
        let n = self.rng.gen_range(3);
        let parts: Vec<String> = (0..n).map(|_| self.typed(t, d.saturating_sub(1))).collect();
        format!("[{}]", parts.join(", "))
    }

    /// An expression whose static type is `ty`, and not one that `ty` accepts.
    fn exact_expr(&mut self, ty: &Ty, depth: usize) -> Option<String> {
        // Any two machines can be compared.
        if *ty == Ty::Machine || !ty.has_subtypes() {
            return Some(self.expr(ty, depth));
        }
        let places = self.places(ty, true);
        (!places.is_empty()).then(|| self.pick(&places).clone())
    }

    fn container_ty(&mut self) -> Ty {
        let pool = std::mem::take(&mut self.pool);
        let containers: Vec<&Ty> = pool
            .iter()
            .filter(|t| matches!(t, Ty::Seq(_) | Ty::Set(_) | Ty::Map(_, _)))
            .collect();
        let ty = (*self.pick(&containers)).clone();
        self.pool = pool;
        ty
    }

    fn new_expr(&mut self, depth: usize) -> String {
        let i = self.rng.gen_range(self.helpers.len());
        let printed = std::mem::replace(&mut self.printed, false);
        let arg = match self.helpers[i].clone() {
            Helper::Plain => String::new(),
            Helper::Entry(t) => self.expr(&t, depth),
            Helper::Params(params) => {
                let named = self.chance(50);
                let args: Vec<String> = (params.iter())
                    .map(|(name, ty)| {
                        let value = self.expr(ty, depth);
                        if named {
                            format!("{name} = {value}")
                        } else {
                            value
                        }
                    })
                    .collect();
                args.join(", ")
            }
        };
        self.printed = printed;
        format!("new Helper{i}({arg})")
    }

    fn bool_expr(&mut self, d: usize) -> String {
        let boxes = self.places(&Ty::Any, true);
        if !boxes.is_empty() && self.chance(20) {
            return format!("({} {} null)", self.pick(&boxes), self.pick(&["==", "!="]));
        }
        let options = self.places_where(|t| matches!(t, Ty::Opt(_)), false);
        if !options.is_empty() && self.chance(15) {
            let (place, ty) = self.pick(&options).clone();
            let Ty::Opt(t) = &ty else { unreachable!() };
            let op = self.pick(&["==", "!="]);
            let other = if self.chance(60) {
                "none".to_string()
            } else {
                self.expr(t, d)
            };
            return if self.chance(50) {
                format!("({place} {op} {other})")
            } else {
                format!("({other} {op} {place})")
            };
        }
        match self.rng.gen_range(8) {
            0 => format!("(!{})", self.expr(&Ty::Bool, d)),
            1 => format!(
                "({} {} {})",
                self.expr(&Ty::Bool, d),
                self.pick(&["&&", "||", "==>"]),
                self.expr(&Ty::Bool, d)
            ),
            2 | 3 => {
                let ty = self.pick(&[Ty::Int, Ty::Int, Ty::Float, Ty::Str]).clone();
                format!(
                    "({} {} {})",
                    self.expr(&ty, d),
                    self.pick(&["<", "<=", ">", ">="]),
                    self.expr(&ty, d)
                )
            }
            4 => {
                let ty = self.container_ty();
                let elem = match &ty {
                    Ty::Seq(t) | Ty::Set(t) | Ty::Map(t, _) => (**t).clone(),
                    _ => unreachable!(),
                };
                let elem = self.expr(&elem, d);
                match self.exact_expr(&ty, d) {
                    Some(all) if self.chance(40) => format!("{all}.contains({elem})"),
                    Some(all) if self.chance(10) => format!("{all}.isEmpty()"),
                    Some(all) => format!("({elem} {} {all})", self.pick(&["in", "!in"])),
                    None => format!("({elem} in default({}))", ty.syntax()),
                }
            }
            _ => {
                let ty = self.pool_ty();
                let Some(mut lhs) = self.exact_expr(&ty, d) else {
                    return self.literal(&Ty::Bool, 0);
                };
                let mut rhs = self.typed(&ty, d);
                // `indexOf` compared with a constant below 0 is an error.
                let is_constant = |e: &str| e.starts_with("CONST") || e.starts_with("(-");
                if lhs.contains(".indexOf(") && is_constant(&rhs) {
                    rhs = "none".to_string();
                } else if rhs.contains(".indexOf(") && is_constant(&lhs) {
                    return self.literal(&Ty::Bool, 0);
                }
                // On the left, nothing says yet that both sides of an `if` can be an `any`.
                let needs_type = ty.has_subtypes() && rhs.contains("(if (")
                    // If both sides are written out, the left one says what the type is.
                    || ty.has_option() && lhs.starts_with('(') && rhs.starts_with('(');
                if self.chance(50) && !needs_type {
                    std::mem::swap(&mut lhs, &mut rhs);
                }
                format!("({lhs} {} {rhs})", self.pick(&["==", "!="]))
            }
        }
    }

    // ---- Statements ----

    fn block(&mut self, out: &mut String, indent: usize, n: usize, depth: usize) {
        let outer = self.scope.len();
        for _ in 0..n {
            self.stmt(out, indent, depth);
        }
        let inner = self.scope.split_off(outer);
        self.scope.extend(inner.into_iter().filter(|v| !v.in_block));
    }

    /// A declaration in the middle of a block: with a type, a value, or both.
    fn declare(&mut self, out: &mut String, indent: usize) {
        let ty = self.pool_ty();
        let name = self.fresh("v");
        // The type of 'this' is its own machine, and 'null' has none.
        let exact = (ty != Ty::Machine && self.chance(40))
            .then(|| self.exact_expr(&ty, 2))
            .flatten();
        let text = match exact {
            Some(value) => format!("var {name} = {value};"),
            None if self.chance(70) => {
                format!("var {name}: {} = {};", ty.syntax(), self.typed(&ty, 3))
            }
            None => format!("var {name}: {};", ty.syntax()),
        };
        self.line(out, indent, &text);
        self.scope.push(Var {
            name,
            ty,
            read_only: false,
            in_block: true,
        });
    }

    fn line(&self, out: &mut String, indent: usize, text: &str) {
        let _ = writeln!(out, "{}{text}", "    ".repeat(indent));
    }

    fn stmt(&mut self, out: &mut String, indent: usize, depth: usize) {
        match self.rng.gen_range(30) {
            0..=4 => self.assign(out, indent),
            28 | 29 if depth > 0 => self.switch(out, indent, depth),
            5..=9 => self.update_container(out, indent),
            10 | 11 if !self.spec => self.send(out, indent),
            12 => {
                let (a, b) = (self.pool_ty(), self.pool_ty());
                let text = format!(
                    "print format(\"{{0}} {{1}}\", {}, {});",
                    self.expr(&a, 2),
                    self.expr(&b, 1)
                );
                self.line(out, indent, &text);
            }
            13 | 14 if depth > 0 && self.chance(40) && self.if_some(out, indent, depth) => {}
            13 | 14 if depth > 0 => {
                let cond = self.expr(&Ty::Bool, 2);
                self.line(out, indent, &format!("if ({cond}) {{"));
                self.block(out, indent + 1, 2, depth - 1);
                if self.chance(50) {
                    self.line(out, indent, "} else {");
                    self.block(out, indent + 1, 1, depth - 1);
                }
                self.line(out, indent, "}");
            }
            15 if depth > 0 => self.while_loop(out, indent, depth),
            16 if depth > 0 => self.foreach_loop(out, indent, depth),
            26 | 27 if depth > 0 => self.for_loop(out, indent, depth),
            17 if !self.spec => {
                let (ev, payload) = self.event_and_payload(true);
                self.line(out, indent, &format!("announce {ev}{payload};"));
            }
            18 | 19 if self.may_leave => self.leave(out, indent),
            20 => {
                let voids: Vec<usize> = (0..self.funs.len())
                    .filter(|&i| {
                        self.funs[i].ret.is_none() && (self.may_leave || !self.funs[i].leaves)
                    })
                    .collect();
                if !voids.is_empty() {
                    let i = *self.pick(&voids);
                    let call = self.call_fun(i, 2);
                    self.line(out, indent, &format!("{call};"));
                }
            }
            21 if self.chance(50) => {
                // A cast that works, to a type that the value may have lost inside `any`.
                let boxes = self.places(&Ty::Any, true);
                let ty = if self.chance(30) {
                    Ty::Machine
                } else {
                    self.pool_ty()
                };
                let targets = self.places(&ty, true);
                let is_boxed = !matches!(ty, Ty::Any | Ty::Opt(_));
                if !boxes.is_empty() && !targets.is_empty() && is_boxed {
                    let any = self.pick(&boxes).clone();
                    let target = self.pick(&targets).clone();
                    let value = if ty.holds(&[Ty::Any]) {
                        self.constant(&ty)
                    } else {
                        self.expr(&ty, 2)
                    };
                    self.line(out, indent, &format!("{any} = {value};"));
                    let text = format!("{target} = ({any} as {});", ty.syntax());
                    self.line(out, indent, &text);
                    let text = format!("if ({any} == null) {{ count = count + 1; }}");
                    self.line(out, indent, &text);
                }
            }
            21 if !self.spec => {
                let new = self.new_expr(1);
                self.line(out, indent, &format!("{new};"));
            }
            22 if self.chance(30) => {
                let cond = self.expr(&Ty::Bool, 2);
                let msg = self.message();
                // Generated Rust refuses an `assume` in a spec.
                let word = if self.spec || self.chance(80) {
                    "assert"
                } else {
                    "assume"
                };
                self.line(out, indent, &format!("{word} {cond}, {msg};"));
            }
            23 if self.in_loop => {
                let cond = self.expr(&Ty::Bool, 1);
                let word = self.pick(&["break", "continue"]).to_string();
                self.line(out, indent, &format!("if ({cond}) {{ {word}; }}"));
            }
            24 | 25 => self.declare(out, indent),
            _ => self.assign(out, indent),
        }
    }

    /// `if (var x = option) { .. } else { .. }`, if there is an option to look into.
    fn if_some(&mut self, out: &mut String, indent: usize, depth: usize) -> bool {
        let options = self.places_where(|t| matches!(t, Ty::Opt(_)), false);
        if options.is_empty() {
            return false;
        }
        let (place, ty) = self.pick(&options).clone();
        // The value of a function changes fields while it is computed.
        let value = match self.call(&ty, 2) {
            Some(call) if self.chance(30) => call,
            _ => place.clone(),
        };
        let Ty::Opt(inner) = ty else { unreachable!() };
        let name = self.fresh("inside");
        self.line(out, indent, &format!("if (var {name} = {value}) {{"));
        self.scope.push(Var {
            name: name.clone(),
            ty: *inner,
            read_only: true,
            in_block: true,
        });
        let writable = self.places_where(|t| matches!(t, Ty::Opt(_)), true);
        if self.chance(30) && writable.iter().any(|(path, _)| *path == place) {
            // The variable is a copy.
            self.line(out, indent + 1, &format!("{place} = none;"));
        }
        self.block(out, indent + 1, 2, depth - 1);
        let at = self.scope.iter().rposition(|v| v.name == name).unwrap();
        self.scope.remove(at);
        if self.chance(50) {
            self.line(out, indent, "} else {");
            self.block(out, indent + 1, 1, depth - 1);
        }
        self.line(out, indent, "}");
        true
    }

    fn switch(&mut self, out: &mut String, indent: usize, depth: usize) {
        let ty = self.pool_ty();
        let is_scalar = ty.is_scalar();
        let n = if is_scalar {
            1 + self.rng.gen_range(4)
        } else {
            1
        };
        let mut values: Vec<String> = match &ty {
            // All of them, so that no `default` is needed.
            Ty::Bool if self.chance(50) => vec!["true".to_string(), "false".to_string()],
            Ty::Color if self.chance(50) => {
                vec![
                    "BLUE".to_string(),
                    "Color.RED".to_string(),
                    "GREEN".to_string(),
                ]
            }
            _ => (0..n).filter_map(|_| self.field_value(&ty)).collect(),
        };
        let all = values.len();
        let mut seen = Vec::new();
        values.retain(|value| {
            let value = value.replace("Color.", "");
            let is_new = !seen.contains(&value);
            seen.push(value);
            is_new
        });
        if values.is_empty() {
            return;
        }
        let covers_all = match &ty {
            Ty::Bool => values.len() == 2,
            Ty::Color => values.len() == COLORS.len(),
            _ => false,
        };
        // Nothing else says what the type is.
        let Some(value) = self.exact_expr(&ty, 2) else {
            return;
        };
        self.line(out, indent, &format!("switch ({value}) {{"));
        while !values.is_empty() {
            let n = 1 + self.rng.gen_range(values.len().min(2));
            let here: Vec<String> = values.drain(..n).collect();
            self.line(out, indent + 1, &format!("case {} {{", here.join(", ")));
            self.block(out, indent + 2, 1, depth - 1);
            self.line(out, indent + 1, "}");
        }
        if !covers_all || all > COLORS.len() {
            self.line(out, indent + 1, "default {");
            self.block(out, indent + 2, 1, depth - 1);
            self.line(out, indent + 1, "}");
        }
        self.line(out, indent, "}");
    }

    fn assign(&mut self, out: &mut String, indent: usize) {
        let places = self.places_where(|_| true, true);
        let (mut place, mut ty) = self.pick(&places).clone();
        // `x += e` reads `x`, so what it changes must be there.
        let reads = self.chance(30);
        // Go into the collections, as long as there is one.
        let mut guard = Vec::new();
        while !ty.is_scalar() && self.chance(60) {
            match ty.clone() {
                Ty::Map(k, v) => {
                    let key = self.expr(&k, 1);
                    // Assigning to the last key adds it, so only the ones before must be there.
                    if !reads && (v.is_scalar() || self.chance(40)) {
                        place = format!("{place}[{key}]");
                        ty = *v;
                        break;
                    }
                    let key = self.key_variable(out, indent, &k, key);
                    guard.push(format!("{key} in {place}"));
                    place = format!("{place}[{key}]");
                    ty = *v;
                }
                Ty::Seq(t) => {
                    guard.push(format!("sizeof({place}) > 1"));
                    let index = match self.rng.gen_range(20) {
                        0 => self.expr(&Ty::Int, 2),
                        1..=6 => self.zero(),
                        _ => "1".to_string(),
                    };
                    place = format!("{place}[{index}]");
                    ty = *t;
                }
                Ty::Tuple(ts) => {
                    let i = self.rng.gen_range(ts.len());
                    place = format!("{place}.{i}");
                    ty = ts[i].clone();
                }
                Ty::Named(fs) => {
                    let (n, t) = self.pick(&fs).clone();
                    place = format!("{place}.{n}");
                    ty = t;
                }
                _ => break,
            }
        }
        let stmt = match &ty {
            Ty::Int | Ty::Float if reads => {
                let divide = self.chance(20);
                let (op, value) = match ty {
                    Ty::Int if divide => (["/", "%"], self.pick(&["2", "-3", "7"]).to_string()),
                    _ => (["+", "-"], self.expr(&ty, 3)),
                };
                let op = if self.chance(10) {
                    "*"
                } else {
                    *self.pick(&op)
                };
                format!("{place} {op}= {value};")
            }
            // Adding a variable would soon make a text that is too long to print.
            Ty::Str if reads => format!("{place} += {};", self.literal(&ty, 0)),
            _ => format!("{place} = {};", self.typed(&ty, 3)),
        };
        self.guarded(out, indent, &guard, &stmt);
    }

    /// Stores a key in a local, so that it can be tested before it is used.
    fn key_variable(&mut self, out: &mut String, indent: usize, ty: &Ty, key: String) -> String {
        let name = self.fresh("k");
        if self.chance(50) {
            let text = format!("var {name}: {} = {key};", ty.syntax());
            self.line(out, indent, &text);
            return name;
        }
        self.locals.push((name.clone(), ty.clone()));
        self.line(out, indent, &format!("{name} = {key};"));
        name
    }

    fn guarded(&mut self, out: &mut String, indent: usize, guard: &[String], stmt: &str) {
        if guard.is_empty() || self.chance(4) {
            self.line(out, indent, stmt);
        } else {
            let text = format!("if ({}) {{ {stmt} }}", guard.join(" && "));
            self.line(out, indent, &text);
        }
    }

    fn update_container(&mut self, out: &mut String, indent: usize) {
        let places = self.places_where(
            |t| matches!(t, Ty::Seq(_) | Ty::Set(_) | Ty::Map(_, _)),
            true,
        );
        if places.is_empty() {
            return;
        }
        let (mut place, mut ty) = self.pick(&places).clone();
        let mut guard = Vec::new();
        while let Ty::Map(k, v) = ty.clone()
            && matches!(*v, Ty::Seq(_) | Ty::Set(_) | Ty::Map(_, _))
            && self.chance(70)
        {
            let key = self.expr(&k, 1);
            let key = self.key_variable(out, indent, &k, key);
            guard.push(format!("{key} in {place}"));
            place = format!("{place}[{key}]");
            ty = *v;
        }
        let remove = self.chance(25);
        let stmt = match &ty {
            Ty::Seq(t) if remove => {
                guard.push(format!("sizeof({place}) > 0"));
                let targets = self.places_where(|to| to.accepts(t), true);
                match self.rng.gen_range(4) {
                    0 => format!("{place} -= (0);"),
                    1 => format!("{place}.removeAt({place}.size() - 1);"),
                    _ if targets.is_empty() => format!("{place}.removeAt(0);"),
                    _ => {
                        let target = self.pick(&targets).0.clone();
                        let end = self.pick(&["Front", "Back"]);
                        format!("{target} = {place}.pop{end}();")
                    }
                }
            }
            Ty::Seq(t) => {
                if self.chance(40) {
                    format!("{place}.append({});", self.element(&place, t))
                } else if self.chance(50) {
                    format!("{place} += (sizeof({place}), {});", self.element(&place, t))
                } else {
                    format!("{place} += ({}, {});", self.zero(), self.element(&place, t))
                }
            }
            Ty::Set(t) if self.chance(50) => {
                let method = if remove { "remove" } else { "add" };
                format!("{place}.{method}({});", self.element(&place, t))
            }
            Ty::Set(t) => {
                let op = if remove { "-=" } else { "+=" };
                format!("{place} {op} ({});", self.element(&place, t))
            }
            Ty::Map(k, _) if remove => format!("{place} -= ({});", self.element(&place, k)),
            Ty::Map(k, v) => {
                let key = self.expr(k, 1);
                let key = self.key_variable(out, indent, k, key);
                guard.push(format!("!({key} in {place})"));
                if self.chance(50) {
                    format!("{place}.insertNew({key}, {});", self.typed(v, 3))
                } else {
                    format!("{place} += ({key}, {});", self.typed(v, 3))
                }
            }
            _ => unreachable!("not a collection"),
        };
        self.guarded(out, indent, &guard, &stmt);
    }

    /// 0, sometimes from a call that changes fields.
    fn zero(&mut self) -> String {
        if self.chance(30)
            && let Some(call) = self.call(&Ty::Int, 1)
        {
            format!("0 * {call}")
        } else {
            "0".to_string()
        }
    }

    /// `named` tells whether the statement will name the event, which gives the payload its type.
    fn event_and_payload(&mut self, named: bool) -> (String, String) {
        let i = self.rng.gen_range(self.events.len());
        let name = self.events[i].name.clone();
        let payload = match self.events[i].payload.clone() {
            Some(t) if named => format!(", {}", self.typed(&t, 2)),
            Some(t) => format!(", {}", self.expr(&t, 2)),
            None => String::new(),
        };
        (name, payload)
    }

    fn send(&mut self, out: &mut String, indent: usize) {
        // Hold the event in a variable first, or send whatever a variable holds.
        let events = self.places(&Ty::Event, true);
        let held = !events.is_empty() && self.chance(30);
        let (mut event, payload) = self.event_and_payload(!held);
        if held {
            let var = self.pick(&events).clone();
            if self.chance(85) {
                self.line(out, indent, &format!("{var} = {event};"));
            }
            event = var;
        }
        let machines = self.places(&Ty::Machine, false);
        if self.chance(25) {
            let mut guard = "fuel > 0".to_string();
            let list = self.chance(50);
            let targets = if self.chance(30) {
                // This may hold a `null`, which fails in each engine.
                let machine = Box::new(Ty::Machine);
                let ty = if list {
                    Ty::Seq(machine)
                } else {
                    Ty::Set(machine)
                };
                self.typed(&ty, 2)
            } else {
                let mut targets = vec!["this".to_string()];
                for _ in 0..2 {
                    if !machines.is_empty() && self.chance(60) {
                        let target = self.pick(&machines).clone();
                        guard = format!("{target} != null && {guard}");
                        targets.insert(self.rng.gen_range(targets.len() + 1), target);
                    }
                }
                let targets = targets.join(", ");
                if list {
                    format!("[{targets}]")
                } else {
                    format!("{{{targets}}}")
                }
            };
            let text = format!(
                "if ({guard}) {{ fuel = fuel - 1; send all {targets}, {event}{payload}; }}"
            );
            self.line(out, indent, &text);
        } else if self.chance(35) || machines.is_empty() {
            // The fuel makes sure that a machine does not keep itself busy forever.
            let text = format!("if (fuel > 0) {{ fuel = fuel - 1; send this, {event}{payload}; }}");
            self.line(out, indent, &text);
        } else if self.chance(5) {
            let target = self.expr(&Ty::Machine, 1);
            let text =
                format!("if (fuel > 0) {{ fuel = fuel - 1; send {target}, {event}{payload}; }}");
            self.line(out, indent, &text);
        } else {
            let target = self.pick(&machines).clone();
            let text = format!(
                "if ({target} != null && fuel > 0) {{ fuel = fuel - 1; send {target}, {event}{payload}; }}"
            );
            self.line(out, indent, &text);
        }
    }

    fn leave(&mut self, out: &mut String, indent: usize) {
        let stmt = if self.chance(50) {
            let (event, payload) = self.event_and_payload(true);
            format!("raise {event}{payload};")
        } else if !self.spec && self.chance(3) {
            "raise halt;".to_string()
        } else {
            let s = self.rng.gen_range(STATES);
            match self.state_payloads[s].clone() {
                Some(t) => format!("goto S{s}, {};", self.typed(&t, 2)),
                None => format!("goto S{s};"),
            }
        };
        let cond = self.expr(&Ty::Bool, 1);
        let text = format!("if (fuel > 0 && {cond}) {{ fuel = fuel - 1; {stmt} }}");
        self.line(out, indent, &text);
    }

    fn while_loop(&mut self, out: &mut String, indent: usize, depth: usize) {
        let i = self.fresh("i");
        let in_block = self.chance(50);
        if !in_block {
            self.locals.push((i.clone(), Ty::Int));
        }
        self.scope.push(Var {
            name: i.clone(),
            ty: Ty::Int,
            read_only: true,
            in_block,
        });
        let var = if in_block { "var " } else { "" };
        self.line(out, indent, &format!("{var}{i} = 0;"));
        self.line(out, indent, &format!("while ({i} < 3) {{"));
        self.line(out, indent + 1, &format!("{i} = {i} + 1;"));
        let outer = std::mem::replace(&mut self.in_loop, true);
        self.block(out, indent + 1, 2, depth - 1);
        self.in_loop = outer;
        self.line(out, indent, "}");
    }

    fn foreach_loop(&mut self, out: &mut String, indent: usize, depth: usize) {
        let ty = self.container_ty();
        let elem = match &ty {
            Ty::Seq(t) | Ty::Set(t) | Ty::Map(t, _) => (**t).clone(),
            _ => unreachable!(),
        };
        let over = self.expr(&ty, 1);
        let over = if self.places(&ty, false).contains(&over) {
            over
        } else {
            // The parser wants a variable here.
            self.key_variable(out, indent, &ty, over)
        };
        let x = self.fresh("x");
        self.locals.push((x.clone(), elem.clone()));
        // The body may add to the collection. Without a limit it could double it each time.
        self.line(out, indent, &format!("if (sizeof({over}) < 8) {{"));
        self.line(out, indent, &format!("foreach ({x} in {over}) {{"));
        self.scope.push(Var {
            name: x,
            ty: elem,
            read_only: true,
            in_block: false,
        });
        let outer = std::mem::replace(&mut self.in_loop, true);
        self.block(out, indent + 1, 2, depth - 1);
        self.in_loop = outer;
        self.line(out, indent, "} }");
    }

    fn for_loop(&mut self, out: &mut String, indent: usize, depth: usize) {
        let all = (!self.chance(40)).then(|| self.container_ty());
        let is_range = all.is_none();
        let scope = self.scope.len();
        let Some(binder) = self.binder(all, 2) else {
            return;
        };
        // The body may add to the collection, which could double it each time.
        let limit = match binder.split_once(" in ") {
            Some((_, over)) if !is_range => format!("if (sizeof({over}) < 8) "),
            _ => String::new(),
        };
        self.line(out, indent, &format!("{limit}for ({binder}) {{"));
        let outer = std::mem::replace(&mut self.in_loop, true);
        self.block(out, indent + 1, 2, depth - 1);
        if self.chance(30) {
            let cond = self.expr(&Ty::Bool, 1);
            let word = self.pick(&["break", "continue"]).to_string();
            self.line(out, indent + 1, &format!("if ({cond}) {{ {word}; }}"));
            self.stmt(out, indent + 1, 0);
        }
        self.in_loop = outer;
        let inner = self.scope.split_off(scope);
        self.scope.extend(inner.into_iter().filter(|v| !v.in_block));
        self.line(out, indent, "}");
    }

    // ---- Declarations ----

    /// A constant that a field can start with, if there is one for this type.
    fn field_value(&mut self, ty: &Ty) -> Option<String> {
        Some(match ty {
            Ty::Machine | Ty::Any => return None,
            Ty::Opt(_) if self.chance(35) => "none".to_string(),
            Ty::Opt(t) => return self.field_value(t),
            Ty::Seq(t) | Ty::Set(t) => {
                let n = self.rng.gen_range(4);
                let parts: Vec<String> = (0..n).filter_map(|_| self.field_value(t)).collect();
                match ty {
                    Ty::Seq(_) => format!("[{}]", parts.join(", ")),
                    _ => format!("{{{}}}", parts.join(", ")),
                }
            }
            Ty::Map(k, v) => {
                let n = self.rng.gen_range(4);
                let keys = (0..n).filter_map(|_| self.field_value(k)).collect();
                let pairs: Vec<String> = different_keys(k, keys)
                    .into_iter()
                    .filter_map(|key| Some(format!("{key}: {}", self.field_value(v)?)))
                    .collect();
                format!("{{{}}}", pairs.join(", "))
            }
            Ty::Int => self.pick(&["3", "-2", "0"]).to_string(),
            Ty::Tuple(ts) => {
                let parts: Option<Vec<String>> = ts.iter().map(|t| self.field_value(t)).collect();
                format!("({})", parts?.join(", "))
            }
            Ty::Named(fs) => {
                let parts: Option<Vec<String>> = fs
                    .iter()
                    .map(|(n, t)| Some(format!("{n} = {}", self.field_value(t)?)))
                    .collect();
                format!("({})", parts?.join(", "))
            }
            _ => self.literal(ty, 0),
        })
    }

    /// The inside of a function: its locals, then its statements.
    fn body(&mut self, params: &[(String, Ty)], n: usize, indent: usize) -> String {
        let (locals, stmts) = self.body_parts(params, n, indent);
        locals + &stmts
    }

    fn body_parts(&mut self, params: &[(String, Ty)], n: usize, indent: usize) -> (String, String) {
        self.scope = params
            .iter()
            .map(|(name, ty)| Var {
                name: name.clone(),
                ty: ty.clone(),
                read_only: false,
                in_block: false,
            })
            .collect();
        self.locals.clear();
        for i in 0..2 {
            let ty = self.pool_ty();
            let name = format!("l{i}");
            self.locals.push((name.clone(), ty.clone()));
            self.scope.push(Var {
                name,
                ty,
                read_only: false,
                in_block: false,
            });
        }
        let mut stmts = String::new();
        self.block(&mut stmts, indent, n, 2);
        if let Some(ret) = self.ret.clone() {
            let value = self.typed(&ret, 2);
            self.line(&mut stmts, indent, &format!("return {value};"));
        }
        let mut out = String::new();
        for (name, ty) in std::mem::take(&mut self.locals) {
            self.line(&mut out, indent, &format!("var {name}: {};", ty.syntax()));
        }
        (out, stmts)
    }

    fn machine(&mut self, name: &str, arg: Option<Ty>, params: &[(String, Ty)]) -> String {
        self.fields = (0..7)
            .map(|i| Var {
                name: format!("f{i}"),
                ty: self.pool_ty(),
                read_only: false,
                in_block: false,
            })
            .collect();
        self.fields.push(Var {
            name: "count".to_string(),
            ty: Ty::Int,
            read_only: false,
            in_block: false,
        });
        let declared = self.fields.len();
        self.fields.extend(params.iter().map(|(name, ty)| Var {
            name: name.clone(),
            ty: ty.clone(),
            read_only: true,
            in_block: false,
        }));
        self.state_payloads = vec![arg.clone()];
        for _ in 1..STATES {
            let payload = self.chance(50).then(|| self.pool_ty());
            self.state_payloads.push(payload);
        }

        let head = if self.spec {
            let events: Vec<&str> = self.events.iter().map(|e| e.name.as_str()).collect();
            format!("spec {name} observes {}", events.join(", "))
        } else {
            format!("machine {name}{}", param_list(params))
        };
        let mut out = format!("{head} {{\n    var fuel: int;\n    var begun: bool;\n");
        for i in 0..declared {
            let ty = self.fields[i].ty.clone();
            let constant = self
                .chance(30)
                .then(|| self.declared_constant(&ty))
                .flatten();
            let value = match constant.or_else(|| self.field_value(&ty)) {
                Some(v) if self.chance(50) => format!(" = {v}"),
                _ => String::new(),
            };
            let name = &self.fields[i].name;
            let _ = writeln!(out, "    var {name}: {}{value};", ty.syntax());
        }
        out.push('\n');

        // A function calls only the ones before it, so there is no recursion.
        self.funs.truncate(self.makers);
        self.funs.push(Fun {
            name: "Next".to_string(),
            params: Vec::new(),
            ret: Some(Ty::Int),
            leaves: false,
            only_reads: false,
        });
        out.push_str("    fun Next(): int { count = count + 1; return count; }\n");
        out.push_str("    fun Even(n: int): bool { return n == 2 * (n / 2); }\n\n");
        self.has_next = true;
        out.push_str(&self.growers());
        for i in 0..5 {
            let params: Vec<(String, Ty)> = (0..self.rng.gen_range(3))
                .map(|j| (format!("p{j}"), self.pool_ty()))
                .collect();
            let leaves = i >= 3;
            // A function that returns a value cannot leave its handler.
            let ret = (!leaves).then(|| self.pool_ty());
            self.ret = ret.clone();
            self.may_leave = leaves;
            let body = self.body(&params, 3, 2);
            let sig: Vec<String> = params
                .iter()
                .map(|(n, t)| format!("{n}: {}", t.syntax()))
                .collect();
            let ret_syntax = ret
                .as_ref()
                .map_or(String::new(), |t| format!(": {}", t.syntax()));
            let _ = writeln!(
                out,
                "    fun Fun{i}({}){ret_syntax} {{\n{body}    }}\n",
                sig.join(", ")
            );
            self.funs.push(Fun {
                name: format!("Fun{i}"),
                params: params.into_iter().map(|(_, t)| t).collect(),
                ret,
                leaves,
                only_reads: false,
            });
        }
        self.ret = None;

        for s in 0..STATES {
            let start = match s {
                0 => "start ",
                1 if self.spec => "hot ",
                2 if self.spec => "cold ",
                _ => "",
            };
            let _ = writeln!(out, "    {start}state S{s} {{");
            let params: Vec<(String, Ty)> = self.state_payloads[s]
                .iter()
                .map(|t| ("p".to_string(), t.clone()))
                .collect();
            let sig = params
                .first()
                .map_or(String::new(), |(n, t)| format!(" ({n}: {})", t.syntax()));
            self.may_leave = true;
            // The VM does not start a run in which a spec already fails.
            let n = if self.spec && s == 0 { 0 } else { 3 };
            let (locals, stmts) = self.body_parts(&params, n, 3);
            let _ = writeln!(out, "        entry{sig} {{\n{locals}");
            if s == 0 {
                out.push_str("            if (!begun) { begun = true; fuel = 6; }\n");
            }
            let _ = writeln!(out, "{stmts}        }}");
            if self.chance(50) {
                self.may_leave = false;
                let body = self.body(&[], 2, 3);
                let _ = writeln!(out, "        exit {{\n{body}        }}");
            }
            for e in 0..self.events.len() {
                self.handler(&mut out, e);
            }
            if !self.spec {
                for i in 0..self.rng.gen_range(3) {
                    self.action(&mut out, i);
                }
            }
            out.push_str("    }\n\n");
        }
        out.push_str("}\n\n");
        out
    }

    fn handler(&mut self, out: &mut String, e: usize) {
        let event = self.events[e].name.clone();
        let params: Vec<(String, Ty)> = self.events[e]
            .payload
            .iter()
            .map(|t| ("p".to_string(), t.clone()))
            .collect();
        let has_type = self.chance(50);
        let sig = params
            .first()
            .map_or(String::new(), |(n, t)| match has_type {
                true => format!(" ({n}: {})", t.syntax()),
                false => format!(" ({n})"),
            });
        match self.rng.gen_range(20) {
            0 if self.chance(50) => {}
            0 | 1 => {
                let _ = writeln!(out, "        ignore {event};");
            }
            2 | 3 if !self.spec => {
                let _ = writeln!(out, "        defer {event};");
            }
            4..=6 => {
                // The target must take the payload of the event, or none.
                let payload = self.events[e].payload.clone();
                let targets: Vec<usize> = (0..STATES)
                    .filter(|&s| match (&self.state_payloads[s], &payload) {
                        (None, _) => true,
                        (Some(want), Some(have)) => want.accepts(have),
                        (Some(_), None) => false,
                    })
                    .collect();
                if targets.is_empty() {
                    let _ = writeln!(out, "        ignore {event};");
                    return;
                }
                let s = *self.pick(&targets);
                self.may_leave = false;
                let body = self.body(&params, 2, 3);
                let _ = writeln!(
                    out,
                    "        on {event} goto S{s} with{sig} {{\n{body}        }}"
                );
            }
            _ => {
                self.may_leave = true;
                let body = self.body(&params, 5, 3);
                let _ = writeln!(out, "        on {event} do{sig} {{\n{body}        }}");
            }
        }
    }

    fn action(&mut self, out: &mut String, i: usize) {
        let fair = if self.chance(50) { "fair " } else { "" };
        let when = if self.chance(75) {
            format!(" when {}", self.condition(1))
        } else {
            String::new()
        };
        self.may_leave = true;
        let body = self.body(&[], 4, 3);
        let _ = writeln!(out, "        {fair}action a{i}{when} {{\n{body}        }}");
    }

    /// A condition of an action. It cannot fail: the VM evaluates it each time the machine is
    /// ready, and the host of generated Rust when it wants to know.
    fn condition(&mut self, depth: usize) -> String {
        let i = self.rng.gen_range(self.fields.len());
        let (name, ty) = (self.fields[i].name.clone(), self.fields[i].ty.clone());
        match self.rng.gen_range(6) {
            0 if depth > 0 => format!("!({})", self.condition(depth - 1)),
            1 if depth > 0 => {
                let op = *self.pick(&["&&", "||"]);
                let (a, b) = (self.condition(depth - 1), self.condition(depth - 1));
                format!("({a} {op} {b})")
            }
            2 => format!("fuel > {}", self.rng.gen_range(5)),
            3 => "Even(count)".to_string(),
            _ => match ty {
                Ty::Bool => name,
                Ty::Seq(_) | Ty::Set(_) | Ty::Map(..) => format!("sizeof({name}) > 0"),
                _ => format!("{name} != default({})", ty.syntax()),
            },
        }
    }

    /// For each field that is a collection, a function that changes it and returns something that
    /// can be added to it: `f1 += (Grow_f1())`.
    fn growers(&mut self) -> String {
        self.scope.clear();
        let mut out = String::new();
        for i in 0..self.fields.len() {
            let (name, ty) = (self.fields[i].name.clone(), self.fields[i].ty.clone());
            let (elem, change) = match &ty {
                Ty::Seq(t) => (t, format!("{name} += (0, {});", self.expr(t, 1))),
                Ty::Set(t) => (t, format!("{name} += ({});", self.expr(t, 1))),
                Ty::Map(k, v) => (
                    k,
                    format!("{name}[{}] = {};", self.expr(k, 1), self.expr(v, 1)),
                ),
                _ => continue,
            };
            let ret = self.expr(elem, 1);
            let _ = writeln!(
                out,
                "    fun Grow_{name}(): {} {{\n        {change}\n        return {ret};\n    }}\n",
                elem.syntax()
            );
        }
        out
    }

    /// The element to add to or remove from the collection at `place`.
    fn element(&mut self, place: &str, ty: &Ty) -> String {
        let is_field = self.fields.iter().any(|f| f.name == place);
        if is_field && self.chance(30) {
            format!("Grow_{place}()")
        } else {
            self.typed(ty, 3)
        }
    }

    /// Global functions that return collections with something in them.
    fn collection_makers(&mut self) -> String {
        let mut out = String::new();
        for (i, ty) in self.pool.clone().into_iter().enumerate() {
            let mut adds = String::new();
            // Sets of `any` get more, as the order of values of different types matters.
            let n = if ty == Ty::Set(Box::new(Ty::Any)) {
                8
            } else {
                2
            };
            for j in 0..n {
                let stmt = match &ty {
                    Ty::Seq(t) => format!("r += ({j}, {});", self.expr(t, 1)),
                    Ty::Set(t) => format!("r += ({});", self.expr(t, 1)),
                    Ty::Map(k, v) => format!("r[{}] = {};", self.expr(k, 1), self.expr(v, 1)),
                    _ => continue,
                };
                self.line(&mut adds, 1, &stmt);
            }
            if adds.is_empty() {
                continue;
            }
            let calls_one_that_does_more =
                (self.funs.iter()).any(|f| !f.only_reads && adds.contains(&format!("{}(", f.name)));
            let only_reads = !adds.contains("new ") && !calls_one_that_does_more;
            let syntax = ty.syntax();
            let _ = writeln!(
                out,
                "fun Make{i}(): {syntax} {{\n    var r: {syntax};\n{adds}    return r;\n}}\n"
            );
            self.funs.push(Fun {
                name: format!("Make{i}"),
                params: Vec::new(),
                ret: Some(ty),
                leaves: false,
                only_reads,
            });
        }
        self.makers = self.funs.len();
        out
    }

    /// Chooses the types of the program, and declares its enum, events, helper machines and
    /// global functions.
    fn declarations(&mut self) -> String {
        self.pool = vec![
            Ty::Bool,
            Ty::Int,
            Ty::Str,
            Ty::Color,
            Ty::Event,
            Ty::Machine,
            Ty::Any,
            Ty::Opt(Box::new(Ty::Int)),
            Ty::Seq(Box::new(Ty::Int)),
            Ty::Set(Box::new(Ty::Any)),
            Ty::Map(Box::new(Ty::Int), Box::new(Ty::Set(Box::new(Ty::Any)))),
        ];
        for _ in 0..5 {
            let ty = self.composite_ty(2);
            self.pool.push(ty);
        }
        self.events = vec![EventDecl {
            name: "eUnit".to_string(),
            payload: None,
        }];
        for i in 0..5 {
            let payload = Some(self.pool_ty());
            self.events.push(EventDecl {
                name: format!("e{i}"),
                payload,
            });
        }
        self.helpers = vec![
            Helper::Plain,
            Helper::Entry(self.pool_ty()),
            Helper::Entry(self.pool_ty()),
            Helper::Params(vec![("a".to_string(), self.pool_ty())]),
            Helper::Params((0..3).map(|i| (format!("a{i}"), self.pool_ty())).collect()),
        ];

        let mut source = String::from("enum Color { RED = 4, GREEN = 0, BLUE = 9 }\n\n");
        for e in &self.events {
            let payload = e
                .payload
                .as_ref()
                .map_or(String::new(), |t| format!(": {}", t.syntax()));
            let _ = writeln!(source, "event {}{payload};", e.name);
        }
        source.push_str(&self.constants());
        let events: Vec<&str> = self.events.iter().map(|e| e.name.as_str()).collect();
        let ignore = match events.is_empty() {
            true => String::new(),
            false => format!("ignore {}; ", events.join(", ")),
        };
        for (i, helper) in self.helpers.iter().enumerate() {
            let (params, entry) = match helper {
                Helper::Plain => (String::new(), String::new()),
                Helper::Entry(t) => (String::new(), format!(" entry (p: {}) {{}} ", t.syntax())),
                Helper::Params(params) => (param_list(params), String::new()),
            };
            let _ = writeln!(
                source,
                "machine Helper{i}{params} {{ start state S {{{entry}{ignore}}} }}"
            );
        }
        source.push('\n');
        source.push_str(&self.collection_makers());
        source
    }

    /// Some values of the types in the pool. Later ones can use earlier ones.
    fn constants(&mut self) -> String {
        let mut out = String::from("\n");
        for i in 0..4 {
            let ty = self.pool_ty();
            let earlier = (self.consts.iter())
                .find(|(_, have)| *have == Ty::Int && ty == Ty::Int)
                .map(|(name, _)| format!("({name} * 3 - 7) % 5"));
            let Some(value) = earlier.or_else(|| self.field_value(&ty)) else {
                continue;
            };
            let _ = writeln!(out, "const CONST{i}: {} = {value};", ty.syntax());
            self.consts.push((format!("CONST{i}"), ty));
        }
        out.push('\n');
        out
    }

    fn messages(&mut self, n: usize) -> Vec<LockstepEvent> {
        (0..n)
            .map(|_| {
                let e = self.rng.gen_range(self.events.len());
                let payload = match self.events[e].payload.clone() {
                    Some(t) => self.value(&t, 3),
                    None => LockstepVal::Unit,
                };
                LockstepEvent {
                    event_name: self.events[e].name.clone(),
                    payload,
                }
            })
            .collect()
    }

    fn program(&mut self, n_machines: usize) -> GeneratedMachines {
        let mut source = self.declarations();
        let mut cases = Vec::new();
        for i in 0..n_machines {
            let name = format!("Target{i}");
            // The harness writes constructor arguments as Rust values. It has no names for the
            // structs of named tuples inside other types.
            let arg = Some(self.pool_ty()).filter(|t| t.is_scalar());
            // Every second machine has parameters.
            let (arg, params) = if i % 2 == 0 {
                (arg, Vec::new())
            } else {
                let types = (0..4).map(|_| self.pool_ty()).filter(|t| t.is_scalar());
                let names = ["a0", "a1", "a2", "a3"].map(String::from);
                let first = ("start_".to_string(), Ty::Int);
                (
                    None,
                    std::iter::once(first)
                        .chain(names.into_iter().zip(types))
                        .collect(),
                )
            };
            let text = self.machine(&name, arg.clone(), &params);
            source.push_str(&text);
            for _ in 0..2 {
                self.constructing = true;
                let arg = if params.is_empty() {
                    arg.as_ref().map_or(LockstepVal::Unit, |t| self.value(t, 3))
                } else {
                    let value = |(name, t): &(String, Ty)| (name.clone(), self.value(t, 3));
                    LockstepVal::NamedTuple(params.iter().map(value).collect())
                };
                self.constructing = false;
                let events = self.messages(8);
                let picks = (0..9).map(|_| self.rng.gen_range(6)).collect();
                cases.push(LockstepCase {
                    machine: name.clone(),
                    arg,
                    events,
                    picks,
                });
            }
        }
        GeneratedMachines { source, cases }
    }
}
