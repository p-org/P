//! Declarations other than tests and modules.

use p_span::Span;
use p_syntax::TokenKind;
use p_syntax::ast::{
    AxiomDecl, FunDecl, HandlerRef, InvariantDecl, InvariantGroupDecl, InvariantGroupKind,
    MachineDecl, MachineKind, Param, ProgramFile, StateItem, TopDecl,
};

use crate::Migrator;

impl Migrator<'_> {
    pub(crate) fn file(&mut self, file: &ProgramFile) {
        for decl in &file.decls {
            self.decl(decl);
        }
    }

    fn decl(&mut self, decl: &TopDecl) {
        match decl {
            TopDecl::Import(_)
            | TopDecl::Enum(_)
            | TopDecl::EventSet(_)
            | TopDecl::SpecGroup(_)
            | TopDecl::Error(_) => {}
            TopDecl::TypeDef(d) => d.ty.iter().for_each(|t| self.type_expr(t)),
            TopDecl::Event(d) => d.payload.iter().for_each(|t| self.type_expr(t)),
            TopDecl::Interface(d) => self.note(
                d.span,
                "P 4 has no `interface`",
                "use the name of the machine, and `replace A with B in M` to put another machine \
                 in its place",
            ),
            TopDecl::Machine(d) => self.machine(d),
            TopDecl::Fun(d) => self.fun(d),
            TopDecl::Pure(d) => {
                self.params(&d.params);
                self.type_expr(&d.ret);
                d.body.iter().for_each(|e| self.expr(e));
            }
            TopDecl::NamedModule(d) => self.module(d),
            TopDecl::Test(d) => self.test(d),
            TopDecl::Implementation(d) => {
                self.bindings(&d.expr);
                self.note(
                    d.span,
                    "P 4 has no `implementation`",
                    "remove it; a `module` can hold the machines, and a `test` runs them",
                );
            }
            TopDecl::GlobalParam(d) => self.global_param(d),
            TopDecl::Const(d) => {
                d.ty.iter().for_each(|t| self.type_expr(t));
                d.value.iter().for_each(|e| self.expr(e));
            }
            TopDecl::Invariant(d) | TopDecl::Reachable(d) => self.expr(&d.body),
            TopDecl::InvariantGroup(d) => self.group(d),
            TopDecl::Axiom(d) => self.axiom(d),
            TopDecl::InitCondition(d) => {
                // `init-condition` or `init-holds` can be three tokens.
                let tokens = self.edits.tokens_in(d.span.start, d.span.end);
                let end = match tokens {
                    [a, minus, b, ..]
                        if minus.kind == TokenKind::Minus && a.span.end == minus.span.start =>
                    {
                        b.span.end
                    }
                    _ => tokens[0].span.end,
                };
                if self.edits.slice(Span { end, ..d.span }) != "init" {
                    self.edits.replace(d.span.start, end, "init");
                }
                self.expr(&d.body);
            }
            // It only names invariants, lemmas and theorems.
            TopDecl::ProofBlock(d) => self.replace_first_word(d.span, "proof"),
        }
    }

    fn replace_first_word(&mut self, span: Span, word: &str) {
        let first = self.edits.tokens_in(span.start, span.end)[0].span;
        if self.edits.slice(first) != word {
            self.edits.replace(first.start, first.end, word);
        }
    }

    fn group(&mut self, d: &InvariantGroupDecl) {
        let word = match d.kind {
            InvariantGroupKind::Lemma => "lemma",
            InvariantGroupKind::Theorem => "theorem",
        };
        self.replace_first_word(d.span, word);
        let invariants: &[InvariantDecl] = &d.invariants;
        invariants.iter().for_each(|i| self.expr(&i.body));
    }

    fn axiom(&mut self, d: &AxiomDecl) {
        if d.name.is_some() {
            self.replace_first_word(d.span, "axiom");
        } else {
            // Proofs in Lean already use this name.
            let id = self
                .program
                .verif
                .axioms
                .iter()
                .position(|a| a.span == d.span);
            let name = self.new_name(&format!("axiom_{}", id.unwrap_or(0)));
            self.replace_first_word(d.span, &format!("axiom {name}:"));
        }
        self.expr(&d.body);
    }

    fn params(&mut self, params: &[Param]) {
        params.iter().for_each(|p| self.type_expr(&p.ty));
    }

    fn fun(&mut self, d: &FunDecl) {
        self.params(&d.params);
        d.ret.iter().for_each(|t| self.type_expr(t));
        d.ret_param.iter().for_each(|p| self.type_expr(&p.ty));
        for e in d.requires.iter().chain(&d.ensures) {
            self.expr(e);
        }
        if let Some(body) = &d.body {
            self.plan_loops(body);
            self.body(body);
        }
    }

    fn machine(&mut self, d: &MachineDecl) {
        self.params(&d.params);
        let name = self.program.full_name(&d.name);
        let id = self.program.machine_by_name.get(&name);
        match id.and_then(|id| self.setups.get(id)) {
            Some(Some(setup)) => self.write_setup(d, &setup.clone()),
            Some(None) => self.note(
                d.name.span,
                "the start state of a machine takes no payload in P 4",
                format!("give the machine parameters: `machine {name}(x: T)`"),
            ),
            None => {}
        }
        if d.kind == MachineKind::Machine && d.buffer.is_none() && self.needs_queue(d) {
            let params = d.params.last().map(|p| p.span.end);
            let close = params.and_then(|end| self.edits.next_token_of(end, TokenKind::RParen));
            let end = close.map_or(d.name.span.end, |t| t.span.end);
            self.edits.insert_after(end, " [buffer = queue]");
        }
        d.vars.iter().for_each(|v| self.var_decl(v));
        d.funs.iter().for_each(|f| self.fun(f));
        for item in d.states.iter().flat_map(|s| &s.items) {
            self.state_item(item);
        }
    }

    /// Whether it can make a difference in which order the machine takes its messages. A driver often
    /// takes none.
    fn needs_queue(&self, d: &MachineDecl) -> bool {
        use TokenKind::*;
        let mut tokens = self.edits.tokens_in(d.span.start, d.span.end).iter();
        // One that it only defers stays in the buffer.
        let takes_message = |kind| matches!(kind, On | Ignore);
        self.options.keep_queues
            && (self.facts.is_halted
                || tokens.any(|t| {
                    takes_message(t.kind) || self.receivers.contains(self.edits.slice(t.span))
                }))
    }

    fn state_item(&mut self, item: &StateItem) {
        let handler = match item {
            StateItem::Entry(handler, _) | StateItem::Exit(handler, _) => Some(handler),
            StateItem::Defer(..) | StateItem::Ignore(..) => None,
            StateItem::OnDo {
                events, handler, ..
            } => {
                events.iter().for_each(|e| self.event_ref(e));
                Some(handler)
            }
            StateItem::OnGoto {
                events, handler, ..
            } => {
                events.iter().for_each(|e| self.event_ref(e));
                handler.as_ref()
            }
            StateItem::Action(action) => {
                action.when.iter().for_each(|e| self.expr(e));
                self.plan_loops(&action.handler.body);
                self.handler(&action.handler);
                None
            }
        };
        if let Some(HandlerRef::Anon(handler)) = handler {
            self.plan_loops(&handler.body);
            self.handler(handler);
        }
    }
}
