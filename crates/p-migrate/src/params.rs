//! The payload of a start state becomes parameters of the machine: one for each part of a record or
//! a tuple, or one for all of it. A field that only keeps a part of the payload is that parameter.

use std::collections::BTreeSet;

use p_sema::SymbolRef;
use p_sema::hir::{MachineId, StateId, VarId, VarRole};
use p_sema::ty::{PType, is_same_type};
use p_span::Span;
use p_syntax::ast::{
    Expr, FunBody, HandlerRef, Ident, LValue, MachineDecl, ModExpr, ProgramFile, StateItem, Stmt,
    TopDecl, TypeExpr,
};
use p_syntax::{Token, TokenKind};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::loops::changed_in;
use crate::{Facts, Migrator};

/// What becomes of the payload of one machine.
#[derive(Clone)]
pub struct Setup {
    /// The names of the parts of the payload, or nothing if there is one parameter for all of it.
    pub labels: Option<Vec<String>>,
    /// The name and the type of each parameter.
    pub params: Vec<(String, String)>,
    /// The fields that become parameters.
    pub fields: FxHashSet<Span>,
    /// The statements that only fill these fields.
    pub copies: Vec<Span>,
    /// Where the entry code reads a part, and the new name of that.
    pub uses: Vec<(Span, String)>,
    pub entry: Entry,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Entry {
    /// Only the start state uses the entry code, so its parameter goes.
    Own,
    /// The entry code changes the payload, so it keeps a variable for it.
    Changed,
    /// `entry F;`, and `F` is also called elsewhere.
    Called,
    /// Code also goes to the start state, so another one gets the parameter.
    InFront,
}

/// The entry code of a start state and its payload.
#[derive(Clone, Copy)]
struct Start<'a> {
    decl: &'a MachineDecl,
    machine: MachineId,
    state: StateId,
    param: &'a Ident,
    ty: &'a TypeExpr,
    body: &'a FunBody,
    /// Whether nothing else runs this code.
    is_own: bool,
}

impl Migrator<'_> {
    /// Decides for all machines. `None` if a person has to write the parameters.
    pub(crate) fn plan_params(
        &mut self,
        files: &[ProgramFile],
        facts: &Facts,
    ) -> FxHashMap<MachineId, Option<Setup>> {
        let decls = files.iter().flat_map(|f| &f.decls);
        let starts = decls.filter_map(|decl| match decl {
            TopDecl::Machine(d) => self.start(d),
            _ => None,
        });
        let starts: Vec<Start> = starts.collect();
        let mut setups = FxHashMap::default();
        for first in &starts {
            if setups.contains_key(&first.machine) {
                continue;
            }
            // One machine can only replace another one if both have the same parameters.
            let mut names = BTreeSet::from([self.key(first.machine)]);
            loop {
                let known = names.len();
                for (a, b) in &facts.pairs {
                    if names.contains(a) || names.contains(b) {
                        names.extend([a.clone(), b.clone()]);
                    }
                }
                if names.len() == known {
                    break;
                }
            }
            let group = starts
                .iter()
                .filter(|s| names.contains(&self.key(s.machine)));
            let group: Vec<Start> = group.copied().collect();
            let can_split = names.is_disjoint(&facts.computed);
            let setup = if !names.is_disjoint(&facts.behind) {
                None
            } else if names.len() == 1 {
                let setup = self.setup(first, files, can_split, None);
                setup.map(|s| vec![s])
            } else {
                self.setups_of(&group, can_split, files)
            };
            let mut setup = setup.unwrap_or_default().into_iter();
            for start in &group {
                setups.insert(start.machine, setup.next());
            }
        }
        setups
    }

    /// The parameters of machines that need the same ones.
    fn setups_of(
        &mut self,
        group: &[Start],
        can_split: bool,
        files: &[ProgramFile],
    ) -> Option<Vec<Setup>> {
        for is_split in [true, false] {
            for first in group.iter().filter(|_| can_split || !is_split) {
                let Some(setup) = self.setup(first, files, is_split, Some(&[])) else {
                    continue;
                };
                let names: Vec<String> =
                    setup.params.iter().map(|(name, _)| name.clone()).collect();
                let all = group.iter();
                let all = all.map(|s| self.setup(s, files, is_split, Some(&names)));
                let all: Option<Vec<Setup>> = all.collect();
                if let Some(all) = all.filter(|a| a.iter().all(|s| s.labels.is_some() == is_split))
                {
                    return Some(all);
                }
            }
        }
        None
    }

    /// A name that is the same in each project that has this machine.
    pub(crate) fn key(&self, machine: MachineId) -> String {
        let machine = &self.program.machines[machine.0 as usize];
        format!("{}: {}", self.sm.file(machine.span.file).name, machine.name)
    }

    fn key_of(&self, name: &Ident) -> Option<String> {
        let name = self.program.full_name(name);
        let id = self.program.machine_by_name.get(&name);
        id.map(|id| self.key(*id))
    }

    /// The machines that replace each other in a module, and those behind an interface.
    pub(crate) fn bindings(&mut self, e: &ModExpr) {
        match e {
            ModExpr::Primitive(machines, _) => {
                for m in machines {
                    let Some(interface) = &m.interface else {
                        continue;
                    };
                    match (self.key_of(interface), self.key_of(&m.machine)) {
                        (Some(a), Some(b)) => {
                            self.facts.pairs.insert((a, b));
                        }
                        (None, Some(b)) => {
                            self.facts.behind.insert(b);
                        }
                        _ => {}
                    }
                }
            }
            ModExpr::Named(_) | ModExpr::Error(_) => {}
            ModExpr::Compose(parts, _) | ModExpr::Union(parts, _) => {
                parts.iter().for_each(|p| self.bindings(p));
            }
            ModExpr::Replace {
                old, new, inner, ..
            } => {
                if let (Some(a), Some(b)) = (self.key_of(old), self.key_of(new)) {
                    self.facts.pairs.insert((a, b));
                }
                self.bindings(inner);
            }
            ModExpr::Assert(_, inner, _)
            | ModExpr::HideEvents(_, inner, _)
            | ModExpr::HideInterfaces(_, inner, _)
            | ModExpr::Rename { inner, .. }
            | ModExpr::Main { inner, .. } => self.bindings(inner),
        }
    }

    /// The entry code of the start state, if it takes a payload. That of a spec never does, nor that
    /// of a machine with parameters.
    fn start<'a>(&self, d: &'a MachineDecl) -> Option<Start<'a>> {
        let name = self.program.full_name(&d.name);
        let id = *self.program.machine_by_name.get(&name)?;
        let state = d.states.iter().find(|s| s.is_start)?;
        let entry = state.items.iter().find_map(|item| match item {
            StateItem::Entry(entry, _) => Some(entry),
            _ => None,
        })?;
        let machine = &self.program.machines[id.0 as usize];
        let state = machine.start_state?;
        match entry {
            HandlerRef::Anon(handler) => {
                let param = handler.param.as_ref()?;
                Some(Start {
                    decl: d,
                    machine: id,
                    state,
                    param: &param.name,
                    ty: param.ty.as_ref()?,
                    body: &handler.body,
                    is_own: true,
                })
            }
            HandlerRef::Named(name) => {
                let fun = d.funs.iter().find(|f| f.name.name == name.name)?;
                let param = fun.params.first()?;
                let calls = self.symbol_of(name.span)?;
                let calls = self.program.index.references_of(calls).iter();
                let others = calls.filter(|at| **at != name.span && **at != fun.name.span);
                Some(Start {
                    decl: d,
                    machine: id,
                    state,
                    param: &param.name,
                    ty: &param.ty,
                    body: fun.body.as_ref()?,
                    is_own: others.count() == 0,
                })
            }
        }
    }

    /// `names` is for a machine that has the same parameters as others: those that they need to
    /// have, or nothing if this is the first one. `None` if it cannot have them.
    fn setup(
        &mut self,
        start: &Start,
        files: &[ProgramFile],
        can_split: bool,
        names: Option<&[String]>,
    ) -> Option<Setup> {
        let (d, id) = (start.decl, start.machine);
        let program = self.program;
        let Some(SymbolRef::Var(payload)) = self.symbol_of(start.param.span) else {
            return None;
        };
        let uses = program.index.references_of(SymbolRef::Var(payload));
        let uses: Vec<Span> = (uses.iter().copied())
            .filter(|at| *at != start.param.span)
            .collect();
        let goes_there = |(at, symbol): &(Span, SymbolRef)| {
            let is_question = || {
                let before = self.modules.source_of(at.file).token_before(at.start);
                before.is_some_and(|t| t.kind == TokenKind::Is)
            };
            *symbol == SymbolRef::State(id, start.state) && !is_question()
        };
        // The declaration of the state is one.
        let entry = if self.symbols_in(d.span).filter(goes_there).count() > 1 {
            Entry::InFront
        } else if !start.is_own {
            Entry::Called
        } else if changed_in(start.body).iter().any(|at| uses.contains(at)) {
            Entry::Changed
        } else {
            Entry::Own
        };

        let ty = self.record_type(start.ty, files);
        let parts = match ty {
            TypeExpr::NamedTuple(fields, _) => {
                let parts = fields.iter();
                parts
                    .map(|(name, ty)| (name.name.to_string(), ty))
                    .collect()
            }
            TypeExpr::Tuple(fields, _) if fields.len() > 1 => {
                let parts = fields.iter().enumerate();
                parts.map(|(n, ty)| (n.to_string(), ty)).collect()
            }
            _ => Vec::new(),
        };
        // Where the entry code reads which part.
        let reads: Option<Vec<(Span, usize)>> = (uses.iter())
            .map(|at| {
                let (place, label) = self.part_of(*at)?;
                let part = parts.iter().position(|(name, _)| name == label)?;
                Some((place, part))
            })
            .collect();
        let is_split = entry == Entry::Own && can_split && !parts.is_empty();
        let (parts, reads, labels) = match reads.filter(|_| is_split) {
            Some(reads) => {
                let labels = parts.iter().map(|(name, _)| name.clone()).collect();
                (parts, reads, Some(labels))
            }
            None => {
                // An unnamed tuple with one part is just this part now.
                let is_one = matches!(ty, TypeExpr::Tuple(..));
                let place = |at: &Span| match self.part_of(*at) {
                    Some((place, "0")) if is_one && parts.is_empty() => (place, 0),
                    _ => (*at, 0),
                };
                let reads = uses.iter().map(place).collect();
                (vec![(start.param.name.to_string(), start.ty)], reads, None)
            }
        };

        let mut setup = Setup {
            labels,
            params: Vec::new(),
            fields: FxHashSet::default(),
            copies: Vec::new(),
            uses: Vec::new(),
            entry,
        };
        for (n, (label, ty)) in parts.iter().enumerate() {
            let reads: Vec<Span> = (reads.iter())
                .filter(|(_, part)| *part == n)
                .map(|(place, _)| *place)
                .collect();
            let field = (entry == Entry::Own && names.is_none())
                .then(|| self.field_with(d, start, &reads))
                .flatten();
            let label = match label.parse::<usize>() {
                Ok(n) => format!("{}_{n}", start.param.as_str()),
                Err(_) => label.clone(),
            };
            // The variable that the entry code keeps would hide it.
            let is_free = |name: &str| {
                (entry != Entry::Changed || name != start.param.as_str())
                    && self.is_free(d, start, name, payload)
            };
            let name = match (&field, names.and_then(|names| names.get(n))) {
                (Some((name, ..)), _) => name.clone(),
                (None, Some(name)) if is_free(name) => name.clone(),
                (None, Some(_)) => return None,
                (None, None) if is_free(&label) => label,
                (None, None) => self.new_inner_name(&format!("start_{label}"), &setup.params),
            };
            if let Some((_, var, copy)) = field {
                setup.fields.insert(var);
                setup.copies.push(copy);
            }
            if entry == Entry::Own {
                let uses = reads.into_iter().map(|at| (at, name.clone()));
                setup.uses.extend(uses);
            }
            setup.params.push((name, self.type_text(ty)));
        }
        Some(setup)
    }

    /// All names in this part of a file, and what they stand for.
    fn symbols_in(&self, part: Span) -> impl Iterator<Item = (Span, SymbolRef)> + '_ {
        let symbols = self.program.index.span_to_symbol.iter().copied();
        symbols.filter(move |(at, _)| {
            at.file == part.file && part.start <= at.start && at.end <= part.end
        })
    }

    /// `.x` or `.0` behind a name: the place with the name, and what is read.
    fn part_of(&self, name: Span) -> Option<(Span, &str)> {
        let source = self.modules.source_of(name.file);
        let dot = source.next_token(name.end)?;
        let label = source.next_token(dot.span.end)?;
        let is_part = dot.kind == TokenKind::Dot;
        is_part.then(|| (name.merge(label.span), source.slice(label.span)))
    }

    /// Whether a parameter of the machine can have this name without taking it from something else.
    fn is_free(&self, d: &MachineDecl, start: &Start, name: &str, payload: VarId) -> bool {
        let source = self.modules.source_of(d.span.file);
        // A field cannot have the name of a constant.
        if self.program.const_by_name.contains_key(name)
            || self.program.global_param_by_name.contains_key(name)
        {
            return false;
        }
        let named = self.symbols_in(d.span);
        let mut named = named.filter(|(at, _)| source.slice(*at) == name);
        let body = start.body.span;
        named.all(|(at, symbol)| match symbol {
            SymbolRef::Var(var) if var == payload => true,
            // It hides the parameter of the machine, but not where the payload is read.
            SymbolRef::Var(var) => {
                let is_outside =
                    at.file != body.file || at.end <= body.start || body.end <= at.start;
                self.program.vars[var.0 as usize].role == VarRole::Param && is_outside
            }
            _ => false,
        })
    }

    /// A field that has this part of the payload from the start of the entry code on, and nothing
    /// else ever: its name, its declaration and the statement that fills it.
    fn field_with(
        &self,
        d: &MachineDecl,
        start: &Start,
        reads: &[Span],
    ) -> Option<(String, Span, Span)> {
        let stmts = &start.body.stmts;
        stmts.iter().find_map(|stmt| {
            let Stmt::Assign {
                lhs: LValue::Var(field),
                rhs,
                span,
            } = stmt
            else {
                return None;
            };
            let Some(SymbolRef::Var(id)) = self.symbol_of(field.span) else {
                return None;
            };
            let var = &self.program.vars[id.0 as usize];
            let is_plain = !var.is_ghost && var.init.is_none();
            let is_same = |ty: &PType| is_same_type(ty, &var.ty, self.program);
            let before = Span {
                end: span.start,
                ..start.body.span
            };
            let can_go = reads.contains(&rhs.span())
                && is_plain
                && self.type_of(rhs.span()).is_some_and(is_same)
                && self.is_set_once(d, id)
                && !self.may_notice(before, id)
                && self.is_free_field(start, field.as_str(), id);
            can_go.then(|| (field.name.to_string(), var.span, *span))
        })
    }

    /// Whether nothing in the entry code hides the field.
    fn is_free_field(&self, start: &Start, name: &str, field: VarId) -> bool {
        let source = self.modules.source_of(start.body.span.file);
        let mut named = self.symbols_in(start.body.span);
        named.all(|(at, symbol)| source.slice(at) != name || symbol == SymbolRef::Var(field))
    }

    fn is_set_once(&self, d: &MachineDecl, field: VarId) -> bool {
        let handlers = d.states.iter().flat_map(|s| &s.items);
        let handlers = handlers.filter_map(|item| match item {
            StateItem::Entry(HandlerRef::Anon(h), _)
            | StateItem::Exit(HandlerRef::Anon(h), _)
            | StateItem::OnDo {
                handler: HandlerRef::Anon(h),
                ..
            }
            | StateItem::OnGoto {
                handler: Some(HandlerRef::Anon(h)),
                ..
            } => Some(&h.body),
            StateItem::Action(action) => Some(&action.handler.body),
            _ => None,
        });
        let bodies = d
            .funs
            .iter()
            .filter_map(|f| f.body.as_ref())
            .chain(handlers);
        let uses = self.program.index.references_of(SymbolRef::Var(field));
        let changes = bodies.flat_map(changed_in).filter(|at| uses.contains(at));
        // `x = queue.popFront()` changes a field, too.
        let source = self.modules.source_of(d.span.file);
        let pops = |t: &Token| matches!(source.slice(t.span), "popFront" | "popBack");
        let mut tokens = source.tokens_in(d.span.start, d.span.end).iter();
        changes.count() == 1 && !tokens.any(pops)
    }

    /// Whether this code can end early or read the field, by itself or through a function.
    fn may_notice(&self, code: Span, field: VarId) -> bool {
        use TokenKind::*;
        let source = self.modules.source_of(code.file);
        let mut tokens = source.tokens_in(code.start, code.end).iter();
        tokens.any(|t| matches!(t.kind, Return | Goto | Raise | Receive))
            || self.symbols_in(code).any(|(_, symbol)| {
                symbol == SymbolRef::Var(field) || matches!(symbol, SymbolRef::Fun(_))
            })
    }

    /// What a `type` stands for.
    fn record_type<'a>(&self, ty: &'a TypeExpr, files: &'a [ProgramFile]) -> &'a TypeExpr {
        let TypeExpr::Named(name) = ty else {
            return ty;
        };
        let mut decls = files.iter().flat_map(|f| &f.decls);
        let found = decls.find_map(|d| match d {
            TopDecl::TypeDef(d) if d.name.name == name.name => d.ty.as_ref(),
            _ => None,
        });
        found.map_or(ty, |found| self.record_type(found, files))
    }

    /// The text of a type, on one line and in the new form.
    fn type_text(&self, ty: &TypeExpr) -> String {
        let list = |types: &[TypeExpr]| {
            let types: Vec<String> = types.iter().map(|t| self.type_text(t)).collect();
            types.join(", ")
        };
        match ty {
            TypeExpr::Seq(t, _) => format!("seq[{}]", self.type_text(t)),
            TypeExpr::Set(t, _) => format!("set[{}]", self.type_text(t)),
            TypeExpr::Option(t, _) => format!("option[{}]", self.type_text(t)),
            TypeExpr::Map(k, v, _) => format!("map[{}, {}]", self.type_text(k), self.type_text(v)),
            TypeExpr::Tuple(types, _) if types.len() == 1 => list(types),
            TypeExpr::Tuple(types, _) => format!("({})", list(types)),
            TypeExpr::NamedTuple(fields, _) => {
                let field = |(name, ty): &(Ident, TypeExpr)| {
                    format!("{}: {}", name.as_str(), self.type_text(ty))
                };
                let fields: Vec<String> = fields.iter().map(field).collect();
                format!("({})", fields.join(", "))
            }
            _ => self
                .modules
                .source_of(ty.span().file)
                .slice(ty.span())
                .to_string(),
        }
    }

    /// Writes the parameters of a machine, and what changes in its entry code.
    pub(crate) fn write_setup(&mut self, d: &MachineDecl, setup: &Setup) {
        let params = setup.params.iter();
        let params: Vec<String> = params.map(|(name, ty)| format!("{name}: {ty}")).collect();
        let text = format!("({})", params.join(", "));
        self.edits.insert_after(d.name.span.end, &text);
        for decl in &d.vars {
            self.drop_names(decl, &setup.fields);
        }
        for copy in &setup.copies {
            self.edits.remove_line(*copy);
        }
        for (at, name) in &setup.uses {
            self.edits.replace_for_good(at.start, at.end, name);
        }
        let name = &setup.params[0].0;
        let Some(state) = d.states.iter().find(|s| s.is_start) else {
            return;
        };
        let entry = state.items.iter().find_map(|item| match item {
            StateItem::Entry(entry, _) => Some(entry),
            _ => None,
        });
        match (setup.entry, entry) {
            (Entry::InFront, _) => {
                let new = self.new_inner_name("Start", &[]);
                let word = self.edits.next_token(state.span.start);
                let word = word.map_or(state.span.start, |t| t.span.end);
                let next = self.edits.next_token(word).map_or(word, |t| t.span.start);
                let line = self.edits.text[..state.span.start as usize]
                    .rsplit('\n')
                    .next();
                let line = line.unwrap_or("");
                let indent = &line[..line.len() - line.trim_start().len()];
                let goto = format!("goto {}, {name};", state.name.as_str());
                let front = format!("start state {new} {{ entry {{ {goto} }} }}\n{indent}");
                self.edits.replace(state.span.start, next, &front);
            }
            (Entry::Called, Some(HandlerRef::Named(fun))) => {
                let end = self
                    .edits
                    .next_token(fun.span.end)
                    .map_or(fun.span.end, |t| t.span.end);
                let call = format!("{{ {}({name}); }}", fun.as_str());
                self.edits.replace(fun.span.start, end, &call);
            }
            (_, Some(entry)) => {
                let Some(start) = self.start(d) else {
                    return;
                };
                self.remove_param(start.param.span.merge(start.ty.span()), entry);
                if setup.entry == Entry::Changed {
                    let vars = start.body.vars.iter().map(|v| v.span.start);
                    let stmts = start.body.stmts.iter().map(|s| s.span().start);
                    if let Some(first) = vars.chain(stmts).next() {
                        let (old, ty) = (start.param.as_str(), &setup.params[0].1);
                        let space = self.space_before(start.body.span.start + 1, first);
                        let copy = format!("var {old}: {ty} = {name};{space}");
                        self.edits.insert_before(first, &copy);
                    }
                }
            }
            _ => {}
        }
    }

    /// `(x: T)` of entry code goes, and only `x: T` for a function.
    fn remove_param(&mut self, param: Span, entry: &HandlerRef) {
        let open = self.edits.token_before(param.start);
        let close = self.edits.next_token(param.end);
        let (Some(open), Some(close)) = (open, close) else {
            return;
        };
        if let HandlerRef::Anon(_) = entry {
            let word = self.edits.token_before(open.span.start);
            let start = word.map_or(open.span.start, |t| t.span.end);
            self.edits.replace_for_good(start, close.span.end, "");
        } else {
            self.edits
                .replace_for_good(open.span.end, close.span.start, "");
        }
    }

    /// The arguments of `new M(..)`.
    pub(crate) fn created(&mut self, machine: MachineId, args: &[Expr]) {
        let is_split = match args {
            [Expr::NamedTuple(..) | Expr::Tuple(..)] | [_, _, ..] => true,
            [arg] => is_path(arg),
            [] => false,
        };
        if !is_split {
            let key = self.key(machine);
            self.facts.computed.insert(key);
        }
        let Some(Some(setup)) = self.setups.get(&machine) else {
            self.pack(args);
            return;
        };
        let Some(labels) = &setup.labels else {
            self.pack(args);
            return;
        };
        let names: Vec<&String> = setup.params.iter().map(|(name, _)| name).collect();
        let [arg] = args else {
            return;
        };
        let place = self.outside(arg);
        match arg {
            Expr::NamedTuple(fields, _) => {
                for (label, _) in fields {
                    let part = labels.iter().position(|l| l == label.as_str());
                    if let Some(name) = part.map(|n| names[n])
                        && name != label.as_str()
                    {
                        self.edits.replace(label.span.start, label.span.end, name);
                    }
                }
                if let (Some((first, _)), Some((_, last))) = (fields.first(), fields.last()) {
                    let end = self.outside(last).end;
                    self.edits.replace(place.start, first.span.start, "");
                    self.edits.replace(end, place.end, "");
                }
            }
            Expr::Tuple(values, _) => {
                if let [first, .., last] = &values[..] {
                    let (start, end) = (self.outside(first).start, self.outside(last).end);
                    self.edits.replace(place.start, start, "");
                    self.edits.replace(end, place.end, "");
                }
            }
            _ => {
                let of = self.edits.take(self.place(arg));
                let is_record = labels.iter().all(|l| l.parse::<usize>().is_err());
                let arg = |(name, label): (&&String, &String)| match is_record {
                    true => format!("{name} = {of}.{label}"),
                    false => format!("{of}.{label}"),
                };
                let args: Vec<String> = names.iter().zip(labels).map(arg).collect();
                self.edits.replace_all(place, args.join(", "));
            }
        }
    }
}

/// Whether `e` can be read more than once: a name, or a field of one.
fn is_path(e: &Expr) -> bool {
    match e {
        Expr::Ident(_) => true,
        Expr::FieldAccess { base, .. } | Expr::TupleAccess { base, .. } => is_path(base),
        _ => false,
    }
}
