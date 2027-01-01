//! Clean-room recursive-descent and Pratt parser for the P modeling language
//! (including module system and PLean verification extensions).

use p_diag::{Diagnostic, STD};
use p_span::{FileId, Span};
use smol_str::SmolStr;

use crate::ast::*;
use crate::lexer::lex;
use crate::token::{Token, TokenKind, TriviaMap};
use slips::Wanted;

mod slips;

const MAX_DEPTH: usize = 128;

pub struct ParseOutput {
    pub file: ProgramFile,
    pub trivia: TriviaMap,
    pub errors: Vec<Diagnostic>,
}

/// Lexes and parses a single P source file with lossless trivia and multi-error recovery.
pub fn parse(file: FileId, src: &str) -> ParseOutput {
    parse_with_projects(file, src, &[])
}

/// Parses a file that can use names from other `projects`, such as `common.Timer`.
pub fn parse_with_projects(file: FileId, src: &str, projects: &[&str]) -> ParseOutput {
    let lexed = lex(file, src);
    let mut parser = Parser {
        src,
        projects,
        tokens: join_names(src, lexed.tokens, projects),
        pos: 0,
        start: 0,
        depth: 0,
        in_test_assume: false,
        errors: lexed.errors,
    };
    let decls = parser.parse_program();
    ParseOutput {
        file: ProgramFile { file, decls },
        trivia: lexed.trivia,
        errors: parser.errors,
    }
}

/// Makes one name out of `common.Timer` if `common` is another project. For the parser, it then is
/// a name like any other. In `row.common.x`, `common` is a field.
fn join_names(src: &str, tokens: Vec<Token>, projects: &[&str]) -> Vec<Token> {
    if projects.is_empty() {
        return tokens;
    }
    let mut joined: Vec<Token> = Vec::with_capacity(tokens.len());
    let mut i = 0;
    while i < tokens.len() {
        let mut token = tokens[i];
        let is_project = |span: Span| {
            projects.contains(&&src[span.start as usize..span.end as usize])
                && joined.last().is_none_or(|t| t.kind != TokenKind::Dot)
        };
        if token.kind == TokenKind::Ident
            && let [_, dot, name, ..] = &tokens[i..]
            && dot.kind == TokenKind::Dot
            && name.kind == TokenKind::Ident
            && is_project(token.span)
        {
            token.span = token.span.merge(name.span);
            i += 2;
        }
        joined.push(token);
        i += 1;
    }
    joined
}

/// The names of a project that `src` has, such as `Timer` and `eTimeOut` for
/// `import std.{Timer}; .. on std.eTimeOut do ..`.
pub fn names_used<'a>(src: &'a str, project: &str) -> Vec<&'a str> {
    if !src.contains(project) {
        return Vec::new();
    }
    let tokens = lex(FileId(0), src).tokens;
    let text = |token: &Token| &src[token.span.start as usize..token.span.end as usize];
    let mut names = Vec::new();
    for (i, token) in tokens.iter().enumerate() {
        let is_field = i > 0 && tokens[i - 1].kind == TokenKind::Dot;
        let rest = &tokens[i + 1..];
        if text(token) != project
            || is_field
            || rest.first().map(|t| t.kind) != Some(TokenKind::Dot)
        {
            continue;
        }
        let in_list = |t: &&Token| matches!(t.kind, TokenKind::Ident | TokenKind::Comma);
        let listed = match rest.get(1).map(|t| t.kind) {
            Some(TokenKind::LBrace) => rest[2..].iter().take_while(in_list).count(),
            _ => 0,
        };
        let used = if listed > 0 {
            &rest[2..2 + listed]
        } else {
            &rest[1..2]
        };
        names.extend(used.iter().filter(|t| t.kind == TokenKind::Ident).map(text));
    }
    names
}

/// The parameters of a test with a block, its `where` and its `cover`.
type TestHeader = (Vec<ParamBinding>, Option<Expr>, Option<TWise>);

struct Parser<'a> {
    src: &'a str,
    /// The other projects that the file can use.
    projects: &'a [&'a str],
    tokens: Vec<Token>,
    pos: usize,
    /// The token that starts the current statement or declaration. Only the hints need it.
    start: usize,
    depth: usize,
    in_test_assume: bool,
    errors: Vec<Diagnostic>,
}

/// What to say when `define` stands outside a test and outside of code.
const MISPLACED_DEFINE: &str = "`define` goes in a test or in the code of its driver";

const ONE_FOR: &str = "a collection has one 'for' and nothing else; use a loop for more";

impl<'a> Parser<'a> {
    // ---- Token cursor helpers ----

    fn peek(&self) -> Token {
        self.tokens
            .get(self.pos)
            .copied()
            .unwrap_or_else(|| *self.tokens.last().expect("tokens ends with Eof"))
    }

    fn peek_kind(&self) -> TokenKind {
        self.peek().kind
    }

    fn peek_at(&self, delta: usize) -> Token {
        self.tokens
            .get(self.pos + delta)
            .copied()
            .unwrap_or_else(|| *self.tokens.last().expect("tokens ends with Eof"))
    }

    fn at(&self, kind: TokenKind) -> bool {
        self.peek_kind() == kind
    }

    fn at_eof(&self) -> bool {
        self.peek_kind() == TokenKind::Eof
    }

    fn at_ident_text(&self, text: &str) -> bool {
        self.at(TokenKind::Ident) && self.slice(self.peek().span) == text
    }

    fn at_init_condition_start(&self) -> bool {
        if self.at(TokenKind::InitCondition) {
            return true;
        }
        let t0 = self.peek();
        let t1 = self.peek_at(1);
        let t2 = self.peek_at(2);
        t0.kind == TokenKind::Ident
            && self.slice(t0.span) == "init"
            && t1.kind == TokenKind::Minus
            && t2.kind == TokenKind::Ident
            && matches!(self.slice(t2.span), "condition" | "holds")
            && t0.span.end == t1.span.start
            && t1.span.end == t2.span.start
    }

    fn is_twise_clause_at(&self, lparen_delta: usize) -> bool {
        self.peek_at(lparen_delta).kind == TokenKind::LParen
            && self.peek_at(lparen_delta + 1).kind == TokenKind::IntLit
            && self.peek_at(lparen_delta + 2).kind == TokenKind::Wise
    }

    /// Inspects a parenthesized group starting at `self.pos + lparen_delta` (`LParen`).
    /// Returns `Some(rparen_abs_idx)` iff the group contains a single non-empty argument
    /// (i.e. not `()` and no top-level `,` separating multiple arguments).
    fn single_paren_arg_end(&self, lparen_delta: usize) -> Option<usize> {
        let lparen_idx = self.pos + lparen_delta;
        if self.tokens.get(lparen_idx)?.kind != TokenKind::LParen {
            return None;
        }
        let mut idx = lparen_idx + 1;
        if self.tokens.get(idx)?.kind == TokenKind::RParen {
            return None; // 0 arguments `()`
        }
        let mut paren_depth: usize = 1;
        let mut brack_depth: usize = 0;
        let mut brace_depth: usize = 0;
        while let Some(tok) = self.tokens.get(idx) {
            match tok.kind {
                TokenKind::Eof => return None,
                TokenKind::LParen => paren_depth += 1,
                TokenKind::RParen => {
                    paren_depth -= 1;
                    if paren_depth == 0 {
                        return Some(idx);
                    }
                }
                TokenKind::LBrack => brack_depth += 1,
                TokenKind::RBrack => brack_depth = brack_depth.saturating_sub(1),
                TokenKind::LBrace => brace_depth += 1,
                TokenKind::RBrace => brace_depth = brace_depth.saturating_sub(1),
                TokenKind::Comma if paren_depth == 1 && brack_depth == 0 && brace_depth == 0 => {
                    return None; // 2+ arguments (or single-element tuple)
                }
                _ => {}
            }
            idx += 1;
        }
        None
    }

    /// Whether the token at `delta` opens a parenthesis that closes right before a `;`.
    fn is_paren_statement_end_at(&self, delta: usize) -> bool {
        self.closing_paren(self.pos + delta)
            .is_some_and(|end| self.tokens[end + 1].kind == TokenKind::Semi)
    }

    fn looks_like_while_clause_or_block(&self) -> bool {
        if self.at(TokenKind::LBrace) || self.at(TokenKind::Invariant) {
            return true;
        }
        (self.at_ident_text("done_with") || self.at_ident_text("decreasing"))
            && !self.is_assigned_at(1)
    }

    /// Whether the name before the token at `delta` starts an assignment.
    fn is_assigned_at(&self, delta: usize) -> bool {
        let kind = self.peek_at(delta).kind;
        kind.is_assignment() || matches!(kind, TokenKind::Dot | TokenKind::LBrack)
    }

    fn try_parse_while_clause(&mut self, kw: &str) -> Option<Expr> {
        if !self.at_ident_text(kw) {
            return None;
        }
        if self.is_assigned_at(1) {
            return None;
        }
        let saved_pos = self.pos;
        let saved_depth = self.depth;
        let saved_err_len = self.errors.len();
        self.bump(); // kw
        if let Ok(e) = self.parse_expr()
            && self.eat(TokenKind::Semi).is_some()
            && self.errors.len() == saved_err_len
            && self.looks_like_while_clause_or_block()
        {
            return Some(e);
        }
        self.pos = saved_pos;
        self.depth = saved_depth;
        self.errors.truncate(saved_err_len);
        None
    }

    fn bump(&mut self) -> Token {
        let tok = self.peek();
        if self.pos + 1 < self.tokens.len() {
            self.pos += 1;
        }
        tok
    }

    fn eat(&mut self, kind: TokenKind) -> Option<Token> {
        if self.at(kind) {
            Some(self.bump())
        } else {
            None
        }
    }

    fn slice(&self, span: Span) -> &'a str {
        let s = (span.start as usize).min(self.src.len());
        let e = (span.end as usize).clamp(s, self.src.len());
        &self.src[s..e]
    }

    fn prev_span(&self) -> Span {
        if self.pos > 0 {
            self.tokens[self.pos - 1].span
        } else {
            self.peek().span
        }
    }

    fn error(&mut self, span: Span, msg: impl Into<String>) {
        self.error_with_code(span, p_diag::codes::E_SYNTAX, msg);
    }

    fn error_with_code(&mut self, span: Span, code: &'static str, msg: impl Into<String>) {
        self.errors
            .push(Diagnostic::error(span, msg).with_code(code));
    }

    fn expect(&mut self, kind: TokenKind) -> Result<Token, ()> {
        if self.at(kind) {
            Ok(self.bump())
        } else {
            let tok = self.peek();
            if tok.kind == TokenKind::DotDotLt {
                let text = "a range such as '0 ..< n' only works in 'for', 'forall' and 'exists'";
                let help = "to test a number, write 'lo <= x && x < hi'";
                let error = Diagnostic::error(tok.span, text).with_help(help);
                self.errors.push(error.with_code(p_diag::codes::E_SYNTAX));
                return Err(());
            }
            if kind == TokenKind::Semi && self.is_after_line_end() && self.can_start_line() {
                // The line before is the wrong one. The parser goes on as if it had its ';'.
                let before = self.prev_span();
                let span = Span::new(before.file, before.end, before.end);
                let text = "expected ';' at the end of this line";
                let help = self.slip(Wanted::Token(kind));
                self.report(span, p_diag::codes::E_MISSING_SEMICOLON, text, help);
                return Ok(Token { kind, span });
            }
            self.unexpected(Wanted::Token(kind), kind.describe());
            Err(())
        }
    }

    /// Reports the current token, with a hint if this is a common mistake.
    fn unexpected(&mut self, wanted: Wanted, what: &str) {
        let tok = self.peek();
        let help = self.slip(wanted);
        if tok.kind == TokenKind::Question {
            let text = "unexpected character '?'";
            return self.report(tok.span, p_diag::codes::E_INVALID_CHAR, text, help);
        }
        let code = match wanted {
            Wanted::Token(TokenKind::Semi) => p_diag::codes::E_MISSING_SEMICOLON,
            Wanted::Token(TokenKind::RBrace) => p_diag::codes::E_UNBALANCED_BRACES,
            _ => p_diag::codes::E_SYNTAX,
        };
        let text = format!("expected {what}, found {}", self.found());
        self.report(tok.span, code, text, help);
    }

    /// The current token, for a message.
    fn found(&self) -> String {
        let tok = self.peek();
        match tok.kind {
            TokenKind::Ident => format!("identifier '{}'", self.slice(tok.span)),
            kind => kind.describe().to_string(),
        }
    }

    fn report(
        &mut self,
        span: Span,
        code: &'static str,
        text: impl Into<String>,
        help: Option<String>,
    ) {
        let error = Diagnostic::error(span, text).with_code(code);
        self.errors.push(error.with_hint(help));
    }

    /// Whether a line ends between the current token and the one before it.
    fn is_after_line_end(&self) -> bool {
        let (before, here) = (self.prev_span(), self.peek().span);
        self.pos > 0
            && (self.at_eof() || self.src[before.end as usize..here.start as usize].contains('\n'))
    }

    /// Whether the current token can start a statement or a declaration, or ends a block.
    fn can_start_line(&self) -> bool {
        let kind = self.peek_kind();
        kind.is_keyword() || matches!(kind, TokenKind::Ident | TokenKind::RBrace | TokenKind::Eof)
    }

    /// The position of the `)` for the `(` at `open`, if there is one there.
    fn closing_paren(&self, open: usize) -> Option<usize> {
        if self.tokens.get(open)?.kind != TokenKind::LParen {
            return None;
        }
        let mut depth = 0usize;
        for (i, tok) in self.tokens.iter().enumerate().skip(open) {
            match tok.kind {
                TokenKind::LParen => depth += 1,
                TokenKind::RParen => depth -= 1,
                _ => {}
            }
            if depth == 0 {
                return Some(i);
            }
        }
        None
    }

    fn is_ident_kind(kind: TokenKind) -> bool {
        matches!(
            kind,
            TokenKind::Ident | TokenKind::Forall | TokenKind::Exists
        )
    }

    /// A field can have any word as its name.
    fn is_field_name(kind: TokenKind) -> bool {
        Self::is_ident_kind(kind) || kind.is_keyword()
    }

    fn expect_field_name(&mut self) -> Result<Ident, ()> {
        if !Self::is_field_name(self.peek_kind()) {
            return self.expect_ident();
        }
        let span = self.bump().span;
        Ok(Ident::new(self.slice(span), span))
    }

    /// A name that is declared here, so it belongs to this project.
    fn expect_ident(&mut self) -> Result<Ident, ()> {
        let id = self.expect_joined_name()?;
        let project = id.as_str().split('.').next().unwrap_or_default();
        if self.projects.contains(&project) {
            let (text, help) = match project == STD {
                true => ("the library of p", "`std.Timer` is a timer, for example"),
                false => (
                    "another project",
                    "it is in the [dependencies] of the p.toml",
                ),
            };
            let text = format!("'{project}' is {text}, so nothing else can have this name");
            self.report(id.span, p_diag::codes::E_DUP_DECL, text, Some(help.into()));
        }
        Ok(id)
    }

    /// The name of something that is declared elsewhere, such as `Timer` or `common.Timer`.
    fn expect_name(&mut self) -> Result<Ident, ()> {
        let id = self.expect_joined_name()?;
        if self.at(TokenKind::Dot) && Self::is_ident_kind(self.peek_at(1).kind) {
            self.bump();
            let name = self.bump().span;
            let joined = format!("{}.{}", id.as_str(), self.slice(name));
            return Ok(Ident::new(joined, id.span.merge(name)));
        }
        Ok(id)
    }

    /// A name in an expression. There, `row.x` is a field, unless `row` is a project.
    fn expect_joined_name(&mut self) -> Result<Ident, ()> {
        if Self::is_ident_kind(self.peek_kind()) {
            let tok = self.bump();
            let name = self.slice(tok.span);
            let is_one_word = |c: char| c == '.' || c == '_' || c.is_alphanumeric();
            if name.chars().all(is_one_word) {
                return Ok(Ident::new(name, tok.span));
            }
            // `common . Timer`, also with a comment inside.
            let parts = lex(tok.span.file, name).tokens;
            let parts = parts
                .iter()
                .map(|t| &name[t.span.start as usize..t.span.end as usize]);
            Ok(Ident::new(parts.collect::<String>(), tok.span))
        } else {
            let tok = self.peek();
            if tok.kind.is_keyword() {
                let word = tok.kind.describe();
                let text = format!("reserved keyword {word} cannot be used as an identifier");
                let help = self.slip(Wanted::Name);
                self.report(tok.span, p_diag::codes::E_SYNTAX, text, help);
            } else {
                self.unexpected(Wanted::Name, "identifier");
            }
            Err(())
        }
    }

    fn enter_depth(&mut self) -> Result<(), ()> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            let sp = self.peek().span;
            self.error(
                sp,
                format!("nesting is too deep (maximum depth {MAX_DEPTH})"),
            );
            self.depth -= 1;
            Err(())
        } else {
            Ok(())
        }
    }

    fn leave_depth(&mut self) {
        self.depth = self.depth.saturating_sub(1);
    }

    fn is_top_decl_start(kind: TokenKind) -> bool {
        use TokenKind::*;
        matches!(
            kind,
            Type | Enum
                | Event
                | Ghost
                | EventSet
                | Interface
                | Machine
                | Spec
                | Scenario
                | Fun
                | Pure
                | Module
                | Test
                | Implementation
                | Param
                | Invariant
                | Lemma
                | Theorem
                | Axiom
                | InitCondition
                | Proof
        )
    }

    fn at_top_decl_start(&self) -> bool {
        Self::is_top_decl_start(self.peek_kind())
            || self.at_ident_text("ghost")
            || self.at_ident_text("paxiom")
            || self.at_init_condition_start()
            || self.at_spec_group()
            || self.at_const()
            // Not reserved words, so these can also be names in a broken line.
            || (self.at(TokenKind::Ident)
                && Self::is_ident_kind(self.peek_at(1).kind)
                && matches!(
                    self.slice(self.peek().span),
                    "reachable" | "lemma" | "theorem" | "proof"
                ))
            || (self.at_ident_text("init")
                && (matches!(self.peek_at(1).kind, TokenKind::Forall | TokenKind::Exists)))
    }

    fn at_const(&self) -> bool {
        self.at_ident_text("const")
            && self.peek_at(1).kind == TokenKind::Ident
            && matches!(self.peek_at(2).kind, TokenKind::Eq | TokenKind::Colon)
    }

    fn at_spec_group(&self) -> bool {
        self.at_ident_text("specs")
            && self.peek_at(1).kind == TokenKind::Ident
            && self.peek_at(2).kind == TokenKind::Eq
    }

    /// Skips the rest of a malformed declaration that starts at the token `start`, with its body.
    fn sync_top_decl(&mut self, start: usize) {
        let (mut depth, mut parens) = (0usize, 0usize);
        for tok in &self.tokens[start..self.pos] {
            match tok.kind {
                TokenKind::LBrace => depth += 1,
                TokenKind::RBrace => depth = depth.saturating_sub(1),
                TokenKind::LParen => parens += 1,
                TokenKind::RParen => parens = parens.saturating_sub(1),
                _ => {}
            }
        }
        while !self.at_eof() {
            if self.at_top_decl_start() && (depth == 0 || self.is_after_body()) {
                return;
            }
            match self.bump().kind {
                TokenKind::Semi if depth == 0 && parens == 0 => return,
                TokenKind::RParen => parens = parens.saturating_sub(1),
                TokenKind::RBrace if depth <= 1 => return,
                TokenKind::RBrace => depth -= 1,
                TokenKind::LBrace => depth += 1,
                _ => {}
            }
        }
    }

    /// In a body whose '}' may be missing: whether a declaration starts here that no body has.
    fn is_after_body(&self) -> bool {
        use TokenKind::*;
        matches!(self.prev_kind(), Some(Semi | RBrace))
            && matches!(
                self.peek_kind(),
                Type | Enum
                    | Event
                    | EventSet
                    | Interface
                    | Machine
                    | Spec
                    | Scenario
                    | Module
                    | Test
            )
    }

    /// Skips the rest of a malformed statement, with its body if it has one.
    fn sync_stmt(&mut self) {
        self.sync_member();
        while self.at(TokenKind::Else) || self.at_ident_text("catch") {
            self.sync_member();
        }
    }

    /// Skips the rest of a malformed member of a machine or a state: up to and including its `;` or
    /// its body, but not the `}` that ends the machine or the state.
    fn sync_member(&mut self) {
        let mut depth = 0usize;
        while !self.at_eof() && (depth > 0 || !self.at(TokenKind::RBrace)) {
            match self.bump().kind {
                TokenKind::LBrace => depth += 1,
                TokenKind::RBrace => {
                    depth -= 1;
                    if depth == 0 {
                        return;
                    }
                }
                TokenKind::Semi if depth == 0 => return,
                _ => {}
            }
        }
    }

    /// Skips the rest of a malformed `var`, but not a `var` that follows a missing `;`.
    fn sync_var_decl(&mut self) {
        let mut depth = 0usize;
        while !self.at_eof()
            && !self.at(TokenKind::Var)
            && (depth > 0 || !self.at(TokenKind::RBrace))
        {
            match self.bump().kind {
                TokenKind::LBrace => depth += 1,
                TokenKind::RBrace => depth -= 1,
                TokenKind::Semi => return,
                _ => {}
            }
        }
    }

    // ---- Top-level declarations ----

    fn parse_program(&mut self) -> Vec<TopDecl> {
        let mut decls = Vec::new();
        while !self.at_eof() {
            // `machine M { ... };`
            if self.eat(TokenKind::Semi).is_some() {
                continue;
            }
            let start_pos = self.pos;
            let start_span = self.peek().span;
            match self.parse_top_decl() {
                Ok(d) => decls.push(d),
                Err(()) => {
                    if self.pos == start_pos && !self.at_eof() {
                        self.bump();
                    }
                    self.sync_top_decl(start_pos);
                    decls.push(TopDecl::Error(start_span.merge(self.prev_span())));
                }
            }
        }
        decls
    }

    fn parse_top_decl(&mut self) -> Result<TopDecl, ()> {
        use TokenKind::*;
        self.start = self.pos;
        if self.at(Ghost) || self.at_ident_text("ghost") {
            let g = self.bump();
            if self.at(Event) {
                return self.parse_event(true, Some(g.span)).map(TopDecl::Event);
            }
            self.error(
                self.peek().span,
                format!(
                    "expected 'event' after top-level 'ghost', found {}",
                    self.peek_kind().describe()
                ),
            );
            return Err(());
        }
        if self.at_ident_text("paxiom") {
            return self.parse_axiom().map(TopDecl::Axiom);
        }
        if self.at_init_condition_start() {
            return self.parse_init_condition().map(TopDecl::InitCondition);
        }
        if self.at_ident_text("init") {
            let start = self.bump().span;
            return self.parse_init(start).map(TopDecl::InitCondition);
        }
        for (word, kind) in [
            ("lemma", InvariantGroupKind::Lemma),
            ("theorem", InvariantGroupKind::Theorem),
        ] {
            if self.at_ident_text(word) {
                let group = self.parse_invariant_group(kind)?;
                return Ok(TopDecl::InvariantGroup(group));
            }
        }
        if self.at_ident_text("proof") {
            return self.parse_proof_block().map(TopDecl::ProofBlock);
        }
        if self.at_ident_text("specs") {
            return self.parse_spec_group().map(TopDecl::SpecGroup);
        }
        if self.at_ident_text("const") {
            return self.parse_const().map(TopDecl::Const);
        }
        if self.at_ident_text("import") && self.peek_at(1).kind == Ident {
            return self.parse_import().map(TopDecl::Import);
        }
        if self.at_ident_text("reachable") {
            let start = self.bump().span;
            return self.parse_named_property(start).map(TopDecl::Reachable);
        }
        match self.peek_kind() {
            Type => self.parse_typedef().map(TopDecl::TypeDef),
            Enum => self.parse_enum().map(TopDecl::Enum),
            Event => self.parse_event(false, None).map(TopDecl::Event),
            EventSet => self.parse_eventset().map(TopDecl::EventSet),
            Interface => self.parse_interface().map(TopDecl::Interface),
            Machine => self
                .parse_machine(MachineKind::Machine)
                .map(TopDecl::Machine),
            Spec => self.parse_machine(MachineKind::Spec).map(TopDecl::Machine),
            Scenario => self
                .parse_machine(MachineKind::Scenario)
                .map(TopDecl::Machine),
            Fun => self.parse_fun_decl().map(TopDecl::Fun),
            Pure => self.parse_pure_decl().map(TopDecl::Pure),
            Module => self.parse_named_module().map(TopDecl::NamedModule),
            Test => self.parse_test_decl().map(TopDecl::Test),
            Implementation => self.parse_impl_decl().map(TopDecl::Implementation),
            Param => self.parse_global_param().map(TopDecl::GlobalParam),
            Invariant => self.parse_invariant().map(TopDecl::Invariant),
            Lemma => self
                .parse_invariant_group(InvariantGroupKind::Lemma)
                .map(TopDecl::InvariantGroup),
            Theorem => self
                .parse_invariant_group(InvariantGroupKind::Theorem)
                .map(TopDecl::InvariantGroup),
            Axiom => self.parse_axiom().map(TopDecl::Axiom),
            InitCondition => self.parse_init_condition().map(TopDecl::InitCondition),
            Proof => self.parse_proof_block().map(TopDecl::ProofBlock),
            _ => {
                let tok = self.peek();
                let (message, help) = match self.at_define() {
                    true => (MISPLACED_DEFINE.to_owned(), None),
                    false => (
                        format!("unexpected token {} at top level", self.found()),
                        self.slip(Wanted::Declaration),
                    ),
                };
                self.report(tok.span, p_diag::codes::E_SYNTAX, message, help);
                Err(())
            }
        }
    }

    /// `import common.{Timer, StartTimer};`
    fn parse_import(&mut self) -> Result<ImportDecl, ()> {
        let start = self.bump().span;
        let project = self.expect_joined_name()?;
        if !self.at(TokenKind::Dot) || self.peek_at(1).kind != TokenKind::LBrace {
            let (project, name) = match project.as_str().split_once('.') {
                Some(both) => both,
                None => (project.as_str(), "Name"),
            };
            let text = format!("expected '.{{' after 'import {project}'");
            let help = match self.projects.contains(&project) {
                true => format!(
                    "write `import {project}.{{{name}}};`, or write `{project}.{name}` where you \
                     need it"
                ),
                false => crate::lexer::NO_IMPORTS.to_string(),
            };
            let code = p_diag::codes::E_SYNTAX;
            self.report(self.peek().span, code, text, Some(help));
            return Err(());
        }
        self.bump();
        self.bump();
        let mut names = Vec::new();
        while !self.at(TokenKind::RBrace) {
            names.push(self.expect_ident()?);
            if self.eat(TokenKind::Comma).is_none() {
                break;
            }
        }
        self.expect(TokenKind::RBrace)?;
        let end = self.expect(TokenKind::Semi)?.span;
        Ok(ImportDecl {
            project,
            names,
            span: start.merge(end),
        })
    }

    fn parse_typedef(&mut self) -> Result<TypeDefDecl, ()> {
        let start = self.expect(TokenKind::Type)?.span;
        let name = self.expect_ident()?;
        let ty = if self.eat(TokenKind::Eq).is_some() {
            Some(self.parse_type()?)
        } else {
            None
        };
        let end = self.expect(TokenKind::Semi)?.span;
        Ok(TypeDefDecl {
            name,
            ty,
            span: start.merge(end),
        })
    }

    fn parse_enum(&mut self) -> Result<EnumDecl, ()> {
        let start = self.expect(TokenKind::Enum)?.span;
        let name = self.expect_ident()?;
        self.expect(TokenKind::LBrace)?;
        let mut variants = Vec::new();
        let mut numbered = false;
        let first_name = self.expect_ident()?;
        if self.eat(TokenKind::Eq).is_some() {
            numbered = true;
            let (val, vspan) = self.parse_signed_int()?;
            variants.push(EnumVariant {
                span: first_name.span.merge(vspan),
                name: first_name,
                value: Some(val),
            });
            while self.eat(TokenKind::Comma).is_some() {
                if self.at(TokenKind::RBrace) {
                    break;
                }
                let vn = self.expect_ident()?;
                self.expect(TokenKind::Eq)?;
                let (val, vspan) = self.parse_signed_int()?;
                variants.push(EnumVariant {
                    span: vn.span.merge(vspan),
                    name: vn,
                    value: Some(val),
                });
            }
        } else {
            variants.push(EnumVariant {
                span: first_name.span,
                name: first_name,
                value: None,
            });
            while self.eat(TokenKind::Comma).is_some() {
                if self.at(TokenKind::RBrace) {
                    break;
                }
                let vn = self.expect_ident()?;
                variants.push(EnumVariant {
                    span: vn.span,
                    name: vn,
                    value: None,
                });
            }
        }
        let end = self.expect(TokenKind::RBrace)?.span;
        Ok(EnumDecl {
            name,
            variants,
            numbered,
            span: start.merge(end),
        })
    }

    fn parse_signed_int(&mut self) -> Result<(i64, Span), ()> {
        let neg = self.eat(TokenKind::Minus);
        let tok = self.expect(TokenKind::IntLit)?;
        let raw = self.slice(tok.span);
        let full = if neg.is_some() {
            format!("-{raw}")
        } else {
            raw.to_string()
        };
        let span = neg.map_or(tok.span, |m| m.span.merge(tok.span));
        let val = full.parse::<i64>().unwrap_or_else(|_| {
            self.error(
                span,
                format!("integer literal '{full}' out of 64-bit range"),
            );
            0
        });
        Ok((val, span))
    }

    fn parse_event(&mut self, is_ghost: bool, ghost_span: Option<Span>) -> Result<EventDecl, ()> {
        let ev_span = self.expect(TokenKind::Event)?.span;
        let start = ghost_span.unwrap_or(ev_span);
        let name = self.expect_ident()?;
        let payload = if self.eat(TokenKind::Colon).is_some() {
            Some(self.parse_type()?)
        } else {
            None
        };
        let end = self.expect(TokenKind::Semi)?.span;
        Ok(EventDecl {
            is_ghost,
            name,
            payload,
            span: start.merge(end),
        })
    }

    fn parse_eventset(&mut self) -> Result<EventSetDecl, ()> {
        let start = self.expect(TokenKind::EventSet)?.span;
        let name = self.expect_ident()?;
        self.expect(TokenKind::Eq)?;
        self.expect(TokenKind::LBrace)?;
        let events = self.parse_non_default_event_list()?;
        self.expect(TokenKind::RBrace)?;
        let end = self.expect(TokenKind::Semi)?.span;
        Ok(EventSetDecl {
            name,
            events,
            span: start.merge(end),
        })
    }

    fn parse_interface(&mut self) -> Result<InterfaceDecl, ()> {
        let start = self.expect(TokenKind::Interface)?.span;
        let name = self.expect_ident()?;
        self.expect(TokenKind::LParen)?;
        let payload = if self.at(TokenKind::RParen) {
            None
        } else {
            Some(self.parse_type()?)
        };
        self.expect(TokenKind::RParen)?;
        let receives = if self.eat(TokenKind::Receives).is_some() {
            if self.at(TokenKind::Semi) {
                Some(Vec::new())
            } else {
                Some(self.parse_non_default_event_list()?)
            }
        } else {
            None
        };
        let end = self.expect(TokenKind::Semi)?.span;
        Ok(InterfaceDecl {
            name,
            payload,
            receives,
            span: start.merge(end),
        })
    }

    /// `[buffer = queue]` after the name of a machine. A wrong annotation gives one error, and the
    /// machine is parsed as if it had none.
    fn parse_buffer_annotation(&mut self, owner: MachineKind) -> Option<BufferKind> {
        use TokenKind::{Eof, Eq, LBrace, LBrack, RBrace, RBrack};
        if !self.at(LBrack) {
            return None;
        }
        let mut span = self.bump().span;
        let mut inside = Vec::new();
        while !matches!(self.peek_kind(), RBrack | LBrace | RBrace | Eof) {
            inside.push(self.bump());
        }
        let last = if self.at(RBrack) {
            Some(self.bump())
        } else {
            inside.last().copied()
        };
        span = last.map_or(span, |token| span.merge(token.span));

        let message = match inside.as_slice() {
            _ if owner != MachineKind::Machine => {
                "a spec has no buffer, because it sees each message as it is sent; remove the \
                 annotation"
                    .to_string()
            }
            [key, eq, value]
                if last.is_some_and(|t| t.kind == RBrack)
                    && self.slice(key.span) == "buffer"
                    && eq.kind == Eq =>
            {
                let name = self.slice(value.span);
                if let Some(kind) = BufferKind::from_name(name) {
                    return Some(kind);
                }
                format!("unknown buffer kind '{name}'; it is `queue`, `perSender` or `bag`")
            }
            _ => "the annotation of a machine is `[buffer = queue]`, `[buffer = perSender]` or \
                  `[buffer = bag]`"
                .to_string(),
        };
        self.error(span, message);
        None
    }

    fn parse_machine(&mut self, kind: MachineKind) -> Result<MachineDecl, ()> {
        let start = self.bump().span;
        if kind == MachineKind::Spec && self.at(TokenKind::Machine) {
            let help = "write `spec S observes e1, e2 { .. }`".to_string();
            let span = self.bump().span;
            let text = "a spec is not a machine";
            self.report(span, p_diag::codes::E_SYNTAX, text, Some(help));
        }
        let name = self.expect_ident()?;
        let mut params = self.parse_machine_params(kind);
        let buffer = self.parse_buffer_annotation(kind);
        if self.at(TokenKind::LParen) && params.is_empty() {
            let open = self.peek().span;
            params = self.parse_machine_params(kind);
            if !params.is_empty() {
                let span = open.merge(self.prev_span());
                self.error(span, "the parameters come before `[buffer = ...]`");
            }
        }
        let mut receives = Vec::new();
        let mut sends = Vec::new();
        let mut observes = Vec::new();

        match kind {
            MachineKind::Machine => loop {
                if self.eat(TokenKind::Receives).is_some() {
                    let evs = if self.at(TokenKind::Semi) {
                        Vec::new()
                    } else {
                        self.parse_non_default_event_list()?
                    };
                    self.expect(TokenKind::Semi)?;
                    receives.push(evs);
                } else if self.eat(TokenKind::Sends).is_some() {
                    let evs = if self.at(TokenKind::Semi) {
                        Vec::new()
                    } else {
                        self.parse_non_default_event_list()?
                    };
                    self.expect(TokenKind::Semi)?;
                    sends.push(evs);
                } else {
                    break;
                }
            },
            MachineKind::Spec | MachineKind::Scenario => {
                self.expect(TokenKind::Observes)?;
                observes = self.parse_non_default_event_list()?;
            }
        }

        self.expect(TokenKind::LBrace)?;
        let mut vars = Vec::new();
        let mut funs = Vec::new();
        let mut states = Vec::new();
        // Handlers that stand directly in the body.
        let mut handlers: Vec<StateItem> = Vec::new();

        while !self.at(TokenKind::RBrace) && !self.at_eof() {
            let entry_start = self.pos;
            match self.peek_kind() {
                TokenKind::Semi => {
                    self.bump();
                }
                TokenKind::Var => {
                    if let Ok(v) = self.parse_var_decl(false, None) {
                        vars.push(v);
                    } else {
                        self.sync_member();
                    }
                }
                TokenKind::Ghost => {
                    let g = self.bump();
                    if let Ok(v) = self.parse_var_decl(true, Some(g.span)) {
                        vars.push(v);
                    } else {
                        self.sync_member();
                    }
                }
                TokenKind::Ident if self.at_ident_text("ghost") => {
                    let g = self.bump();
                    if let Ok(v) = self.parse_var_decl(true, Some(g.span)) {
                        vars.push(v);
                    } else {
                        self.sync_member();
                    }
                }
                TokenKind::Fun => {
                    if let Ok(f) = self.parse_fun_decl() {
                        funs.push(f);
                    } else {
                        self.sync_member();
                    }
                }
                TokenKind::Start | TokenKind::Hot | TokenKind::Cold | TokenKind::State => {
                    if let Ok(s) = self.parse_state_decl() {
                        states.push(s);
                    } else {
                        self.sync_member();
                    }
                }
                TokenKind::Ident if self.at_action() => {
                    if let Ok(action) = self.parse_action() {
                        self.error(
                            action.span,
                            "an action belongs to a state: move it into each state in which it may \
                             happen",
                        );
                    } else {
                        self.sync_member();
                    }
                }
                TokenKind::On
                | TokenKind::Entry
                | TokenKind::Exit
                | TokenKind::Defer
                | TokenKind::Ignore => match self.parse_state_item() {
                    Ok(item) => handlers.push(item),
                    Err(()) => self.sync_member(),
                },
                _ => {
                    if self.at_define() {
                        self.error(self.peek().span, MISPLACED_DEFINE);
                    } else {
                        let what = "'var', 'fun', 'state', or a handler such as 'on' inside \
                                    machine body";
                        self.unexpected(Wanted::Member, what);
                    }
                    self.sync_member();
                }
            }
            debug_assert!(self.pos > entry_start);
        }
        let end = self.expect(TokenKind::RBrace)?.span;
        if let [first, .., last] | [first @ last] = &handlers[..] {
            let (first, last) = (first.span(), last.span());
            if !states.is_empty() {
                self.error(
                    first,
                    format!(
                        "'{}' has states, so every handler belongs to one: move this into a state",
                        name.as_str()
                    ),
                );
            } else if kind == MachineKind::Scenario {
                self.error(
                    first,
                    "a scenario needs states, because it is covered when it ends in a `cold` state: \
                     move this into a state",
                );
            } else {
                states.push(StateDecl {
                    is_unnamed: true,
                    is_start: true,
                    temperature: Temperature::Warm,
                    name: Ident::new(UNNAMED_STATE, name.span),
                    items: handlers,
                    span: first.merge(last),
                });
            }
        }
        Ok(MachineDecl {
            kind,
            name,
            params,
            buffer,
            receives,
            sends,
            observes,
            vars,
            funs,
            states,
            span: start.merge(end),
        })
    }

    fn parse_var_decl(&mut self, is_ghost: bool, ghost_span: Option<Span>) -> Result<VarDecl, ()> {
        self.start = self.pos;
        let vspan = self.expect(TokenKind::Var)?.span;
        let start = ghost_span.unwrap_or(vspan);
        let names = self.parse_ident_list()?;
        if !self.at(TokenKind::Colon) && !self.at(TokenKind::Eq) {
            let name = names[0].as_str();
            let what = format!("':' and a type, or '=' and a value, after 'var {name}'");
            self.unexpected(Wanted::Token(TokenKind::Colon), &what);
            return Err(());
        }
        let ty = if self.eat(TokenKind::Colon).is_some() {
            Some(self.parse_type()?)
        } else {
            None
        };
        let init = if let Some(eq) = self.eat(TokenKind::Eq) {
            if names.len() > 1 {
                self.error(
                    eq.span,
                    "only one variable can get a value here; declare each one on its own",
                );
            }
            Some(self.parse_expr()?)
        } else {
            None
        };
        let end = self.expect(TokenKind::Semi)?.span;
        Ok(VarDecl {
            is_ghost,
            names,
            ty,
            init,
            span: start.merge(end),
        })
    }

    fn parse_fun_decl(&mut self) -> Result<FunDecl, ()> {
        self.start = self.pos;
        let start = self.expect(TokenKind::Fun)?.span;
        let name = self.expect_ident()?;
        self.expect(TokenKind::LParen)?;
        let params = if self.at(TokenKind::RParen) {
            Vec::new()
        } else {
            self.parse_param_list()?
        };
        self.expect(TokenKind::RParen)?;

        // Form 1: P function or standard foreign function with optional `: Type`
        if self.at(TokenKind::Colon)
            || self.at(TokenKind::LBrace)
            || self.at(TokenKind::Creates)
            || self.at(TokenKind::Semi)
        {
            let ret = if self.eat(TokenKind::Colon).is_some() {
                Some(self.parse_type()?)
            } else {
                None
            };
            if self.at(TokenKind::LBrace) {
                let body = self.parse_fun_body()?;
                let span = start.merge(body.span);
                return Ok(FunDecl {
                    name,
                    params,
                    ret,
                    ret_param: None,
                    creates: None,
                    requires: Vec::new(),
                    ensures: Vec::new(),
                    body: Some(body),
                    span,
                });
            }
            let creates = if self.eat(TokenKind::Creates).is_some() {
                Some(self.expect_name()?)
            } else {
                None
            };
            let end = self.expect(TokenKind::Semi)?.span;
            return Ok(FunDecl {
                name,
                params,
                ret,
                ret_param: None,
                creates,
                requires: Vec::new(),
                ensures: Vec::new(),
                body: None,
                span: start.merge(end),
            });
        }

        // Form 2: Verification contract foreign function (`return (x: T); requires e; ensures e;`)
        let mut end = self.prev_span();
        let ret_param = if self.eat(TokenKind::Return).is_some() {
            self.expect(TokenKind::LParen)?;
            let p = self.parse_param()?;
            self.expect(TokenKind::RParen)?;
            end = self.expect(TokenKind::Semi)?.span;
            Some(p)
        } else {
            None
        };
        let mut requires = Vec::new();
        while self.eat(TokenKind::Requires).is_some() {
            requires.push(self.parse_expr()?);
            end = self.expect(TokenKind::Semi)?.span;
        }
        let mut ensures = Vec::new();
        while self.eat(TokenKind::Ensures).is_some() {
            ensures.push(self.parse_expr()?);
            end = self.expect(TokenKind::Semi)?.span;
        }
        if ret_param.is_none() && requires.is_empty() && ensures.is_empty() {
            let what = "'{', ';', or contract clause after function signature";
            self.unexpected(Wanted::Signature, what);
            return Err(());
        }
        Ok(FunDecl {
            name,
            params,
            ret: None,
            ret_param,
            creates: None,
            requires,
            ensures,
            body: None,
            span: start.merge(end),
        })
    }

    fn parse_pure_decl(&mut self) -> Result<PureDecl, ()> {
        let start = self.expect(TokenKind::Pure)?.span;
        let name = self.expect_ident()?;
        self.expect(TokenKind::LParen)?;
        let params = if self.at(TokenKind::RParen) {
            Vec::new()
        } else {
            self.parse_param_list()?
        };
        self.expect(TokenKind::RParen)?;
        self.expect(TokenKind::Colon)?;
        let ret = self.parse_type()?;
        let body = if self.eat(TokenKind::Eq).is_some() {
            Some(self.parse_expr()?)
        } else {
            None
        };
        let end = self.expect(TokenKind::Semi)?.span;
        Ok(PureDecl {
            name,
            params,
            ret,
            body,
            span: start.merge(end),
        })
    }

    fn parse_state_decl(&mut self) -> Result<StateDecl, ()> {
        self.start = self.pos;
        let start = self.peek().span;
        let is_start = self.eat(TokenKind::Start).is_some();
        let temperature = if self.eat(TokenKind::Hot).is_some() {
            Temperature::Hot
        } else if self.eat(TokenKind::Cold).is_some() {
            Temperature::Cold
        } else {
            Temperature::Warm
        };
        self.expect(TokenKind::State)?;
        let name = self.expect_ident()?;
        self.expect(TokenKind::LBrace)?;
        let mut items = Vec::new();
        while !self.at(TokenKind::RBrace) && !self.at_eof() {
            if self.eat(TokenKind::Semi).is_some() {
                continue;
            }
            match self.parse_state_item() {
                Ok(it) => items.push(it),
                Err(()) => self.sync_member(),
            }
        }
        let end = self.expect(TokenKind::RBrace)?.span;
        Ok(StateDecl {
            is_unnamed: false,
            is_start,
            temperature,
            name,
            items,
            span: start.merge(end),
        })
    }

    fn parse_state_item(&mut self) -> Result<StateItem, ()> {
        use TokenKind::*;
        self.start = self.pos;
        match self.peek_kind() {
            Entry => {
                let start = self.bump().span;
                if Self::is_ident_kind(self.peek_kind()) {
                    let name = self.expect_name()?;
                    let end = self.expect(Semi)?.span;
                    Ok(StateItem::Entry(HandlerRef::Named(name), start.merge(end)))
                } else {
                    let h = self.parse_anon_handler(true)?;
                    let span = start.merge(h.span);
                    Ok(StateItem::Entry(HandlerRef::Anon(h), span))
                }
            }
            Exit => {
                let start = self.bump().span;
                if Self::is_ident_kind(self.peek_kind()) {
                    let name = self.expect_name()?;
                    let end = self.expect(Semi)?.span;
                    Ok(StateItem::Exit(HandlerRef::Named(name), start.merge(end)))
                } else {
                    let h = self.parse_anon_handler(false)?;
                    let span = start.merge(h.span);
                    Ok(StateItem::Exit(HandlerRef::Anon(h), span))
                }
            }
            Defer => {
                let start = self.bump().span;
                let events = self.parse_non_default_event_list()?;
                let end = self.expect(Semi)?.span;
                Ok(StateItem::Defer(events, start.merge(end)))
            }
            Ignore => {
                let start = self.bump().span;
                let events = self.parse_non_default_event_list()?;
                let end = self.expect(Semi)?.span;
                Ok(StateItem::Ignore(events, start.merge(end)))
            }
            On => {
                let start = self.bump().span;
                let events = self.parse_event_list()?;
                if self.eat(Do).is_some() {
                    if Self::is_ident_kind(self.peek_kind()) {
                        let name = self.expect_name()?;
                        let end = self.expect(Semi)?.span;
                        Ok(StateItem::OnDo {
                            events,
                            handler: HandlerRef::Named(name),
                            span: start.merge(end),
                        })
                    } else {
                        let h = self.parse_anon_handler(true)?;
                        let span = start.merge(h.span);
                        Ok(StateItem::OnDo {
                            events,
                            handler: HandlerRef::Anon(h),
                            span,
                        })
                    }
                } else if self.eat(Goto).is_some() {
                    let target = self.expect_ident()?;
                    if self.eat(With).is_some() {
                        if Self::is_ident_kind(self.peek_kind()) {
                            let name = self.expect_name()?;
                            let end = self.expect(Semi)?.span;
                            Ok(StateItem::OnGoto {
                                events,
                                target,
                                handler: Some(HandlerRef::Named(name)),
                                span: start.merge(end),
                            })
                        } else {
                            let h = self.parse_anon_handler(true)?;
                            let span = start.merge(h.span);
                            Ok(StateItem::OnGoto {
                                events,
                                target,
                                handler: Some(HandlerRef::Anon(h)),
                                span,
                            })
                        }
                    } else {
                        let end = self.expect(Semi)?.span;
                        Ok(StateItem::OnGoto {
                            events,
                            target,
                            handler: None,
                            span: start.merge(end),
                        })
                    }
                } else {
                    self.unexpected(Wanted::Do, "'do' or 'goto' in 'on' handler");
                    Err(())
                }
            }
            _ if self.at_action() => self.parse_action().map(StateItem::Action),
            _ => {
                let what = "state item ('entry', 'exit', 'defer', 'ignore', 'on', 'action')";
                self.unexpected(Wanted::StateItem, what);
                Err(())
            }
        }
    }

    /// `action` and `fair` are ordinary names everywhere else.
    fn at_action(&self) -> bool {
        self.at_ident_text("action") || self.at_ident_text("fair")
    }

    fn parse_action(&mut self) -> Result<ActionDecl, ()> {
        let start = self.peek().span;
        let is_fair = self.at_ident_text("fair");
        if is_fair {
            self.bump();
            if !self.at_ident_text("action") {
                self.error(
                    start,
                    "`fair` belongs before `action`, as in `fair action retry { ... }`",
                );
                return Err(());
            }
        }
        self.bump();
        if self.at(TokenKind::LBrace) || self.at_ident_text("when") {
            let span = self.peek().span;
            self.error(
                span,
                "an action needs a name, as in `action timeout { ... }`",
            );
            return Err(());
        }
        let name = self.expect_ident()?;
        if self.at(TokenKind::LParen) {
            let open = self.bump().span;
            while !matches!(
                self.peek_kind(),
                TokenKind::RParen | TokenKind::LBrace | TokenKind::RBrace | TokenKind::Eof
            ) {
                self.bump();
            }
            let close = self.eat(TokenKind::RParen);
            self.error(
                close.map_or(open, |t| open.merge(t.span)),
                "an action has no parameters, because no message starts it; use `choose` in its \
                 body to pick a value",
            );
        }
        let when = if self.at_ident_text("when") {
            self.bump();
            Some(self.parse_when_condition()?)
        } else {
            None
        };
        let handler = self.parse_anon_handler(false)?;
        let span = start.merge(handler.span);
        Ok(ActionDecl {
            is_fair,
            name,
            when,
            handler,
            span,
        })
    }

    /// A `{` after `when` can start a set, as in `when {1, 2}.contains(n)`, but it can also be the
    /// body of an action whose condition is missing.
    fn parse_when_condition(&mut self) -> Result<Expr, ()> {
        let (start, errors) = (self.pos, self.errors.len());
        let cond = self.parse_expr();
        let is_body = match &cond {
            Ok(Expr::Set(elements, _)) => elements.is_empty(),
            Ok(_) => false,
            Err(()) => self.tokens[start].kind == TokenKind::LBrace,
        };
        if !is_body {
            return cond;
        }
        self.pos = start;
        self.errors.truncate(errors);
        self.error(
            self.peek().span,
            "expected a condition after `when`, found '{'",
        );
        Err(())
    }

    fn parse_anon_handler(&mut self, allow_param: bool) -> Result<AnonHandler, ()> {
        let start = self.peek().span;
        let param = if allow_param && self.eat(TokenKind::LParen).is_some() {
            let name = self.expect_ident()?;
            let ty = match self.eat(TokenKind::Colon) {
                Some(_) => Some(self.parse_type()?),
                None => None,
            };
            let span = name.span.merge(self.prev_span());
            self.expect(TokenKind::RParen)?;
            Some(HandlerParam { name, ty, span })
        } else {
            None
        };
        let body = self.parse_fun_body()?;
        let span = start.merge(body.span);
        Ok(AnonHandler { param, body, span })
    }

    fn parse_fun_body(&mut self) -> Result<FunBody, ()> {
        self.enter_depth()?;
        let res = (|| {
            let start = self.expect(TokenKind::LBrace)?.span;
            let mut vars = Vec::new();
            let mut stmts = Vec::new();
            while self.at_var_decl() {
                match self.parse_local_var_decl() {
                    Ok(v) if v.init.is_none() => vars.push(v),
                    Ok(v) => {
                        stmts.push(Stmt::Var(v));
                        break;
                    }
                    Err(()) => self.sync_var_decl(),
                }
            }
            self.parse_block_items(&mut stmts);
            let end = self.expect(TokenKind::RBrace)?.span;
            Ok(FunBody {
                vars,
                stmts,
                span: start.merge(end),
            })
        })();
        self.leave_depth();
        res
    }

    // ---- Statements ----

    fn at_var_decl(&self) -> bool {
        self.at(TokenKind::Var)
            || ((self.at(TokenKind::Ghost) || self.at_ident_text("ghost"))
                && self.peek_at(1).kind == TokenKind::Var)
    }

    fn parse_local_var_decl(&mut self) -> Result<VarDecl, ()> {
        if self.at(TokenKind::Var) {
            self.parse_var_decl(false, None)
        } else {
            let g = self.bump();
            self.parse_var_decl(true, Some(g.span))
        }
    }

    /// The statements and declarations up to the `}` of a block.
    fn parse_block_items(&mut self, stmts: &mut Vec<Stmt>) {
        while !self.at(TokenKind::RBrace) && !self.at_eof() {
            let s_pos = self.pos;
            let s_span = self.peek().span;
            let is_var = self.at_var_decl();
            let item = if is_var {
                self.parse_local_var_decl().map(Stmt::Var)
            } else {
                self.parse_stmt()
            };
            match item {
                Ok(st) => {
                    let has_block = self.prev_kind() == Some(TokenKind::RBrace);
                    stmts.push(st);
                    // `if (c) { ... };`
                    while has_block && self.eat(TokenKind::Semi).is_some() {}
                }
                Err(()) => {
                    if self.pos == s_pos && !self.at_eof() {
                        self.bump();
                    }
                    if is_var {
                        self.sync_var_decl();
                    } else {
                        self.sync_stmt();
                    }
                    stmts.push(Stmt::Error(s_span.merge(self.prev_span())));
                }
            }
        }
    }

    fn parse_stmt(&mut self) -> Result<Stmt, ()> {
        self.enter_depth()?;
        let outer = std::mem::replace(&mut self.start, self.pos);
        let res = self.parse_stmt_inner();
        self.start = outer;
        self.leave_depth();
        res
    }

    fn parse_stmt_inner(&mut self) -> Result<Stmt, ()> {
        use TokenKind::*;
        match self.peek_kind() {
            LBrace => {
                let start = self.bump().span;
                let mut stmts = Vec::new();
                self.parse_block_items(&mut stmts);
                let end = self.expect(RBrace)?.span;
                Ok(Stmt::Block(stmts, start.merge(end)))
            }
            Assert => {
                let start = self.bump().span;
                let cond = self.parse_expr()?;
                let msg = if self.eat(Comma).is_some() {
                    Some(self.parse_expr()?)
                } else {
                    None
                };
                let end = self.expect(Semi)?.span;
                Ok(Stmt::Assert {
                    cond,
                    msg,
                    span: start.merge(end),
                })
            }
            Assume => {
                let start = self.bump().span;
                let cond = self.parse_expr()?;
                let msg = if self.eat(Comma).is_some() {
                    Some(self.parse_expr()?)
                } else {
                    None
                };
                let end = self.expect(Semi)?.span;
                Ok(Stmt::Assume {
                    cond,
                    msg,
                    span: start.merge(end),
                })
            }
            Print => {
                let start = self.bump().span;
                let msg = self.parse_expr()?;
                let end = self.expect(Semi)?.span;
                Ok(Stmt::Print {
                    msg,
                    span: start.merge(end),
                })
            }
            Return => {
                let start = self.bump().span;
                let value = if self.at(Semi) || self.at(RBrace) {
                    None
                } else {
                    Some(self.parse_expr()?)
                };
                let end = self.expect(Semi)?.span;
                Ok(Stmt::Return {
                    value,
                    span: start.merge(end),
                })
            }
            Ident if self.at_define() => self.parse_definition().map(|d| Stmt::Define(Box::new(d))),
            Break => {
                let start = self.bump().span;
                let end = self.expect(Semi)?.span;
                Ok(Stmt::Break(start.merge(end)))
            }
            Continue => {
                let start = self.bump().span;
                let end = self.expect(Semi)?.span;
                Ok(Stmt::Continue(start.merge(end)))
            }
            While => {
                let start = self.bump().span;
                self.expect(LParen)?;
                let cond = self.parse_expr()?;
                self.expect(RParen)?;
                let mut invariants = Vec::new();
                while self.at(Invariant) {
                    invariants.push(self.parse_loop_invariant()?);
                }
                let done_with = self.try_parse_while_clause("done_with");
                let decreasing = self.try_parse_while_clause("decreasing");
                let body = Box::new(self.parse_stmt()?);
                let span = start.merge(body.span());
                Ok(Stmt::While {
                    cond,
                    invariants,
                    done_with,
                    decreasing,
                    body,
                    span,
                })
            }
            Foreach => {
                let start = self.bump().span;
                self.expect(LParen)?;
                let item = self.expect_ident()?;
                self.expect(In)?;
                let collection = self.parse_expr()?;
                self.expect(RParen)?;
                let mut invariants = Vec::new();
                while self.at(Invariant) {
                    invariants.push(self.parse_loop_invariant()?);
                }
                let body = Box::new(self.parse_stmt()?);
                let span = start.merge(body.span());
                Ok(Stmt::Foreach {
                    item,
                    collection,
                    invariants,
                    body,
                    span,
                })
            }
            If => {
                let start = self.bump().span;
                self.expect(LParen)?;
                let var = match self.eat(Var) {
                    Some(_) => {
                        let name = self.expect_ident()?;
                        if self.at(Colon) {
                            let text = "the variable has the type of the value inside the option, \
                                        so write no type here";
                            self.error(self.peek().span, text);
                            return Err(());
                        }
                        self.expect(Eq)?;
                        Some(name)
                    }
                    None => None,
                };
                let cond = self.parse_expr()?;
                self.expect(RParen)?;
                let then_branch = Box::new(self.parse_stmt()?);
                let else_branch = if self.eat(Else).is_some() {
                    Some(Box::new(self.parse_stmt()?))
                } else {
                    None
                };
                let end = else_branch
                    .as_ref()
                    .map_or_else(|| then_branch.span(), |b| b.span());
                let span = start.merge(end);
                Ok(match var {
                    Some(name) => Stmt::IfVar {
                        name,
                        value: cond,
                        then_branch,
                        else_branch,
                        span,
                    },
                    None => Stmt::If {
                        cond,
                        then_branch,
                        else_branch,
                        span,
                    },
                })
            }
            New => {
                let start = self.bump().span;
                let interface = self.expect_name()?;
                let (names, args) = self.parse_new_args()?;
                let end = self.expect(Semi)?.span;
                Ok(Stmt::Ctor {
                    interface,
                    names,
                    args,
                    span: start.merge(end),
                })
            }
            Raise => {
                let start = self.bump().span;
                let event = self.parse_expr()?;
                let args = if self.eat(Comma).is_some() {
                    self.parse_rvalue_list()?
                } else {
                    Vec::new()
                };
                let end = self.expect(Semi)?.span;
                Ok(Stmt::Raise {
                    event,
                    args,
                    span: start.merge(end),
                })
            }
            Ghost => {
                let g = self.bump();
                if self.at(Send) {
                    self.parse_send_stmt(true, Some(g.span))
                } else if self.at(Announce) {
                    self.parse_announce_stmt(true, Some(g.span))
                } else {
                    self.error(
                        self.peek().span,
                        format!(
                            "expected 'send' or 'announce' after 'ghost', found {}",
                            self.peek_kind().describe()
                        ),
                    );
                    Err(())
                }
            }
            Send => self.parse_send_stmt(false, None),
            Announce => self.parse_announce_stmt(false, None),
            Goto => {
                let start = self.bump().span;
                let target = self.expect_ident()?;
                let args = if self.eat(Comma).is_some() {
                    self.parse_rvalue_list()?
                } else {
                    Vec::new()
                };
                let end = self.expect(Semi)?.span;
                Ok(Stmt::Goto {
                    target,
                    args,
                    span: start.merge(end),
                })
            }
            Receive => {
                let start = self.bump().span;
                self.expect(LBrace)?;
                let mut cases = Vec::new();
                if self.parse_receive_cases(&mut cases).is_err() {
                    self.skip_to_closing_brace();
                }
                let end = self.expect(RBrace)?.span;
                Ok(Stmt::Receive {
                    cases,
                    span: start.merge(end),
                })
            }
            Semi => {
                let sp = self.bump().span;
                Ok(Stmt::Empty(sp))
            }
            Ident | Forall | Exists => {
                if self.at_ident_text("ghost") {
                    match self.peek_at(1).kind {
                        Send => {
                            let g = self.bump();
                            return self.parse_send_stmt(true, Some(g.span));
                        }
                        Announce => {
                            let g = self.bump();
                            return self.parse_announce_stmt(true, Some(g.span));
                        }
                        Var => {
                            return self.reject_var_outside_block();
                        }
                        _ => {}
                    }
                }
                if self.at_for_loop() {
                    return self.parse_for_loop();
                }
                if self.at_switch() {
                    return self.parse_switch();
                }
                // Disambiguate `fun(args);` vs `lvalue (= | += | -=) ...;`
                if self.peek_at(1).kind == LParen {
                    let name = self.expect_joined_name()?;
                    self.expect(LParen)?;
                    let args = if self.at(RParen) {
                        Vec::new()
                    } else {
                        self.parse_rvalue_list()?
                    };
                    self.expect(RParen)?;
                    let end = self.expect(Semi)?.span;
                    return Ok(Stmt::FunCall {
                        span: name.span.merge(end),
                        name,
                        args,
                    });
                }
                let lhs = self.parse_lvalue()?;
                let start = lhs.span();
                if self.eat(Dot).is_some() {
                    let (method, args, _) = self.parse_method_call()?;
                    let end = self.expect(Semi)?.span;
                    Ok(Stmt::MethodCall {
                        base: lhs,
                        method,
                        args,
                        span: start.merge(end),
                    })
                } else if self.eat(Eq).is_some() {
                    let rhs = self.parse_expr()?;
                    let end = self.expect(Semi)?.span;
                    Ok(Stmt::Assign {
                        lhs,
                        rhs,
                        span: start.merge(end),
                    })
                } else if self.at(PlusEq) && self.is_paren_statement_end_at(1) {
                    self.bump();
                    self.expect(LParen)?;
                    let first = self.parse_expr()?;
                    if self.eat(Comma).is_some() {
                        let value = self.parse_expr()?;
                        self.expect(RParen)?;
                        let end = self.expect(Semi)?.span;
                        Ok(Stmt::Insert {
                            lhs,
                            index: first,
                            value,
                            span: start.merge(end),
                        })
                    } else {
                        self.expect(RParen)?;
                        let end = self.expect(Semi)?.span;
                        Ok(Stmt::Add {
                            lhs,
                            value: first,
                            span: start.merge(end),
                        })
                    }
                } else if self.eat(MinusEq).is_some() {
                    let key = self.parse_expr()?;
                    let end = self.expect(Semi)?.span;
                    Ok(Stmt::Remove {
                        lhs,
                        key,
                        span: start.merge(end),
                    })
                } else {
                    let tok = self.peek();
                    let op = match tok.kind {
                        PlusEq => BinOp::Add,
                        StarEq => BinOp::Mul,
                        SlashEq => BinOp::Div,
                        PercentEq => BinOp::Mod,
                        _ => {
                            let what = "'=' or an operator such as '+=' after the variable";
                            self.unexpected(Wanted::Assignment, what);
                            return Err(());
                        }
                    };
                    self.bump();
                    let rhs = self.parse_expr()?;
                    let end = self.expect(Semi)?.span;
                    Ok(Stmt::OpAssign {
                        op,
                        lhs,
                        rhs,
                        span: start.merge(end),
                    })
                }
            }
            Var => self.reject_var_outside_block(),
            _ => {
                self.unexpected(Wanted::Statement, "statement");
                Err(())
            }
        }
    }

    fn prev_kind(&self) -> Option<TokenKind> {
        let prev = self.pos.checked_sub(1)?;
        Some(self.tokens[prev].kind)
    }

    /// `for` is not a reserved word, so `for(a, b);` can be a call.
    fn at_for_loop(&self) -> bool {
        use TokenKind::*;
        self.at_ident_text("for")
            && self.peek_at(1).kind == LParen
            && (self.wrong_for_header().is_some()
                || match self.peek_at(2).kind {
                    Var | Ghost => true,
                    Ident => match self.peek_at(3).kind {
                        In | Colon => true,
                        Comma => self.peek_at(4).kind == Ident && self.peek_at(5).kind == In,
                        _ => false,
                    },
                    _ => false,
                })
    }

    /// The end of the header of a loop as in other languages: `for (i = 0; i < n; i += 1)` or
    /// `for (x of s) {`. A call of a function `for` has no `;` in it and no block after it.
    fn wrong_for_header(&self) -> Option<usize> {
        let end = self.closing_paren(self.pos + 1)?;
        let header = &self.tokens[self.pos + 2..end];
        let has = |kind| header.iter().any(|t| t.kind == kind);
        let is_loop = self.tokens[end + 1].kind == TokenKind::LBrace;
        (has(TokenKind::Semi) || (is_loop && !has(TokenKind::In))).then_some(end)
    }

    /// An error in the header does not end the parse, as the body would make many more.
    #[inline(never)]
    fn parse_for_loop(&mut self) -> Result<Stmt, ()> {
        if let Some(end) = self.wrong_for_header() {
            let start = self.bump().span;
            let text = "the header of 'for' has the form `x in s`";
            let help = Some(slips::FOR.to_string());
            let header = self.peek().span.merge(self.tokens[end].span);
            self.report(header, p_diag::codes::E_SYNTAX, text, help);
            self.pos = end + 1;
            return Ok(Stmt::Error(start.merge(self.parse_stmt()?.span())));
        }
        let start = self.bump().span;
        self.expect(TokenKind::LParen)?;
        let InBinder { vars, over, .. } = self.parse_in_binder()?;
        self.expect(TokenKind::RParen)?;
        let mut invariants = Vec::new();
        while self.at(TokenKind::Invariant) {
            invariants.push(self.parse_loop_invariant()?);
        }
        let body = Box::new(self.parse_stmt()?);
        Ok(Stmt::For {
            vars,
            over,
            invariants,
            span: start.merge(body.span()),
            body,
        })
    }

    /// `x in s`, `k, v in m` or `i in 0 ..< n`.
    fn parse_in_binder(&mut self) -> Result<InBinder, ()> {
        while matches!(self.peek_kind(), TokenKind::Var | TokenKind::Ghost) {
            let word = self.bump();
            let word_text = word.kind.describe();
            self.error(
                word.span,
                format!("'for' declares its variable; remove {word_text}"),
            );
        }
        let mut vars = vec![self.expect_ident()?];
        if self.eat(TokenKind::Comma).is_some() {
            vars.push(self.expect_ident()?);
        }
        if let Some(colon) = self.eat(TokenKind::Colon) {
            let text = "the elements have a type already; remove ':' and the type";
            self.error(colon.span, text);
            self.parse_type()?;
        }
        self.parse_in_binder_rest(vars)
    }

    fn parse_in_binder_rest(&mut self, vars: Vec<Ident>) -> Result<InBinder, ()> {
        self.expect(TokenKind::In)?;
        let first = self.parse_expr()?;
        let over = if let Some(dots) = self.eat(TokenKind::DotDot) {
            let text = "a range is written with '..<', as its end is not a part of it";
            self.error(dots.span, text);
            ForOver::Range(first, self.parse_expr()?)
        } else if self.eat(TokenKind::DotDotLt).is_some() {
            ForOver::Range(first, self.parse_expr()?)
        } else {
            ForOver::Collection(first)
        };
        Ok(InBinder {
            span: vars[0].span.merge(over.span()),
            vars,
            over,
        })
    }

    /// Whether `x in` or `k, v in` starts `at` tokens from here.
    fn at_in_binder(&self, at: usize) -> bool {
        let kind = |i: usize| self.peek_at(at + i).kind;
        Self::is_ident_kind(kind(0))
            && match kind(1) {
                TokenKind::In => true,
                TokenKind::Comma => Self::is_ident_kind(kind(2)) && kind(3) == TokenKind::In,
                _ => false,
            }
    }

    fn parse_quant_binder(&mut self) -> Result<QuantBinder, ()> {
        if self.at_in_binder(0) {
            return self.parse_in_binder().map(QuantBinder::In);
        }
        let param = self.parse_param()?;
        if !self.at(TokenKind::In) {
            return Ok(QuantBinder::Typed(param));
        }
        let text = "the elements have a type already; remove ':' and the type";
        self.error(param.ty.span(), text);
        (self.parse_in_binder_rest(vec![param.name])).map(QuantBinder::In)
    }

    /// The rest of `[element for x in s if cond]`, from `for` to the bracket at the end.
    #[inline(never)]
    fn parse_build(&mut self, start: Span, element: Expr, is_seq: bool) -> Result<Expr, ()> {
        let word = self.bump().span;
        if let Some(paren) = self.eat(TokenKind::LParen) {
            let text = "a 'for' inside a collection has no parentheses: write 'for x in s'";
            self.error(paren.span, text);
            return Err(());
        }
        let binder = Box::new(self.parse_in_binder()?);
        let cond = match self.eat(TokenKind::If) {
            Some(_) => Some(Box::new(self.parse_expr()?)),
            None => None,
        };
        if self.at_ident_text("for") || self.at(TokenKind::Comma) {
            self.error(word, ONE_FOR);
            return Err(());
        }
        let end = match is_seq {
            true => TokenKind::RBrack,
            false => TokenKind::RBrace,
        };
        Ok(Expr::Build {
            is_seq,
            element: Box::new(element),
            binder,
            cond,
            span: start.merge(self.expect(end)?.span),
        })
    }

    /// `switch` is not a reserved word, so `switch(x);` can be a call.
    fn at_switch(&self) -> bool {
        if !self.at_ident_text("switch") || self.peek_at(1).kind != TokenKind::LParen {
            return false;
        }
        let mut depth = 0usize;
        for (i, tok) in self.tokens.iter().enumerate().skip(self.pos + 1) {
            match tok.kind {
                TokenKind::LParen => depth += 1,
                TokenKind::RParen => depth -= 1,
                _ => {}
            }
            if depth == 0 {
                return self.tokens[i + 1].kind == TokenKind::LBrace;
            }
        }
        false
    }

    /// An error in the `switch` skips the rest of it, as its cases are not statements.
    #[inline(never)]
    fn parse_switch(&mut self) -> Result<Stmt, ()> {
        let start = self.bump().span;
        self.expect(TokenKind::LParen)?;
        let value = self.parse_expr()?;
        self.expect(TokenKind::RParen)?;
        self.expect(TokenKind::LBrace)?;
        let mut cases = Vec::new();
        let mut default = None;
        if self.parse_switch_cases(&mut cases, &mut default).is_err() {
            self.skip_to_closing_brace();
        }
        let end = self.expect(TokenKind::RBrace)?.span;
        Ok(Stmt::Switch {
            value,
            cases,
            default,
            span: start.merge(end),
        })
    }

    /// After an error in the braces of a statement: skips what is left in them, so that it gives
    /// no more errors.
    fn skip_to_closing_brace(&mut self) {
        let mut depth = 0usize;
        while !self.at_eof() && (depth > 0 || !self.at(TokenKind::RBrace)) {
            match self.bump().kind {
                TokenKind::LBrace => depth += 1,
                TokenKind::RBrace => depth -= 1,
                _ => {}
            }
        }
    }

    fn parse_receive_cases(&mut self, cases: &mut Vec<RecvCase>) -> Result<(), ()> {
        while self.at(TokenKind::Case) {
            let start = self.bump().span;
            let events = self.parse_event_list()?;
            self.eat(TokenKind::Colon);
            let handler = self.parse_anon_handler(true)?;
            cases.push(RecvCase {
                events,
                span: start.merge(handler.span),
                handler,
            });
            while self.eat(TokenKind::Semi).is_some() {}
        }
        if cases.is_empty() {
            self.error(self.peek().span, "'receive' requires at least one 'case'");
            return Err(());
        }
        if !self.at(TokenKind::RBrace) {
            self.expect(TokenKind::RBrace)?;
        }
        Ok(())
    }

    fn parse_switch_cases(
        &mut self,
        cases: &mut Vec<SwitchCase>,
        default: &mut Option<Box<Stmt>>,
    ) -> Result<(), ()> {
        use TokenKind::*;
        while !self.at(RBrace) {
            if !self.at(Case) && !self.at(Default) {
                let found = self.peek_kind().describe();
                let text = format!("expected 'case', 'default' or '}}', found {found}");
                self.error(self.peek().span, text);
                return Err(());
            }
            let word = self.bump();
            if default.is_some() {
                self.error(word.span, "`default` is the last part of a `switch`");
                return Err(());
            }
            let mut values = Vec::new();
            if word.kind == Case {
                values.push(self.parse_expr()?);
                while self.eat(Comma).is_some() {
                    values.push(self.parse_expr()?);
                }
            }
            if let Some(colon) = self.eat(Colon) {
                let name = self.slice(word.span).to_string();
                let text = format!("a `{name}` has no ':'; put its statements in '{{' and '}}'");
                self.error(colon.span, text);
                return Err(());
            }
            if !self.at(LBrace) {
                self.expect(LBrace)?;
            }
            let body = self.parse_stmt()?;
            while self.eat(Semi).is_some() {}
            if word.kind == Case {
                cases.push(SwitchCase {
                    span: word.span.merge(body.span()),
                    values,
                    body,
                });
            } else {
                *default = Some(Box::new(body));
            }
        }
        if cases.is_empty() {
            self.error(self.peek().span, "a `switch` needs at least one `case`");
        }
        Ok(())
    }

    fn reject_var_outside_block(&mut self) -> Result<Stmt, ()> {
        self.error_with_code(
            self.peek().span,
            p_diag::codes::E_VAR_DECL_PLACE,
            "a variable declaration must be inside a block; put '{' and '}' around it",
        );
        Err(())
    }

    fn parse_send_stmt(&mut self, is_ghost: bool, ghost_span: Option<Span>) -> Result<Stmt, ()> {
        let sspan = self.expect(TokenKind::Send)?.span;
        let start = ghost_span.unwrap_or(sspan);
        let all = self.at_all().then(|| self.bump().span);
        if let (Some(all), Some(ghost)) = (all, ghost_span) {
            let text = "`send all` cannot be `ghost`; write a loop with a `ghost send`";
            self.error(ghost.merge(all), text);
        }
        let target = self.parse_expr()?;
        self.expect(TokenKind::Comma)?;
        let event = self.parse_expr()?;
        let args = if self.eat(TokenKind::Comma).is_some() {
            self.parse_rvalue_list()?
        } else {
            Vec::new()
        };
        let end = self.expect(TokenKind::Semi)?.span;
        Ok(Stmt::Send {
            is_ghost,
            all,
            target,
            event,
            args,
            span: start.merge(end),
        })
    }

    /// `all` is not a reserved word. In `send all, e;` it is a variable, and so it is in
    /// `send all[0], e;` and `send all(1), e;`, but not with a space after it.
    fn at_all(&self) -> bool {
        use TokenKind::*;
        let next = self.peek_at(1);
        self.at_ident_text("all")
            && match next.kind {
                LParen | LBrack => next.span.start > self.peek().span.end,
                Ident | LBrace | This | New | If | Default | Choose | Keys | Values | Null
                | IntLit | StringLit => true,
                _ => false,
            }
    }

    fn parse_announce_stmt(
        &mut self,
        is_ghost: bool,
        ghost_span: Option<Span>,
    ) -> Result<Stmt, ()> {
        let aspan = self.expect(TokenKind::Announce)?.span;
        let start = ghost_span.unwrap_or(aspan);
        let event = self.parse_expr()?;
        let args = if self.eat(TokenKind::Comma).is_some() {
            self.parse_rvalue_list()?
        } else {
            Vec::new()
        };
        let end = self.expect(TokenKind::Semi)?.span;
        Ok(Stmt::Announce {
            is_ghost,
            event,
            args,
            span: start.merge(end),
        })
    }

    fn parse_loop_invariant(&mut self) -> Result<LoopInvariant, ()> {
        let start = self.expect(TokenKind::Invariant)?.span;
        let name =
            if Self::is_ident_kind(self.peek_kind()) && self.peek_at(1).kind == TokenKind::Colon {
                let id = self.expect_ident()?;
                self.expect(TokenKind::Colon)?;
                Some(id)
            } else {
                None
            };
        let body = self.parse_expr()?;
        let end = self.expect(TokenKind::Semi)?.span;
        Ok(LoopInvariant {
            name,
            body,
            span: start.merge(end),
        })
    }

    fn parse_lvalue(&mut self) -> Result<LValue, ()> {
        let id = self.expect_joined_name()?;
        let mut lv = LValue::Var(id);
        loop {
            if self.at(TokenKind::Dot) && self.is_method_at(1) {
                break;
            }
            if self.eat(TokenKind::Dot).is_some() {
                if self.at(TokenKind::IntLit) {
                    let tok = self.bump();
                    let raw = self.slice(tok.span);
                    let idx = match raw.parse::<i32>() {
                        Ok(v) if v >= 0 => v as u32,
                        _ => {
                            self.error(tok.span, format!("tuple index '{raw}' out of range"));
                            u32::MAX
                        }
                    };
                    let span = lv.span().merge(tok.span);
                    lv = LValue::TupleIndex(Box::new(lv), idx, span);
                } else {
                    let field = self.expect_field_name()?;
                    let span = lv.span().merge(field.span);
                    lv = LValue::NamedField(Box::new(lv), field, span);
                }
            } else if self.eat(TokenKind::LBrack).is_some() {
                let idx = self.parse_expr()?;
                let end = self.expect(TokenKind::RBrack)?.span;
                let span = lv.span().merge(end);
                lv = LValue::Index(Box::new(lv), Box::new(idx), span);
            } else {
                break;
            }
        }
        Ok(lv)
    }

    /// `keys`, `values` and `union` are reserved words, and also methods.
    fn is_method_at(&self, offset: usize) -> bool {
        Self::is_field_name(self.peek_at(offset).kind)
            && self.peek_at(offset + 1).kind == TokenKind::LParen
    }

    /// The part of a method call after the '.', with the span of its ')'.
    fn parse_method_call(&mut self) -> Result<(Ident, Vec<Expr>, Span), ()> {
        let name = self.bump().span;
        self.expect(TokenKind::LParen)?;
        let args = if self.at(TokenKind::RParen) {
            Vec::new()
        } else {
            self.parse_rvalue_list()?
        };
        let end = self.expect(TokenKind::RParen)?.span;
        Ok((Ident::new(self.slice(name), name), args, end))
    }

    // ---- Types ----

    fn parse_type(&mut self) -> Result<TypeExpr, ()> {
        let first = self.pos;
        let mut ty = self.parse_type_in_cast()?;
        // After `x as Row .a`, the '.' means something else.
        if let TypeExpr::Named(project) = &ty
            && self.at(TokenKind::Dot)
            && Self::is_ident_kind(self.peek_at(1).kind)
        {
            self.bump();
            let name = self.bump().span;
            let joined = format!("{}.{}", project.as_str(), self.slice(name));
            ty = TypeExpr::Named(Ident::new(joined, project.span.merge(name)));
        }
        self.reject_foreign_type(first);
        Ok(ty)
    }

    /// `x as Row [0]` and `x as Row < y` are allowed, so nothing is wrong with what comes next.
    fn parse_type_in_cast(&mut self) -> Result<TypeExpr, ()> {
        self.enter_depth()?;
        let res = self.parse_type_inner();
        self.leave_depth();
        res
    }

    /// `list[int]`, `int[]` and `int?` are types of other languages. The parser goes on after them.
    fn reject_foreign_type(&mut self, first: usize) {
        let ty = self.source(first..self.pos);
        let help = match self.peek_kind() {
            TokenKind::LBrack if self.peek_at(1).kind == TokenKind::RBrack => {
                format!("write `seq[{ty}]`")
            }
            TokenKind::LBrack | TokenKind::Lt if slips::foreign_type(&ty).is_some() => {
                format!("write `{}`", self.type_in_p(first))
            }
            TokenKind::Question => format!("write `option[{ty}]`"),
            _ => return,
        };
        let tok = self.bump();
        let mut open = usize::from(tok.kind != TokenKind::Question);
        while open > 0 && !matches!(self.peek_kind(), TokenKind::Semi | TokenKind::Eof) {
            match self.bump().kind {
                TokenKind::LBrack | TokenKind::Lt => open += 1,
                TokenKind::RBrack | TokenKind::Gt => open -= 1,
                _ => {}
            }
        }
        let text = format!("unexpected {} after a type", tok.kind.describe());
        self.report(tok.span, p_diag::codes::E_SYNTAX, text, Some(help));
    }

    fn parse_type_inner(&mut self) -> Result<TypeExpr, ()> {
        use TokenKind::*;
        match self.peek_kind() {
            Bool => Ok(TypeExpr::Bool(self.bump().span)),
            Int => Ok(TypeExpr::Int(self.bump().span)),
            Float => Ok(TypeExpr::Float(self.bump().span)),
            StringKw => Ok(TypeExpr::String(self.bump().span)),
            Event => Ok(TypeExpr::Event(self.bump().span)),
            Machine => Ok(TypeExpr::Machine(self.bump().span)),
            Data => Ok(TypeExpr::Data(self.bump().span)),
            Any => Ok(TypeExpr::Any(self.bump().span)),
            Seq => {
                let start = self.bump().span;
                self.expect(LBrack)?;
                let inner = self.parse_type()?;
                let end = self.expect(RBrack)?.span;
                Ok(TypeExpr::Seq(Box::new(inner), start.merge(end)))
            }
            Set => {
                let start = self.bump().span;
                self.expect(LBrack)?;
                let inner = self.parse_type()?;
                let end = self.expect(RBrack)?.span;
                Ok(TypeExpr::Set(Box::new(inner), start.merge(end)))
            }
            Map => {
                let start = self.bump().span;
                self.expect(LBrack)?;
                let k = self.parse_type()?;
                self.expect(Comma)?;
                let v = self.parse_type()?;
                let end = self.expect(RBrack)?.span;
                Ok(TypeExpr::Map(Box::new(k), Box::new(v), start.merge(end)))
            }
            LParen => {
                let start = self.bump().span;
                if Self::is_field_name(self.peek_kind()) && self.peek_at(1).kind == Colon {
                    let mut fields = Vec::new();
                    loop {
                        let fname = self.expect_field_name()?;
                        self.expect(Colon)?;
                        let fty = self.parse_type()?;
                        fields.push((fname, fty));
                        if self.eat(Comma).is_none() || self.at(RParen) {
                            break;
                        }
                    }
                    let end = self.expect(RParen)?.span;
                    Ok(TypeExpr::NamedTuple(fields, start.merge(end)))
                } else {
                    let mut elems = Vec::new();
                    loop {
                        elems.push(self.parse_type()?);
                        if self.eat(Comma).is_none() {
                            break;
                        }
                    }
                    let end = self.expect(RParen)?.span;
                    Ok(TypeExpr::Tuple(elems, start.merge(end)))
                }
            }
            Ident | Forall | Exists => {
                // Contextual PLean `option[T]` type
                if self.at_ident_text("option") && self.peek_at(1).kind == LBrack {
                    let start = self.bump().span;
                    self.expect(LBrack)?;
                    let inner = self.parse_type()?;
                    let end = self.expect(RBrack)?.span;
                    return Ok(TypeExpr::Option(Box::new(inner), start.merge(end)));
                }
                let id = self.expect_joined_name()?;
                Ok(TypeExpr::Named(id))
            }
            _ => {
                self.unexpected(Wanted::Type, "type");
                Err(())
            }
        }
    }

    // ---- Expressions (Pratt parser) ----

    fn parse_expr(&mut self) -> Result<Expr, ()> {
        let value = self.parse_expr_bp(0)?;
        if self.at(TokenKind::Question) {
            return self.reject_question(value);
        }
        Ok(value)
    }

    /// `c ? a : b`
    #[inline(never)]
    fn reject_question(&mut self, cond: Expr) -> Result<Expr, ()> {
        let help = "write `if (c) a else b` for `c ? a : b`".to_string();
        let text = "unexpected character '?'";
        let span = self.bump().span;
        self.report(span, p_diag::codes::E_INVALID_CHAR, text, Some(help));
        self.parse_expr()?;
        self.expect(TokenKind::Colon)?;
        self.parse_expr()?;
        Ok(cond)
    }

    fn parse_expr_bp(&mut self, min_bp: u8) -> Result<Expr, ()> {
        self.enter_depth()?;
        let res = self.parse_expr_bp_inner(min_bp);
        self.leave_depth();
        res
    }

    fn parse_expr_bp_inner(&mut self, min_bp: u8) -> Result<Expr, ()> {
        let mut lhs = self.parse_prefix_expr()?;

        loop {
            if min_bp <= 100
                && matches!(
                    self.peek_kind(),
                    TokenKind::Dot | TokenKind::LBrack | TokenKind::Is | TokenKind::With
                )
            {
                lhs = self.parse_postfix_step(lhs)?;
                continue;
            }

            // Verification `targets` operator binds tighter than unary `!`/`-` (bp 80) so
            // `!e targets n` parses as `!(e targets n)`, while binding looser than postfix
            // `.` / `[...]` (bp 100) so `e2 targets e1.acceptor` parses as `e2 targets (e1.acceptor)`.
            if min_bp <= 85 && self.at(TokenKind::Targets) {
                lhs = self.parse_targets_step(lhs)?;
                continue;
            }
            if min_bp <= 85 && self.at_ident_text("sentBy") {
                self.bump();
                let sender = self.parse_expr_bp(86)?;
                lhs = Expr::SentBy {
                    span: lhs.span().merge(sender.span()),
                    expr: Box::new(lhs),
                    sender: Box::new(sender),
                };
                continue;
            }

            // Cast operators (`as`, `to`) sit between `+`/`-` (bp 60) and `<`/`>`/`in` (bp 40)
            if min_bp <= 50 && matches!(self.peek_kind(), TokenKind::As | TokenKind::To) {
                lhs = self.parse_cast_step(lhs)?;
                continue;
            }

            let is_word_not = self.at_ident_text("not") && self.peek_at(1).kind == TokenKind::In;
            if is_word_not {
                let span = self.peek().span.merge(self.peek_at(1).span);
                self.error(span, "write `!in` instead of `not in`");
            }
            let is_not_in =
                self.at(TokenKind::Bang) && self.peek_at(1).kind == TokenKind::In || is_word_not;
            let operator = if is_not_in {
                TokenKind::In
            } else if self.at_ident_text("before") {
                TokenKind::Precedes
            } else {
                self.peek_kind()
            };

            // Infix binary operators
            let Some((op, l_bp, r_bp)) = infix_bp(operator) else {
                break;
            };
            if l_bp < min_bp {
                break;
            }
            if op == BinOp::In
                && let Expr::Unary {
                    op: UnaryOp::Not,
                    expr,
                    span,
                } = &lhs
                && *span != expr.span()
                && self.prev_span().end == span.end
            {
                let name = self.slice(expr.span());
                let message = format!(
                    "`!{name} in` means `(!{name}) in`; write `{name} !in ...`, or add the parentheses"
                );
                self.error(span.merge(self.peek().span), message);
            }
            if is_not_in {
                self.bump();
            }
            self.bump();
            let rhs = self.parse_expr_bp(r_bp)?;
            let span = lhs.span().merge(rhs.span());
            lhs = Expr::Binary {
                op,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
                span,
            };
            if is_not_in {
                lhs = Expr::Unary {
                    op: UnaryOp::Not,
                    expr: Box::new(lhs),
                    span,
                };
            }
        }

        Ok(lhs)
    }

    #[inline(never)]
    fn parse_postfix_step(&mut self, lhs: Expr) -> Result<Expr, ()> {
        match self.peek_kind() {
            TokenKind::Dot => {
                self.bump();
                if self.at(TokenKind::IntLit) {
                    let tok = self.bump();
                    let raw = self.slice(tok.span);
                    let idx = match raw.parse::<i32>() {
                        Ok(v) if v >= 0 => v as u32,
                        _ => {
                            self.error(tok.span, format!("tuple index '{raw}' out of range"));
                            u32::MAX
                        }
                    };
                    let span = lhs.span().merge(tok.span);
                    Ok(Expr::TupleAccess {
                        base: Box::new(lhs),
                        index: idx,
                        span,
                    })
                } else if self.is_method_at(0) {
                    let (method, args, end) = self.parse_method_call()?;
                    let span = lhs.span().merge(end);
                    Ok(Expr::MethodCall {
                        base: Box::new(lhs),
                        method,
                        args,
                        span,
                    })
                } else {
                    let field = self.expect_field_name()?;
                    let span = lhs.span().merge(field.span);
                    Ok(Expr::FieldAccess {
                        base: Box::new(lhs),
                        field,
                        span,
                    })
                }
            }
            TokenKind::LBrack => {
                self.bump();
                let index = self.parse_expr()?;
                let end = self.expect(TokenKind::RBrack)?.span;
                let span = lhs.span().merge(end);
                Ok(Expr::Index {
                    base: Box::new(lhs),
                    index: Box::new(index),
                    span,
                })
            }
            TokenKind::Is => {
                self.bump();
                let kind = self.expect_name()?;
                let span = lhs.span().merge(kind.span);
                Ok(Expr::Is {
                    expr: Box::new(lhs),
                    kind,
                    span,
                })
            }
            TokenKind::With => {
                self.bump();
                if !self.at(TokenKind::LParen) {
                    let text = "write the new values in parentheses: `with (field = value)`";
                    self.error(self.peek().span, text);
                    return Err(());
                }
                self.bump();
                let (fields, end) = self.parse_named_values()?;
                Ok(Expr::With {
                    span: lhs.span().merge(end),
                    base: Box::new(lhs),
                    fields,
                })
            }
            _ => Ok(lhs),
        }
    }

    #[inline(never)]
    fn parse_targets_step(&mut self, lhs: Expr) -> Result<Expr, ()> {
        self.bump();
        let target = self.parse_expr_bp(86)?;
        let span = lhs.span().merge(target.span());
        Ok(Expr::Targets {
            expr: Box::new(lhs),
            target: Box::new(target),
            span,
        })
    }

    #[inline(never)]
    fn parse_cast_step(&mut self, lhs: Expr) -> Result<Expr, ()> {
        let kind = if self.bump().kind == TokenKind::As {
            CastKind::As
        } else {
            CastKind::To
        };
        let ty = self.parse_type_in_cast()?;
        let span = lhs.span().merge(ty.span());
        Ok(Expr::Cast {
            expr: Box::new(lhs),
            kind,
            ty,
            span,
        })
    }

    fn parse_prefix_expr(&mut self) -> Result<Expr, ()> {
        use TokenKind::*;
        match self.peek_kind() {
            LParen => self.parse_paren_or_tuple_expr(),
            Minus | Bang | Inflight | Sent => self.parse_unary_prefix_expr(),
            Forall | Exists
                if (self.peek_at(1).kind == New && self.peek_at(2).kind == LParen)
                    || (self.peek_at(1).kind == LParen
                        && (self.at_in_binder(2)
                            || (Self::is_ident_kind(self.peek_at(2).kind)
                                && self.peek_at(3).kind == Colon))) =>
            {
                self.parse_quant_expr()
            }
            Forall | Exists
                if self.at_in_binder(1)
                    || (Self::is_ident_kind(self.peek_at(1).kind)
                        && self.peek_at(2).kind == Colon) =>
            {
                let word = self.peek().kind.describe();
                let text = format!("the variables of {word} are in parentheses");
                let help = "write 'forall (x in s) :: ..' or 'forall (x: T) :: ..'";
                let error = Diagnostic::error(self.peek_at(1).span, text).with_help(help);
                self.errors.push(error.with_code(p_diag::codes::E_SYNTAX));
                Err(())
            }
            Ident | Forall | Exists => self.parse_ident_primary_expr(),
            _ => self.parse_primary_expr(),
        }
    }

    #[inline(never)]
    fn parse_unary_prefix_expr(&mut self) -> Result<Expr, ()> {
        use TokenKind::*;
        match self.peek_kind() {
            Minus => {
                let start = self.bump().span;
                let e = self.parse_expr_bp(80)?;
                let span = start.merge(e.span());
                Ok(Expr::Unary {
                    op: UnaryOp::Neg,
                    expr: Box::new(e),
                    span,
                })
            }
            Bang => {
                let start = self.bump().span;
                let e = self.parse_expr_bp(80)?;
                let span = start.merge(e.span());
                Ok(Expr::Unary {
                    op: UnaryOp::Not,
                    expr: Box::new(e),
                    span,
                })
            }
            Inflight => {
                let start = self.bump().span;
                let e = self.parse_expr_bp(90)?;
                let span = start.merge(e.span());
                Ok(Expr::Inflight(Box::new(e), span))
            }
            _ => {
                let start = self.bump().span;
                let e = self.parse_expr_bp(90)?;
                let span = start.merge(e.span());
                Ok(Expr::Sent(Box::new(e), span))
            }
        }
    }

    #[inline(never)]
    fn parse_quant_expr(&mut self) -> Result<Expr, ()> {
        use TokenKind::*;
        let first = self.pos;
        let tok = self.bump();
        let kind = if tok.kind == Forall {
            QuantKind::Forall
        } else {
            QuantKind::Exists
        };
        let diff = self.eat(New).is_some();
        self.expect(LParen)?;
        let mut binders = vec![self.parse_quant_binder()?];
        while self.eat(Comma).is_some() {
            binders.push(self.parse_quant_binder()?);
        }
        self.expect(RParen)?;
        if !self.at(Colon) || self.peek_at(1).kind != Colon {
            self.start = first;
            self.unexpected(Wanted::TwoColons, "'::'");
            return Err(());
        }
        self.bump();
        self.bump();
        let body = self.parse_expr_bp(0)?;
        let span = tok.span.merge(body.span());
        Ok(Expr::Quant {
            kind,
            diff,
            binders,
            body: Box::new(body),
            span,
        })
    }

    #[inline(never)]
    fn parse_ident_primary_expr(&mut self) -> Result<Expr, ()> {
        use TokenKind::*;
        // Contextual PLean `new_sends e => P`
        if self.at_ident_text("new_sends")
            && Self::is_ident_kind(self.peek_at(1).kind)
            && self.peek_at(2).kind == FatArrow
        {
            let start = self.bump().span;
            let binder = self.expect_ident()?;
            self.expect(FatArrow)?;
            let body = self.parse_expr_bp(0)?;
            let span = start.merge(body.span());
            return Ok(Expr::NewSends {
                binder,
                body: Box::new(body),
                span,
            });
        }
        // Contextual PLean `received(e)` or `received e`, and `unsent(e)` or `unsent e` (disabled
        // inside `test ... assume` so `assume received tc [main=M]` and `assume received (2 wise)`
        // never misparse).
        if !self.in_test_assume && (self.at_ident_text("received") || self.at_ident_text("unsent"))
        {
            let make = if self.at_ident_text("received") {
                Expr::Received
            } else {
                Expr::Unsent
            };
            let next = self.peek_at(1).kind;
            if next == LParen {
                if !self.is_twise_clause_at(1)
                    && let Some(rparen_idx) = self.single_paren_arg_end(1)
                {
                    let after = self.tokens.get(rparen_idx + 1).map(|t| t.kind);
                    if matches!(after, Some(Dot | LBrack)) {
                        // Prefix `received (a).f` or `received (a)[i]`
                        let start = self.bump().span;
                        let e = self.parse_expr_bp(90)?;
                        let span = start.merge(e.span());
                        return Ok(make(Box::new(e), span));
                    }
                    let start = self.bump().span;
                    self.expect(LParen)?;
                    let e = self.parse_expr()?;
                    let end = self.expect(RParen)?.span;
                    return Ok(make(Box::new(e), start.merge(end)));
                }
            } else if Self::is_ident_kind(next) || next == This {
                let start = self.bump().span;
                let e = self.parse_expr_bp(90)?;
                let span = start.merge(e.span());
                return Ok(make(Box::new(e), span));
            }
        }
        // Contextual PLean `stateOf(m)` (only when called with 1 argument and not `(k wise)`).
        if !self.in_test_assume
            && self.at_ident_text("stateOf")
            && self.peek_at(1).kind == LParen
            && !self.is_twise_clause_at(1)
            && self.single_paren_arg_end(1).is_some()
        {
            let start = self.bump().span;
            self.expect(LParen)?;
            let e = self.parse_expr()?;
            let end = self.expect(RParen)?.span;
            return Ok(Expr::StateOf(Box::new(e), start.merge(end)));
        }
        let id = self.expect_joined_name()?;
        if self.at(LParen) && !self.is_twise_clause_at(0) {
            self.bump(); // '('
            let args = if self.at(RParen) {
                Vec::new()
            } else {
                self.parse_rvalue_list()?
            };
            let end = self.expect(RParen)?.span;
            Ok(Expr::Call {
                span: id.span.merge(end),
                name: id,
                args,
            })
        } else {
            Ok(Expr::Ident(id))
        }
    }

    #[inline(never)]
    fn parse_primary_expr(&mut self) -> Result<Expr, ()> {
        use TokenKind::*;
        match self.peek_kind() {
            True => Ok(Expr::Bool(true, self.bump().span)),
            False => Ok(Expr::Bool(false, self.bump().span)),
            Null => Ok(Expr::Null(self.bump().span)),
            This => Ok(Expr::This(self.bump().span)),
            Halt => Ok(Expr::Halt(self.bump().span)),
            Nondet => Ok(Expr::Nondet(self.bump().span)),
            FairNondet => Ok(Expr::FairNondet(self.bump().span)),
            IntLit => {
                let tok = self.bump();
                // Decimal float `IntLit . IntLit`
                if self.at(Dot) && self.peek_at(1).kind == IntLit {
                    self.bump();
                    let frac = self.bump();
                    let span = tok.span.merge(frac.span);
                    let text = format!("{}.{}", self.slice(tok.span), self.slice(frac.span));
                    let val = match text.parse::<f64>() {
                        Ok(v) if v.is_finite() => v,
                        _ => {
                            self.error(span, format!("float literal '{text}' out of range"));
                            0.0
                        }
                    };
                    return Ok(Expr::Float(val, span));
                }
                let raw = self.slice(tok.span);
                let val = raw.parse::<i64>().unwrap_or_else(|_| {
                    self.error(tok.span, format!("integer literal '{raw}' out of range"));
                    0
                });
                Ok(Expr::Int(val, tok.span))
            }
            Dot if self.peek_at(1).kind == IntLit => {
                let dot = self.bump();
                let frac = self.bump();
                let span = dot.span.merge(frac.span);
                let text = format!("0.{}", self.slice(frac.span));
                let val = match text.parse::<f64>() {
                    Ok(v) if v.is_finite() => v,
                    _ => {
                        self.error(span, format!("float literal '{text}' out of range"));
                        0.0
                    }
                };
                Ok(Expr::Float(val, span))
            }
            Float if self.peek_at(1).kind == LParen => {
                let start = self.bump().span;
                self.bump(); // '('
                let _ = self.parse_expr();
                if self.eat(Comma).is_some() {
                    let _ = self.parse_expr();
                }
                let end = self.eat(RParen).map_or(self.prev_span(), |t| t.span);
                let span = start.merge(end);
                self.errors.push(
                    Diagnostic::error(
                        span,
                        "legacy `float(base, exp)` literal syntax was retired in P 4.0",
                    )
                    .with_code("E0090")
                    .with_help("use a decimal float literal such as `1.5` instead"),
                );
                Ok(Expr::Error(span))
            }
            StringLit => {
                let tok = self.bump();
                Ok(Expr::String(
                    unescape_string(self.slice(tok.span)),
                    tok.span,
                ))
            }
            Format => {
                let start = self.bump().span;
                self.expect(LParen)?;
                if self.at(FStringLit) || self.at(FStringOpen) {
                    let text = "`f\"...\"` already has its values; write it without `format`";
                    self.error(self.peek().span, text);
                    return Err(());
                }
                let tmpl_tok = self.expect(StringLit)?;
                let template = unescape_string(self.slice(tmpl_tok.span));
                let args = if self.eat(Comma).is_some() {
                    self.parse_rvalue_list()?
                } else {
                    Vec::new()
                };
                let end = self.expect(RParen)?.span;
                Ok(Expr::Format {
                    template,
                    args,
                    is_fstring: false,
                    span: start.merge(end),
                })
            }
            FStringLit | FStringOpen => self.parse_fstring(),
            If => self.parse_if_expr(),
            Keys => {
                let start = self.bump().span;
                self.expect(LParen)?;
                let e = self.parse_expr()?;
                let end = self.expect(RParen)?.span;
                Ok(Expr::Keys(Box::new(e), start.merge(end)))
            }
            Values => {
                let start = self.bump().span;
                self.expect(LParen)?;
                let e = self.parse_expr()?;
                let end = self.expect(RParen)?.span;
                Ok(Expr::Values(Box::new(e), start.merge(end)))
            }
            Sizeof => {
                let start = self.bump().span;
                self.expect(LParen)?;
                let e = self.parse_expr()?;
                let end = self.expect(RParen)?.span;
                Ok(Expr::Sizeof(Box::new(e), start.merge(end)))
            }
            Default => {
                let start = self.bump().span;
                self.expect(LParen)?;
                let ty = self.parse_type()?;
                let end = self.expect(RParen)?.span;
                Ok(Expr::Default(ty, start.merge(end)))
            }
            New => {
                let start = self.bump().span;
                let interface = self.expect_name()?;
                let (names, args) = self.parse_new_args()?;
                Ok(Expr::New {
                    interface,
                    names,
                    args,
                    span: start.merge(self.prev_span()),
                })
            }
            Choose => {
                let start = self.bump().span;
                self.expect(LParen)?;
                let arg = if self.at(RParen) {
                    None
                } else {
                    Some(Box::new(self.parse_expr()?))
                };
                let end = self.expect(RParen)?.span;
                Ok(Expr::Choose {
                    arg,
                    span: start.merge(end),
                })
            }
            LBrack => self.parse_seq(),
            LBrace => self.parse_set_or_map(),
            _ => {
                self.unexpected(Wanted::Expression, "expression");
                Err(())
            }
        }
    }

    #[inline(never)]
    fn parse_paren_or_tuple_expr(&mut self) -> Result<Expr, ()> {
        let start = self.expect(TokenKind::LParen)?.span;
        // Named tuple: `(name = expr, ...)`
        if Self::is_field_name(self.peek_kind()) && self.peek_at(1).kind == TokenKind::Eq {
            return self.parse_named_tuple_expr(start);
        }

        let first = self.parse_expr()?;
        if self.eat(TokenKind::Comma).is_some() {
            self.parse_tuple_tail(start, first)
        } else {
            self.expect(TokenKind::RParen)?;
            Ok(first)
        }
    }

    #[inline(never)]
    fn parse_seq(&mut self) -> Result<Expr, ()> {
        let start = self.expect(TokenKind::LBrack)?.span;
        let mut elems = Vec::new();
        while !self.at(TokenKind::RBrack) {
            elems.push(self.parse_expr()?);
            if elems.len() == 1 && self.at_ident_text("for") {
                return self.parse_build(start, elems.remove(0), true);
            }
            self.expect_comma_or(TokenKind::RBrack)?;
        }
        let end = self.expect(TokenKind::RBrack)?.span;
        Ok(Expr::Seq(elems, start.merge(end)))
    }

    /// After an element: a `,`, or the bracket that ends the collection, which stays.
    fn expect_comma_or(&mut self, end: TokenKind) -> Result<(), ()> {
        if self.at_ident_text("for") {
            self.error(self.peek().span, ONE_FOR);
            return Err(());
        }
        if self.at(end) || self.eat(TokenKind::Comma).is_some() {
            return Ok(());
        }
        let text = format!("expected ',' or {}, found {}", end.describe(), self.found());
        let help = self.slip(Wanted::Token(end));
        self.report(self.peek().span, p_diag::codes::E_SYNTAX, text, help);
        Err(())
    }

    #[inline(never)]
    fn parse_set_or_map(&mut self) -> Result<Expr, ()> {
        let start = self.expect(TokenKind::LBrace)?.span;
        let res = self.parse_set_or_map_rest(start);
        if res.is_err() {
            // The '}' of this set or map must not end the block around it.
            let mut open = 1;
            while open > 0 && !self.at_eof() && !self.at(TokenKind::Semi) {
                match self.bump().kind {
                    TokenKind::LBrace => open += 1,
                    TokenKind::RBrace => open -= 1,
                    _ => {}
                }
            }
        }
        res
    }

    fn parse_set_or_map_rest(&mut self, start: Span) -> Result<Expr, ()> {
        let (mut elems, mut pairs) = (Vec::new(), Vec::new());
        while !self.at(TokenKind::RBrace) {
            let first = self.parse_expr()?;
            let is_pair = self.at(TokenKind::Colon);
            let is_mixed = if is_pair {
                !elems.is_empty()
            } else {
                !pairs.is_empty()
            };
            if is_mixed {
                self.error(
                    first.span(),
                    "write 'key: value' for every element of a map, or for none in a set",
                );
                return Err(());
            }
            if self.eat(TokenKind::Colon).is_some() {
                pairs.push((first, self.parse_expr()?));
                if self.at_ident_text("for") {
                    let text = "a map cannot be built with 'for'; fill it in a loop";
                    self.error(self.peek().span, text);
                    return Err(());
                }
            } else if elems.is_empty() && self.at_ident_text("for") {
                return self.parse_build(start, first, false);
            } else {
                elems.push(first);
            }
            self.expect_comma_or(TokenKind::RBrace)?;
        }
        let span = start.merge(self.expect(TokenKind::RBrace)?.span);
        Ok(match pairs.is_empty() {
            true => Expr::Set(elems, span),
            false => Expr::Map(pairs, span),
        })
    }

    /// The tokens of `f"a {x} b"` become the template `a {0} b` and the value `x`.
    #[inline(never)]
    fn parse_fstring(&mut self) -> Result<Expr, ()> {
        let first = self.bump();
        let whole = self.slice(first.span);
        let (mut template, mut args) = (String::new(), Vec::new());
        let mut last = first;
        if first.kind == TokenKind::FStringLit {
            template = unescape(whole.get(2..whole.len() - 1).unwrap_or_default());
        }
        while matches!(last.kind, TokenKind::FStringOpen | TokenKind::FStringMiddle) {
            let text = self.slice(last.span);
            let from = if args.is_empty() { 2 } else { 1 };
            template += &unescape(&text[from..text.len() - 1]);
            template += &format!("{{{}}}", args.len());
            args.push(self.parse_expr()?);
            if !matches!(
                self.peek_kind(),
                TokenKind::FStringMiddle | TokenKind::FStringClose
            ) {
                let tok = self.peek();
                let text = match tok.kind {
                    TokenKind::Colon => "a value in a string has no format after it".to_string(),
                    other => format!("expected '}}', found {}", other.describe()),
                };
                self.error(tok.span, text);
                return Err(());
            }
            last = self.bump();
        }
        if last.kind == TokenKind::FStringClose {
            let text = self.slice(last.span);
            template += &unescape(&text[1..text.len() - 1]);
        }
        Ok(Expr::Format {
            template,
            args,
            is_fstring: true,
            span: first.span.merge(last.span),
        })
    }

    /// `if (c) a else b`, where `b` goes as far as possible.
    #[inline(never)]
    fn parse_if_expr(&mut self) -> Result<Expr, ()> {
        let start = self.bump().span;
        self.expect(TokenKind::LParen)?;
        if self.at(TokenKind::Var) {
            let text = "`if (var x = ..)` is a statement and gives no value";
            let help =
                "write `o.getOr(d)` for the value inside an option `o`, or `d` if it has none";
            let error = Diagnostic::error(self.peek().span, text).with_help(help);
            self.errors.push(error.with_code(p_diag::codes::E_SYNTAX));
            return Err(());
        }
        let cond = self.parse_expr()?;
        self.expect(TokenKind::RParen)?;
        let then = self.parse_expr()?;
        if self.eat(TokenKind::Else).is_none() {
            let text = "an `if` that gives a value needs an `else`";
            self.error(self.peek().span, text);
            return Err(());
        }
        let other = self.parse_expr()?;
        Ok(Expr::If {
            span: start.merge(other.span()),
            cond: Box::new(cond),
            then: Box::new(then),
            other: Box::new(other),
        })
    }

    #[inline(never)]
    fn parse_named_tuple_expr(&mut self, start: Span) -> Result<Expr, ()> {
        let (fields, end) = self.parse_named_values()?;
        Ok(Expr::NamedTuple(fields, start.merge(end)))
    }

    /// `a = 1, b = 2)`, and where the `)` is.
    fn parse_named_values(&mut self) -> Result<(Vec<(Ident, Expr)>, Span), ()> {
        let mut fields = Vec::new();
        loop {
            let fname = self.expect_field_name()?;
            self.expect(TokenKind::Eq)?;
            let val = self.parse_expr()?;
            fields.push((fname, val));
            if self.eat(TokenKind::Comma).is_none() || self.at(TokenKind::RParen) {
                break;
            }
        }
        let end = self.expect(TokenKind::RParen)?.span;
        Ok((fields, end))
    }

    #[inline(never)]
    fn parse_tuple_tail(&mut self, start: Span, first: Expr) -> Result<Expr, ()> {
        let mut elems = vec![first];
        if !self.at(TokenKind::RParen) {
            loop {
                elems.push(self.parse_expr()?);
                if self.eat(TokenKind::Comma).is_none() {
                    break;
                }
                if self.at(TokenKind::RParen) {
                    break;
                }
            }
        }
        let end = self.expect(TokenKind::RParen)?.span;
        Ok(Expr::Tuple(elems, start.merge(end)))
    }

    // ---- Module system & tests ----

    fn parse_named_module(&mut self) -> Result<NamedModuleDecl, ()> {
        let start = self.expect(TokenKind::Module)?.span;
        let name = self.expect_ident()?;
        self.expect(TokenKind::Eq)?;
        let expr = self.parse_mod_expr()?;
        let end = self.expect(TokenKind::Semi)?.span;
        Ok(NamedModuleDecl {
            name,
            expr,
            span: start.merge(end),
        })
    }

    /// `specs Safety = Agreement, Validity(3);`
    fn parse_spec_group(&mut self) -> Result<SpecGroupDecl, ()> {
        let start = self.bump().span;
        let name = self.expect_ident()?;
        self.expect(TokenKind::Eq)?;
        let specs = self.parse_test_uses()?;
        let end = self.expect(TokenKind::Semi)?.span;
        Ok(SpecGroupDecl {
            name,
            specs,
            span: start.merge(end),
        })
    }

    fn parse_mod_expr(&mut self) -> Result<ModExpr, ()> {
        self.enter_depth()?;
        let res = self.parse_mod_expr_inner();
        self.leave_depth();
        res
    }

    fn parse_mod_expr_inner(&mut self) -> Result<ModExpr, ()> {
        use TokenKind::*;
        match self.peek_kind() {
            LParen => {
                self.bump();
                let inner = self.parse_mod_expr()?;
                self.expect(RParen)?;
                Ok(inner)
            }
            LBrace => {
                let start = self.bump().span;
                let mut binds = Vec::new();
                loop {
                    let m = self.expect_name()?;
                    let (iface, bspan) = if self.eat(RArrow).is_some() {
                        let i = self.expect_name()?;
                        let sp = m.span.merge(i.span);
                        (Some(i), sp)
                    } else {
                        (None, m.span)
                    };
                    binds.push(BindExpr {
                        machine: m,
                        interface: iface,
                        span: bspan,
                    });
                    if self.eat(Comma).is_none() {
                        break;
                    }
                }
                let end = self.expect(RBrace)?.span;
                Ok(ModExpr::Primitive(binds, start.merge(end)))
            }
            Compose => {
                let start = self.bump().span;
                let mut parts = vec![self.parse_mod_expr()?];
                self.expect(Comma)?;
                loop {
                    parts.push(self.parse_mod_expr()?);
                    if self.eat(Comma).is_none() {
                        break;
                    }
                }
                let end = parts.last().map_or(start, ModExpr::span);
                Ok(ModExpr::Compose(parts, start.merge(end)))
            }
            Union => {
                let start = self.bump().span;
                let mut parts = vec![self.parse_mod_expr()?];
                self.expect(Comma)?;
                loop {
                    parts.push(self.parse_mod_expr()?);
                    if self.eat(Comma).is_none() {
                        break;
                    }
                }
                let end = parts.last().map_or(start, ModExpr::span);
                Ok(ModExpr::Union(parts, start.merge(end)))
            }
            HideE => {
                let start = self.bump().span;
                let evs = self.parse_non_default_event_list()?;
                self.expect(In)?;
                let inner = self.parse_mod_expr()?;
                let span = start.merge(inner.span());
                Ok(ModExpr::HideEvents(evs, Box::new(inner), span))
            }
            HideI => {
                let start = self.bump().span;
                let ids = self.parse_name_list()?;
                self.expect(In)?;
                let inner = self.parse_mod_expr()?;
                let span = start.merge(inner.span());
                Ok(ModExpr::HideInterfaces(ids, Box::new(inner), span))
            }
            Assert => {
                let start = self.bump().span;
                let ids = self.parse_name_list()?;
                self.expect(In)?;
                let inner = self.parse_mod_expr()?;
                let span = start.merge(inner.span());
                Ok(ModExpr::Assert(ids, Box::new(inner), span))
            }
            Rename => {
                let start = self.bump().span;
                let old = self.expect_name()?;
                self.expect(To)?;
                let new = self.expect_name()?;
                self.expect(In)?;
                let inner = self.parse_mod_expr()?;
                let span = start.merge(inner.span());
                Ok(ModExpr::Rename {
                    old,
                    new,
                    inner: Box::new(inner),
                    span,
                })
            }
            Main => {
                let start = self.bump().span;
                let main = self.expect_name()?;
                self.expect(In)?;
                let inner = self.parse_mod_expr()?;
                let span = start.merge(inner.span());
                Ok(ModExpr::Main {
                    main,
                    inner: Box::new(inner),
                    span,
                })
            }
            Ident if self.at_ident_text("replace") && self.peek_at(1).kind == Ident => {
                let start = self.bump().span;
                let old = self.expect_name()?;
                self.expect(With)?;
                let new = self.expect_name()?;
                self.expect(In)?;
                let inner = self.parse_mod_expr()?;
                let span = start.merge(inner.span());
                Ok(ModExpr::Replace {
                    old,
                    new,
                    inner: Box::new(inner),
                    span,
                })
            }
            Ident | Forall | Exists => Ok(ModExpr::Named(self.expect_name()?)),
            _ => {
                self.unexpected(Wanted::Module, "module expression");
                Err(())
            }
        }
    }

    fn parse_const(&mut self) -> Result<ConstDecl, ()> {
        let start = self.bump().span;
        let name = self.expect_ident()?;
        let ty = match self.eat(TokenKind::Colon) {
            Some(_) => Some(self.parse_type()?),
            None => None,
        };
        let is_open = self.at(TokenKind::Semi)
            || (!self.at(TokenKind::Eq) && self.is_after_line_end() && self.can_start_line());
        let value = if is_open {
            if ty.is_none() {
                let message = format!(
                    "a constant without a value needs a type: `const {}: int;`",
                    name.as_str()
                );
                self.error(name.span, message);
            }
            None
        } else {
            self.expect(TokenKind::Eq)?;
            Some(self.parse_expr()?)
        };
        let end = self.expect(TokenKind::Semi)?.span;
        Ok(ConstDecl {
            name,
            ty,
            value,
            span: start.merge(end),
        })
    }

    fn at_define(&self) -> bool {
        self.at_ident_text("define") && Self::is_ident_kind(self.peek_at(1).kind)
    }

    /// `define f(x, y: int) = e;` or, for a constant, `define n = e;`
    fn parse_definition(&mut self) -> Result<Definition, ()> {
        let start = self.bump().span;
        let name = self.expect_name()?;
        let mut params = None;
        if self.eat(TokenKind::LParen).is_some() {
            let mut list = Vec::new();
            while !self.at(TokenKind::RParen) {
                let name = self.expect_ident()?;
                let ty = match self.eat(TokenKind::Colon) {
                    Some(_) => Some(self.parse_type()?),
                    None => None,
                };
                let span = name.span.merge(self.prev_span());
                list.push(HandlerParam { name, ty, span });
                if self.eat(TokenKind::Comma).is_none() {
                    break;
                }
            }
            self.expect(TokenKind::RParen)?;
            params = Some(list);
        }
        if let Some(colon) = self.eat(TokenKind::Colon) {
            self.parse_type()?;
            let span = colon.span.merge(self.prev_span());
            let message = format!(
                "the declaration of '{}' says what type it has; remove this one",
                name.as_str()
            );
            self.error(span, message);
        }
        self.expect(TokenKind::Eq)?;
        let value = self.parse_expr()?;
        let end = self.expect(TokenKind::Semi)?.span;
        Ok(Definition {
            name,
            params,
            value,
            span: start.merge(end),
        })
    }

    fn parse_global_param(&mut self) -> Result<GlobalParamDecl, ()> {
        let start = self.expect(TokenKind::Param)?.span;
        let names = self.parse_ident_list()?;
        self.expect(TokenKind::Colon)?;
        let ty = self.parse_type()?;
        let end = self.expect(TokenKind::Semi)?.span;
        Ok(GlobalParamDecl {
            names,
            ty,
            span: start.merge(end),
        })
    }

    fn parse_test_decl(&mut self) -> Result<TestDecl, ()> {
        let start = self.expect(TokenKind::Test)?.span;
        if self.at(TokenKind::Ident) && self.peek_at(1).kind != TokenKind::LBrack {
            return self.parse_test_block(start);
        }
        let params = if self.eat(TokenKind::Param).is_some() {
            self.expect(TokenKind::LParen)?;
            let mut bindings = Vec::new();
            loop {
                let pname = self.expect_name()?;
                self.expect(TokenKind::In)?;
                self.expect(TokenKind::LBrack)?;
                let mut vals = Vec::new();
                loop {
                    vals.push(self.parse_param_val()?);
                    if self.eat(TokenKind::Comma).is_none() {
                        break;
                    }
                }
                let rbrack = self.expect(TokenKind::RBrack)?.span;
                bindings.push(ParamBinding {
                    span: pname.span.merge(rbrack),
                    name: pname,
                    ty: None,
                    values: vals,
                });
                if self.eat(TokenKind::Comma).is_none() {
                    break;
                }
            }
            self.expect(TokenKind::RParen)?;
            bindings
        } else {
            Vec::new()
        };

        let assume = if self.eat(TokenKind::Assume).is_some() {
            let prev = self.in_test_assume;
            self.in_test_assume = true;
            let res = self.parse_expr();
            self.in_test_assume = prev;
            Some(res?)
        } else {
            None
        };

        let twise = if self.eat(TokenKind::Pairwise).is_some() {
            Some(TWise::Pairwise)
        } else if self.eat(TokenKind::LParen).is_some() {
            let k_tok = self.expect(TokenKind::IntLit)?;
            let k = self.slice(k_tok.span).parse::<u32>().unwrap_or(0);
            self.expect(TokenKind::Wise)?;
            self.expect(TokenKind::RParen)?;
            Some(TWise::Wise(k))
        } else {
            None
        };

        let name = self.expect_ident()?;
        self.expect(TokenKind::LBrack)?;
        self.expect(TokenKind::Main)?;
        self.expect(TokenKind::Eq)?;
        let main = self.expect_name()?;
        self.expect(TokenKind::RBrack)?;
        self.expect(TokenKind::Colon)?;
        let expr = self.parse_mod_expr()?;

        if let Some(ref_tok) = self.eat(TokenKind::Refines) {
            let rhs = self.parse_mod_expr()?;
            let span = ref_tok.span.merge(rhs.span());
            self.errors.push(
                Diagnostic::error(span, "`refines` refinement tests were retired in P 4.0")
                    .with_code("E0090")
                    .with_help("express safety properties with `spec` monitors or `Theorem`/`invariant` blocks"),
            );
        }

        let end = self.expect(TokenKind::Semi)?.span;
        Ok(TestDecl {
            name,
            params,
            assume,
            twise,
            main,
            expr,
            block: None,
            span: start.merge(end),
        })
    }

    /// What comes before the `{` in `test T(n: int in [1, 2]) where n > 1 cover 2 { ... }`, after
    /// the name.
    fn parse_test_header(&mut self) -> Result<TestHeader, ()> {
        let mut params = Vec::new();
        if self.eat(TokenKind::LParen).is_some() {
            if self.at(TokenKind::RParen) {
                let span = self.peek().span;
                let message = "without parameters, there are no parentheses after the name";
                self.error(span, message);
                return Err(());
            }
            loop {
                params.push(self.parse_typed_param_binding()?);
                if self.eat(TokenKind::Comma).is_none() {
                    break;
                }
            }
            self.expect(TokenKind::RParen)?;
        }
        let mut assume = None;
        if self.at_ident_text("where") {
            self.bump();
            assume = Some(self.parse_expr()?);
        }
        let mut twise = None;
        if self.at_ident_text("cover") {
            self.bump();
            let k = self.expect(TokenKind::IntLit)?;
            twise = Some(TWise::Wise(self.slice(k.span).parse().unwrap_or(0)));
        }
        if !self.at(TokenKind::LBrace) {
            self.expect(TokenKind::LBrace)?;
        }
        Ok((params, assume, twise))
    }

    /// `n: int in [1, 2]`
    fn parse_typed_param_binding(&mut self) -> Result<ParamBinding, ()> {
        let name = self.expect_ident()?;
        self.expect(TokenKind::Colon)?;
        let ty = self.parse_type()?;
        self.expect(TokenKind::In)?;
        self.expect(TokenKind::LBrack)?;
        if self.at(TokenKind::RBrack) {
            let message = format!("list at least one value for '{}'", name.as_str());
            self.error(self.peek().span, message);
            return Err(());
        }
        let mut values = vec![self.parse_param_val()?];
        while self.eat(TokenKind::Comma).is_some() {
            values.push(self.parse_param_val()?);
        }
        let end = self.expect(TokenKind::RBrack)?.span;
        Ok(ParamBinding {
            span: name.span.merge(end),
            name,
            ty: Some(ty),
            values,
        })
    }

    /// The rest of `test T(n: int in [1, 2]) where n > 1 cover 2 { ... }` after `test`.
    fn parse_test_block(&mut self, start: Span) -> Result<TestDecl, ()> {
        let name = self.expect_ident()?;
        let header = self.parse_test_header();
        if header.is_err() {
            // The block can still have errors of its own.
            while !self.at(TokenKind::LBrace) && !self.at_eof() && !self.at_top_decl_start() {
                self.bump();
            }
            if !self.at(TokenKind::LBrace) {
                return Err(());
            }
        }

        self.expect(TokenKind::LBrace)?;
        let (mut system, mut main, mut checks, mut order) = (None, None, Vec::new(), Vec::new());
        let (mut defines, mut expect, mut reachables) = (Vec::new(), None, Vec::new());
        let errors_before = self.errors.len();
        while !self.at(TokenKind::RBrace) && !self.at_eof() {
            // After a wrong clause such as `system = { A };`.
            if self.errors.len() > errors_before && self.eat(TokenKind::Semi).is_some() {
                continue;
            }
            self.start = self.pos;
            let first = self.peek().span;
            let item = if self.at_ident_text("system") {
                self.parse_system_clause().map(|expr| {
                    order.push(TestItem::System(first.merge(self.prev_span())));
                    let again = system.is_some();
                    system.get_or_insert(expr);
                    again.then_some("system")
                })
            } else if self.at(TokenKind::Main) {
                self.parse_main_clause().map(|driver| {
                    order.push(TestItem::Main(first.merge(self.prev_span())));
                    let again = main.is_some();
                    main.get_or_insert(driver);
                    again.then_some("main")
                })
            } else if self.at_ident_text("check") {
                self.parse_check_clause().map(|clause| {
                    order.push(TestItem::Check(clause.span));
                    checks.push(clause);
                    None
                })
            } else if self.at_define() {
                self.parse_definition().map(|definition| {
                    order.push(TestItem::Define(definition.span));
                    defines.push(definition);
                    None
                })
            } else if self.at_ident_text("expect") {
                self.parse_expect_clause().map(|name| {
                    order.push(TestItem::Expect(first.merge(self.prev_span())));
                    let again = expect.is_some();
                    expect.get_or_insert(name);
                    again.then_some("expect violation")
                })
            } else if self.at_ident_text("reachable") {
                self.bump();
                self.parse_named_property(first).map(|property| {
                    order.push(TestItem::Reachable(property.span));
                    reachables.push(property);
                    None
                })
            } else {
                self.error(
                    first,
                    "a test contains only `system`, `main`, `check`, `define`, `reachable` and \
                     `expect violation`; code belongs in the machine that `main` names",
                );
                Err(())
            };
            match item {
                Ok(None) => {}
                Ok(Some(word)) => self.error(first, format!("a test has only one `{word}`")),
                Err(()) => self.sync_member(),
            }
        }
        let end = self.expect(TokenKind::RBrace)?.span;
        if self.errors.len() == errors_before {
            let what = match (&system, &main) {
                (None, _) => {
                    Some("`system`, which names its machines: `system { Client, Server };`")
                }
                (_, None) => Some("`main`, which names the machine that starts: `main Driver;`"),
                _ => None,
            };
            if let Some(what) = what {
                let message = format!("test '{}' needs {what}", name.as_str());
                self.error(name.span, message);
            }
        }
        let (params, assume, twise) = header?;
        let (Some(expr), Some(main)) = (system, main) else {
            return Err(());
        };
        Ok(TestDecl {
            name,
            params,
            assume,
            twise,
            main: main.machine.clone(),
            expr,
            block: Some(TestBlock {
                main,
                checks,
                defines,
                expect,
                reachables,
                order,
            }),
            span: start.merge(end),
        })
    }

    fn parse_system_clause(&mut self) -> Result<ModExpr, ()> {
        self.bump();
        let expr = self.parse_module()?;
        self.expect(TokenKind::Semi)?;
        Ok(expr)
    }

    /// The module of `system` or `check ... in`. A list of modules needs `union`.
    fn parse_module(&mut self) -> Result<ModExpr, ()> {
        let expr = self.parse_mod_expr()?;
        if self.at(TokenKind::Comma) {
            while self.eat(TokenKind::Comma).is_some() {
                self.parse_mod_expr()?;
            }
            let span = expr.span().merge(self.prev_span());
            self.error(
                span,
                "several modules are joined with `union`: `union A, B`",
            );
        }
        Ok(expr)
    }

    fn parse_main_clause(&mut self) -> Result<TestUse, ()> {
        self.bump();
        let driver = self.parse_test_use()?;
        self.expect(TokenKind::Semi)?;
        Ok(driver)
    }

    /// `expect violation X;`
    fn parse_expect_clause(&mut self) -> Result<Ident, ()> {
        let expect = self.bump().span;
        if !self.at_ident_text("violation") {
            let message = "write `expect violation X;`, where `X` is the invariant or the spec that \
                           this test has to break";
            self.error(expect.merge(self.peek().span), message);
            return Err(());
        }
        self.bump();
        let name = self.expect_name()?;
        if self.at(TokenKind::Comma) {
            let message =
                "a test expects only one violation; write another test for each other one";
            self.error(self.peek().span, message);
            return Err(());
        }
        self.expect(TokenKind::Semi)?;
        Ok(name)
    }

    fn parse_check_clause(&mut self) -> Result<CheckClause, ()> {
        let start = self.bump().span;
        let specs = self.parse_test_uses()?;
        let within = match self.eat(TokenKind::In) {
            Some(_) => Some(self.parse_module()?),
            None => None,
        };
        let end = self.expect(TokenKind::Semi)?.span;
        Ok(CheckClause {
            specs,
            within,
            span: start.merge(end),
        })
    }

    fn parse_test_uses(&mut self) -> Result<Vec<TestUse>, ()> {
        let mut uses = vec![self.parse_test_use()?];
        while self.eat(TokenKind::Comma).is_some() {
            uses.push(self.parse_test_use()?);
        }
        Ok(uses)
    }

    fn parse_test_use(&mut self) -> Result<TestUse, ()> {
        let machine = self.expect_name()?;
        let (mut names, mut args) = (Vec::new(), Vec::new());
        if self.at(TokenKind::LParen) {
            (names, args) = self.parse_new_args()?;
            if args.is_empty() {
                let message = "write no parentheses when there are no arguments";
                self.error(self.prev_span(), message);
            }
        }
        Ok(TestUse {
            span: machine.span.merge(self.prev_span()),
            machine,
            names,
            args,
        })
    }

    fn parse_param_val(&mut self) -> Result<ParamVal, ()> {
        match self.peek_kind() {
            TokenKind::True => Ok(ParamVal::Bool(true, self.bump().span)),
            TokenKind::False => Ok(ParamVal::Bool(false, self.bump().span)),
            TokenKind::Minus | TokenKind::IntLit => {
                let (v, sp) = self.parse_signed_int()?;
                Ok(ParamVal::Int(v, sp))
            }
            TokenKind::Ident => self.expect_name().map(ParamVal::Const),
            _ => {
                let tok = self.peek();
                self.error(
                    tok.span,
                    format!(
                        "expected a number, `true`, `false` or a constant, found {}",
                        tok.kind.describe()
                    ),
                );
                Err(())
            }
        }
    }

    fn parse_impl_decl(&mut self) -> Result<ImplDecl, ()> {
        let start = self.expect(TokenKind::Implementation)?.span;
        let name = self.expect_ident()?;
        let main = if self.eat(TokenKind::LBrack).is_some() {
            self.expect(TokenKind::Main)?;
            self.expect(TokenKind::Eq)?;
            let m = self.expect_name()?;
            self.expect(TokenKind::RBrack)?;
            Some(m)
        } else {
            None
        };
        self.expect(TokenKind::Colon)?;
        let expr = self.parse_mod_expr()?;
        let end = self.expect(TokenKind::Semi)?.span;
        Ok(ImplDecl {
            name,
            main,
            expr,
            span: start.merge(end),
        })
    }

    // ---- Verification / PLean declarations ----

    fn parse_invariant(&mut self) -> Result<InvariantDecl, ()> {
        let start = self.expect(TokenKind::Invariant)?.span;
        self.parse_named_property(start)
    }

    /// The rest of `invariant name: e;` or `reachable name: e;`.
    fn parse_named_property(&mut self, start: Span) -> Result<InvariantDecl, ()> {
        let name = self.expect_ident()?;
        self.expect(TokenKind::Colon)?;
        let body = self.parse_expr()?;
        let end = self.expect(TokenKind::Semi)?.span;
        Ok(InvariantDecl {
            name,
            body,
            span: start.merge(end),
        })
    }

    fn parse_invariant_group(
        &mut self,
        kind: InvariantGroupKind,
    ) -> Result<InvariantGroupDecl, ()> {
        let start = self.bump().span;
        let Ok(name) = self.expect_ident() else {
            self.sync_member();
            return Err(());
        };
        self.expect(TokenKind::LBrace)?;
        let mut invariants = Vec::new();
        while !self.at(TokenKind::RBrace) && !self.at_eof() {
            match self.parse_invariant() {
                Ok(invariant) => invariants.push(invariant),
                Err(()) => self.sync_member(),
            }
        }
        let end = self.expect(TokenKind::RBrace)?.span;
        Ok(InvariantGroupDecl {
            kind,
            name,
            invariants,
            span: start.merge(end),
        })
    }

    fn parse_axiom(&mut self) -> Result<AxiomDecl, ()> {
        let start = if self.at(TokenKind::Axiom) || self.at_ident_text("paxiom") {
            self.bump().span
        } else {
            self.expect(TokenKind::Axiom)?.span
        };
        // Support both PLean named `paxiom name : prop;` and legacy `axiom prop;`.
        let name = if self.peek_at(1).kind == TokenKind::Colon {
            let id = self.expect_ident()?;
            self.expect(TokenKind::Colon)?;
            Some(id)
        } else {
            None
        };
        let body = self.parse_expr()?;
        let end = self.expect(TokenKind::Semi)?.span;
        Ok(AxiomDecl {
            name,
            body,
            span: start.merge(end),
        })
    }

    fn parse_init_condition(&mut self) -> Result<InitConditionDecl, ()> {
        let start = if let Some(tok) = self.eat(TokenKind::InitCondition) {
            tok.span
        } else if self.at_init_condition_start() {
            let t0 = self.bump();
            let _minus = self.bump();
            let t2 = self.bump();
            t0.span.merge(t2.span)
        } else {
            self.expect(TokenKind::InitCondition)?.span
        };
        self.parse_init(start)
    }

    /// The rest of `init e;`.
    fn parse_init(&mut self, start: Span) -> Result<InitConditionDecl, ()> {
        let body = self.parse_expr()?;
        let end = self.expect(TokenKind::Semi)?.span;
        Ok(InitConditionDecl {
            body,
            span: start.merge(end),
        })
    }

    fn parse_proof_block(&mut self) -> Result<ProofBlockDecl, ()> {
        let start = self.bump().span;
        let name = if Self::is_ident_kind(self.peek_kind()) {
            Some(self.expect_ident()?)
        } else {
            None
        };
        self.expect(TokenKind::LBrace)?;
        let mut items = Vec::new();
        while !self.at(TokenKind::RBrace) && !self.at_eof() {
            match self.parse_proof_item() {
                Ok(item) => items.push(item),
                Err(()) => self.sync_member(),
            }
        }
        let end = self.expect(TokenKind::RBrace)?.span;
        Ok(ProofBlockDecl {
            name,
            items,
            span: start.merge(end),
        })
    }

    /// `prove a, b using c except d;`
    fn parse_proof_item(&mut self) -> Result<ProofItem, ()> {
        let pstart = self.expect(TokenKind::Prove)?.span;
        let targets = if self.eat(TokenKind::Star).is_some() {
            ProofTarget::All
        } else if self.eat(TokenKind::Default).is_some() {
            ProofTarget::Default
        } else {
            let mut exprs = Vec::new();
            loop {
                exprs.push(self.parse_expr()?);
                if self.eat(TokenKind::Comma).is_none() {
                    break;
                }
            }
            ProofTarget::Exprs(exprs)
        };
        let premises = if self.eat(TokenKind::Using).is_some() {
            if self.eat(TokenKind::Star).is_some() {
                Some(ProofPremises::All)
            } else {
                let mut exprs = Vec::new();
                loop {
                    exprs.push(self.parse_expr()?);
                    if self.eat(TokenKind::Comma).is_none() {
                        break;
                    }
                }
                Some(ProofPremises::Exprs(exprs))
            }
        } else {
            None
        };
        let excludes = if self.eat(TokenKind::Except).is_some() {
            let mut exprs = Vec::new();
            loop {
                exprs.push(self.parse_expr()?);
                if self.eat(TokenKind::Comma).is_none() {
                    break;
                }
            }
            exprs
        } else {
            Vec::new()
        };
        let pend = self.expect(TokenKind::Semi)?.span;
        Ok(ProofItem {
            targets,
            premises,
            excludes,
            span: pstart.merge(pend),
        })
    }

    // ---- Shared list helpers ----

    fn parse_name_list(&mut self) -> Result<Vec<Ident>, ()> {
        let mut ids = vec![self.expect_name()?];
        while self.eat(TokenKind::Comma).is_some() {
            ids.push(self.expect_name()?);
        }
        Ok(ids)
    }

    fn parse_ident_list(&mut self) -> Result<Vec<Ident>, ()> {
        let mut ids = vec![self.expect_ident()?];
        while self.eat(TokenKind::Comma).is_some() {
            ids.push(self.expect_ident()?);
        }
        Ok(ids)
    }

    /// `(c, 2)` or `(server = c, n = 2)` after `new Client`.
    fn parse_new_args(&mut self) -> Result<(Vec<Ident>, Vec<Expr>), ()> {
        self.expect(TokenKind::LParen)?;
        let (mut names, mut args) = (Vec::new(), Vec::new());
        while !self.at(TokenKind::RParen) {
            if !args.is_empty() {
                self.expect(TokenKind::Comma)?;
            }
            let is_named = self.peek_at(1).kind == TokenKind::Eq;
            if !args.is_empty() && is_named == names.is_empty() {
                let span = self.peek().span;
                self.error(span, "name every argument or none of them");
                return Err(());
            }
            if is_named {
                names.push(self.expect_ident()?);
                self.expect(TokenKind::Eq)?;
            }
            args.push(self.parse_expr()?);
        }
        self.expect(TokenKind::RParen)?;
        Ok((names, args))
    }

    /// `(server: Server, n: int)` after the name of a machine. A wrong list gives one error, and
    /// the machine is parsed as if it had none.
    fn parse_machine_params(&mut self, owner: MachineKind) -> Vec<Param> {
        if !self.at(TokenKind::LParen) {
            return Vec::new();
        }
        let start = self.bump().span;
        let params = if let Some(end) = self.eat(TokenKind::RParen) {
            let message = "without parameters, there are no parentheses after the name";
            self.error(start.merge(end.span), message);
            return Vec::new();
        } else {
            self.parse_param_list()
        };
        if params.is_err() || self.expect(TokenKind::RParen).is_err() {
            while !matches!(
                self.peek_kind(),
                TokenKind::RParen | TokenKind::LBrace | TokenKind::RBrace | TokenKind::Eof
            ) {
                self.bump();
            }
            self.eat(TokenKind::RParen);
            return Vec::new();
        }
        if owner == MachineKind::Scenario {
            let span = start.merge(self.prev_span());
            self.error(span, "a scenario cannot have parameters");
        }
        params.unwrap_or_default()
    }

    fn parse_param_list(&mut self) -> Result<Vec<Param>, ()> {
        let mut params = vec![self.parse_param()?];
        while self.eat(TokenKind::Comma).is_some() {
            params.push(self.parse_param()?);
        }
        Ok(params)
    }

    fn parse_param(&mut self) -> Result<Param, ()> {
        let name = self.expect_ident()?;
        self.expect(TokenKind::Colon)?;
        let ty = self.parse_type()?;
        let span = name.span.merge(ty.span());
        Ok(Param { name, ty, span })
    }

    fn parse_non_default_event(&mut self) -> Result<EventRef, ()> {
        if let Some(tok) = self.eat(TokenKind::Halt) {
            Ok(EventRef::Halt(tok.span))
        } else {
            Ok(EventRef::Named(self.expect_name()?))
        }
    }

    fn parse_non_default_event_list(&mut self) -> Result<Vec<EventRef>, ()> {
        let mut evs = vec![self.parse_non_default_event()?];
        while self.eat(TokenKind::Comma).is_some() {
            evs.push(self.parse_non_default_event()?);
        }
        Ok(evs)
    }

    fn parse_event_id(&mut self) -> Result<EventRef, ()> {
        if let Some(tok) = self.eat(TokenKind::Null) {
            Ok(EventRef::Null(tok.span))
        } else if let Some(tok) = self.eat(TokenKind::Halt) {
            Ok(EventRef::Halt(tok.span))
        } else {
            Ok(EventRef::Named(self.expect_name()?))
        }
    }

    fn parse_event_list(&mut self) -> Result<Vec<EventRef>, ()> {
        let mut evs = vec![self.parse_event_id()?];
        while self.eat(TokenKind::Comma).is_some() {
            evs.push(self.parse_event_id()?);
        }
        Ok(evs)
    }

    fn parse_rvalue_list(&mut self) -> Result<Vec<Expr>, ()> {
        let mut args = vec![self.parse_expr()?];
        while self.eat(TokenKind::Comma).is_some() {
            args.push(self.parse_expr()?);
        }
        Ok(args)
    }
}

/// Binding powers `(op, left_bp, right_bp)` matching `master:PParser.g4` + `≺`.
fn infix_bp(kind: TokenKind) -> Option<(BinOp, u8, u8)> {
    use BinOp::*;
    Some(match kind {
        TokenKind::Star => (Mul, 70, 71),
        TokenKind::Slash => (Div, 70, 71),
        TokenKind::Percent => (Mod, 70, 71),
        TokenKind::Plus => (Add, 60, 61),
        TokenKind::Minus => (Sub, 60, 61),
        // Cast (`as`/`to`) sits at bp 50
        TokenKind::Lt => (Lt, 40, 41),
        TokenKind::Gt => (Gt, 40, 41),
        TokenKind::Le => (Le, 40, 41),
        TokenKind::Ge => (Ge, 40, 41),
        TokenKind::In => (In, 40, 41),
        TokenKind::Precedes => (Precedes, 40, 41),
        TokenKind::EqEq => (Eq, 30, 31),
        TokenKind::NotEq => (Ne, 30, 31),
        TokenKind::AndAnd => (And, 20, 21),
        TokenKind::OrOr => (Or, 15, 16),
        TokenKind::Implies => (Implies, 10, 11),
        TokenKind::Iff => (Iff, 5, 6),
        _ => return None,
    })
}

fn unescape_string(raw: &str) -> String {
    let inner = raw
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(raw);
    unescape(inner)
}

fn unescape(inner: &str) -> String {
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[allow(dead_code)]
fn _assert_smol_ident(_: SmolStr) {}
