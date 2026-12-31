//! Random models with random invariants, and a second evaluator to compare the one in `p-vm` with.
//!
//! This evaluator is as simple as possible. Integer variables take every value of a fixed window,
//! every quantifier looks at all its values, and what happened to messages is read off the trace.
//! It shares no code with `p_vm::property`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use p_vm::StepAction;
use p_vm::replay::{TraceEvent, TraceEventKind};
use p_vm::runtime::{MachineStage, Runtime};
use p_vm::value::Value;

use crate::generator::SplitMix64;

/// The values that the simple evaluator tries for a variable of type `int`. A formula that
/// calculates with a number outside of it is given up.
const WINDOW: std::ops::RangeInclusive<i64> = -15..=25;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ty {
    Int,
    Bool,
    Node,
    Main,
    Nodes,
    Ask,
    Num,
    Tick,
    AnyMessage,
}

impl Ty {
    fn source(self) -> &'static str {
        match self {
            Ty::Int => "int",
            Ty::Bool => "bool",
            Ty::Node => "N",
            Ty::Main => "Main",
            Ty::Nodes => "set[N]",
            Ty::Ask => "eAsk",
            Ty::Num => "eNum",
            Ty::Tick => "eTick",
            Ty::AnyMessage => "event",
        }
    }
}

/// A formula. Variables have unique names.
#[derive(Clone, Debug)]
pub enum F {
    Int(i64),
    Bool(bool),
    Var(String),
    /// `default(N)`
    NoNode,
    Field(Box<F>, &'static str),
    /// `eAsk` has the fields `n` and `who`.
    Ask(Box<F>, &'static str),
    /// The payload of an `eNum`.
    Num(Box<F>),
    /// A variable or parameter of a spec.
    Spec(&'static str, &'static str),
    SpecHigh,
    InState(Box<F>, &'static str),
    IsEvent(Box<F>, &'static str),
    Not(Box<F>),
    Neg(Box<F>),
    Op(&'static str, Box<F>, Box<F>),
    Size(Box<F>),
    Keys(Box<F>),
    Values(Box<F>),
    At(Box<F>, Box<F>),
    /// `x.name(..)`
    Method(&'static str, Box<F>, Vec<F>),
    List(Vec<F>),
    Set(Vec<F>),
    /// Keys and values in turn.
    Map(Vec<F>),
    /// One of [`CONSTANTS`].
    Const(&'static str),
    /// `(n = a, up = b)`
    Pair(Box<F>, Box<F>),
    /// The whole payload of an `eAsk`.
    WholeAsk(Box<F>),
    /// A part of a pair or of the payload of an `eAsk`.
    Part(Box<F>, &'static str),
    With(Box<F>, &'static str, Box<F>),
    If(Box<F>, Box<F>, Box<F>),
    /// The option without a value.
    Nothing,
    /// `min`, `max` or `abs` of numbers.
    Library(&'static str, Vec<F>),
    /// An f-string with these numbers.
    Text(Vec<F>),
    /// The text between two numbers.
    Bar,
    Sent(Box<F>),
    Inflight(Box<F>),
    Received(Box<F>),
    Targets(Box<F>, Box<F>),
    SentBy(Box<F>, Box<F>),
    Call(&'static str, Vec<F>),
    Quant(bool, Vec<(String, Ty)>, Box<F>),
    Query(Box<Query>),
}

/// An expression about all elements of a collection.
#[derive(Clone, Debug)]
pub struct Query {
    gives: Gives,
    /// An element, or a key with its value.
    vars: Vec<String>,
    /// The collection, or the two ends of a range.
    over: Vec<F>,
    cond: Option<F>,
    body: F,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Gives {
    All,
    Any,
    List,
    Set,
}

impl Query {
    fn parts(&self) -> impl Iterator<Item = &F> {
        self.over.iter().chain(&self.cond).chain([&self.body])
    }
}

/// The constants that every model has, and the functions that its handlers call. What stands in a
/// line of its own, with its type, can also be defined in the test: see [`place_definitions`].
const CONSTANTS: &str = "const LIMIT = 1 + 1; const FEW = [0, LIMIT]; \
                         const BASE = (n = LIMIT, up = 0);\n\
                         const RAISED: (n: int, up: int) = BASE with (up = 3);\n\
                         const STEP: int = 1;\n\
                         pure bump(x: int, n: int): int = (x + n + STEP) % 4;\n\
                         pure other(b: bool): bool = !b;\n\
                         const LEADER: N;\n";

struct Pure {
    name: &'static str,
    params: Vec<(&'static str, Ty)>,
    body: F,
}

/// Pure functions that every model has.
fn pures() -> Vec<Pure> {
    let v = |s: &str| Box::new(F::Var(s.to_string()));
    let field = |of: &str, f| Box::new(F::Field(v(of), f));
    let op = |o, a, b| Box::new(F::Op(o, a, b));
    let limit = op("<=", Box::new(F::Int(0)), v("p_i"));
    let pure = |name, params, body| Pure { name, params, body };
    vec![
        pure(
            "small",
            vec![("p_i", Ty::Int), ("p_n", Ty::Node)],
            *op("&&", limit, op("<=", v("p_i"), field("p_n", "x"))),
        ),
        pure(
            "listed",
            vec![("p_i", Ty::Int), ("p_n", Ty::Node)],
            F::If(
                field("p_n", "b"),
                op("in", v("p_i"), field("p_n", "xs")),
                op("==", v("p_i"), Box::new(F::Const("LIMIT"))),
            ),
        ),
        pure(
            "knows",
            vec![("p_a", Ty::Node), ("p_b", Ty::Node)],
            *op("==", field("p_a", "peer"), v("p_b")),
        ),
        pure(
            "most",
            vec![("p_q", Ty::Nodes)],
            *op(">", Box::new(F::Size(v("p_q"))), Box::new(F::Int(1))),
        ),
        pure(
            "done",
            vec![("p_e", Ty::Ask)],
            *op(
                "||",
                Box::new(F::Received(v("p_e"))),
                op(">", Box::new(F::Ask(v("p_e"), "n")), Box::new(F::Int(2))),
            ),
        ),
        pure(
            "near",
            vec![("p_a", Ty::Node), ("p_b", Ty::Node), ("p_k", Ty::Int)],
            *op(
                "||",
                op("==", v("p_a"), v("p_b")),
                op(
                    "&&",
                    op(">", v("p_k"), Box::new(F::Int(0))),
                    Box::new(F::Call(
                        "near",
                        vec![
                            F::Field(v("p_a"), "peer"),
                            F::Var("p_b".to_string()),
                            *op("-", v("p_k"), Box::new(F::Int(1))),
                        ],
                    )),
                ),
            ),
        ),
    ]
}

impl F {
    pub fn source(&self) -> String {
        let list = |fs: &[F]| fs.iter().map(F::source).collect::<Vec<_>>().join(", ");
        match self {
            F::Int(i) if *i < 0 => format!("(-{})", -i),
            F::Int(i) => i.to_string(),
            F::Bool(b) => b.to_string(),
            F::Var(v) => v.clone(),
            F::NoNode => "default(N)".to_string(),
            F::Field(m, f) | F::Ask(m, f) => format!("{}.{f}", m.source()),
            F::Num(m) => format!("{}.payload", m.source()),
            F::Spec(spec, field) => format!("{spec}.{field}"),
            F::SpecHigh => "(W is High)".to_string(),
            F::InState(a, s) | F::IsEvent(a, s) => format!("({} is {s})", a.source()),
            F::Not(a) => format!("!({})", a.source()),
            F::Neg(a) => format!("(-{})", a.source()),
            F::Op(op, a, b) => format!("({} {op} {})", a.source(), b.source()),
            F::Size(a) => format!("sizeof({})", a.source()),
            F::Keys(a) => format!("keys({})", a.source()),
            F::Values(a) => format!("values({})", a.source()),
            F::At(a, b) => format!("{}[{}]", a.source(), b.source()),
            F::Method(name, of, args) => format!("{}.{name}({})", of.source(), list(args)),
            F::List(parts) => format!("[{}]", list(parts)),
            F::Set(parts) => format!("{{{}}}", list(parts)),
            F::Map(parts) => {
                let entries: Vec<String> = (parts.as_chunks::<2>().0.iter())
                    .map(|[key, value]| format!("{}: {}", key.source(), value.source()))
                    .collect();
                format!("{{{}}}", entries.join(", "))
            }
            F::Const(name) => (*name).to_string(),
            F::Pair(n, up) => format!("(n = {}, up = {})", n.source(), up.source()),
            F::WholeAsk(e) => format!("{}.payload", e.source()),
            F::Part(of, f) => format!("({}).{f}", of.source()),
            F::With(of, f, x) => format!("({} with ({f} = {}))", of.source(), x.source()),
            F::If(c, x, y) => {
                format!("(if ({}) {} else {})", c.source(), x.source(), y.source())
            }
            F::Nothing => "none".to_string(),
            F::Library(f, args) => format!("{f}({})", list(args)),
            F::Text(parts) => {
                let parts: Vec<String> = (parts.iter())
                    // Two braces next to each other would stand for one brace of the text.
                    .map(|x| format!("{{ {} }}", x.source()))
                    .collect();
                format!("f\"{}\"", parts.join("|"))
            }
            F::Bar => "\"|\"".to_string(),
            F::Sent(a) => format!("(sent {})", a.source()),
            F::Inflight(a) => format!("(inflight {})", a.source()),
            F::Received(a) => format!("(received {})", a.source()),
            F::Targets(a, b) => format!("({} targets {})", a.source(), b.source()),
            F::SentBy(a, b) => format!("({} sentBy {})", a.source(), b.source()),
            F::Call(f, args) => format!("{f}({})", list(args)),
            F::Quant(all, vars, body) => {
                let vars: Vec<String> = (vars.iter())
                    .map(|(v, ty)| format!("{v}: {}", ty.source()))
                    .collect();
                let word = if *all { "forall" } else { "exists" };
                format!("({word} ({}) :: {})", vars.join(", "), body.source())
            }
            F::Query(q) => {
                let over: Vec<String> = q.over.iter().map(F::source).collect();
                let over = format!("{} in {}", q.vars.join(", "), over.join(" ..< "));
                let cond = match &q.cond {
                    Some(cond) => format!(" if {}", cond.source()),
                    None => String::new(),
                };
                let body = q.body.source();
                match q.gives {
                    Gives::All => format!("(forall ({over}) :: {body})"),
                    Gives::Any => format!("(exists ({over}) :: {body})"),
                    Gives::List => format!("[{body} for {over}{cond}]"),
                    Gives::Set => format!("{{{body} for {over}{cond}}}"),
                }
            }
        }
    }
}

// ============================================================================
// Models
// ============================================================================

#[derive(Clone, Copy, Debug)]
pub struct ModelSize {
    pub nodes: usize,
    /// How often each machine may send.
    pub fuel: usize,
}

/// A model without its invariants.
pub fn generate_model(rng: &mut SplitMix64, size: ModelSize) -> String {
    let buffer = [
        "",
        " [buffer = queue]",
        " [buffer = perSender]",
        " [buffer = bag]",
    ];
    let mut out = format!(
        "{CONSTANTS}event eAsk: (n: int, who: N); event eNum: int; event eTick;\n\
         machine N(k: int, boss: Main){} {{\n  var x: int = 1; var b: bool; var fuel: int = {}; \
         var xs: seq[int]; var ms: map[int, int]; var s: set[N]; var peer: N; \
         var hasPeer: bool; var r: (n: int, up: int) = BASE; var o: option[int];\n",
        buffer[rng.gen_range(4)],
        size.fuel
    );
    for (i, state) in ["S0", "S1"].into_iter().enumerate() {
        let start = if i == 0 { "start " } else { "" };
        let _ = writeln!(out, "  {start}state {state} {{");
        if i == 0 {
            let _ = writeln!(
                out,
                "    entry {{ x = k; {} }}",
                actions(rng, "k", "this", 1)
            );
        } else if rng.gen_bool(1, 2) {
            let _ = writeln!(out, "    entry {{ {} }}", actions(rng, "x", "this", 1));
        }
        if rng.gen_bool(1, 3) {
            let _ = writeln!(out, "    exit {{ {} }}", actions(rng, "x", "this", 1));
        }
        for name in ["one", "two"].into_iter().take(rng.gen_range(3)) {
            let fair = if rng.gen_bool(1, 4) { "fair " } else { "" };
            let when = ["b", "x == 1", "!hasPeer"][rng.gen_range(3)];
            let _ = writeln!(
                out,
                "    {fair}action {name} when fuel > 0 && {when} {{ fuel = fuel - 1; {} }}",
                actions(rng, "x", "this", 2)
            );
        }
        for (event, param, n, who) in [
            ("eAsk", " (p: (n: int, who: N))", "p.n", "p.who"),
            ("eNum", " (n: int)", "n", "this"),
            ("eTick", "", "x", "this"),
        ] {
            match rng.gen_range(8) {
                0 => {
                    let _ = writeln!(out, "    ignore {event};");
                }
                1 => {
                    let _ = writeln!(out, "    defer {event};");
                }
                _ => {
                    let mut body = actions(rng, n, who, 3);
                    match rng.gen_range(10) {
                        0..=2 => body.push_str(["goto S1;", "goto S0;"][rng.gen_range(2)]),
                        3 => body.push_str("raise halt;"),
                        _ => {}
                    }
                    let _ = writeln!(out, "    on {event} do{param} {{ {body} }}");
                }
            }
        }
        out.push_str("  }\n");
    }
    out.push_str("}\nmachine Main {\n  var ns: seq[N];\n  start state S {\n    entry {\n");
    for i in 0..size.nodes {
        let _ = writeln!(out, "      ns += ({i}, new N({}, this));", rng.gen_range(3));
    }
    let _ = writeln!(
        out,
        "      define LEADER = ns[{}];",
        rng.gen_range(size.nodes)
    );
    for i in 0..size.nodes + rng.gen_range(2) {
        let (to, who) = (rng.gen_range(size.nodes), rng.gen_range(size.nodes));
        let n = rng.gen_range(3);
        let kind = if i == 0 { 0 } else { rng.gen_range(6) };
        let _ = match kind {
            0 => writeln!(out, "      send ns[{to}], eNum, {n};"),
            1 => writeln!(out, "      send ns[{to}], eTick;"),
            2 => writeln!(out, "      send all {{ns[{to}], ns[{who}]}}, eNum, {n};"),
            3 => writeln!(out, "      send all ns, eTick;"),
            _ => writeln!(
                out,
                "      send ns[{to}], eAsk, (n = {n}, who = ns[{who}]);"
            ),
        };
    }
    // A spec may observe only what the model can send.
    out.push_str("      if (sizeof(ns) == 0) { send this, eTick; }\n");
    out.push_str(
        "    }\n    ignore eAsk, eNum, eTick;\n  }\n}\n\
         spec W(limit: int) observes eNum {\n  var total: int;\n  start state Low {\n    \
         on eNum do (n: int) { total = total + n; if (total > limit) { goto High; } }\n  }\n  \
         state High { ignore eNum; }\n}\n\
         spec C(every: int) observes eTick {\n  var ticks: int;\n  start state S {\n    \
         on eTick do { ticks = (ticks + 1) % every; }\n  }\n}\n",
    );
    for Pure { name, params, body } in pures() {
        let params: Vec<String> = (params.iter())
            .map(|(p, ty)| format!("{p}: {}", ty.source()))
            .collect();
        let _ = writeln!(
            out,
            "pure {name}({}): bool = {};",
            params.join(", "),
            body.source()
        );
    }
    let mut specs = Vec::new();
    for (name, args) in [("W", [2, 0, 5]), ("C", [3, 2, 1])] {
        for arg in &args[..1 + rng.gen_range(3)] {
            specs.push(format!("{name}({arg})"));
        }
    }
    // Which spec comes first in the test must not matter.
    if rng.gen_bool(1, 2) {
        specs.reverse();
    }
    let _ = writeln!(
        out,
        "test tc {{ system {{ Main, N }}; main Main; check {}; }}",
        specs.join(", ")
    );
    out
}

/// The same model, with some of its constants and functions defined in the test or in the driver
/// instead of at their declaration.
pub fn place_definitions(rng: &mut SplitMix64, model: &str) -> String {
    let (mut out, mut in_test, mut in_driver) = (String::new(), String::new(), String::new());
    for line in model.lines() {
        let declared = (line.strip_prefix("const ").or(line.strip_prefix("pure ")))
            .and_then(|rest| rest.strip_suffix(';')?.split_once(" = "));
        // Only the declaration can have a body that reads machines or messages.
        let is_movable = |head: &str, value: &str| {
            head.contains(": ") && !value.contains('.') && !value.contains("received")
        };
        let place = rng.gen_range(4);
        let declared = declared.filter(|(head, value)| place > 0 && is_movable(head, value));
        let Some((head, value)) = declared else {
            let _ = writeln!(out, "{line}");
            continue;
        };
        let kind = &line[..line.find(' ').unwrap()];
        let _ = writeln!(out, "{kind} {head};");
        // Without the type of the result. It has no parentheses, or it is the one of a constant.
        let name = match kind {
            "pure" => &head[..=head.rfind(')').unwrap()],
            _ => head.split_once(": ").unwrap().0,
        };
        match (place, kind) {
            (1, _) => _ = write!(in_test, " define {name} = {value};"),
            (2, "const") => {
                let _ = writeln!(in_driver, "      var v_{name} = {value};");
                let _ = writeln!(in_driver, "      define {name} = v_{name};");
            }
            _ => _ = writeln!(in_driver, "      define {name} = {value};"),
        }
    }
    let driver = "machine Main {\n  var ns: seq[N];\n  start state S {\n    entry {\n";
    assert!(out.contains(driver) && out.contains("main Main;"), "{out}");
    out.replace(driver, &format!("{driver}{in_driver}"))
        .replace("main Main;", &format!("main Main;{in_test}"))
}

fn actions(rng: &mut SplitMix64, n: &str, who: &str, most: usize) -> String {
    let mut out = String::new();
    for _ in 0..rng.gen_range(most + 1) {
        let text = match rng.gen_range(20) {
            0 | 1 => format!("x = bump(x, {n});"),
            2 => format!("if (sizeof(xs) < 3) {{ xs += (sizeof(xs), {n}); }}"),
            3 => format!("ms[x] = {n};"),
            4 => format!("if ({n} in ms) {{ ms -= ({n}); }}"),
            5 => format!("s += ({who});"),
            6 | 7 => format!("peer = {who}; hasPeer = true;"),
            8 => "b = other(b);".to_string(),
            9 => format!(
                "if (fuel > 0) {{ fuel = fuel - 1; send {who}, eAsk, (n = x, who = this); }}"
            ),
            10 => format!("if (fuel > 0) {{ fuel = fuel - 1; send {who}, eNum, x; }}"),
            11 => "if (fuel > 0) { fuel = fuel - 1; send this, eTick; }".to_string(),
            12 => format!("r = r with (up = {n});"),
            13 => "if (fuel > 0) { fuel = fuel - 1; send all s, eNum, x; }".to_string(),
            14 => "r = if (b) RAISED else (n = x, up = r.n);".to_string(),
            15 => format!("o = {n};"),
            16 => "o = xs.indexOf(x);".to_string(),
            17 => "peer = LEADER; hasPeer = true;".to_string(),
            18 => "if (this == LEADER) { x = 0; }".to_string(),
            _ => "x = choose(2);".to_string(),
        };
        out.push_str(&text);
        out.push(' ');
    }
    out
}

// ============================================================================
// Formulas
// ============================================================================

struct Gen<'a> {
    rng: &'a mut SplitMix64,
    vars: Vec<(String, Ty)>,
    next: usize,
}

/// A random formula without free variables.
pub fn generate_formula(rng: &mut SplitMix64) -> F {
    let mut g = Gen {
        rng,
        vars: Vec::new(),
        next: 0,
    };
    // Most of what can be said needs a machine to speak of.
    g.vars.push(("v".to_string(), Ty::Node));
    let body = if g.rng.gen_bool(1, 8) {
        g.two_messages()
    } else {
        g.quant(3)
    };
    let all = g.rng.gen_bool(2, 3);
    F::Quant(all, vec![("v".to_string(), Ty::Node)], b(body))
}

fn b(f: F) -> Box<F> {
    Box::new(f)
}

fn op(o: &'static str, x: F, y: F) -> F {
    F::Op(o, b(x), b(y))
}

impl Gen<'_> {
    fn pick<T: Copy>(&mut self, from: &[T]) -> T {
        from[self.rng.gen_range(from.len())]
    }

    fn var(&mut self, ty: Ty) -> Option<F> {
        let all: Vec<&String> = (self.vars.iter())
            .filter(|(_, t)| *t == ty)
            .map(|(v, _)| v)
            .collect();
        (!all.is_empty()).then(|| F::Var(all[self.rng.gen_range(all.len())].clone()))
    }

    fn quant(&mut self, depth: usize) -> F {
        let before = self.vars.len();
        let all = self.rng.gen_bool(2, 3);
        let mut vars = Vec::new();
        let mut limits = Vec::new();
        for _ in 0..=self.rng.gen_range(2) {
            let ty = self.pick(&[
                Ty::Node,
                Ty::Node,
                Ty::Node,
                Ty::Int,
                Ty::Int,
                Ty::Ask,
                Ty::Ask,
                Ty::Num,
                Ty::Tick,
                Ty::AnyMessage,
                Ty::Nodes,
                Ty::Main,
                Ty::Bool,
            ]);
            let numbers = (self.vars.iter()).filter(|(_, t)| *t == Ty::Int).count();
            if ty == Ty::Int && numbers == 2 {
                continue;
            }
            let name = format!("v{}", self.next);
            self.next += 1;
            if ty == Ty::Int {
                limits.push(self.limit(&name));
            }
            self.vars.push((name.clone(), ty));
            vars.push((name, ty));
        }
        if vars.is_empty() {
            return self.boolean(depth);
        }
        let mut body = self.boolean(depth - 1);
        for limit in limits.into_iter().rev() {
            body = match (all, self.rng.gen_range(4)) {
                (_, 3) => F::If(b(limit), b(body), b(F::Bool(all))),
                (true, 0) => op("||", F::Not(b(limit)), body),
                (true, _) => op("==>", limit, body),
                (false, 0) => F::Not(b(op("||", F::Not(b(limit)), F::Not(b(body))))),
                (false, _) => op("&&", limit, body),
            };
        }
        self.vars.truncate(before);
        F::Quant(all, vars, b(body))
    }

    /// Something about the elements of a collection.
    fn query(&mut self, gives: Gives, depth: usize) -> F {
        let before = self.vars.len();
        let mut ty = Ty::Int;
        let mut names = 1;
        let kinds = if gives == Gives::List { 3 } else { 8 };
        let over = match self.rng.gen_range(kinds) {
            0 => vec![F::Int(self.rng.gen_range(3) as i64 - 1), self.int(1)],
            1 | 2 => vec![self.list(depth.min(1))],
            3 => vec![self.set(depth.min(1))],
            4 => vec![self.numbers()],
            5 => {
                names = 1 + self.rng.gen_range(2);
                vec![F::Field(b(self.node(0)), "ms")]
            }
            _ => {
                ty = Ty::Node;
                vec![F::Field(b(self.node(0)), "s")]
            }
        };
        let mut vars = Vec::new();
        for _ in 0..names {
            let name = format!("v{}", self.next);
            self.next += 1;
            self.vars.push((name.clone(), ty));
            vars.push(name);
        }
        let less = depth.saturating_sub(1);
        let (cond, body) = match gives {
            Gives::All | Gives::Any => (None, self.boolean(less)),
            Gives::List | Gives::Set => (
                self.rng.gen_bool(1, 2).then(|| self.boolean(0)),
                self.int(less),
            ),
        };
        self.vars.truncate(before);
        F::Query(Box::new(Query {
            gives,
            vars,
            over,
            cond,
            body,
        }))
    }

    /// `exists (x in s) :: x == v`, or a similar way to say that `v` is one of the elements.
    fn is_an_element(&mut self, v: &str) -> F {
        let x = format!("v{}", self.next);
        self.next += 1;
        let element = match self.rng.gen_range(2) {
            0 => F::Var(x.clone()),
            _ => op("-", F::Var(x.clone()), F::Int(1)),
        };
        let over = match self.rng.gen_range(3) {
            0 => vec![F::Int(0), F::Spec("W", "limit")],
            _ => vec![self.numbers()],
        };
        let not = self.rng.gen_bool(1, 2);
        let same = op(
            if not { "!=" } else { "==" },
            element,
            F::Var(v.to_string()),
        );
        let found = F::Query(Box::new(Query {
            gives: if not { Gives::All } else { Gives::Any },
            vars: vec![x],
            over,
            cond: None,
            body: same,
        }));
        if not { F::Not(b(found)) } else { found }
    }

    /// What two messages of one event have to do with each other, which chance rarely finds.
    fn two_messages(&mut self) -> F {
        let ty = self.pick(&[Ty::Ask, Ty::Num, Ty::Tick, Ty::Tick]);
        let var = |name: &str| F::Var(name.to_string());
        let states = [F::Received as fn(_) -> _, F::Received, F::Inflight, F::Sent];
        let (x, y) = (self.pick(&states), self.pick(&states));
        let both = op("&&", x(b(var("m1"))), y(b(var("m2"))));
        let (x, y) = (var("m1"), var("m2"));
        let related = match self.rng.gen_range(4) {
            0 => op("==", x, y),
            1 => op("before", x, y),
            2 => op("==>", op("before", y.clone(), x), F::Received(b(y))),
            _ => op("==>", op("before", y.clone(), x), F::Inflight(b(y))),
        };
        let vars = vec![("m1".to_string(), ty), ("m2".to_string(), ty)];
        F::Quant(true, vars, b(op("==>", both, related)))
    }

    /// A condition that leaves few values for the number `v`.
    fn limit(&mut self, v: &str) -> F {
        let var = || F::Var(v.to_string());
        let kind = if self.var(Ty::Node).is_some() {
            self.rng.gen_range(22)
        } else {
            self.rng.gen_range(4)
        };
        match kind {
            0 => {
                let low = F::Int(self.rng.gen_range(3) as i64 - 1);
                let high = self.int(1);
                op("&&", op("<=", low, var()), op("<", var(), high))
            }
            1 => {
                let x = self.int(1);
                op("==", var(), x)
            }
            2 => {
                let (x, y) = (self.int(1), self.int(1));
                op(
                    "||",
                    op("==", x, var()),
                    op(
                        "&&",
                        op(">=", var(), y.clone()),
                        op(">", op("+", y, F::Int(2)), var()),
                    ),
                )
            }
            3 => {
                let e = format!("v{}", self.next);
                self.next += 1;
                let sent = F::Var(e.clone());
                let same = op("==", F::Num(b(sent.clone())), var());
                let state = self.pick(&[F::Sent as fn(_) -> _, F::Inflight, F::Received]);
                F::Quant(false, vec![(e, Ty::Num)], b(op("&&", state(b(sent)), same)))
            }
            4 => {
                let n = self.node(0);
                let size = F::Size(b(F::Field(b(n), "xs")));
                op(
                    "&&",
                    op(">=", var(), F::Int(0)),
                    F::Not(b(op(">=", var(), size))),
                )
            }
            5 => op("in", var(), F::Field(b(self.node(0)), "xs")),
            6 => op("in", var(), F::Field(b(self.node(0)), "ms")),
            7 => op("in", var(), F::Keys(b(F::Field(b(self.node(0)), "ms")))),
            8 => op("in", var(), F::Values(b(F::Field(b(self.node(0)), "ms")))),
            9 => F::Call("small", vec![var(), self.node(0)]),
            10 => {
                let ms = F::Field(b(self.node(0)), "ms");
                op("in", var(), F::Method("keys", b(ms), Vec::new()))
            }
            11 => {
                let field = self.pick(&["xs", "ms"]);
                let all = F::Field(b(self.node(0)), field);
                F::Method("contains", b(all), vec![var()])
            }
            12 => {
                let parts = vec![self.int(1), self.int(0)];
                let all = [F::List as fn(_) -> _, F::Set][self.rng.gen_range(2)];
                op("in", var(), all(parts))
            }
            13 => F::Call("listed", vec![var(), self.node(0)]),
            14 => op("in", var(), F::Const("FEW")),
            15 => {
                let (x, y) = match self.rng.gen_range(3) {
                    0 => (self.set(1), self.set(0)),
                    _ => (self.list(1), self.list(0)),
                };
                op("in", var(), F::If(b(self.boolean(0)), b(x), b(y)))
            }
            16 => {
                let c = self.boolean(0);
                let (x, y) = (self.limit(v), self.limit(v));
                F::If(b(c), b(x), b(y))
            }
            18 => self.is_an_element(v),
            19 => {
                let gives = self.pick(&[Gives::List, Gives::Set]);
                op("in", var(), self.query(gives, 1))
            }
            17 => {
                // The condition is a limit as well.
                let (c, x, y) = (self.numbers(), self.boolean(0), self.int(1));
                F::If(b(op("in", var(), c)), b(x), b(op("==", var(), y)))
            }
            _ => {
                let x = self.boolean(0);
                let (a, c) = (F::Field(b(self.node(0)), "xs"), F::Int(1));
                op("&&", x, op("||", op("in", var(), a), op("==", var(), c)))
            }
        }
    }

    /// A collection of numbers.
    fn numbers(&mut self) -> F {
        match self.rng.gen_range(5) {
            0 => F::Const("FEW"),
            1 => F::Keys(b(F::Field(b(self.node(0)), "ms"))),
            2 => self.list(1),
            3 => self.set(1),
            _ => F::Field(b(self.node(0)), "xs"),
        }
    }

    /// A sequence of numbers. It has no value if a part is asked for that does not exist.
    fn list(&mut self, depth: usize) -> F {
        match self.rng.gen_range(7) {
            6 if depth > 0 => self.query(Gives::List, depth - 1),
            0 if depth > 0 => {
                let (x, y) = (self.list(depth - 1), self.list(depth - 1));
                op("+", x, y)
            }
            1 if depth > 0 => {
                let of = self.list(depth - 1);
                let end = match self.rng.gen_range(2) {
                    0 => F::Size(b(of.clone())),
                    _ => self.int(0),
                };
                F::Method(
                    "slice",
                    b(of),
                    vec![F::Int(self.rng.gen_range(2) as i64), end],
                )
            }
            2 => F::List((0..=self.rng.gen_range(2)).map(|_| self.int(0)).collect()),
            3 => F::Const("FEW"),
            _ => F::Field(b(self.node(0)), "xs"),
        }
    }

    /// A set of numbers.
    fn set(&mut self, depth: usize) -> F {
        match self.rng.gen_range(6) {
            5 if depth > 0 => self.query(Gives::Set, depth - 1),
            0 | 1 if depth > 0 => {
                let name = self.pick(&["union", "intersect", "difference"]);
                let (x, y) = (self.set(depth - 1), self.set(depth - 1));
                F::Method(name, b(x), vec![y])
            }
            2 => F::Set((0..=self.rng.gen_range(2)).map(|_| self.int(0)).collect()),
            _ => F::Method("keys", b(F::Field(b(self.node(0)), "ms")), Vec::new()),
        }
    }

    /// An `option[int]`, but never just `none`, which says nothing about its type.
    fn option(&mut self, depth: usize) -> F {
        let n = self.node(0);
        match self.rng.gen_range(6) {
            0 | 1 => F::Method("get", b(F::Field(b(n), "ms")), vec![self.int(0)]),
            2 => F::Method("indexOf", b(self.list(depth)), vec![self.int(0)]),
            3 if depth > 0 => {
                let (x, c) = (self.option(depth - 1), self.boolean(0));
                match self.rng.gen_range(3) {
                    0 => F::If(b(c), b(x), b(F::Nothing)),
                    1 => F::If(b(c), b(F::Nothing), b(x)),
                    _ => F::If(b(c), b(x), b(self.int(0))),
                }
            }
            _ => F::Field(b(n), "o"),
        }
    }

    fn pair(&mut self, depth: usize) -> F {
        if depth > 0 {
            match self.rng.gen_range(3) {
                0 => {
                    let field = self.pick(&["n", "up"]);
                    let (of, x) = (self.pair(depth - 1), self.int(depth - 1));
                    return F::With(b(of), field, b(x));
                }
                1 => {
                    let (x, y) = (self.pair(depth - 1), self.pair(depth - 1));
                    return F::If(b(self.boolean(0)), b(x), b(y));
                }
                _ => {}
            }
        }
        match self.rng.gen_range(5) {
            0 => F::Const("BASE"),
            1 => F::Const("RAISED"),
            2 => F::Pair(b(self.int(0)), b(self.int(0))),
            _ => F::Field(b(self.node(0)), "r"),
        }
    }

    /// The payload of an `eAsk`, perhaps with changes.
    fn ask(&mut self) -> Option<F> {
        let e = F::WholeAsk(b(self.var(Ty::Ask)?));
        Some(match self.rng.gen_range(3) {
            0 => e,
            1 => F::With(b(e), "n", b(self.int(0))),
            _ => F::With(b(e), "who", b(self.node(0))),
        })
    }

    fn int(&mut self, depth: usize) -> F {
        let n = self.var(Ty::Node);
        for _ in 0..4 {
            let found = match self.rng.gen_range(21) {
                0 => Some(F::Int(self.rng.gen_range(4) as i64)),
                1 | 2 => self.var(Ty::Int),
                3 | 4 => n.clone().map(|n| F::Field(b(n), "x")),
                5 => self.var(Ty::Ask).map(|e| F::Ask(b(e), "n")),
                6 => self.var(Ty::Num).map(|e| F::Num(b(e))),
                7 => Some(F::Spec("W", "total")),
                11 => {
                    let (spec, field) = self.pick(&[
                        ("W", "limit"),
                        ("W", "total"),
                        ("C", "every"),
                        ("C", "ticks"),
                    ]);
                    Some(F::Spec(spec, field))
                }
                12 => n.clone().map(|n| F::Field(b(n), "k")),
                13 if depth > 0 => self.method(depth - 1),
                14 => Some(F::Const("LIMIT")),
                15 => {
                    let field = self.pick(&["n", "up"]);
                    Some(F::Part(b(self.pair(depth)), field))
                }
                16 => self.ask().map(|e| F::Part(b(e), "n")),
                18 if depth > 0 => {
                    let (x, other) = (self.option(depth - 1), self.int(depth - 1));
                    Some(F::Method("getOr", b(x), vec![other]))
                }
                19 if depth > 0 => Some(match self.rng.gen_range(3) {
                    0 => F::Library("abs", vec![self.int(depth - 1)]),
                    1 => F::Library("min", vec![self.int(0), self.int(0), self.int(0)]),
                    _ => F::Library("max", vec![self.int(0), self.int(depth - 1)]),
                }),
                20 => {
                    let of = match self.rng.gen_range(2) {
                        0 => self.list(depth.min(1)),
                        _ => self.set(depth.min(1)),
                    };
                    let name = self.pick(&["sum", "size"]);
                    Some(F::Method(name, b(of), Vec::new()))
                }
                17 if depth > 0 => {
                    let (x, y) = (self.int(depth - 1), self.int(depth - 1));
                    Some(F::If(b(self.boolean(0)), b(x), b(y)))
                }
                8 => {
                    let field = self.pick(&["xs", "ms", "s"]);
                    (n.clone()).map(|n| F::Size(b(F::Field(b(n), field))))
                }
                9 if depth > 0 => {
                    let field = self.pick(&["xs", "ms"]);
                    let at = self.int(depth - 1);
                    (n.clone()).map(|n| F::At(b(F::Field(b(n), field)), b(at)))
                }
                10 if depth > 0 => {
                    let o = self.pick(&["+", "-", "+", "-", "/", "%"]);
                    let (x, y) = (self.int(depth - 1), self.int(depth - 1));
                    Some(match self.rng.gen_range(6) {
                        0 => F::Neg(b(x)),
                        _ => op(o, x, y),
                    })
                }
                _ => None,
            };
            if let Some(found) = found {
                return found;
            }
        }
        F::Int(1)
    }

    /// A number out of a collection.
    fn method(&mut self, depth: usize) -> Option<F> {
        let of = |n: F, field| b(F::Field(b(n), field));
        let list = |g: &mut Self| {
            let parts = (0..=g.rng.gen_range(2)).map(|_| g.int(depth)).collect();
            b(F::List(parts))
        };
        let n = self.var(Ty::Node)?;
        let map = |g: &mut Self, n: F| {
            // The compiler rejects two equal keys that are constants.
            let mut parts = vec![g.int(depth), g.int(depth)];
            if g.rng.gen_bool(1, 2) {
                parts.extend([*of(n, "x"), g.int(depth)]);
            }
            b(F::Map(parts))
        };
        Some(match self.rng.gen_range(8) {
            0 | 1 => F::Method("get", of(n, "ms"), vec![self.int(depth), self.int(depth)]),
            2 => F::Method("last", of(n, "xs"), Vec::new()),
            3 => F::Method("first", of(n, "xs"), Vec::new()),
            4 => F::Method("last", list(self), Vec::new()),
            5 => F::At(list(self), b(self.int(depth))),
            6 => F::At(map(self, n), b(self.int(depth))),
            _ => F::Size(b(F::Method("keys", map(self, n), Vec::new()))),
        })
    }

    fn node(&mut self, depth: usize) -> F {
        let n = self.var(Ty::Node);
        match self.rng.gen_range(8) {
            6 if depth > 0 => {
                let (x, y) = (self.node(depth - 1), self.node(depth - 1));
                let same = op("==", F::Field(b(self.node(0)), "peer"), F::NoNode);
                F::If(b(same), b(x), b(y))
            }
            7 => match self.ask() {
                Some(e) => F::Part(b(e), "who"),
                None => n.unwrap_or(F::NoNode),
            },
            0 if depth > 0 => {
                let n = self.node(depth - 1);
                F::Field(b(n), "peer")
            }
            1 => match self.var(Ty::Ask) {
                Some(e) => F::Ask(b(e), "who"),
                None => n.unwrap_or(F::NoNode),
            },
            _ => n.unwrap_or(F::NoNode),
        }
    }

    fn message(&mut self) -> Option<F> {
        let start = self.rng.gen_range(4);
        let all = [Ty::Ask, Ty::Num, Ty::Tick, Ty::AnyMessage];
        (0..4).find_map(|i| self.var(all[(start + i) % 4]))
    }

    fn boolean(&mut self, depth: usize) -> F {
        if depth > 0 {
            match self.rng.gen_range(12) {
                10 | 11 => {
                    let gives = self.pick(&[Gives::All, Gives::Any]);
                    return self.query(gives, depth);
                }
                9 => {
                    let (x, y) = (self.boolean(depth - 1), self.boolean(depth - 1));
                    return F::If(b(self.boolean(depth - 1)), b(x), b(y));
                }
                0 => return self.quant(depth),
                1 => return F::Not(b(self.boolean(depth - 1))),
                2 | 3 => {
                    let (x, y) = (self.boolean(depth - 1), self.boolean(depth - 1));
                    return op("&&", x, y);
                }
                4 | 5 => {
                    let (x, y) = (self.boolean(depth - 1), self.boolean(depth - 1));
                    return op("==>", x, y);
                }
                6 => {
                    let o = self.pick(&["||", "||", "<==>"]);
                    let (x, y) = (self.boolean(depth - 1), self.boolean(depth - 1));
                    return op(o, x, y);
                }
                _ => {}
            }
        }
        let n = self.var(Ty::Node);
        for _ in 0..6 {
            let found = match self.rng.gen_range(29) {
                19 => {
                    let same = self.pick(&["==", "!="]);
                    let (x, y) = (self.pair(2), self.pair(1));
                    Some(op(same, x, y))
                }
                20 => {
                    let (x, y) = ([self.int(0), self.int(0)], [self.int(0), self.int(0)]);
                    let [first, second] = &x;
                    let x = match self.rng.gen_range(2) {
                        0 => F::Text(x.to_vec()),
                        _ => {
                            let bar = F::Text(vec![second.clone()]);
                            op("+", F::Text(vec![first.clone()]), op("+", F::Bar, bar))
                        }
                    };
                    Some(op("==", x, F::Text(y.to_vec())))
                }
                22 | 23 => {
                    let same = self.pick(&["==", "!="]);
                    let x = self.option(1);
                    let y = match self.rng.gen_range(3) {
                        0 => F::Nothing,
                        1 => self.int(0),
                        _ => self.option(0),
                    };
                    Some(match self.rng.gen_range(2) {
                        0 => op(same, x, y),
                        _ => op(same, y, x),
                    })
                }
                24 => {
                    let same = self.pick(&["==", "!="]);
                    let (x, y) = (self.list(2), self.list(1));
                    Some(op(same, x, y))
                }
                25 => {
                    let same = self.pick(&["==", "!="]);
                    let (x, y) = (self.set(2), self.set(1));
                    Some(op(same, x, y))
                }
                26 => {
                    let (x, y) = (self.set(1), self.set(1));
                    Some(F::Method("isSubsetOf", b(x), vec![y]))
                }
                27 => {
                    // Sets of machines.
                    let name = self.pick(&["union", "intersect", "difference"]);
                    let (x, y) = (self.node(0), self.node(0));
                    let [x, y] = [x, y].map(|n| F::Field(b(n), "s"));
                    let both = F::Method(name, b(x.clone()), vec![y.clone()]);
                    Some(match self.rng.gen_range(3) {
                        0 => F::Method("isSubsetOf", b(x), vec![y]),
                        1 => op("in", self.node(0), both),
                        _ => op("==", both, x),
                    })
                }
                21 => {
                    let (x, all) = (self.int(0), self.numbers());
                    Some(op("!in", x, all))
                }
                0..=2 => {
                    let o = self.pick(&["<", "<=", ">", ">=", "==", "!="]);
                    let (x, y) = (self.int(1), self.int(1));
                    Some(op(o, x, y))
                }
                3 => {
                    let o = self.pick(&["==", "!="]);
                    let (x, y) = (self.node(1), self.node(1));
                    Some(op(o, x, y))
                }
                4 => n.clone().map(|n| F::Field(b(n), "b")),
                5 => {
                    // The guard of a field that may have no value.
                    let same = self.pick(&["==", "!="]);
                    (n.clone()).map(|n| op(same, F::Field(b(n), "peer"), F::NoNode))
                }
                6 => {
                    let state = self.pick(&["S0", "S1"]);
                    n.clone().map(|n| F::InState(b(n), state))
                }
                7 => {
                    let (x, y) = (self.node(1), self.node(0));
                    Some(op("in", x, F::Field(b(y), "s")))
                }
                8 | 9 => {
                    let state =
                        self.pick(&[F::Sent as fn(_) -> _, F::Inflight, F::Received, F::Received]);
                    self.message().map(|e| state(b(e)))
                }
                10 => {
                    let node = self.node(0);
                    let end = self.pick(&[F::Targets as fn(_, _) -> _, F::SentBy]);
                    self.message().map(|e| end(b(e), b(node)))
                }
                11 | 12 => {
                    let ty = self.pick(&[Ty::Ask, Ty::Num, Ty::Tick, Ty::AnyMessage]);
                    let o = self.pick(&["before", "before", "==", "!="]);
                    let other = if o == "before" {
                        self.message()
                    } else {
                        self.var(ty)
                    };
                    match (self.var(ty), other) {
                        (Some(x), Some(y)) => Some(op(o, x, y)),
                        _ => None,
                    }
                }
                13 => {
                    let event = self.pick(&["eAsk", "eNum", "eTick"]);
                    self.var(Ty::AnyMessage).map(|e| F::IsEvent(b(e), event))
                }
                14 => match self.var(Ty::Nodes) {
                    Some(q) if self.rng.gen_bool(1, 2) => Some(op("in", self.node(0), q)),
                    Some(q) => Some(F::Call("most", vec![q])),
                    None => None,
                },
                15 => Some(match self.rng.gen_range(3) {
                    0 => F::SpecHigh,
                    1 => F::Bool(self.rng.gen_bool(1, 2)),
                    _ => self.var(Ty::Bool).unwrap_or(F::SpecHigh),
                }),
                16 => match self.rng.gen_range(3) {
                    0 => self.var(Ty::Ask).map(|e| F::Call("done", vec![e])),
                    1 => Some(F::Call("knows", vec![self.node(0), self.node(0)])),
                    _ => {
                        let k = F::Int(self.rng.gen_range(3) as i64);
                        Some(F::Call("near", vec![self.node(0), self.node(0), k]))
                    }
                },
                17 => {
                    let at = F::Int(self.rng.gen_range(3) as i64);
                    let main = match self.var(Ty::Main) {
                        Some(main) => Some(main),
                        None => n.clone().map(|n| F::Field(b(n), "boss")),
                    };
                    let n = self.node(0);
                    main.map(|m| op("==", F::At(b(F::Field(b(m), "ns")), b(at)), n))
                }
                18 => {
                    let nodes = F::Set(vec![self.node(0), self.node(1)]);
                    let same = F::Field(b(self.node(0)), "s");
                    Some(match self.rng.gen_range(3) {
                        0 => op("==", same, nodes),
                        1 => F::Method("contains", b(same), vec![self.node(1)]),
                        _ => F::Method("contains", b(nodes), vec![self.node(1)]),
                    })
                }
                _ => {
                    // The parts call functions, so this becomes one operation.
                    let call = F::Call("knows", vec![self.node(0), self.node(0)]);
                    let size = F::Call("small", vec![self.int(0), self.node(0)]);
                    Some(F::Method("contains", b(F::List(vec![call])), vec![size]))
                }
            };
            if let Some(found) = found {
                return found;
            }
        }
        F::Bool(true)
    }
}

// ============================================================================
// The simple evaluator
// ============================================================================

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum V {
    Null,
    Bool(bool),
    Int(i64),
    Machine(u32),
    List(Vec<V>),
    Set(BTreeSet<V>),
    Map(BTreeMap<V, V>),
    /// The first part is called `n`.
    Pair(Box<[V; 2]>),
    Text(String),
    /// Position among all messages.
    Message(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    Waits,
    Taken,
    Lost,
}

#[derive(Clone, Debug)]
struct Sent {
    sender: u32,
    event: String,
    text: String,
    numbers: Vec<i64>,
    target: u32,
    place: Place,
}

/// All messages of a run, in the order in which they were sent.
#[derive(Clone, Debug, Default)]
pub struct Messages {
    all: Vec<Sent>,
    halted: BTreeSet<u32>,
}

impl Messages {
    /// Adds what happened in one step. `equal_ones_before` counts the messages in the buffer that
    /// are equal to the one that the step takes and were sent before it.
    pub fn add(&mut self, events: &[TraceEvent], equal_ones_before: usize) {
        for event in events {
            match &event.kind {
                TraceEventKind::SendEvent {
                    sender,
                    target,
                    event_name,
                    payload,
                    ..
                } => self.all.push(Sent {
                    sender: sender.0,
                    event: event_name.clone(),
                    text: payload.clone(),
                    numbers: (payload.split(|c: char| !c.is_ascii_digit() && c != '-'))
                        .filter_map(|word| word.parse().ok())
                        .collect(),
                    target: target.0,
                    place: if self.halted.contains(&target.0) {
                        Place::Lost
                    } else {
                        Place::Waits
                    },
                }),
                TraceEventKind::DequeueEvent {
                    machine_id,
                    sender: Some(sender),
                    event_name,
                    payload,
                    ..
                } => {
                    let taken = (self.all.iter_mut())
                        .filter(|m| {
                            m.place == Place::Waits
                                && (m.sender, m.target) == (sender.0, machine_id.0)
                                && &m.event == event_name
                                && &m.text == payload
                        })
                        .nth(equal_ones_before)
                        .expect("a message that is taken was sent");
                    taken.place = Place::Taken;
                }
                TraceEventKind::Halt { machine_id, .. } => {
                    self.halted.insert(machine_id.0);
                    for m in &mut self.all {
                        if m.target == machine_id.0 && m.place == Place::Waits {
                            m.place = Place::Lost;
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

/// See [`Messages::add`]. A buffer keeps equal messages of one sender in the order of their `send`.
pub fn equal_ones_before(rt: &Runtime, action: StepAction) -> usize {
    let StepAction::Deliver { actor, queue_index } = action else {
        return 0;
    };
    let taker = rt.machines().iter().find(|m| m.id == actor).unwrap();
    let taken = &taker.queue[queue_index];
    (taker.queue.iter().take(queue_index))
        .filter(|m| *m == taken)
        .count()
}

/// Whether invariants have to hold in this state.
pub fn is_between_handlers(rt: &Runtime) -> bool {
    !rt.in_setup()
        && (rt.machines().iter()).all(|m| {
            matches!(
                m.stage,
                MachineStage::Idle
                    | MachineStage::PendingEntry { .. }
                    | MachineStage::WaitingReceive { .. }
            )
        })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Truth {
    True,
    False,
    /// Some part has no value.
    Error,
    /// A number was outside of the window.
    Unknown,
}

/// After so many values the evaluation of a formula is given up.
const VALUES_TO_TRY: usize = 20_000;

pub struct Oracle<'a> {
    machines: Vec<Node>,
    messages: &'a Messages,
    specs: Vec<Node>,
    /// Which one of `specs` stands for `W`, and which one for `C`.
    chosen: [usize; 2],
    pures: Vec<Pure>,
    /// How many values may still be tried.
    left: usize,
    tried: usize,
}

struct Node {
    id: u32,
    kind: String,
    state: String,
    fields: BTreeMap<String, V>,
}

type Env = Vec<(String, V)>;

fn value(v: &Value) -> V {
    match v {
        Value::Null => V::Null,
        Value::Bool(x) => V::Bool(*x),
        Value::Int(x) => V::Int(*x),
        Value::Machine(id) => V::Machine(id.0),
        Value::Seq(vs) => V::List(vs.iter().map(value).collect()),
        Value::Set(vs) => V::Set(vs.iter().map(value).collect()),
        Value::Map(vs) => V::Map(vs.iter().map(|(k, v)| (value(k), value(v))).collect()),
        Value::NamedTuple(parts) if parts.1.len() == 2 => {
            V::Pair(Box::new([value(&parts.1[0]), value(&parts.1[1])]))
        }
        other => panic!("the models have no such value: {other:?}"),
    }
}

fn number(v: &V) -> i64 {
    match v {
        V::Int(x) => *x,
        other => panic!("not a number: {other:?}"),
    }
}

/// The result of a calculation. The next numbers on either side must be in the window, too.
fn in_window(result: i64) -> Result<V, Truth> {
    let inside = WINDOW.contains(&(result - 3)) && WINDOW.contains(&(result + 3));
    inside.then_some(V::Int(result)).ok_or(Truth::Unknown)
}

impl<'a> Oracle<'a> {
    pub fn new(rt: &Runtime, messages: &'a Messages) -> Self {
        let code = rt.code();
        let node = |id: u32, kind: u32, state: u32, fields: &[Value]| {
            let machine = &code.machines[kind as usize];
            Node {
                id,
                kind: machine.name.to_string(),
                state: machine.states[state as usize].name.to_string(),
                fields: (machine.fields.iter().zip(fields))
                    .map(|(f, v)| (f.name.to_string(), value(v)))
                    .collect(),
            }
        };
        Self {
            machines: (rt.machines().iter())
                .map(|m| node(m.id.0, m.machine_id, m.state, &m.fields))
                .collect(),
            messages,
            specs: (rt.monitors().iter())
                .map(|m| node(m.id.0, m.machine_id, m.state, &m.fields))
                .collect(),
            chosen: [0, 0],
            pures: pures(),
            left: 0,
            tried: 0,
        }
    }

    /// The result for each `W` together with each `C`, up to the first one that is unknown.
    fn evaluate_for_each(&mut self, f: &F) -> Vec<Truth> {
        let copies = |of: &str| -> Vec<usize> {
            (0..self.specs.len())
                .filter(|&i| self.specs[i].kind == of)
                .collect()
        };
        let mut results = Vec::new();
        self.tried = 0;
        let (ws, cs) = (copies("W"), copies("C"));
        for w in ws {
            for &c in &cs {
                self.chosen = [w, c];
                results.push(self.evaluate_for_chosen(f));
                self.tried += VALUES_TO_TRY - self.left;
                if results.last() == Some(&Truth::Unknown) {
                    return results;
                }
            }
        }
        results
    }

    /// An invariant has to hold for each `W` together with each `C`. If it does not, the result is
    /// that for the first two for which it does not.
    pub fn evaluate(&mut self, f: &F) -> Truth {
        self.evaluate_both_ways(f).0
    }

    /// The result of `f` as an invariant, and whether it is true for some `W` together with some
    /// `C`, which is enough for a `reachable`.
    pub fn evaluate_both_ways(&mut self, f: &F) -> (Truth, bool) {
        let results = self.evaluate_for_each(f);
        let some = results.contains(&Truth::True);
        let not_true = results.iter().find(|r| **r != Truth::True);
        let all = if results.contains(&Truth::Unknown) {
            Truth::Unknown
        } else {
            not_true.copied().unwrap_or(Truth::True)
        };
        (all, some)
    }

    fn spec(&self, name: &str) -> &Node {
        &self.specs[self.chosen[usize::from(name == "C")]]
    }

    fn evaluate_for_chosen(&mut self, f: &F) -> Truth {
        self.left = VALUES_TO_TRY;
        match self.value(f, &mut Vec::new()) {
            Ok(V::Bool(true)) => Truth::True,
            Ok(V::Bool(false)) => Truth::False,
            Ok(other) => panic!("a formula has the value {other:?}"),
            Err(truth) => truth,
        }
    }

    /// How many values the last evaluation tried.
    pub fn tried(&self) -> usize {
        self.tried
    }

    fn truth(&mut self, f: &F, env: &mut Env) -> Result<bool, Truth> {
        match self.value(f, env)? {
            V::Bool(x) => Ok(x),
            other => panic!("not a truth value: {other:?}"),
        }
    }

    fn int(&mut self, f: &F, env: &mut Env) -> Result<i64, Truth> {
        match self.value(f, env)? {
            V::Int(x) => Ok(x),
            other => panic!("not a number: {other:?}"),
        }
    }

    fn pair(&mut self, f: &F, env: &mut Env) -> Result<Box<[V; 2]>, Truth> {
        match self.value(f, env)? {
            V::Pair(parts) => Ok(parts),
            other => panic!("not a pair: {other:?}"),
        }
    }

    fn message(&mut self, f: &F, env: &mut Env) -> Result<&'a Sent, Truth> {
        match self.value(f, env)? {
            V::Message(at) => Ok(&self.messages.all[at]),
            other => panic!("not a message: {other:?}"),
        }
    }

    fn values_of(&self, ty: Ty, skip: &BTreeSet<u32>) -> Vec<V> {
        let messages = |event: Option<&str>| {
            (self.messages.all.iter().enumerate())
                .filter(|(_, m)| event.is_none_or(|e| m.event == e))
                .map(|(at, _)| V::Message(at))
                .collect()
        };
        let machines = |kind: &str| -> Vec<V> {
            (self.machines.iter())
                .filter(|m| m.kind == kind && !skip.contains(&m.id))
                .map(|m| V::Machine(m.id))
                .collect()
        };
        match ty {
            Ty::Int => WINDOW.map(V::Int).collect(),
            Ty::Bool => vec![V::Bool(false), V::Bool(true)],
            Ty::Node => machines("N"),
            Ty::Main => machines("Main"),
            Ty::Nodes => {
                let mut sets = vec![BTreeSet::new()];
                for m in machines("N") {
                    let mut with: Vec<BTreeSet<V>> = sets.clone();
                    for set in &mut with {
                        set.insert(m.clone());
                    }
                    sets.extend(with);
                }
                sets.into_iter().map(V::Set).collect()
            }
            Ty::Ask => messages(Some("eAsk")),
            Ty::Num => messages(Some("eNum")),
            Ty::Tick => messages(Some("eTick")),
            Ty::AnyMessage => messages(None),
        }
    }

    /// Whether `f` reads the field `peer` of the machine in variable `v`, other than to ask
    /// whether it has a value.
    fn reads_peer(&self, f: &F, v: &str) -> bool {
        let is_v = |f: &F| matches!(f, F::Var(name) if name == v);
        let of_v = |f: &F| matches!(f, F::Field(m, "peer") if is_v(m));
        match f {
            F::Op("==" | "!=", x, y) if of_v(x) && matches!(**y, F::NoNode) => false,
            F::Op("==" | "!=", x, y) if of_v(y) && matches!(**x, F::NoNode) => false,
            f if of_v(f) => true,
            F::Call(name, args) => {
                // `near` calls itself with other machines.
                let Pure { params, body, .. } =
                    (self.pures.iter()).find(|p| p.name == *name).unwrap();
                (args.iter().zip(params)).any(|(arg, (param, _))| {
                    self.reads_peer(arg, v)
                        || (is_v(arg) && *name != "near" && self.reads_peer(body, param))
                        || (is_v(arg) && *name == "near" && *param == "p_a")
                })
            }
            F::Field(x, _)
            | F::Ask(x, _)
            | F::Num(x)
            | F::InState(x, _)
            | F::IsEvent(x, _)
            | F::Not(x)
            | F::Neg(x)
            | F::Size(x)
            | F::Keys(x)
            | F::Values(x)
            | F::Sent(x)
            | F::Inflight(x)
            | F::Received(x)
            | F::Quant(_, _, x) => self.reads_peer(x, v),
            F::Query(q) => q.parts().any(|x| self.reads_peer(x, v)),
            F::Op(_, x, y) | F::At(x, y) | F::Targets(x, y) | F::SentBy(x, y) => {
                self.reads_peer(x, v) || self.reads_peer(y, v)
            }
            F::Method(_, x, parts) => {
                self.reads_peer(x, v) || parts.iter().any(|x| self.reads_peer(x, v))
            }
            F::List(parts)
            | F::Set(parts)
            | F::Map(parts)
            | F::Text(parts)
            | F::Library(_, parts) => parts.iter().any(|x| self.reads_peer(x, v)),
            F::WholeAsk(x) | F::Part(x, _) => self.reads_peer(x, v),
            F::Pair(x, y) | F::With(x, _, y) => self.reads_peer(x, v) || self.reads_peer(y, v),
            F::If(c, x, y) => [c, x, y].into_iter().any(|x| self.reads_peer(x, v)),
            F::Int(_)
            | F::Bool(_)
            | F::Var(_)
            | F::NoNode
            | F::Nothing
            | F::Bar
            | F::Spec(..)
            | F::SpecHigh
            | F::Const(_) => false,
        }
    }

    fn all_values(
        &mut self,
        vars: &[(String, Ty)],
        body: &F,
        env: &mut Env,
        out: &mut Vec<Result<bool, Truth>>,
    ) {
        let Some(((v, ty), rest)) = vars.split_first() else {
            if self.left == 0 {
                out.push(Err(Truth::Unknown));
                return;
            }
            self.left -= 1;
            out.push(self.truth(body, env));
            return;
        };
        let mut skip = BTreeSet::new();
        if *ty == Ty::Node && self.reads_peer(body, v) {
            for m in &self.machines {
                if m.kind == "N" && m.fields["hasPeer"] == V::Bool(false) {
                    skip.insert(m.id);
                }
            }
        }
        for value in self.values_of(*ty, &skip) {
            env.push((v.clone(), value));
            self.all_values(rest, body, env, out);
            env.pop();
        }
    }

    fn values(&mut self, fs: &[F], env: &mut Env) -> Result<Vec<V>, Truth> {
        fs.iter().map(|f| self.value(f, env)).collect()
    }

    fn query(&mut self, q: &Query, env: &mut Env) -> Result<V, Truth> {
        let one = |x| vec![x];
        let elements: Vec<Vec<V>> = match self.values(&q.over, env)?.as_slice() {
            [V::Int(from), V::Int(to)] => (*from..*to).map(V::Int).map(one).collect(),
            [V::List(all)] => all.iter().cloned().map(one).collect(),
            [V::Set(all)] => all.iter().cloned().map(one).collect(),
            [V::Map(all)] => (all.iter().map(|(k, v)| vec![k.clone(), v.clone()])).collect(),
            other => panic!("no elements: {other:?}"),
        };
        let mut results = Vec::new();
        for element in elements {
            if self.left == 0 {
                return Err(Truth::Unknown);
            }
            self.left -= 1;
            let before = env.len();
            env.extend(q.vars.iter().cloned().zip(element));
            let included = match &q.cond {
                Some(cond) => self.truth(cond, env),
                None => Ok(true),
            };
            match included {
                Ok(true) => results.push(self.value(&q.body, env)),
                Ok(false) => {}
                Err(stop) => results.push(Err(stop)),
            }
            env.truncate(before);
        }
        if results.contains(&Err(Truth::Unknown)) {
            return Err(Truth::Unknown);
        }
        let results: Vec<V> = results.into_iter().collect::<Result<_, _>>()?;
        Ok(match q.gives {
            Gives::All => V::Bool(!results.contains(&V::Bool(false))),
            Gives::Any => V::Bool(results.contains(&V::Bool(true))),
            Gives::List => V::List(results),
            Gives::Set => V::Set(results.into_iter().collect()),
        })
    }

    fn value(&mut self, f: &F, env: &mut Env) -> Result<V, Truth> {
        Ok(match f {
            F::Int(i) => V::Int(*i),
            F::Bool(x) => V::Bool(*x),
            F::Var(v) => env
                .iter()
                .rev()
                .find(|(name, _)| name == v)
                .unwrap()
                .1
                .clone(),
            F::NoNode => V::Null,
            F::Field(m, field) => match self.value(m, env)? {
                V::Machine(id) => {
                    let m = self.machines.iter().find(|m| m.id == id).unwrap();
                    m.fields[*field].clone()
                }
                _ => return Err(Truth::Error),
            },
            F::Ask(m, "n") => V::Int(self.message(m, env)?.numbers[0]),
            F::Ask(m, _) => V::Machine(self.message(m, env)?.numbers[1] as u32),
            F::Num(m) => V::Int(self.message(m, env)?.numbers[0]),
            F::Spec(spec, field) => self.spec(spec).fields[*field].clone(),
            F::SpecHigh => V::Bool(self.spec("W").state == "High"),
            F::InState(m, state) => {
                let id = self.value(m, env)?;
                V::Bool((self.machines.iter()).any(|m| V::Machine(m.id) == id && m.state == *state))
            }
            F::IsEvent(m, event) => V::Bool(self.message(m, env)?.event == *event),
            F::Not(x) => V::Bool(!self.truth(x, env)?),
            F::Neg(x) => V::Int(-self.int(x, env)?),
            F::Op("&&", x, y) => V::Bool(self.truth(x, env)? && self.truth(y, env)?),
            F::Op("||", x, y) => V::Bool(self.truth(x, env)? || self.truth(y, env)?),
            F::Op("==>", x, y) => V::Bool(!self.truth(x, env)? || self.truth(y, env)?),
            F::Op(o, x, y) => {
                let (x, y) = (self.value(x, env)?, self.value(y, env)?);
                match (*o, x, y) {
                    ("==" | "<==>", x, y) => V::Bool(x == y),
                    ("!=", x, y) => V::Bool(x != y),
                    ("before", V::Message(x), V::Message(y)) => V::Bool(x < y),
                    ("in", x, V::List(all)) => V::Bool(all.contains(&x)),
                    ("in", x, V::Set(all)) => V::Bool(all.contains(&x)),
                    ("in", x, V::Map(all)) => V::Bool(all.contains_key(&x)),
                    ("!in", x, V::List(all)) => V::Bool(!all.contains(&x)),
                    ("!in", x, V::Set(all)) => V::Bool(!all.contains(&x)),
                    ("<", x, y) => V::Bool(x < y),
                    ("<=", x, y) => V::Bool(x <= y),
                    (">", x, y) => V::Bool(x > y),
                    (">=", x, y) => V::Bool(x >= y),
                    ("+", V::List(x), V::List(y)) => V::List([x, y].concat()),
                    ("+", V::Text(x), V::Text(y)) => V::Text(x + &y),
                    (o, V::Int(x), V::Int(y)) => {
                        let result = match o {
                            "+" => x + y,
                            "-" => x - y,
                            _ if y == 0 => return Err(Truth::Error),
                            "/" => x / y,
                            _ => x % y,
                        };
                        in_window(result)?
                    }
                    (o, x, y) => panic!("cannot calculate {x:?} {o} {y:?}"),
                }
            }
            F::Size(x) => V::Int(match self.value(x, env)? {
                V::List(all) => all.len(),
                V::Set(all) => all.len(),
                V::Map(all) => all.len(),
                other => panic!("no container: {other:?}"),
            } as i64),
            F::Keys(x) => match self.value(x, env)? {
                V::Map(all) => V::List(all.into_keys().collect()),
                other => panic!("no map: {other:?}"),
            },
            F::Values(x) => match self.value(x, env)? {
                V::Map(all) => V::List(all.into_values().collect()),
                other => panic!("no map: {other:?}"),
            },
            F::At(x, at) => {
                let (x, at) = (self.value(x, env)?, self.value(at, env)?);
                let found = match (x, &at) {
                    (V::List(all), V::Int(i)) => {
                        usize::try_from(*i).ok().and_then(|i| all.get(i).cloned())
                    }
                    (V::Map(all), at) => all.get(at).cloned(),
                    (x, at) => panic!("cannot index {x:?} with {at:?}"),
                };
                found.ok_or(Truth::Error)?
            }
            F::Method(name, of, args) => {
                let of = self.value(of, env)?;
                let args = self.values(args, env)?;
                match (*name, of, args.as_slice()) {
                    ("get", V::Map(all), [key, other]) => all.get(key).unwrap_or(other).clone(),
                    ("get", V::Map(all), [key]) => all.get(key).cloned().unwrap_or(V::Null),
                    ("getOr", V::Null, [other]) => other.clone(),
                    ("getOr", x, [_]) => x,
                    ("indexOf", V::List(all), [x]) => {
                        let at = all.iter().position(|y| y == x);
                        at.map_or(V::Null, |at| V::Int(at as i64))
                    }
                    ("slice", V::List(all), [V::Int(from), V::Int(to)]) => {
                        if *from < 0 || to < from || *to > all.len() as i64 {
                            return Err(Truth::Error);
                        }
                        V::List(all[*from as usize..*to as usize].to_vec())
                    }
                    ("size", V::List(all), []) => V::Int(all.len() as i64),
                    ("size", V::Set(all), []) => V::Int(all.len() as i64),
                    ("sum", V::List(all), []) => in_window(all.iter().map(number).sum())?,
                    ("sum", V::Set(all), []) => in_window(all.iter().map(number).sum())?,
                    ("union", V::Set(x), [V::Set(y)]) => V::Set(&x | y),
                    ("intersect", V::Set(x), [V::Set(y)]) => V::Set(&x & y),
                    ("difference", V::Set(x), [V::Set(y)]) => V::Set(&x - y),
                    ("isSubsetOf", V::Set(x), [V::Set(y)]) => V::Bool(x.is_subset(y)),
                    ("keys", V::Map(all), []) => V::Set(all.into_keys().collect()),
                    ("first", V::List(all), []) => all.first().cloned().ok_or(Truth::Error)?,
                    ("last", V::List(all), []) => all.last().cloned().ok_or(Truth::Error)?,
                    ("contains", V::List(all), [x]) => V::Bool(all.contains(x)),
                    ("contains", V::Set(all), [x]) => V::Bool(all.contains(x)),
                    ("contains", V::Map(all), [x]) => V::Bool(all.contains_key(x)),
                    (name, of, args) => panic!("cannot call {name} on {of:?} with {args:?}"),
                }
            }
            F::List(parts) => V::List(self.values(parts, env)?),
            F::Set(parts) => V::Set(self.values(parts, env)?.into_iter().collect()),
            F::Map(parts) => {
                let mut map = BTreeMap::new();
                for [key, value] in self.values(parts, env)?.as_chunks::<2>().0 {
                    if map.insert(key.clone(), value.clone()).is_some() {
                        return Err(Truth::Error);
                    }
                }
                V::Map(map)
            }
            F::Const("LIMIT") => V::Int(2),
            F::Const("FEW") => V::List(vec![V::Int(0), V::Int(2)]),
            F::Const("BASE") => V::Pair(Box::new([V::Int(2), V::Int(0)])),
            F::Const(_) => V::Pair(Box::new([V::Int(2), V::Int(3)])),
            F::Pair(n, up) => V::Pair(Box::new([self.value(n, env)?, self.value(up, env)?])),
            F::WholeAsk(m) => {
                let numbers = &self.message(m, env)?.numbers;
                V::Pair(Box::new([
                    V::Int(numbers[0]),
                    V::Machine(numbers[1] as u32),
                ]))
            }
            F::Part(of, field) => self.pair(of, env)?[usize::from(*field != "n")].clone(),
            F::With(of, field, x) => {
                let mut pair = self.pair(of, env)?;
                pair[usize::from(*field != "n")] = self.value(x, env)?;
                V::Pair(pair)
            }
            F::If(c, x, y) => {
                if self.truth(c, env)? {
                    self.value(x, env)?
                } else {
                    self.value(y, env)?
                }
            }
            F::Nothing => V::Null,
            F::Library(name, args) => {
                let mut all = Vec::new();
                for arg in args {
                    all.push(self.int(arg, env)?);
                }
                V::Int(match *name {
                    "abs" => all[0].abs(),
                    "min" => all.into_iter().min().unwrap(),
                    _ => all.into_iter().max().unwrap(),
                })
            }
            F::Bar => V::Text("|".to_string()),
            F::Text(parts) => {
                let mut texts = Vec::new();
                for part in parts {
                    texts.push(self.int(part, env)?.to_string());
                }
                V::Text(texts.join("|"))
            }
            F::Sent(m) => {
                self.message(m, env)?;
                V::Bool(true)
            }
            F::Inflight(m) => V::Bool(self.message(m, env)?.place == Place::Waits),
            F::Received(m) => V::Bool(self.message(m, env)?.place == Place::Taken),
            F::Targets(m, to) => {
                let target = self.message(m, env)?.target;
                V::Bool(V::Machine(target) == self.value(to, env)?)
            }
            F::SentBy(m, by) => {
                let sender = self.message(m, env)?.sender;
                V::Bool(V::Machine(sender) == self.value(by, env)?)
            }
            F::Call(name, args) => {
                let pure = self.pures.iter().find(|p| p.name == *name).unwrap();
                let (params, body) = (pure.params.clone(), pure.body.clone());
                let mut inner = Vec::new();
                for ((param, _), arg) in params.iter().zip(args) {
                    inner.push((param.to_string(), self.value(arg, env)?));
                }
                self.value(&body, &mut inner)?
            }
            F::Query(q) => self.query(q, env)?,
            F::Quant(all, vars, body) => {
                let mut results = Vec::new();
                self.all_values(vars, body, env, &mut results);
                if results.contains(&Err(Truth::Unknown)) {
                    return Err(Truth::Unknown);
                }
                let results: Vec<bool> = results.into_iter().collect::<Result<_, _>>()?;
                V::Bool(if *all {
                    results.iter().all(|x| *x)
                } else {
                    results.iter().any(|x| *x)
                })
            }
        })
    }
}
