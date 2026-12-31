#![forbid(unsafe_code)]
//! Random programs with a `queue`, `perSender` buffer or bag on every machine, and with actions,
//! compared with a second implementation of the rules (SEMANTICS 2, 3, 4 and 9.1).
//!
//! The explorer in this file shares nothing with `p-vm`: it keeps messages in order of arrival,
//! stops before every send, and applies no reduction. For each program it lists every sequence of
//! messages that the collector `C` can log. The VM must reach exactly those, and every search mode
//! must find a log that is possible and must not find one that is impossible.
//!
//! A second test does the same for workers that can be exchanged, so that `--scalarset` has
//! something to do. There the logs come from the VM without any reduction.

use std::collections::{BTreeSet, HashSet, VecDeque};
use std::fmt::Write as _;
use std::sync::Arc;

use p_checker::{BufferKind, BugCategory, ExplicitConfig, Verdict};
use p_ir::CoreProgram;
use p_test_harness::diff_rust::compile_p_to_core;
use p_test_harness::directives::EngineKind;
use p_test_harness::generator::{SplitMix64, fuzz_case_counts};
use p_test_harness::runner::run_explicit_engine_with;
use p_vm::code::Code;
use p_vm::codec::encode_state_key;
use p_vm::compile::compile_program;
use p_vm::runtime::{Runtime, RuntimeConfig};
use p_vm::{ForeignRegistry, Value, VmStepper};

const EVENTS: usize = 4;
/// Programs with more states than this are left out.
const MAX_STATES: usize = 5_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Num {
    Lit(i64),
    X,
}

/// At least two different machines.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Targets {
    /// In this order.
    Seq(Vec<usize>),
    /// In any order.
    Set(Vec<usize>),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Stmt {
    /// Machine 0 is the collector.
    Send(usize, usize, Num),
    SendAll(Targets, usize, Num),
    SendHalt(usize),
    Set(i64),
    Choose(Vec<Stmt>, Vec<Stmt>),
    Receive(usize),
    HaltSelf,
    /// At the end of a handler or action.
    Goto(usize),
}

#[derive(Clone, Debug)]
enum Handler {
    Ignore,
    Defer,
    Do(Vec<Stmt>),
    Goto(Vec<Stmt>),
}

/// Can happen while the worker has started fewer than [`Model::budget`] actions.
#[derive(Clone, Debug)]
struct Action {
    fair: bool,
    /// The value that `x` must have.
    x: Option<i64>,
    body: Vec<Stmt>,
}

#[derive(Clone, Debug)]
struct State {
    entry: Vec<Stmt>,
    on: Vec<Handler>,
    idle: Option<Vec<Stmt>>,
    actions: Vec<Action>,
}

#[derive(Clone, Debug)]
struct Model {
    default_buffer: BufferKind,
    collector: Option<BufferKind>,
    /// The declared buffer and the states `S0` and `S1` of each kind of worker.
    kinds: Vec<(Option<BufferKind>, Vec<State>)>,
    /// The kind of each worker. Worker `i` is machine `i + 1`.
    workers: Vec<usize>,
    budget: usize,
}

// ---- Generator ----

struct Gen {
    rng: SplitMix64,
    machines: usize,
    receive: bool,
    halt: bool,
    idle: bool,
    actions: bool,
    /// Every machine has idle handlers, and most messages come in pairs to machine 1. Then it
    /// shows whether a machine can be idle between two messages.
    focus: bool,
}

impl Gen {
    fn buffer(&mut self) -> Option<BufferKind> {
        match self.rng.gen_range(5) {
            0 => Some(BufferKind::Queue),
            1 => Some(BufferKind::PerSender),
            2 => Some(BufferKind::Bag),
            _ => None,
        }
    }

    fn targets(&mut self) -> Targets {
        let mut all: Vec<usize> = (0..self.machines).collect();
        for i in (1..all.len()).rev() {
            all.swap(i, self.rng.gen_range(i + 1));
        }
        all.truncate(2 + self.rng.gen_range(all.len() - 1));
        if self.rng.gen_bool(2, 3) {
            Targets::Set(all)
        } else {
            Targets::Seq(all)
        }
    }

    /// Up to two actions of a state, if the program has any.
    fn some_actions(&mut self, state: usize) -> Vec<Action> {
        let mut actions = Vec::new();
        for _ in 0..2 {
            if self.actions && self.rng.gen_bool(3, 5) {
                let fair = self.rng.gen_bool(1, 2);
                let x = (self.rng.gen_bool(1, 2)).then(|| self.rng.gen_range(2) as i64);
                let mut body = self.body(1, 0);
                if state == 0 && self.rng.gen_bool(1, 3) {
                    body.push(Stmt::Goto(1));
                }
                actions.push(Action { fair, x, body });
            }
        }
        actions
    }

    /// Statements that send only events after `event`, so that every run ends.
    fn body(&mut self, event: usize, depth: usize) -> Vec<Stmt> {
        let len = if self.focus {
            self.rng.gen_range(3)
        } else if self.actions {
            [0, 0, 1, 1, 2][self.rng.gen_range(5)]
        } else {
            [1, 2, 2, 3, 3][self.rng.gen_range(5)] - usize::from(depth > 0)
        };
        let mut out = Vec::new();
        for i in 0..len {
            let num = [Num::Lit(0), Num::Lit(1), Num::X][self.rng.gen_range(3)];
            // Where there are few statements, waiting for a message is more often one of them.
            let pick = if self.actions && self.rng.gen_bool(1, 6) {
                84
            } else {
                self.rng.gen_range(100)
            };
            match pick {
                0..70 if event < EVENTS && !self.focus && self.rng.gen_bool(1, 5) => {
                    let event = event + self.rng.gen_range(EVENTS - event);
                    out.push(Stmt::SendAll(self.targets(), event, num));
                }
                0..70 if event < EVENTS => {
                    let to = if self.focus {
                        usize::from(self.rng.gen_bool(2, 3))
                    } else if self.rng.gen_bool(1, 2) {
                        0
                    } else {
                        self.rng.gen_range(self.machines)
                    };
                    // Often two in a row, so that their order counts.
                    for _ in 0..1 + usize::from(self.focus || self.rng.gen_bool(1, 3)) {
                        let event = event + self.rng.gen_range(EVENTS - event);
                        out.push(Stmt::Send(to, event, num));
                    }
                }
                70..76 => out.push(Stmt::Set(self.rng.gen_range(3) as i64)),
                76..84 if depth < 1 => {
                    let one = self.body(event, depth + 1);
                    out.push(Stmt::Choose(one, self.body(event, depth + 1)));
                }
                84..90 if self.receive && depth == 0 => {
                    out.push(Stmt::Receive(self.rng.gen_range(EVENTS)));
                }
                90..95 if self.halt => {
                    out.push(Stmt::SendHalt(1 + self.rng.gen_range(self.machines - 1)));
                }
                95..100 if self.halt && depth == 0 && i + 1 == len => out.push(Stmt::HaltSelf),
                _ => {}
            }
        }
        out
    }
}

/// A random program. With `actions`, it has few messages and many actions.
fn generate(seed: u64, actions: bool) -> Model {
    let mut rng = SplitMix64::new(seed);
    let default_buffer = BufferKind::ALL[rng.gen_range(3)];
    // Worker 1 waits for a message that only an action of worker 2 sends.
    let awaits_action = actions && rng.gen_bool(1, 2);
    let kinds = if awaits_action {
        2
    } else {
        1 + rng.gen_range(2)
    };
    let mut workers: Vec<usize> = (0..kinds).collect();
    let focus = !actions && rng.gen_bool(1, 4);
    if kinds == 1 || !focus && !awaits_action && rng.gen_bool(1, 2) {
        workers.push(rng.gen_range(kinds));
    }
    let mut g = Gen {
        focus,
        machines: 1 + workers.len(),
        receive: !focus && !awaits_action && (actions || rng.gen_bool(2, 5)),
        halt: !focus && rng.gen_bool(2, 5),
        idle: focus || rng.gen_bool(1, 2),
        actions,
        rng,
    };
    let collector = g.buffer();
    let mut kinds: Vec<_> = (0..kinds)
        .map(|_| {
            let buffer = g.buffer();
            let states: Vec<_> = (0..2)
                .map(|state| State {
                    idle: (g.focus || g.idle && g.rng.gen_bool(1, 2)).then(|| g.body(2, 0)),
                    entry: {
                        let first = [0, 0, 1, 2][g.rng.gen_range(4)];
                        g.body(first, 0)
                    },
                    on: (0..EVENTS)
                        .map(|e| match g.rng.gen_range(20) {
                            0..3 => Handler::Ignore,
                            3..6 => Handler::Defer,
                            6..10 if state == 0 => Handler::Goto(g.body(e + 1, 0)),
                            _ => Handler::Do(g.body(e + 1, 0)),
                        })
                        .collect(),
                    actions: g.some_actions(state),
                })
                .collect();
            (buffer, states)
        })
        .collect();
    if awaits_action {
        let event = g.rng.gen_range(EVENTS);
        kinds[0].1[0].entry.insert(0, Stmt::Receive(event));
        let sender: &mut State = &mut kinds[1].1[0];
        sender.actions.truncate(1);
        sender.actions.push(Action {
            fair: g.rng.gen_bool(1, 2),
            x: None,
            body: vec![Stmt::Send(1, event, Num::Lit(1))],
        });
    }
    Model {
        default_buffer,
        collector,
        kinds,
        workers,
        budget: 1 + g.rng.gen_range(2),
    }
}

// ---- The program as P text ----

fn annotation(buffer: Option<BufferKind>) -> String {
    buffer.map_or(String::new(), |b| format!(" [buffer = {}]", b.name()))
}

fn text(body: &[Stmt]) -> String {
    let mut out = String::new();
    let text_of = |num: &Num| match num {
        Num::Lit(n) => n.to_string(),
        Num::X => "x".to_string(),
    };
    for stmt in body {
        let _ = match stmt {
            Stmt::Send(to, event, num) => {
                write!(out, "send peers[{to}], e{event}, {}; ", text_of(num))
            }
            Stmt::SendAll(targets, event, num) => {
                let (all, open, close) = match targets {
                    Targets::Seq(all) => (all, "[", "]"),
                    Targets::Set(all) => (all, "{", "}"),
                };
                let all: Vec<String> = all.iter().map(|to| format!("peers[{to}]")).collect();
                let all = all.join(", ");
                let num = text_of(num);
                write!(out, "send all {open}{all}{close}, e{event}, {num}; ")
            }
            Stmt::SendHalt(to) => write!(out, "send peers[{to}], halt; "),
            Stmt::Set(n) => write!(out, "x = {n}; "),
            Stmt::Choose(a, b) => write!(out, "if ($) {{ {}}} else {{ {}}} ", text(a), text(b)),
            Stmt::Receive(event) => {
                write!(out, "receive {{ case e{event}: (n: int) {{ x = n; }} }} ")
            }
            Stmt::HaltSelf => write!(out, "raise halt; "),
            Stmt::Goto(state) => write!(out, "goto S{state}; "),
        };
    }
    out
}

/// The program, in which the collector asserts that its log is never `forbidden`.
fn program(model: &Model, forbidden: Option<&[i64]>) -> String {
    let mut out = String::new();
    for e in 0..EVENTS {
        let _ = writeln!(out, "event e{e}: int;");
    }
    let _ = writeln!(out, "event eInit: seq[machine];");
    let _ = write!(
        out,
        "machine C{} {{\n  var log: seq[int];\n  start state S {{\n",
        annotation(model.collector)
    );
    let check = forbidden.map_or(String::new(), |log| {
        let mut same = format!("sizeof(log) == {}", log.len());
        for (i, n) in log.iter().enumerate() {
            let _ = write!(same, " && log[{i}] == {n}");
        }
        format!("assert !({same}), \"seen\"; ")
    });
    for e in 0..EVENTS {
        let _ = writeln!(
            out,
            "    on e{e} do (n: int) {{ log += (sizeof(log), {} + n); {check}}}",
            10 * e
        );
    }
    out.push_str("  }\n}\n");
    let all = "e0, e1, e2, e3";
    for (k, (buffer, states)) in model.kinds.iter().enumerate() {
        let _ = write!(
            out,
            "machine W{k}{} {{\n  var x: int;\n  var acted: int;\n  var peers: seq[machine];\n  start state Init {{\n    \
             defer {all};\n    on eInit do (p: seq[machine]) {{ peers = p; goto S0; }}\n  }}\n",
            annotation(*buffer)
        );
        for (s, state) in states.iter().enumerate() {
            let _ = writeln!(
                out,
                "  state S{s} {{\n    entry {{ {}}}",
                text(&state.entry)
            );
            for (e, handler) in state.on.iter().enumerate() {
                let _ = match handler {
                    Handler::Ignore => writeln!(out, "    ignore e{e};"),
                    Handler::Defer => writeln!(out, "    defer e{e};"),
                    Handler::Do(b) => {
                        writeln!(out, "    on e{e} do (n: int) {{ x = n; {}}}", text(b))
                    }
                    Handler::Goto(b) => writeln!(
                        out,
                        "    on e{e} do (n: int) {{ x = n; {}goto S1; }}",
                        text(b)
                    ),
                };
            }
            if let Some(body) = &state.idle {
                let _ = writeln!(out, "    on null do {{ {}goto S2; }}", text(body));
            }
            for (i, action) in state.actions.iter().enumerate() {
                let fair = if action.fair { "fair " } else { "" };
                let x = action.x.map_or(String::new(), |n| format!("x == {n} && "));
                let _ = writeln!(
                    out,
                    "    {fair}action a{i} when {x}acted < {} {{ acted = acted + 1; {}}}",
                    model.budget,
                    text(&action.body)
                );
            }
            out.push_str("  }\n");
        }
        let _ = writeln!(out, "  state S2 {{ ignore {all}; }}\n}}");
    }
    let mut boot = "peers += (0, new C()); ".to_string();
    for (i, kind) in model.workers.iter().enumerate() {
        let _ = write!(boot, "peers += ({}, new W{kind}()); ", i + 1);
    }
    for i in 1..=model.workers.len() {
        let _ = write!(boot, "send peers[{i}], eInit, peers; ");
    }
    let _ = writeln!(
        out,
        "machine Main {{ start state S {{ entry {{ var peers: seq[machine]; {boot}}} }} }}"
    );
    out
}

// ---- The second implementation of the rules ----

const HALT: usize = 100;
const INIT: usize = 101;
const MAIN: usize = 200;

#[derive(Clone, PartialEq, Eq, Hash)]
enum Doing {
    /// Has not entered its start state.
    New,
    Idle,
    /// Is before a send, or at the start of the handler for an empty buffer.
    Running(Vec<Stmt>),
    Receiving(usize, Vec<Stmt>),
    Halted,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct Worker {
    /// `None` is the start state, in which it waits for its peers.
    state: Option<usize>,
    x: i64,
    acted: usize,
    /// Event, payload and sender, in order of arrival.
    buffer: Vec<(usize, i64, usize)>,
    doing: Doing,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct World {
    /// How many workers have been told their peers.
    told: usize,
    log: Vec<i64>,
    inbox: Vec<(usize, i64, usize)>,
    workers: Vec<Worker>,
}

#[derive(Default)]
struct Behavior {
    logs: BTreeSet<Vec<i64>>,
    /// Some run ends with a machine stuck in `receive`.
    stuck: bool,
    /// Some action happens.
    acts: bool,
}

/// The messages that can be taken. Message `i` has to wait for an earlier message that can be
/// taken too, if the buffer keeps the two in order.
fn can_take(
    kind: BufferKind,
    buffer: &[(usize, i64, usize)],
    wanted: impl Fn(usize) -> bool,
) -> Vec<usize> {
    let waits_for = |earlier: usize, later: usize| match kind {
        BufferKind::Queue => true,
        BufferKind::PerSender => buffer[earlier].2 == buffer[later].2,
        BufferKind::Bag => false,
    };
    (0..buffer.len())
        .filter(|&i| wanted(buffer[i].0))
        .filter(|&i| !(0..i).any(|j| wanted(buffer[j].0) && waits_for(j, i)))
        .collect()
}

struct Explorer<'a> {
    model: &'a Model,
}

impl Explorer<'_> {
    fn kind_of(&self, worker: usize) -> BufferKind {
        self.model.kinds[self.model.workers[worker]]
            .0
            .unwrap_or(self.model.default_buffer)
    }

    fn state(&self, worker: usize, state: usize) -> Option<&State> {
        self.model.kinds[self.model.workers[worker]].1.get(state)
    }

    /// Runs `body` on worker `w` up to and including its next send, or to its end.
    fn run(&self, mut world: World, w: usize, mut body: VecDeque<Stmt>, out: &mut Vec<World>) {
        while let Some(stmt) = body.pop_front() {
            match stmt {
                Stmt::Set(n) => world.workers[w].x = n,
                Stmt::Choose(a, b) => {
                    for branch in [a, b] {
                        let rest = branch.into_iter().chain(body.iter().cloned()).collect();
                        self.run(world.clone(), w, rest, out);
                    }
                    return;
                }
                Stmt::Receive(event) => {
                    world.workers[w].doing = Doing::Receiving(event, body.into());
                    out.push(world);
                    return;
                }
                Stmt::HaltSelf => {
                    world.workers[w].doing = Doing::Halted;
                    world.workers[w].buffer.clear();
                    out.push(world);
                    return;
                }
                Stmt::Goto(state) => {
                    world.workers[w].state = Some(state);
                    body = self
                        .state(w, state)
                        .map(|s| s.entry.iter().cloned().collect())
                        .unwrap_or_default();
                }
                // One send to a target that may be the next one, and then the others.
                Stmt::SendAll(targets, event, num) => {
                    let nexts = match &targets {
                        Targets::Seq(_) => 0..1,
                        Targets::Set(all) => 0..all.len(),
                    };
                    for i in nexts {
                        let mut targets = targets.clone();
                        let (Targets::Seq(all) | Targets::Set(all)) = &mut targets;
                        let to = all.remove(i);
                        let is_last = all.is_empty();
                        let mut rest = body.clone();
                        if !is_last {
                            rest.push_front(Stmt::SendAll(targets, event, num));
                        }
                        rest.push_front(Stmt::Send(to, event, num));
                        self.run(world.clone(), w, rest, out);
                    }
                    return;
                }
                Stmt::Send(..) | Stmt::SendHalt(_) => {
                    let (to, event, value) = match stmt {
                        Stmt::Send(to, event, Num::Lit(n)) => (to, event, n),
                        Stmt::Send(to, event, Num::X) => (to, event, world.workers[w].x),
                        Stmt::SendHalt(to) => (to, HALT, 0),
                        _ => unreachable!(),
                    };
                    let message = (event, value, w);
                    match to.checked_sub(1) {
                        None => world.inbox.push(message),
                        Some(to) if world.workers[to].doing == Doing::Halted => {}
                        Some(to) => world.workers[to].buffer.push(message),
                    }
                    world.workers[w].doing = Doing::Running(body.into());
                    out.push(world);
                    return;
                }
            }
        }
        world.workers[w].doing = Doing::Idle;
        out.push(world);
    }

    /// The states after worker `w` starts an action, plain or fair.
    fn actions_of(&self, world: &World, w: usize, fair: bool, out: &mut Vec<World>) {
        let me = &world.workers[w];
        let state = match (&me.doing, me.state) {
            (Doing::Idle, Some(state)) => self.state(w, state),
            _ => None,
        };
        for action in state.iter().flat_map(|s| &s.actions) {
            if action.fair == fair
                && me.acted < self.model.budget
                && action.x.is_none_or(|n| n == me.x)
            {
                let mut next = world.clone();
                next.workers[w].acted += 1;
                self.run(next, w, action.body.clone().into(), out);
            }
        }
    }

    /// The states after one step of worker `w` other than an action.
    fn steps_of(&self, world: &World, w: usize, out: &mut Vec<World>) {
        let me = &world.workers[w];
        let take = |i: usize| {
            let mut next = world.clone();
            let message = next.workers[w].buffer.remove(i);
            (next, message)
        };
        match &me.doing {
            Doing::Halted => {}
            Doing::New => {
                let mut next = world.clone();
                next.workers[w].doing = Doing::Idle;
                out.push(next);
            }
            Doing::Running(rest) => self.run(world.clone(), w, rest.clone().into(), out),
            Doing::Receiving(event, rest) => {
                for i in can_take(self.kind_of(w), &me.buffer, |e| e == *event || e == HALT) {
                    let (mut next, (e, value, _)) = take(i);
                    let body = if e == HALT {
                        vec![Stmt::HaltSelf]
                    } else {
                        next.workers[w].x = value;
                        rest.clone()
                    };
                    self.run(next, w, body.into(), out);
                }
            }
            Doing::Idle => {
                let state = me.state.map(|s| self.state(w, s));
                let deferred = |e: usize| match state {
                    None => e < EVENTS,
                    Some(Some(s)) => e < EVENTS && matches!(s.on[e], Handler::Defer),
                    Some(None) => false,
                };
                let ready = can_take(self.kind_of(w), &me.buffer, |e| !deferred(e));
                for &i in &ready {
                    let (mut next, (e, value, _)) = take(i);
                    let handler = match state {
                        Some(Some(s)) if e < EVENTS => s.on[e].clone(),
                        _ => Handler::Ignore,
                    };
                    let body = match handler {
                        _ if e == HALT => vec![Stmt::HaltSelf],
                        _ if e == INIT => vec![Stmt::Goto(0)],
                        Handler::Ignore => vec![],
                        Handler::Defer => unreachable!("deferred messages are not taken"),
                        Handler::Do(body) => {
                            next.workers[w].x = value;
                            body
                        }
                        Handler::Goto(mut body) => {
                            next.workers[w].x = value;
                            body.push(Stmt::Goto(1));
                            body
                        }
                    };
                    self.run(next, w, body.into(), out);
                }
                if ready.is_empty()
                    && let Some(Some(State {
                        idle: Some(body), ..
                    })) = state
                {
                    // It can start only while there is no message, but messages may arrive before
                    // its first send. For other handlers that makes no difference, because they
                    // could start later just as well.
                    let mut body = body.clone();
                    body.push(Stmt::Goto(2));
                    let mut next = world.clone();
                    next.workers[w].doing = Doing::Running(body);
                    out.push(next);
                }
            }
        }
    }

    /// Everything the program can do, or `None` if it has too many states.
    fn explore(&self) -> Option<Behavior> {
        let worker = Worker {
            state: None,
            x: 0,
            acted: 0,
            buffer: Vec::new(),
            doing: Doing::New,
        };
        let start = World {
            told: 0,
            log: Vec::new(),
            inbox: Vec::new(),
            workers: vec![worker; self.model.workers.len()],
        };
        let collector = self.model.collector.unwrap_or(self.model.default_buffer);
        let mut seen = HashSet::from([start.clone()]);
        let mut todo = vec![start];
        let mut found = Behavior::default();
        while let Some(world) = todo.pop() {
            found.logs.insert(world.log.clone());
            let mut next = Vec::new();
            if world.told < world.workers.len() {
                let mut after = world.clone();
                if after.workers[world.told].doing != Doing::Halted {
                    after.workers[world.told].buffer.push((INIT, 0, MAIN));
                }
                after.told += 1;
                next.push(after);
            }
            for i in can_take(collector, &world.inbox, |_| true) {
                let mut after = world.clone();
                let (event, value, _) = after.inbox.remove(i);
                after.log.push(10 * event as i64 + value);
                next.push(after);
            }
            for w in 0..world.workers.len() {
                self.steps_of(&world, w, &mut next);
                let before = next.len();
                self.actions_of(&world, w, true, &mut next);
                found.acts |= next.len() > before;
            }
            // Nothing has to happen any more, so the run may end here.
            if next.is_empty() {
                let waits = |w: &Worker| matches!(w.doing, Doing::Receiving(..));
                found.stuck |= world.workers.iter().any(waits);
            }
            for w in 0..world.workers.len() {
                let before = next.len();
                self.actions_of(&world, w, false, &mut next);
                found.acts |= next.len() > before;
            }
            for world in next {
                if seen.insert(world.clone()) {
                    todo.push(world);
                }
            }
            if seen.len() > MAX_STATES {
                return None;
            }
        }
        Some(found)
    }
}

// ---- The comparison ----

fn compile(name: &str, source: &str) -> (CoreProgram, Arc<Code>) {
    let core = compile_p_to_core(name, source).unwrap_or_else(|e| panic!("{e}\n{source}"));
    let code = compile_program(&core).expect("bytecode");
    (core, code)
}

/// Every log that the VM can reach, by trying every action in every state. `None` if there are more
/// than `max_states` states.
fn logs_in_vm(
    code: &Arc<Code>,
    default_buffer: BufferKind,
    max_states: usize,
) -> Option<BTreeSet<Vec<i64>>> {
    let config = RuntimeConfig {
        default_buffer,
        ..RuntimeConfig::default()
    };
    let registry = Arc::new(ForeignRegistry::new());
    let start = Runtime::new_with_config(Arc::clone(code), 0, registry, config).unwrap();
    let mut seen = HashSet::from([encode_state_key(&start, false)]);
    let mut todo = vec![start];
    let mut logs = BTreeSet::from([Vec::new()]);
    while let Some(rt) = todo.pop() {
        if seen.len() > max_states {
            return None;
        }
        for machine in rt.machines() {
            if code.machines[machine.machine_id as usize].name == "C"
                && let Some(Value::Seq(log)) = machine.fields.first()
            {
                logs.insert(
                    log.iter()
                        .map(|v| match v {
                            Value::Int(n) => *n,
                            other => panic!("the log has numbers only, not {other:?}"),
                        })
                        .collect(),
                );
            }
        }
        for action in rt.enabled_actions() {
            let mut next = rt.clone();
            next.step(action).expect("the program has no failing step");
            if seen.insert(encode_state_key(&next, false)) {
                todo.push(next);
            }
        }
    }
    Some(logs)
}

/// Search modes, with their number of workers.
const EVERY_SEARCH: &[(EngineKind, usize)] = &[
    (EngineKind::Pex, 1),
    (EngineKind::PexScalarset, 1),
    (EngineKind::PexExact, 1),
    (EngineKind::PexBfs, 1),
    (EngineKind::PexIddfs, 1),
    (EngineKind::PexSymmetry, 1),
    (EngineKind::PexDpor, 1),
    (EngineKind::PexAmple, 1),
    (EngineKind::Pex, 3),
    (EngineKind::PexBfs, 3),
];
const WITH_AND_WITHOUT_EXCHANGE: &[(EngineKind, usize)] =
    &[(EngineKind::Pex, 1), (EngineKind::PexScalarset, 1)];

/// Checks that each of `searches` has the verdict `expected`. Returns the number of states without
/// a reduction and with exchangeable machines.
fn check(
    searches: &[(EngineKind, usize)],
    name: &str,
    source: &str,
    default_buffer: BufferKind,
    expected: Option<BugCategory>,
) -> [usize; 2] {
    let (core, code) = compile(name, source);
    let mut states = [0; 2];
    for &(engine, workers) in searches {
        let limits = ExplicitConfig {
            max_states: 200_000,
            max_depth: 5_000,
            default_buffer,
            shrink_bug_trace: false,
            check_liveness: false,
            workers,
            ..ExplicitConfig::default()
        };
        let out = run_explicit_engine_with(&core, Arc::clone(&code), 0, engine, limits, None);
        let report = out.check.report;
        let context = || {
            format!(
                "{} with {workers} worker(s) on {name}, default {}\n{source}",
                engine.as_str(),
                default_buffer.name()
            )
        };
        assert_ne!(report.verdict, Verdict::Incomplete, "{}", context());
        let found = report.bug.map(|b| b.category);
        assert_eq!(found, expected, "{}", context());
        match engine {
            EngineKind::Pex if workers == 1 => states[0] = out.stats.states_visited,
            EngineKind::PexScalarset => states[1] = out.stats.states_visited,
            _ => {}
        }
    }
    states
}

/// Some logs to look for: the longest possible one, any other, and the longest one shuffled, which
/// is often impossible.
fn targets(seed: u64, logs: &BTreeSet<Vec<i64>>) -> BTreeSet<Vec<i64>> {
    let mut rng = SplitMix64::new(seed ^ 0xB0F);
    let longest = logs.iter().max_by_key(|log| log.len()).unwrap();
    let mut mixed = longest.clone();
    for i in (1..mixed.len()).rev() {
        mixed.swap(i, rng.gen_range(i + 1));
    }
    let any = logs.iter().nth(rng.gen_range(logs.len())).unwrap();
    let mut targets = BTreeSet::from([longest.clone(), mixed, any.clone()]);
    targets.remove(&Vec::new());
    targets
}

/// Adds up `compare(seed)` for all seeds, on a few threads.
fn total<const N: usize>(cases: u64, compare: fn(u64) -> [usize; N]) -> [usize; N] {
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get().clamp(1, 4)) as u64;
    let add = |mut sum: [usize; N], more: [usize; N]| {
        sum.iter_mut().zip(more).for_each(|(sum, n)| *sum += n);
        sum
    };
    std::thread::scope(|scope| {
        let parts: Vec<_> = (0..threads)
            .map(|part| {
                scope.spawn(move || {
                    (part..cases)
                        .step_by(threads as usize)
                        .map(compare)
                        .fold([0; N], add)
                })
            })
            .collect();
        parts
            .into_iter()
            .map(|part| part.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))
            .fold([0; N], add)
    })
}

#[test]
fn random_programs_do_what_the_rules_say_with_every_buffer_kind() {
    let cases = 4 * fuzz_case_counts().0 as u64;
    let [compared, stuck, possible, impossible, order_matters, ..] =
        total(cases, |seed| compare(seed, false));
    println!(
        "{compared} of {cases} programs compared: {stuck} can get stuck in `receive`, {possible} \
         possible and {impossible} impossible logs; the kinds make a difference in {order_matters}"
    );
    assert!(compared as u64 > cases / 2);
    assert!(stuck > 0 && possible > 0 && impossible > 0 && order_matters > 0);
}

#[test]
fn random_programs_with_actions_do_what_the_rules_say() {
    let cases = 4 * fuzz_case_counts().0 as u64;
    let [compared, stuck, possible, impossible, _, acts, fair_matters] =
        total(cases, |seed| compare(seed, true));
    println!(
        "{compared} of {cases} programs compared: {acts} start actions, {stuck} can get stuck in \
         `receive`, {possible} possible and {impossible} impossible logs; `fair` makes a \
         difference in {fair_matters}"
    );
    assert!(compared as u64 > cases / 2 && acts * 2 > compared);
    assert!(stuck > 0 && possible > 0 && impossible > 0 && fair_matters > 0);
}

/// In a random program, some other machine nearly always has something left to do, so a search that
/// gave up where the run may end would still find everything. Here there is only one machine.
#[test]
fn every_search_judges_a_possible_end_and_goes_on_from_there() {
    let source = |action: &str, limit: i64| {
        format!(
            "event eDone;
spec Ends observes eDone {{
  start hot state Open {{ on eDone goto Closed; }}
  cold state Closed {{ ignore eDone; }}
}}
machine Main {{
  var n: int;
  start state S {{
    entry {{ if ($) {{ announce eDone; }} else {{ n = 10; }} }}
    {action} up when n < 3 {{ n = n + 1; assert n < {limit}; }}
    {action} down when n > 9 {{ n = n - 10; announce eDone; }}
  }}
}}
test tc [main=Main]: assert Ends in {{ Main }};
"
        )
    };
    for (action, limit, expected) in [
        ("fair action", 3, Some(BugCategory::AssertionFailure)),
        ("fair action", 4, None),
        // `down` may never happen.
        ("action", 4, Some(BugCategory::LivenessViolation)),
    ] {
        let name = format!("{action}, n < {limit}");
        for buffer in BufferKind::ALL {
            check(
                EVERY_SEARCH,
                &name,
                &source(action, limit),
                buffer,
                expected,
            );
        }
    }
    // The third action in a row fails, and the run may end before each of them.
    let plain = source("action", 3).replace("else { n = 10; }", "else { announce eDone; }");
    for buffer in BufferKind::ALL {
        check(
            EVERY_SEARCH,
            "plain",
            &plain,
            buffer,
            Some(BugCategory::AssertionFailure),
        );
    }
}

/// Counts: compared, can get stuck, possible logs, impossible logs, kinds make a difference,
/// starts actions, `fair` makes a difference.
fn compare(seed: u64, actions: bool) -> [usize; 7] {
    let model = generate(seed, actions);
    let Some(expected) = (Explorer { model: &model }).explore() else {
        return [0; 7];
    };
    let name = format!("seed {seed}");
    let source = program(&model, None);
    let (_, code) = compile(&name, &source);
    assert_eq!(
        logs_in_vm(&code, model.default_buffer, 20 * MAX_STATES).as_ref(),
        Some(&expected.logs),
        "{name}, default {}\n{source}",
        model.default_buffer.name()
    );
    let mut counts = [1, usize::from(expected.stuck), 0, 0, 0, 0, 0];
    if expected.stuck {
        let bug = Some(BugCategory::Deadlock);
        check(EVERY_SEARCH, &name, &source, model.default_buffer, bug);
    } else {
        for log in targets(seed, &expected.logs) {
            let possible = expected.logs.contains(&log);
            counts[if possible { 2 } else { 3 }] += 1;
            check(
                EVERY_SEARCH,
                &name,
                &program(&model, Some(&log)),
                model.default_buffer,
                possible.then_some(BugCategory::AssertionFailure),
            );
        }
    }
    let with = |kind| {
        let mut model = model.clone();
        model.collector = Some(kind);
        model.kinds.iter_mut().for_each(|k| k.0 = Some(kind));
        let behavior = (Explorer { model: &model }).explore();
        behavior.map(|b| (b.logs, b.stuck))
    };
    counts[4] = usize::from(with(BufferKind::Queue) != with(BufferKind::Bag));
    counts[5] = usize::from(expected.acts);
    let stuck_if_all = |fair| {
        let mut model = model.clone();
        let states = model.kinds.iter_mut().flat_map(|k| &mut k.1);
        states
            .flat_map(|s| &mut s.actions)
            .for_each(|a| a.fair = fair);
        (Explorer { model: &model }).explore().map(|b| b.stuck)
    };
    counts[6] = usize::from(stuck_if_all(true) != stuck_if_all(false));
    counts
}

// ---- Workers that can be exchanged ----

/// A pool of equal workers that know the collector and a hub, but not each other. The workers send
/// to the hub, which answers them, remembers one of them, or tells the collector.
fn pool(seed: u64, forbidden: Option<&[i64]>) -> (String, BufferKind) {
    let mut rng = SplitMix64::new(seed ^ 0x9001);
    let default_buffer = BufferKind::ALL[rng.gen_range(3)];
    let annotations: Vec<String> = (0..3)
        .map(|_| {
            annotation(
                [None]
                    .into_iter()
                    .chain(BufferKind::ALL.map(Some))
                    .nth(rng.gen_range(4))
                    .flatten(),
            )
        })
        .collect();
    let mut body = |choices: &[&str], max: usize| -> String {
        (0..1 + rng.gen_range(max))
            .map(|_| choices[rng.gen_range(choices.len())])
            .collect()
    };
    let to_hub = [
        "send hub, eOne, (from = this, n = 0); ",
        "send hub, eOne, (from = this, n = 1); ",
        "send hub, eTwo, (from = this, n = 2); ",
    ];
    let to_send = [&to_hub[..], &["send c, eLog, 3; "]].concat();
    let mut entry = body(&to_send, 3);
    if body(&["yes", "no"], 1) == "yes" {
        entry = format!("if ($) {{ {entry}}} else {{ {}}}", body(&to_send, 3));
    }
    let on_answer = body(&["send c, eLog, 40 + n; ", "", "x = x + n; "], 2);
    let hub = [
        "send m.from, eAnswer, m.n; ",
        "send c, eLog, 50 + m.n; ",
        "last = m.from; ",
        "if (last != default(machine)) { send last, eAnswer, 7; } ",
        "known.add(m.from); send all known, eAnswer, 8; ",
    ];
    let on_one = body(&hub, 2);
    let on_two = body(&hub, 2);
    // In a hub that starts only when all workers have sent everything, messages of several
    // workers wait in the buffer, and there their order is all that is left of it.
    let first = match rng.gen_range(4) {
        0 => format!(
            "ignore eStart; defer eTwo; on eOne do (m: Request) {{ {on_one} goto Second; }}"
        ),
        1 => format!(
            "ignore eStart; on eTwo do (m: Request) {{ {on_two}}} on eOne do (m: Request) {{ {on_one} goto Second; }}"
        ),
        _ => "defer eOne, eTwo; on eStart goto Second;".to_string(),
    };
    let workers = 2 + usize::from(rng.gen_bool(1, 5));
    let check = forbidden.map_or(String::new(), |log| {
        let mut same = format!("sizeof(log) == {}", log.len());
        for (i, n) in log.iter().enumerate() {
            let _ = write!(same, " && log[{i}] == {n}");
        }
        format!("assert !({same}), \"seen\";")
    });
    let source = format!(
        "type Request = (from: machine, n: int);
event eOne: Request; event eTwo: Request; event eAnswer: int; event eLog: int;
event eSent; event eStart;
machine C{} {{
  var log: seq[int];
  start state S {{ on eLog do (n: int) {{ log += (sizeof(log), n); {check} }} }}
}}
machine Hub{} {{
  var c: machine; var last: machine; var known: set[machine];
  start state First {{
    entry (x: machine) {{ c = x; }}
    {first}
  }}
  state Second {{
    ignore eStart;
    on eOne do (m: Request) {{ {on_one} }}
    on eTwo do (m: Request) {{ {on_two} }}
  }}
}}
machine Worker{} {{
  var c: machine; var x: int;
  start state S {{
    entry (arg: (hub: machine, c: machine, boss: machine)) {{
      var hub: machine;
      hub = arg.hub; c = arg.c;
      {entry}
      send arg.boss, eSent;
    }}
    on eAnswer do (n: int) {{ {on_answer} }}
  }}
}}
machine Main {{
  var ready: int; var hub: machine;
  start state S {{
    entry {{
      var c: machine; var i: int;
      c = new C(); hub = new Hub(c);
      while (i < {workers}) {{ new Worker((hub = hub, c = c, boss = this)); i = i + 1; }}
    }}
    on eSent do {{ ready = ready + 1; if (ready == {workers}) {{ send hub, eStart; }} }}
  }}
}}
",
        annotations[0], annotations[1], annotations[2]
    );
    (source, default_buffer)
}

/// Counts: compared, possible logs, impossible logs, smaller with exchangeable workers.
fn compare_pool(seed: u64) -> [usize; 4] {
    let (source, default_buffer) = pool(seed, None);
    let name = format!("pool {seed}");
    let Some(logs) = logs_in_vm(&compile(&name, &source).1, default_buffer, MAX_STATES) else {
        return [0; 4];
    };
    let mut counts = [1, 0, 0, 0];
    let searches = WITH_AND_WITHOUT_EXCHANGE;
    let [all, exchanged] = check(searches, &name, &source, default_buffer, None);
    counts[3] = usize::from(exchanged < all);
    for log in targets(seed, &logs) {
        let possible = logs.contains(&log);
        counts[if possible { 1 } else { 2 }] += 1;
        let (source, _) = pool(seed, Some(&log));
        let bug = possible.then_some(BugCategory::AssertionFailure);
        check(searches, &name, &source, default_buffer, bug);
    }
    counts
}

#[test]
fn exchanging_equal_workers_loses_nothing_with_any_buffer_kind() {
    let cases = 6 * fuzz_case_counts().0 as u64;
    let [compared, possible, impossible, smaller] = total(cases, compare_pool);
    println!(
        "{compared} of {cases} pools compared: {possible} possible and {impossible} impossible \
         logs; {smaller} have fewer states with `--scalarset`"
    );
    assert!(compared as u64 > cases / 3);
    assert!(possible > 0 && impossible > 0 && smaller * 2 > compared);
}
