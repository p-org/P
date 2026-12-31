//! Specs as shared ghost state.
//!
//! P runs every spec that observes an event at the moment the event is sent. PLean's own `spec`
//! command only replays finished runs, so a proof would say nothing about a spec's assertions or
//! variables. Instead each spec `W` becomes a record in PLean's `ghost` state, and each event `e`
//! that specs observe gets
//!
//! ```text
//! observe e (p : t) {
//!   ghost assert (<the assertions in W's handler for e hold>)
//!   ghost.W = { <every variable of W after that handler> }
//! }
//! ```
//!
//! PLean runs a handler as one step, but in P another machine may send between two sends of a
//! handler, and the specs see that order. So in a module with `observe`, what a handler sends
//! waits in the machine's outbox, observed events leave it one at a time, and any other machine
//! can run in between (`PLean.Semantics.Outbox`). `unsent e` says that `e` still waits.

use std::collections::{BTreeMap, BTreeSet};

use p_ir::p_sema::hir::{
    CollectionOp, HirExpr, HirExprKind, HirLValue, HirLValueKind, HirStateAction, HirStmt,
};
use p_ir::p_sema::literals::keys_to_compare;
use p_ir::p_sema::ty::PType;
use p_ir::p_sema::{BinOp, EventId, FunId, MachineId, MachineKind, StateId, Temperature, VarId};
use p_ir::{CoreProgram, IrMachine, IrVar};
use p_span::Span;

use crate::NotCovered;
use crate::checks::{can_fail, children, global_names};
use crate::expr::{
    Cast, PureMeta, SpecExprCtx, built_in_works, cast_of, expr_uses_world_state, is_enum_value,
};
use crate::types::{TypeRegistry, is_extensional_container, sanitize_ident};
use crate::writer::LeanWriter;

/// A spec that runs any handler along more paths than this is not translated.
const MAX_PATHS: usize = 64;

/// The specs that a proof covers.
#[derive(Debug, Clone, Default)]
pub(crate) struct Specs {
    pub(crate) lowered: BTreeMap<MachineId, LoweredSpec>,
}

#[derive(Debug, Clone)]
pub(crate) struct LoweredSpec {
    /// The ghost field that holds the state.
    name: String,
    state_type: String,
    /// `(field, type)`
    fields: Vec<(String, String)>,
    /// The constant that stands for each parameter. The proof covers every value.
    params: BTreeMap<String, String>,
    tracks_state: bool,
    /// The value of every field after the entry code of the start state, if that does anything.
    start: Option<State>,
    handlers: BTreeMap<EventId, LoweredHandler>,
}

/// The value of every field, as a term over [`STATE`] and [`PAYLOAD`].
type State = BTreeMap<String, String>;

/// The solver works better on terms written out in place than on helper functions.
#[derive(Debug, Clone)]
struct LoweredHandler {
    /// The spec's handler for the event.
    span: Span,
    payload_type: Option<String>,
    ok: String,
    /// `None`: nothing changes.
    next: Option<State>,
}

/// Stand for the state and the payload until the place of use is known.
const STATE: &str = "⟦w⟧";
const PAYLOAD: &str = "⟦p⟧";

/// The payload in an `observe`. No name of the P program has a `'`.
const PAYLOAD_NAME: &str = "p'";

const AT: &str = "at_state";
const STARTED: &str = "started";

/// A field of the state `w`, given what entry code makes of the first state.
fn field_of(start: Option<&State>, field: &str) -> String {
    match start.and_then(|s| s.get(field)) {
        Some(first) => {
            format!("(if {STATE}.{STARTED} = true then {STATE}.{field} else {first})")
        }
        None => format!("{STATE}.{field}"),
    }
}

impl LoweredSpec {
    /// A field at `ghost` (`s.ghost`, or `None` for the state before the first step).
    pub(crate) fn field(&self, ghost: Option<&str>, field: &str) -> String {
        if let Some(constant) = self.params.get(field) {
            return constant.clone();
        }
        let state = match ghost {
            Some(g) => format!("{g}.{}", self.name),
            None => format!("(default : {})", self.state_type),
        };
        field_of(self.start.as_ref(), field).replace(STATE, &state)
    }

    pub(crate) fn is_in_state(&self, ghost: Option<&str>, state: StateId) -> String {
        if self.tracks_state {
            format!("({} = {})", self.field(ghost, AT), state.0)
        } else {
            "True".to_string()
        }
    }
}

impl Specs {
    fn observing(&self, event: EventId) -> impl Iterator<Item = (&LoweredSpec, &LoweredHandler)> {
        (self.lowered.values()).filter_map(move |s| s.handlers.get(&event).map(|h| (s, h)))
    }

    /// Whether the module has ghost state, and with it the theorem about the specs.
    pub(crate) fn has_state(&self) -> bool {
        !self.lowered.is_empty()
    }

    /// What the release of `event` does to the specs.
    fn emit_observe(&self, w: &mut LeanWriter<'_>, core: &CoreProgram, event: EventId) {
        let Some(ev) = core.events.get(event.0 as usize) else {
            return;
        };
        let name = sanitize_ident(&ev.name);
        if let Some((_, h)) = self.observing(event).next() {
            w.span_marker(format!("observe:{name}"), h.span);
        }
        let ty = (self.observing(event)).find_map(|(_, h)| h.payload_type.as_deref());
        match ty {
            Some(ty) => w.writeln(&format!("observe {name} ({PAYLOAD_NAME} : {ty}) {{")),
            None => w.writeln(&format!("observe {name} {{")),
        }
        w.indent();
        for (spec, handler) in self.observing(event) {
            let state = format!("ghost.{}", spec.name);
            let place = |term: &str| {
                let payload = if ty.is_some() { PAYLOAD_NAME } else { "()" };
                (term.replace(STATE, &state)).replace(PAYLOAD, payload)
            };
            if handler.ok != "True" || handler.next.is_none() {
                w.writeln(&format!("ghost assert ({})", place(&handler.ok)));
            }
            if let Some(next) = &handler.next {
                let fields: Vec<String> = (next.iter())
                    .map(|(f, v)| format!("{f} := {}", place(v)))
                    .collect();
                w.writeln(&format!("{state} = {{ {} }}", fields.join(", ")));
            }
        }
        w.dedent();
        w.writeln("}");
    }

    pub(crate) fn emit_declarations(&self, w: &mut LeanWriter<'_>, core: &CoreProgram) {
        for (mid, spec) in &self.lowered {
            w.blank();
            if let Some(m) = core.machines.get(mid.0 as usize) {
                w.span_marker(format!("machine:{}", sanitize_ident(&m.name)), m.span);
            }
            let fields: Vec<String> = (spec.fields.iter())
                .map(|(n, t)| format!("{n} : {t}"))
                .collect();
            w.writeln(&format!(
                "type {} = ({})",
                spec.state_type,
                fields.join(", ")
            ));
            w.writeln(&format!("ghost {} : {}", spec.name, spec.state_type));
        }
        let observed: BTreeSet<EventId> = (self.lowered.values())
            .flat_map(|s| s.handlers.keys().copied())
            .collect();
        for event in observed {
            w.blank();
            self.emit_observe(w, core, event);
        }
    }
}

/// The parameters of a spec with the constants that stand for them.
pub(crate) fn spec_params<'a>(
    core: &'a CoreProgram,
    spec: &'a IrMachine,
) -> impl Iterator<Item = (&'a IrVar, String)> {
    let taken = global_names(core);
    (spec.fields[..spec.param_count].iter()).map(move |vid| {
        let var = &core.vars[vid.0 as usize];
        let mut name = sanitize_ident(&format!("{}_{}", spec.name, var.name));
        while taken.contains_key(&name) {
            name.push('_');
        }
        (var, name)
    })
}

/// Translates every spec it can.
pub(crate) fn lower_specs(
    core: &CoreProgram,
    types: &TypeRegistry,
    not_covered: &mut Vec<NotCovered>,
) -> Specs {
    let pures = PureMeta::analyze(core);
    let mut specs = Specs::default();
    for m in &core.machines {
        if m.kind != MachineKind::Spec {
            continue;
        }
        match Lowering::new(core, types, &pures, m).run() {
            Ok((spec, dropped)) => {
                specs.lowered.insert(m.id, spec);
                not_covered.extend(dropped);
            }
            Err(Unsupported { why, span }) => {
                not_covered.push(uncovered(m, &why, span));
            }
        }
    }
    if !specs.lowered.is_empty()
        && let Some(Unsupported { why, span }) = untracked(core)
    {
        for mid in std::mem::take(&mut specs.lowered).into_keys() {
            if let Some(m) = core.machines.get(mid.0 as usize) {
                not_covered.push(uncovered(m, &why, span));
            }
        }
    }
    for mid in specs.lowered.keys() {
        if let Some(m) = core.machines.get(mid.0 as usize)
            && m.states.iter().any(|s| s.temperature == Temperature::Hot)
        {
            not_covered.push(NotCovered {
                what: format!("the liveness of spec '{}' is not verified", m.name),
                span: m.span,
                blocks_pass: false,
            });
        }
    }
    specs
}

fn uncovered(m: &IrMachine, why: &str, span: Span) -> NotCovered {
    NotCovered {
        what: format!("spec '{}' is not verified: {why}", m.name),
        span,
        blocks_pass: true,
    }
}

#[derive(Debug)]
struct Unsupported {
    why: String,
    span: Span,
}

fn unsupported<T>(why: impl Into<String>, span: Span) -> Result<T, Unsupported> {
    Err(Unsupported {
        why: why.into(),
        span,
    })
}

// ---- Translating a spec's handlers ----

struct Lowering<'a> {
    core: &'a CoreProgram,
    types: &'a TypeRegistry,
    pures: &'a PureMeta,
    spec: &'a IrMachine,
    paths: usize,
    dropped: Vec<NotCovered>,
    tracks_state: bool,
    start: Option<State>,
}

/// A spec partway through a handler: every variable as a term over the state `w` and payload `p`
/// at the start of the handler.
#[derive(Clone)]
struct Env {
    vars: BTreeMap<VarId, String>,
    at: StateId,
    /// The state the spec was in at the start of the handler.
    from: StateId,
    /// `on e goto S with ...`: where to go when the current code ends.
    then_goto: Option<(StateId, Option<String>)>,
    jumps: usize,
}

struct Outcome {
    ok: String,
    next: State,
}

fn and(a: String, b: String) -> String {
    match (a.as_str(), b.as_str()) {
        ("True", _) => b,
        (_, "True") => a,
        _ => format!("({a} ∧ {b})"),
    }
}

impl<'a> Lowering<'a> {
    fn new(
        core: &'a CoreProgram,
        types: &'a TypeRegistry,
        pures: &'a PureMeta,
        spec: &'a IrMachine,
    ) -> Self {
        Self {
            core,
            types,
            pures,
            spec,
            paths: 0,
            dropped: Vec::new(),
            tracks_state: spec.states.len() > 1,
            start: None,
        }
    }

    fn run(mut self) -> Result<(LoweredSpec, Vec<NotCovered>), Unsupported> {
        let Some(start_state) = self.spec.start_state else {
            return unsupported("it has no start state", self.spec.span);
        };
        let name = sanitize_ident(&self.spec.name);
        let taken = global_names(self.core);
        let mut state_type = format!("{name}_State");
        while taken.contains_key(&state_type) {
            state_type.push('_');
        }

        // Entry code of the start state, from the default values.
        // `default` is state 0.
        let mut env = self.env(StateId(0));
        for v in (self.spec.fields.iter()).filter_map(|f| self.core.vars.get(f.0 as usize)) {
            if let Some(init) = &v.init {
                let value = self.cx(&env).emit_val(init);
                env.vars.insert(v.id, value);
            }
        }
        let first = self.enter(env, start_state, None)?;
        if first.ok != "True" {
            return unsupported("the entry code of its start state can fail", self.spec.span);
        }
        if first.next != self.unchanged() {
            let mut values = first.next;
            for v in values.values_mut() {
                // The entry code runs on the default values, which are what `w` holds then.
                *v = format!("({v})");
            }
            self.start = Some(values);
        }

        let mut fields = Vec::new();
        if self.tracks_state {
            fields.push((AT.to_string(), "Int".to_string()));
        }
        if self.start.is_some() {
            fields.push((STARTED.to_string(), "Bool".to_string()));
        }
        for v in self.variables() {
            let field = sanitize_ident(&v.name);
            if fields.iter().any(|(n, _)| *n == field) {
                return unsupported(format!("PLean needs the name '{field}'"), v.span);
            }
            fields.push((field, self.types.format_ptype(self.core, &v.ty, false)));
        }

        if fields.is_empty() {
            // `ghost assert` needs a module with ghost state.
            fields.push(("unused".to_string(), "Bool".to_string()));
        }

        let mut handlers = BTreeMap::new();
        for &eid in &self.spec.observes {
            let Some(ev) = self.core.events.get(eid.0 as usize) else {
                continue;
            };
            if ev.is_builtin {
                return unsupported(format!("it observes '{}'", ev.name), self.spec.span);
            }
            let payload_type = (!matches!(ev.payload, PType::Null))
                .then(|| self.types.format_ptype(self.core, &ev.payload, false));
            self.paths = 0;
            let mut whole: Option<Outcome> = None;
            for st in self.spec.states.iter().rev() {
                let env = self.env(st.id);
                let out =
                    self.dispatch(env, eid, payload_type.is_some().then(|| PAYLOAD.into()))?;
                whole = Some(match whole {
                    None => out,
                    Some(rest) => {
                        let at = field_of(self.start.as_ref(), AT);
                        let here = format!("{at} = {}", st.id.0);
                        branch(&here, out, rest)
                    }
                });
            }
            let Some(out) = whole else { continue };
            let next = (out.next != self.unchanged()).then(|| {
                let mut next = out.next;
                if self.start.is_some() {
                    next.insert(STARTED.into(), "true".into());
                }
                next
            });
            handlers.insert(
                eid,
                LoweredHandler {
                    span: self.handler_span(eid),
                    payload_type,
                    ok: out.ok,
                    next,
                },
            );
        }
        let mut dropped: Vec<NotCovered> = Vec::new();
        for d in self.dropped {
            if !dropped.contains(&d) {
                dropped.push(d);
            }
        }
        let lowered = LoweredSpec {
            name,
            state_type,
            fields,
            params: (spec_params(self.core, self.spec))
                .map(|(v, constant)| (sanitize_ident(&v.name), constant))
                .collect(),
            tracks_state: self.tracks_state,
            start: self.start,
            handlers,
        };
        Ok((lowered, dropped))
    }

    /// The variables that the spec can change, so not its parameters.
    fn variables(&self) -> impl Iterator<Item = &'a IrVar> + use<'a> {
        let core = self.core;
        (self.spec.fields[self.spec.param_count..].iter())
            .filter_map(move |f| core.vars.get(f.0 as usize))
    }

    fn env(&self, at: StateId) -> Env {
        let vars = (self.variables())
            .map(|v| {
                let field = sanitize_ident(&v.name);
                (v.id, field_of(self.start.as_ref(), &field))
            })
            .chain(spec_params(self.core, self.spec).map(|(v, constant)| (v.id, constant)))
            .collect();
        Env {
            vars,
            at,
            from: at,
            then_goto: None,
            jumps: 0,
        }
    }

    /// The first handler of the spec for `event`, or the spec if it has none.
    fn handler_span(&self, event: EventId) -> Span {
        (self.spec.states.iter())
            .flat_map(|st| &st.handlers)
            .find(|(e, _)| *e == event)
            .map_or(self.spec.span, |(_, action)| match action {
                HirStateAction::Defer(span)
                | HirStateAction::Ignore(span)
                | HirStateAction::Do { span, .. }
                | HirStateAction::Goto { span, .. } => *span,
            })
    }

    /// The state in which a handler starts.
    fn unchanged(&self) -> State {
        let mut state = State::new();
        if self.tracks_state {
            state.insert(AT.into(), field_of(self.start.as_ref(), AT));
        }
        for v in self.variables() {
            let field = sanitize_ident(&v.name);
            let value = field_of(self.start.as_ref(), &field);
            state.insert(field, value);
        }
        state
    }

    fn cx(&self, env: &Env) -> SpecExprCtx<'a> {
        SpecExprCtx::new(self.core, self.types, self.pures, None, false)
            .with_var_renames(env.vars.clone())
            .for_spec_code()
    }

    fn dispatch(
        &mut self,
        mut env: Env,
        event: EventId,
        payload: Option<String>,
    ) -> Result<Outcome, Unsupported> {
        let state = &self.spec.states[env.at.0 as usize];
        let action = (state.handlers.iter())
            .find(|(e, _)| *e == event)
            .map(|(_, a)| a);
        match action {
            // A spec must handle or ignore what it observes.
            None => Ok(Outcome {
                ok: "False".into(),
                next: self.unchanged(),
            }),
            Some(HirStateAction::Ignore(_)) => self.finish(env),
            Some(HirStateAction::Defer(span)) => unsupported("it defers an event", *span),
            Some(HirStateAction::Do { handler, .. }) => self.call(env, *handler, payload),
            Some(HirStateAction::Goto {
                target,
                transition_fn,
                ..
            }) => match transition_fn {
                None => self.leave(env, *target, payload),
                Some(f) => {
                    env.then_goto = Some((*target, payload.clone()));
                    self.call(env, *f, payload)
                }
            },
        }
    }

    fn call(
        &mut self,
        mut env: Env,
        fun: FunId,
        arg: Option<String>,
    ) -> Result<Outcome, Unsupported> {
        let core = self.core;
        let Some(f) = core.funs.get(fun.0 as usize) else {
            return self.finish(env);
        };
        if let (Some(&p), Some(arg)) = (f.params.first(), arg) {
            env.vars.insert(p, arg);
        }
        for v in f.locals.iter().filter_map(|l| core.vars.get(l.0 as usize)) {
            env.vars.insert(v.id, self.types.default_expr(core, &v.ty));
        }
        let todo = f.body.iter().rev().collect();
        self.exec(env, todo)
    }

    fn leave(
        &mut self,
        mut env: Env,
        to: StateId,
        payload: Option<String>,
    ) -> Result<Outcome, Unsupported> {
        let state = &self.spec.states[env.at.0 as usize];
        if let Some(exit) = state.exit.and_then(|f| self.core.funs.get(f.0 as usize))
            && !exit.body.is_empty()
        {
            return unsupported("it has exit code", exit.span);
        }
        env.jumps += 1;
        if env.jumps > self.spec.states.len() * 2 {
            return unsupported("its 'goto's may never end", state.span);
        }
        self.enter(env, to, payload)
    }

    fn enter(
        &mut self,
        mut env: Env,
        to: StateId,
        payload: Option<String>,
    ) -> Result<Outcome, Unsupported> {
        env.at = to;
        match self.spec.states[to.0 as usize].entry {
            Some(f) => self.call(env, f, payload),
            None => self.finish(env),
        }
    }

    /// The end of a path: the new state.
    fn finish(&mut self, mut env: Env) -> Result<Outcome, Unsupported> {
        if let Some((to, payload)) = env.then_goto.take() {
            return self.leave(env, to, payload);
        }
        self.paths += 1;
        if self.paths > MAX_PATHS {
            return unsupported("its handlers have too many paths", self.spec.span);
        }
        let mut next = State::new();
        if self.tracks_state {
            let at = if env.at == env.from {
                field_of(self.start.as_ref(), AT)
            } else {
                env.at.0.to_string()
            };
            next.insert(AT.into(), at);
        }
        for v in self.variables() {
            next.insert(sanitize_ident(&v.name), env.vars[&v.id].clone());
        }
        Ok(Outcome {
            ok: "True".into(),
            next,
        })
    }

    /// Runs `todo`, a stack with the next statement on top.
    fn exec(&mut self, mut env: Env, mut todo: Vec<&'a HirStmt>) -> Result<Outcome, Unsupported> {
        let mut ok = "True".to_string();
        while let Some(s) = todo.pop() {
            match s {
                HirStmt::Block(ss, _) => todo.extend(ss.iter().rev()),
                HirStmt::Empty(_) => {}
                HirStmt::Assert { cond, span, .. } => {
                    if let Some(why) = self.cannot_translate(cond, true) {
                        self.dropped.push(NotCovered {
                            what: format!(
                                "an assertion of spec '{}' is not verified: it {why}",
                                self.spec.name
                            ),
                            span: *span,
                            blocks_pass: true,
                        });
                        continue;
                    }
                    let safe = self.no_failure(&env, cond)?;
                    let cond = self.cx(&env).emit_prop(cond);
                    ok = and(ok, and(safe, cond));
                }
                HirStmt::Print { msg, .. } => {
                    self.check(msg)?;
                    let safe = self.no_failure(&env, msg)?;
                    ok = and(ok, safe);
                }
                HirStmt::Assign { lhs, rhs, .. } => {
                    let (safe, value) = self.value(&env, rhs)?;
                    ok = and(ok, safe);
                    let safe = self.write(&mut env, lhs, value)?;
                    ok = and(ok, safe);
                }
                HirStmt::Add { lhs, value, .. } if matches!(lhs.ty, PType::Set(_)) => {
                    let (safe, value) = self.value(&env, value)?;
                    let (safe_lhs, old) = self.read(&env, lhs)?;
                    ok = and(ok, and(safe, safe_lhs));
                    let safe =
                        self.write(&mut env, lhs, format!("(PLean.PSet.add {old} {value})"))?;
                    ok = and(ok, safe);
                }
                HirStmt::Insert {
                    lhs, index, value, ..
                } if matches!(lhs.ty, PType::Map(..)) => {
                    let (safe_key, key) = self.value(&env, index)?;
                    let (safe, value) = self.value(&env, value)?;
                    let (safe_lhs, old) = self.read(&env, lhs)?;
                    ok = and(ok, and(safe_key, and(safe, safe_lhs)));
                    ok = and(ok, format!("(({old}).get {key} = none)"));
                    let new = format!("(PLean.PMap.put {old} {key} {value})");
                    let safe = self.write(&mut env, lhs, new)?;
                    ok = and(ok, safe);
                }
                HirStmt::Remove { lhs, key, .. }
                    if matches!(lhs.ty, PType::Set(_) | PType::Map(..)) =>
                {
                    let (safe, key) = self.value(&env, key)?;
                    let (safe_lhs, old) = self.read(&env, lhs)?;
                    ok = and(ok, and(safe, safe_lhs));
                    let ty = if matches!(lhs.ty, PType::Set(_)) {
                        "PSet"
                    } else {
                        "PMap"
                    };
                    let new = format!("(PLean.{ty}.del {old} {key})");
                    let safe = self.write(&mut env, lhs, new)?;
                    ok = and(ok, safe);
                }
                HirStmt::If {
                    cond,
                    then_branch,
                    else_branch,
                    ..
                } => {
                    self.check(cond)?;
                    let safe = self.no_failure(&env, cond)?;
                    let cond = self.cx(&env).emit_prop(cond);
                    let mut then_todo = todo.clone();
                    then_todo.push(then_branch);
                    if let Some(e) = else_branch {
                        todo.push(e);
                    }
                    let yes = self.exec(env.clone(), then_todo)?;
                    let no = self.exec(env, todo)?;
                    let out = branch(&cond, yes, no);
                    return Ok(Outcome {
                        ok: and(ok, and(safe, out.ok)),
                        next: out.next,
                    });
                }
                HirStmt::Return { .. } => break,
                HirStmt::Goto { target, args, .. } => {
                    let (safe, payload) = self.payload(&env, args)?;
                    env.then_goto = None;
                    let out = self.leave(env, *target, payload)?;
                    return Ok(Outcome {
                        ok: and(ok, and(safe, out.ok)),
                        next: out.next,
                    });
                }
                HirStmt::Raise { event, args, span } => {
                    let HirExprKind::EventRef(eid) = event.kind else {
                        return unsupported("it raises an event held in a variable", *span);
                    };
                    let (safe, payload) = self.payload(&env, args)?;
                    env.then_goto = None;
                    env.jumps += 1;
                    if env.jumps > self.spec.states.len() * 2 {
                        return unsupported("its 'raise's may never end", *span);
                    }
                    let out = self.dispatch(env, eid, payload)?;
                    return Ok(Outcome {
                        ok: and(ok, and(safe, out.ok)),
                        next: out.next,
                    });
                }
                HirStmt::While { span, .. } | HirStmt::Foreach { span, .. } => {
                    return unsupported("it has a loop", *span);
                }
                other => {
                    let span = stmt_span(other).unwrap_or(self.spec.span);
                    return unsupported("it has a statement that ghost state cannot follow", span);
                }
            }
        }
        let out = self.finish(env)?;
        Ok(Outcome {
            ok: and(ok, out.ok),
            next: out.next,
        })
    }

    fn payload(
        &self,
        env: &Env,
        args: &[HirExpr],
    ) -> Result<(String, Option<String>), Unsupported> {
        let mut safe = "True".to_string();
        let mut values = Vec::new();
        for a in args {
            let (s, v) = self.value(env, a)?;
            safe = and(safe, s);
            values.push(v);
        }
        let value = match values.len() {
            0 => None,
            1 => values.pop(),
            _ => Some(format!("({})", values.join(", "))),
        };
        Ok((safe, value))
    }

    fn value(&self, env: &Env, e: &HirExpr) -> Result<(String, String), Unsupported> {
        self.check(e)?;
        Ok((self.no_failure(env, e)?, self.cx(env).emit_val(e)))
    }

    fn check(&self, e: &HirExpr) -> Result<(), Unsupported> {
        match self.cannot_translate(e, false) {
            Some(why) => unsupported(format!("it {why}"), e.span),
            None => Ok(()),
        }
    }

    /// Why `e` has no meaning as a pure function of the spec's own state and the payload.
    fn cannot_translate(&self, e: &HirExpr, quantifiers: bool) -> Option<&'static str> {
        if expr_uses_world_state(self.core, e) {
            return Some("reads the state of machines or messages");
        }
        match &e.kind {
            HirExprKind::Nondet
            | HirExprKind::FairNondet
            | HirExprKind::Choose(_)
            | HirExprKind::Call { .. }
            | HirExprKind::New { .. } => return Some("makes a choice"),
            HirExprKind::This(_) | HirExprKind::Error => return Some("uses 'this'"),
            HirExprKind::PureCall { pure, .. } if self.pures.state_dep_pures.contains(pure) => {
                return Some("reads the state of machines or messages");
            }
            HirExprKind::Quant { binders, body, .. } => {
                if !quantifiers {
                    return Some("decides on a quantified formula");
                }
                if can_fail(body) {
                    return Some("has a lookup inside a quantifier");
                }
                let over_world = (binders.iter())
                    .filter_map(|b| self.core.vars.get(b.0 as usize))
                    .any(|v| {
                        matches!(
                            v.ty,
                            PType::Machine
                                | PType::NamedMachine(_)
                                | PType::Event
                                | PType::EventInstance(_)
                        )
                    });
                if over_world {
                    return Some("quantifies over machines or messages");
                }
            }
            _ => {}
        }
        (children(e).into_iter()).find_map(|c| self.cannot_translate(c, quantifiers))
    }

    /// The condition for evaluating `e` without an error.
    fn no_failure(&self, env: &Env, e: &HirExpr) -> Result<String, Unsupported> {
        if !can_fail(e) {
            return Ok("True".into());
        }
        if let HirExprKind::Binary { op, lhs, rhs } = &e.kind
            && matches!(op, BinOp::And | BinOp::Or | BinOp::Implies)
        {
            // The right side only runs if the left side does not decide.
            let left = self.no_failure(env, lhs)?;
            let right = self.no_failure(env, rhs)?;
            if right == "True" {
                return Ok(left);
            }
            let l = self.cx(env).emit_prop(lhs);
            let runs = if *op == BinOp::Or {
                format!("¬ ({l})")
            } else {
                l
            };
            return Ok(and(left, format!("({runs} → {right})")));
        }
        if let HirExprKind::If(parts) = &e.kind {
            let ok = self.no_failure(env, &parts[0])?;
            let cond = self.cx(env).emit_prop(&parts[0]);
            let then = self.no_failure(env, &parts[1])?;
            let other = self.no_failure(env, &parts[2])?;
            return Ok(and(
                ok,
                format!("(({cond} → {then}) ∧ (¬ ({cond}) → {other}))"),
            ));
        }
        let mut ok = "True".to_string();
        for c in children(e) {
            ok = and(ok, self.no_failure(env, c)?);
        }
        let mut cx = self.cx(env);
        match &e.kind {
            HirExprKind::Index { base, index } => {
                let (b, i) = (cx.emit_val(base), cx.emit_val(index));
                ok = and(ok, in_range(&base.ty, &b, &i));
            }
            HirExprKind::Binary {
                op: BinOp::Div | BinOp::Mod,
                rhs,
                ..
            } => ok = and(ok, format!("({} ≠ 0)", cx.emit_val(rhs))),
            HirExprKind::Cast { expr, target, .. } => {
                if let Some(Cast::IntToEnum(en)) = cast_of(&expr.ty, target) {
                    ok = and(ok, is_enum_value(self.core, en, &cx.emit_val(expr)));
                }
            }
            HirExprKind::Collection {
                op: CollectionOp::Value,
                args,
            } => ok = and(ok, format!("({} ≠ none)", cx.emit_val(&args[0]))),
            HirExprKind::Collection {
                op: op @ (CollectionOp::Slice | CollectionOp::Least | CollectionOp::Greatest),
                args,
            } => {
                let names: Vec<String> = args.iter().map(|a| cx.emit_val(a)).collect();
                if let Some(works) = built_in_works(*op, &names, &args[0].ty) {
                    ok = and(ok, works);
                }
            }
            HirExprKind::Collection {
                op: CollectionOp::Literal,
                args,
            } if matches!(e.ty, PType::Map(..)) => {
                for (i, j) in keys_to_compare(args) {
                    let (k, l) = (cx.emit_val(&args[i]), cx.emit_val(&args[j]));
                    ok = and(ok, format!("({k} ≠ {l})"));
                }
            }
            _ => {}
        }
        Ok(ok)
    }

    fn read(&self, env: &Env, lv: &HirLValue) -> Result<(String, String), Unsupported> {
        match &lv.kind {
            HirLValueKind::Var(v) => match env.vars.get(v) {
                Some(value) => Ok(("True".into(), value.clone())),
                None => unsupported("it uses an unknown variable", lv.span),
            },
            HirLValueKind::NamedField(base, field, _) => {
                let (safe, b) = self.read(env, base)?;
                Ok((safe, format!("({b}).{}", sanitize_ident(field))))
            }
            HirLValueKind::Index(base, index) => {
                let (safe, b) = self.read(env, base)?;
                let (safe_index, i) = self.value(env, index)?;
                let ok = and(safe, and(safe_index, in_range(&base.ty, &b, &i)));
                let default = self.types.default_expr(self.core, &lv.ty);
                match base.ty {
                    PType::Map(..) => Ok((ok, format!("((({b}).get {i}).getD {default})"))),
                    _ => unsupported("it changes a sequence", lv.span),
                }
            }
            HirLValueKind::TupleIndex(..) | HirLValueKind::Error => {
                unsupported("it changes part of a tuple", lv.span)
            }
        }
    }

    fn write(&self, env: &mut Env, lv: &HirLValue, value: String) -> Result<String, Unsupported> {
        match &lv.kind {
            HirLValueKind::Var(v) => {
                env.vars.insert(*v, value);
                Ok("True".into())
            }
            HirLValueKind::NamedField(base, field, _) => {
                let (safe, b) = self.read(env, base)?;
                let new = format!("{{ {b} with {} := {value} }}", sanitize_ident(field));
                Ok(and(safe, self.write(env, base, new)?))
            }
            HirLValueKind::Index(base, index) if matches!(base.ty, PType::Map(..)) => {
                let (safe, b) = self.read(env, base)?;
                let (safe_index, i) = self.value(env, index)?;
                let new = format!("(PLean.PMap.put {b} {i} {value})");
                Ok(and(safe, and(safe_index, self.write(env, base, new)?)))
            }
            HirLValueKind::Index(..) => unsupported("it changes a sequence", lv.span),
            HirLValueKind::TupleIndex(..) | HirLValueKind::Error => {
                unsupported("it changes part of a tuple", lv.span)
            }
        }
    }
}

fn in_range(collection: &PType, c: &str, index: &str) -> String {
    match collection {
        PType::Map(..) => format!("({index} ∈ {c})"),
        _ => format!("(0 ≤ {index} ∧ {index} < Int.ofNat ({c}).length)"),
    }
}

fn branch(cond: &str, yes: Outcome, no: Outcome) -> Outcome {
    let ok = if yes.ok == no.ok {
        yes.ok
    } else {
        let implied = |c: String, ok: String| match ok.as_str() {
            "True" => ok,
            _ => format!("({c} → {ok})"),
        };
        and(
            implied(format!("({cond})"), yes.ok),
            implied(format!("¬ ({cond})"), no.ok),
        )
    };
    let mut next = yes.next;
    for (field, value) in &mut next {
        if let Some(other) = no.next.get(field)
            && other != value
        {
            *value = format!("(if {cond} then {value} else {other})");
        }
    }
    Outcome { ok, next }
}

/// Whether sets or maps are compared, which spec code does by content.
pub(crate) fn compares_containers(lhs: &HirExpr, rhs: &HirExpr) -> bool {
    is_extensional_container(&lhs.ty) || is_extensional_container(&rhs.ty)
}

// ---- What PLean cannot release one at a time ----

/// The first thing in the machines' code that keeps PLean from tracking what the specs see.
fn untracked(core: &CoreProgram) -> Option<Unsupported> {
    let mut todo: Vec<FunId> = Vec::new();
    for m in &core.machines {
        if m.kind != MachineKind::Machine {
            continue;
        }
        for st in &m.states {
            todo.extend(st.entry.iter().chain(&st.exit));
            todo.extend(st.handlers.iter().filter_map(|(_, action)| match action {
                HirStateAction::Do { handler, .. } => Some(*handler),
                HirStateAction::Goto { transition_fn, .. } => *transition_fn,
                _ => None,
            }));
        }
    }
    let mut seen = BTreeSet::new();
    let mut found = None;
    while let Some(f) = todo.pop() {
        if !seen.insert(f) {
            continue;
        }
        let Some(fun) = core.funs.get(f.0 as usize) else {
            continue;
        };
        visit(&fun.body, &mut |s| match s {
            HirStmt::Send { event, span, .. } | HirStmt::Announce { event, span, .. }
                if !matches!(event.kind, HirExprKind::EventRef(_)) =>
            {
                let why = "a machine sends an event held in a variable".into();
                found.get_or_insert(Unsupported { why, span: *span });
            }
            HirStmt::While { body, .. } | HirStmt::Foreach { body, .. } => {
                visit(std::slice::from_ref(body), &mut |s| {
                    if let HirStmt::Announce { span, .. } = s {
                        let why = "a machine uses 'announce' in a loop".into();
                        found.get_or_insert(Unsupported { why, span: *span });
                    }
                });
            }
            HirStmt::Receive { cases, .. } => todo.extend(cases.iter().map(|c| c.handler)),
            _ => {}
        });
    }
    found
}

pub(crate) fn visit<'s>(stmts: &'s [HirStmt], f: &mut dyn FnMut(&'s HirStmt)) {
    for s in stmts {
        f(s);
        match s {
            HirStmt::Block(ss, _) => visit(ss, f),
            HirStmt::If {
                then_branch,
                else_branch,
                ..
            } => {
                visit(std::slice::from_ref(then_branch), f);
                if let Some(e) = else_branch {
                    visit(std::slice::from_ref(e), f);
                }
            }
            HirStmt::While { body, .. } | HirStmt::Foreach { body, .. } => {
                visit(std::slice::from_ref(body), f);
            }
            _ => {}
        }
    }
}

fn stmt_span(s: &HirStmt) -> Option<Span> {
    match s {
        HirStmt::Assume { span, .. }
        | HirStmt::Insert { span, .. }
        | HirStmt::Add { span, .. }
        | HirStmt::Remove { span, .. }
        | HirStmt::Ctor { span, .. }
        | HirStmt::FunCall { span, .. }
        | HirStmt::Send { span, .. }
        | HirStmt::Announce { span, .. }
        | HirStmt::Receive { span, .. }
        | HirStmt::Break(span)
        | HirStmt::Continue(span)
        | HirStmt::Error(span) => Some(*span),
        _ => None,
    }
}
