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
mod tests;

use std::collections::BTreeSet;

use p_diag::Diagnostic;
use p_sema::ty::{PType, TypeId};
use p_sema::{Program, SymbolRef};
use p_span::{FileId, SourceMap, Span};
use p_syntax::TokenKind;
use p_syntax::ast::{ProgramFile, TopDecl};
use rustc_hash::FxHashMap;

use crate::edits::Edits;
use crate::loops::LoopVar;

#[derive(Debug, Clone)]
pub struct Options {
    /// Adds `[buffer = queue]` to each machine that takes messages. P 3 has no other buffer, and the
    /// default of P 4 is a bag.
    pub keep_queues: bool,
    /// The tests that keep the old form, because they do not define what the model leaves open.
    pub open_tests: BTreeSet<String>,
    /// Whether another project that shares files with this one sends `halt`.
    pub is_halted: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            keep_queues: true,
            open_tests: BTreeSet::new(),
            is_halted: false,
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
    /// Whether one machine may halt another, which is a message to any machine.
    pub is_halted: bool,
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
    let mut is_halted = options.is_halted;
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
    let mut param_names = FxHashMap::default();
    let mut migration = Migration {
        texts: Vec::new(),
        notes: Vec::new(),
        number_choices: Vec::new(),
        is_halted,
    };
    for file in files {
        let text = &sm.file(file.file).text;
        let mut migrator = Migrator {
            program,
            options,
            modules: &modules,
            types: &types,
            symbols: &symbols,
            names: &mut names,
            param_names: &mut param_names,
            is_halted,
            receivers: &receivers,
            edits: Edits::new(text, p_syntax::lex(file.file, text)),
            notes: Vec::new(),
            number_choices: Vec::new(),
            loop_vars: FxHashMap::default(),
        };
        migrator.file(file);
        let Migrator {
            edits,
            notes,
            number_choices,
            ..
        } = migrator;
        migration.notes.extend(notes);
        migration.number_choices.extend(number_choices);
        if !edits.is_empty() {
            migration.texts.push((file.file, edits.finish()));
        }
    }
    migration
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
    program: &'a Program,
    options: &'a Options,
    modules: &'a tests::Modules<'a>,
    types: &'a FxHashMap<Span, TypeId>,
    symbols: &'a FxHashMap<Span, SymbolRef>,
    /// All words of the model, so that a new name is really new.
    names: &'a mut BTreeSet<String>,
    /// The test parameter that gives each global `param` its value.
    param_names: &'a mut FxHashMap<String, String>,
    /// Whether one machine may halt another.
    is_halted: bool,
    /// The functions outside of machines that wait for a message.
    receivers: &'a BTreeSet<&'a str>,
    edits: Edits<'a>,
    notes: Vec<Diagnostic>,
    number_choices: Vec<Span>,
    /// The variable of each `foreach` in the function at hand, by the place of the loop.
    loop_vars: FxHashMap<Span, LoopVar>,
}

impl Migrator<'_> {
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
        let numbered = (2..).map(|n| format!("{wanted}_{n}"));
        let mut names = std::iter::once(wanted.to_string()).chain(numbered);
        let name = names.find(|name| !self.names.contains(name) && p_syntax::is_name(name));
        let name = name.expect("there are more numbers than names");
        self.names.insert(name.clone());
        name
    }
}
