#![forbid(unsafe_code)]
//! Rewrites a model from the syntax of P 3 to that of P 4.
//!
//! Each change is one-to-one: the new form means the same, and the rest of the text stays as it is.
//! What a change needs to know, such as whether `x += (y)` is about a set or a sequence, comes from
//! the semantic analysis, so only a model without errors can be migrated.
//!
//! Some forms have no counterpart that is always right, for example `null`. They are left as they
//! are, with a note that says what to do.

mod code;
mod decls;
mod edits;
mod loops;
mod params;
mod tests;

use std::collections::BTreeSet;

use p_diag::Diagnostic;
use p_sema::hir::MachineId;
use p_sema::ty::{PType, TypeId};
use p_sema::{Program, SymbolRef};
use p_span::{FileId, SourceMap, Span};
use p_syntax::TokenKind;
use p_syntax::ast::{ProgramFile, TopDecl};
use rustc_hash::FxHashMap;

use crate::edits::Edits;
use crate::loops::LoopVar;
use crate::params::Setup;

#[derive(Debug, Clone)]
pub struct Options {
    /// Adds `[buffer = queue]` to each machine that takes messages. P 3 has no other buffer, and the
    /// default of P 4 is a bag.
    pub keep_queues: bool,
    /// The tests that keep the old form, because they do not define what the model leaves open.
    pub open_tests: BTreeSet<String>,
    /// What the other projects do that share files with this one.
    pub others: Facts,
}

/// What a project does with the machines that it may share with others.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Facts {
    /// Whether one machine may halt another, which is a message to any machine.
    pub is_halted: bool,
    /// The machines that are created with a payload that is computed there, such as `new M(f())`.
    pub computed: BTreeSet<String>,
    /// `{ A -> B }` or `replace A with B`.
    pub pairs: BTreeSet<(String, String)>,
    /// The machines behind an interface.
    pub behind: BTreeSet<String>,
}

impl Facts {
    pub fn merge(&mut self, other: &Facts) {
        self.is_halted |= other.is_halted;
        self.computed.extend(other.computed.iter().cloned());
        self.pairs.extend(other.pairs.iter().cloned());
        self.behind.extend(other.behind.iter().cloned());
    }
}

impl Default for Options {
    fn default() -> Self {
        Self {
            keep_queues: true,
            open_tests: BTreeSet::new(),
            others: Facts::default(),
        }
    }
}

#[derive(Debug)]
pub struct Migration {
    /// The new text of each file that changes.
    pub texts: Vec<(FileId, String)>,
    /// What a person has to change.
    pub notes: Vec<Diagnostic>,
    /// Each `choose(n)` with a number: P 3 never chose `n` itself.
    pub number_choices: Vec<Span>,
    pub facts: Facts,
}

/// `files` are those of the model that change. `program` is the whole model, with no errors.
pub fn migrate(
    sm: &SourceMap,
    files: &[ProgramFile],
    program: &Program,
    options: &Options,
) -> Migration {
    let types = (program.index.span_to_type.iter()).copied().collect();
    let symbols = (program.index.span_to_symbol.iter()).copied().collect();
    let mut names = BTreeSet::new();
    let mut is_halted = false;
    for file in sm.files() {
        let tokens = p_syntax::lex(file.id, &file.text).tokens;
        for (n, token) in tokens.iter().enumerate() {
            let word = &file.text[token.span.start as usize..token.span.end as usize];
            if p_syntax::is_name(word) {
                names.insert(word.to_string());
            }
            let is_raised = n > 0 && tokens[n - 1].kind == TokenKind::Raise;
            is_halted |= token.kind == TokenKind::Halt && !is_raised;
        }
    }
    let receivers = receivers(sm, files);
    let modules = tests::Modules::new(sm, files);
    let start = || Migrator {
        sm,
        program,
        options,
        modules: &modules,
        types: &types,
        symbols: &symbols,
        names: names.clone(),
        inner_names: BTreeSet::new(),
        param_names: FxHashMap::default(),
        receivers: &receivers,
        setups: FxHashMap::default(),
        facts: Facts {
            is_halted,
            ..options.others.clone()
        },
        edits: Edits::new("", p_syntax::lex(FileId(0), "")),
        notes: Vec::new(),
        number_choices: Vec::new(),
        loop_vars: FxHashMap::default(),
    };
    // The first round only finds out how each machine is created.
    let mut first = start();
    first.files(sm, files);
    let mut facts = first.facts;
    facts.is_halted |= options.others.is_halted;
    let mut migrator = start();
    migrator.setups = migrator.plan_params(files, &facts);
    migrator.facts = facts.clone();
    Migration {
        texts: migrator.files(sm, files),
        notes: migrator.notes,
        number_choices: migrator.number_choices,
        facts,
    }
}

/// The functions outside of machines that wait for a message, or call one that does.
fn receivers<'a>(sm: &'a SourceMap, files: &'a [ProgramFile]) -> BTreeSet<&'a str> {
    let mut functions = Vec::new();
    for file in files {
        let text = &sm.file(file.file).text;
        for decl in &file.decls {
            if let TopDecl::Fun(f) = decl {
                let body = &text[f.span.start as usize..f.span.end as usize];
                let tokens = p_syntax::lex(file.file, body).tokens.into_iter();
                let words = tokens.map(|t| &body[t.span.start as usize..t.span.end as usize]);
                functions.push((f.name.as_str(), words.collect::<BTreeSet<_>>()));
            }
        }
    }
    let mut found = BTreeSet::from(["receive"]);
    loop {
        let known = found.len();
        for (name, words) in &functions {
            if !words.is_disjoint(&found) {
                found.insert(*name);
            }
        }
        if found.len() == known {
            return found;
        }
    }
}

struct Migrator<'a> {
    sm: &'a SourceMap,
    program: &'a Program,
    options: &'a Options,
    modules: &'a tests::Modules<'a>,
    types: &'a FxHashMap<Span, TypeId>,
    symbols: &'a FxHashMap<Span, SymbolRef>,
    /// All words of the model, so that a new name is really new.
    names: BTreeSet<String>,
    /// The new names inside of machines.
    inner_names: BTreeSet<String>,
    /// The test parameter that gives each global `param` its value.
    param_names: FxHashMap<String, String>,
    /// The functions outside of machines that wait for a message.
    receivers: &'a BTreeSet<&'a str>,
    /// The parameters of each machine whose start state takes a payload, or nothing if a person has
    /// to write them.
    setups: FxHashMap<MachineId, Option<Setup>>,
    facts: Facts,
    edits: Edits<'a>,
    notes: Vec<Diagnostic>,
    number_choices: Vec<Span>,
    /// The variable of each `foreach` in the function at hand, by the place of the loop.
    loop_vars: FxHashMap<Span, LoopVar>,
}

impl<'a> Migrator<'a> {
    /// The new text of each file that changes.
    fn files(&mut self, sm: &'a SourceMap, files: &[ProgramFile]) -> Vec<(FileId, String)> {
        let mut texts = Vec::new();
        for file in files {
            let text = &sm.file(file.file).text;
            self.edits = Edits::new(text, p_syntax::lex(file.file, text));
            self.file(file);
            let edits = std::mem::replace(
                &mut self.edits,
                Edits::new("", p_syntax::lex(file.file, "")),
            );
            if !edits.is_empty() {
                texts.push((file.file, edits.finish()));
            }
        }
        texts
    }

    /// The type of an expression or of something that is assigned.
    fn type_of(&self, span: Span) -> Option<&PType> {
        Some(self.program.types.get(*self.types.get(&span)?))
    }

    fn symbol_of(&self, span: Span) -> Option<SymbolRef> {
        self.symbols.get(&span).copied()
    }

    fn note(&mut self, span: Span, message: impl Into<String>, help: impl Into<String>) {
        let note = Diagnostic::warning(span, message.into()).with_help(help.into());
        let code = p_diag::codes::E_DEPRECATED_SYNTAX;
        self.notes.push(note.with_code(code));
    }

    /// A name that nothing in the model has: `wanted`, or the same with a number.
    fn new_name(&mut self, wanted: &str) -> String {
        let name = numbered(wanted).find(|name| !self.names.contains(name));
        let name = name.expect("there are more numbers than names");
        self.names.insert(name.clone());
        name
    }

    /// The same for something inside of a machine, where these `others` are. Two machines can use
    /// one name.
    fn new_inner_name(&mut self, wanted: &str, others: &[(String, String)]) -> String {
        let name = numbered(wanted).find(|name| {
            (self.inner_names.contains(name) || !self.names.contains(name))
                && !others.iter().any(|(other, _)| other == name)
        });
        let name = name.expect("there are more numbers than names");
        self.names.insert(name.clone());
        self.inner_names.insert(name.clone());
        name
    }
}

/// `name`, `name_2`, `name_3` and so on.
fn numbered(name: &str) -> impl Iterator<Item = String> + '_ {
    let numbers = (2..).map(move |n| format!("{name}_{n}"));
    let names = std::iter::once(name.to_string()).chain(numbers);
    names.filter(|name| p_syntax::is_name(name))
}
