//! Idempotent, lossless comment-preserving canonical P formatter over `Ast` and `TriviaMap`
//! (Specialist `W4-B`).

use std::fmt::Write as _;

use p_diag::Diagnostic;
use p_span::{FileId, Span};

use crate::ast::*;
use crate::lexer::lex;
use crate::parser::parse_with_projects;
use crate::token::{Token, TokenKind, Trivia, TriviaKind};

/// Canonical formatting options for `p fmt`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FormatOptions {
    pub indent_width: usize,
    pub max_width: usize,
}

impl Default for FormatOptions {
    fn default() -> Self {
        Self {
            indent_width: 4,
            max_width: 100,
        }
    }
}

/// Formats P source code canonically and losslessly.
///
/// Returns `Err(diagnostics)` without modifying source if `src` contains lex or parse errors.
pub fn format_p(src: &str, opts: &FormatOptions) -> Result<String, Vec<Diagnostic>> {
    format_p_with_projects(src, opts, &[])
}

/// Like [`format_p`], for a file that can use names from other `projects`, such as `common.Timer`.
pub fn format_p_with_projects(
    src: &str,
    opts: &FormatOptions,
    projects: &[&str],
) -> Result<String, Vec<Diagnostic>> {
    let parsed = parse_with_projects(FileId(0), src, projects);
    if !parsed.errors.is_empty() {
        return Err(parsed.errors);
    }

    let lexed = lex(FileId(0), src);
    if !lexed.errors.is_empty() {
        return Err(lexed.errors);
    }

    let trivia = parsed.trivia.items().to_vec();
    if parsed.file.decls.is_empty() && trivia.is_empty() {
        return Ok(String::new());
    }

    let mut line_starts = vec![0u32];
    for (i, &b) in src.as_bytes().iter().enumerate() {
        if b == b'\n' {
            line_starts.push((i + 1) as u32);
        }
    }

    let mut fmt = Formatter {
        src,
        opts,
        tokens: lexed.tokens,
        trivia,
        trivia_idx: 0,
        line_starts,
        out: String::with_capacity(src.len() + src.len() / 8),
        indent: 0,
    };

    fmt.format_file(&parsed.file);

    // Normalize final trailing newline: single `\n` for non-empty output.
    while fmt.out.ends_with("\n\n") {
        fmt.out.pop();
    }
    if !fmt.out.is_empty() && !fmt.out.ends_with('\n') {
        fmt.out.push('\n');
    }

    Ok(fmt.out)
}

struct Formatter<'a> {
    src: &'a str,
    opts: &'a FormatOptions,
    tokens: Vec<Token>,
    trivia: Vec<Trivia>,
    trivia_idx: usize,
    line_starts: Vec<u32>,
    out: String,
    indent: usize,
}

impl<'a> Formatter<'a> {
    // ---- Line / span / token helpers ----

    fn slice(&self, span: Span) -> &'a str {
        let s = (span.start as usize).min(self.src.len());
        let e = (span.end as usize).clamp(s, self.src.len());
        &self.src[s..e]
    }

    fn line_of(&self, offset: u32) -> usize {
        self.line_starts
            .partition_point(|&s| s <= offset)
            .saturating_sub(1)
    }

    fn line_start_of(&self, offset: u32) -> u32 {
        self.line_starts[self.line_of(offset)]
    }

    fn has_blank_line_between(&self, prev_end: u32, next_start: u32) -> bool {
        let prev_line = self.line_of(prev_end.saturating_sub(1));
        let next_line = self.line_of(next_start);
        next_line >= prev_line + 2
    }

    fn has_trivia_before(&self, pos: u32) -> bool {
        self.trivia
            .get(self.trivia_idx)
            .is_some_and(|t| t.span.end <= pos)
    }

    fn has_trivia_in_range(&self, start: u32, end: u32) -> bool {
        let idx = self.trivia.partition_point(|t| t.span.start < start);
        self.trivia.get(idx).is_some_and(|t| t.span.end <= end)
    }

    fn find_token_in_range(&self, kind: TokenKind, start: u32, end: u32) -> Option<Token> {
        let idx = self.tokens.partition_point(|t| t.span.start < start);
        for tok in &self.tokens[idx..] {
            if tok.span.start >= end {
                break;
            }
            if tok.kind == kind {
                return Some(*tok);
            }
        }
        None
    }

    fn find_last_token_in_range(&self, kind: TokenKind, start: u32, end: u32) -> Option<Token> {
        let idx = self.tokens.partition_point(|t| t.span.start < start);
        let mut found = None;
        for tok in &self.tokens[idx..] {
            if tok.span.start >= end {
                break;
            }
            if tok.kind == kind {
                found = Some(*tok);
            }
        }
        found
    }

    // ---- Output buffer helpers ----

    fn write_indent(&mut self) {
        self.write_indent_level(self.indent);
    }

    fn write_indent_level(&mut self, level: usize) {
        let spaces = level * self.opts.indent_width;
        for _ in 0..spaces {
            self.out.push(' ');
        }
    }

    fn at_line_start(&self) -> bool {
        self.out.is_empty() || self.out.ends_with('\n')
    }

    fn at_indent_only(&self) -> bool {
        if self.out.is_empty() {
            return true;
        }
        let after_nl = match self.out.rfind('\n') {
            Some(pos) => &self.out[pos + 1..],
            None => &self.out[..],
        };
        after_nl.bytes().all(|b| b == b' ')
    }

    fn trim_trailing_line_spaces(&mut self) {
        while self.out.ends_with(' ') || self.out.ends_with('\t') {
            self.out.pop();
        }
    }

    fn push_space_unless_line_indent(&mut self) {
        if !self.at_indent_only() && !self.out.ends_with(' ') {
            self.out.push(' ');
        }
    }

    fn ensure_blank_line(&mut self) {
        if !self.out.is_empty() && !self.out.ends_with("\n\n") {
            if !self.out.ends_with('\n') {
                self.out.push('\n');
            }
            self.out.push('\n');
        }
    }

    fn emit_comment_standalone(&mut self, trivia: Trivia, indent_level: usize) {
        let raw = self.slice(trivia.span);
        match trivia.kind {
            TriviaKind::LineComment => {
                self.write_indent_level(indent_level);
                self.out.push_str(raw.trim_end());
            }
            TriviaKind::BlockComment => {
                let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
                let mut lines = normalized.split('\n');
                let first = lines.next().unwrap_or("");
                self.write_indent_level(indent_level);
                self.out.push_str(first.trim_end());

                let orig_line_start = self.line_start_of(trivia.span.start) as usize;
                let before = &self.src[orig_line_start..(trivia.span.start as usize)];
                let orig_was_sol = before.bytes().all(|b| b == b' ' || b == b'\t');
                let orig_prefix = if orig_was_sol { before } else { "" };

                for line in lines {
                    self.out.push('\n');
                    let trimmed = line.trim_end();
                    if trimmed.is_empty() {
                        continue;
                    }
                    if orig_was_sol {
                        if let Some(rest) = trimmed.strip_prefix(orig_prefix) {
                            self.write_indent_level(indent_level);
                            self.out.push_str(rest);
                        } else {
                            self.out.push_str(trimmed);
                        }
                    } else {
                        self.out.push_str(trimmed);
                    }
                }
            }
        }
    }

    fn emit_comment_inline(&mut self, trivia: Trivia) {
        let raw = self.slice(trivia.span);
        match trivia.kind {
            TriviaKind::LineComment => {
                self.out.push_str(raw.trim_end());
            }
            TriviaKind::BlockComment => {
                let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
                let mut lines = normalized.split('\n');
                if let Some(first) = lines.next() {
                    self.out.push_str(first.trim_end());
                }
                for line in lines {
                    self.out.push('\n');
                    self.out.push_str(line.trim_end());
                }
            }
        }
    }

    /// Flushes all pending comments with `span.end <= before_pos` at line boundaries.
    /// Returns `(emitted_any, last_end)`.
    fn flush_leading_comments(
        &mut self,
        before_pos: u32,
        prev_end: Option<u32>,
        force_blank_before_first: bool,
        allow_blank_before_first: bool,
    ) -> (bool, Option<u32>) {
        let mut cur_prev_end = prev_end;
        let mut emitted_any = false;

        while self.trivia_idx < self.trivia.len()
            && self.trivia[self.trivia_idx].span.end <= before_pos
        {
            let t = self.trivia[self.trivia_idx];
            self.trivia_idx += 1;

            let need_blank = if !emitted_any {
                force_blank_before_first
                    || (allow_blank_before_first
                        && cur_prev_end
                            .is_some_and(|pe| self.has_blank_line_between(pe, t.span.start)))
            } else {
                cur_prev_end.is_some_and(|pe| self.has_blank_line_between(pe, t.span.start))
            };
            if need_blank {
                self.ensure_blank_line();
            }

            self.emit_comment_standalone(t, self.indent);
            self.out.push('\n');
            cur_prev_end = Some(t.span.end);
            emitted_any = true;
        }

        (emitted_any, cur_prev_end)
    }

    /// Emits leading comments and optional blank line before a line-oriented item at `item_start`.
    fn prepare_item(
        &mut self,
        item_start: u32,
        prev_end: Option<u32>,
        force_blank: bool,
        allow_blank: bool,
    ) {
        let (emitted_any, cur_prev_end) =
            self.flush_leading_comments(item_start, prev_end, force_blank, allow_blank);

        let need_blank = if !emitted_any {
            force_blank
                || (allow_blank
                    && cur_prev_end.is_some_and(|pe| self.has_blank_line_between(pe, item_start)))
        } else {
            cur_prev_end.is_some_and(|pe| self.has_blank_line_between(pe, item_start))
        };
        if need_blank {
            self.ensure_blank_line();
        }
    }

    /// Flushes trailing comments on the same source line as `node_end` (up to `max_pos`).
    /// Returns the end offset of the last flushed trailing comment, if any.
    fn flush_trailing_same_line_comments(
        &mut self,
        node_end: u32,
        max_pos: u32,
        line_comment_only: bool,
    ) -> Option<u32> {
        let end_line = self.line_of(node_end.saturating_sub(1));
        let mut last_end = None;

        while self.trivia_idx < self.trivia.len() {
            let t = self.trivia[self.trivia_idx];
            if t.span.end > max_pos {
                break;
            }
            if self.line_of(t.span.start) != end_line {
                break;
            }
            // After `{ x;`, a comment belongs to `x`.
            let next = self.tokens.partition_point(|t| t.span.start < node_end);
            let is_after_token =
                (self.tokens.get(next)).is_some_and(|n| n.span.start < t.span.start);
            if line_comment_only && (is_after_token || t.kind != TriviaKind::LineComment) {
                break;
            }
            self.trivia_idx += 1;
            self.trim_trailing_line_spaces();
            self.out.push(' ');
            self.emit_comment_inline(t);
            last_end = Some(t.span.end);

            if t.kind == TriviaKind::LineComment
                || self.line_of(t.span.end.saturating_sub(1)) != end_line
            {
                break;
            }
        }

        last_end
    }

    /// Flushes inline comments inside an expression, header, parameter list, etc. before `before_pos`.
    /// Returns `true` if output transitioned onto a newly indented line.
    fn flush_inline_comments(
        &mut self,
        before_pos: u32,
        mut prev_end: Option<u32>,
        trailing_space: bool,
        close_delim: bool,
    ) -> bool {
        let mut broke_line = false;
        let cont_indent = if close_delim {
            self.indent
        } else {
            self.indent + 1
        };

        while self.trivia_idx < self.trivia.len()
            && self.trivia[self.trivia_idx].span.end <= before_pos
        {
            let t = self.trivia[self.trivia_idx];
            self.trivia_idx += 1;
            let raw = self.slice(t.span);
            let is_single_line_block =
                t.kind == TriviaKind::BlockComment && !raw.contains('\n') && !raw.contains('\r');

            if is_single_line_block {
                if self.at_line_start() {
                    self.write_indent_level(cont_indent);
                } else if !self.out.ends_with([' ', '(', '[', '{']) {
                    self.out.push(' ');
                }
                self.out.push_str(raw.trim_end());
                if trailing_space {
                    self.out.push(' ');
                }
            } else {
                let same_line = !self.at_indent_only()
                    && prev_end.is_some_and(|pe| {
                        self.line_of(pe.saturating_sub(1)) == self.line_of(t.span.start)
                    });
                if same_line {
                    self.trim_trailing_line_spaces();
                    self.out.push(' ');
                    self.emit_comment_inline(t);
                    self.out.push('\n');
                } else {
                    if !self.at_line_start() {
                        self.trim_trailing_line_spaces();
                        if !self.at_line_start() {
                            self.out.push('\n');
                        }
                    }
                    self.emit_comment_standalone(t, self.indent + 1);
                    self.out.push('\n');
                }
                broke_line = true;
            }
            prev_end = Some(t.span.end);
        }

        if broke_line && self.at_line_start() {
            self.write_indent_level(cont_indent);
        }

        broke_line
    }

    // ---- File & Top-Level Declarations ----

    fn format_file(&mut self, file: &ProgramFile) {
        let src_end = self.src.len() as u32;
        let mut prev_end: Option<u32> = None;
        let mut prev_is_block = false;

        for (i, decl) in file.decls.iter().enumerate() {
            let span = decl.span();
            let next_start = file
                .decls
                .get(i + 1)
                .map_or(src_end, |next| next.span().start);
            let cur_is_block = top_decl_is_block(decl);
            let force_blank = i > 0 && (prev_is_block || cur_is_block);

            self.prepare_item(span.start, prev_end, force_blank, i > 0);
            self.format_top_decl(decl, next_start);
            let trail = self.flush_trailing_same_line_comments(span.end, next_start, false);
            self.out.push('\n');

            prev_end = Some(trail.unwrap_or(span.end));
            prev_is_block = cur_is_block;
        }

        // Flush any remaining dangling comments at EOF.
        self.flush_leading_comments(src_end, prev_end, false, prev_end.is_some());
    }

    fn format_top_decl(&mut self, decl: &TopDecl, _next_start: u32) {
        match decl {
            TopDecl::Import(d) => self.format_import(d),
            TopDecl::TypeDef(d) => self.format_typedef(d),
            TopDecl::Enum(d) => self.format_enum(d),
            TopDecl::Event(d) => self.format_event(d),
            TopDecl::EventSet(d) => self.format_eventset(d),
            TopDecl::Interface(d) => self.format_interface(d),
            TopDecl::Machine(d) => self.format_machine(d),
            TopDecl::Fun(d) => self.format_fun_decl(d),
            TopDecl::Pure(d) => self.format_pure_decl(d),
            TopDecl::NamedModule(d) => self.format_named_module(d),
            TopDecl::SpecGroup(d) => self.format_spec_group(d),
            TopDecl::Test(d) => self.format_test_decl(d),
            TopDecl::Implementation(d) => self.format_impl_decl(d),
            TopDecl::GlobalParam(d) => self.format_global_param(d),
            TopDecl::Const(d) => self.format_const(d),
            TopDecl::Invariant(d) => self.format_named_property("invariant", d),
            TopDecl::Reachable(d) => self.format_named_property("reachable", d),
            TopDecl::InvariantGroup(d) => self.format_invariant_group(d),
            TopDecl::Axiom(d) => self.format_axiom(d),
            TopDecl::InitCondition(d) => self.format_init_condition(d),
            TopDecl::ProofBlock(d) => self.format_proof_block(d),
            TopDecl::Error(_) => {}
        }
    }

    fn format_import(&mut self, d: &ImportDecl) {
        self.write_indent();
        self.out.push_str("import ");
        self.flush_inline_comments(d.project.span.start, Some(d.span.start + 6), true, false);
        self.out.push_str(d.project.as_str());
        self.out.push_str(".{");
        let mut prev_end = d.project.span.end;
        for (i, name) in d.names.iter().enumerate() {
            if i > 0 {
                self.out.push_str(", ");
            }
            self.flush_inline_comments(name.span.start, Some(prev_end), true, false);
            self.out.push_str(name.as_str());
            prev_end = name.span.end;
        }
        self.flush_inline_comments(d.span.end, Some(prev_end), false, true);
        self.out.push_str("};");
    }

    fn format_typedef(&mut self, d: &TypeDefDecl) {
        self.write_indent();
        self.out.push_str("type ");
        self.flush_inline_comments(d.name.span.start, Some(d.span.start + 4), true, false);
        self.out.push_str(d.name.as_str());
        if let Some(ty) = &d.ty {
            let eq = self
                .find_token_in_range(TokenKind::Eq, d.name.span.end, ty.span().start)
                .map(|t| t.span);
            if let Some(eqs) = eq {
                self.flush_inline_comments(eqs.start, Some(d.name.span.end), false, false);
            }
            self.push_space_unless_line_indent();
            self.out.push_str("= ");
            self.flush_inline_comments(ty.span().start, eq.map(|s| s.end), true, false);
            self.format_type(ty);
            self.flush_inline_comments(d.span.end, Some(ty.span().end), false, true);
        } else {
            self.flush_inline_comments(d.span.end, Some(d.name.span.end), false, true);
        }
        self.out.push(';');
    }

    fn format_enum(&mut self, d: &EnumDecl) {
        self.write_indent();
        self.out.push_str("enum ");
        self.flush_inline_comments(d.name.span.start, Some(d.span.start + 4), true, false);
        self.out.push_str(d.name.as_str());

        let lbrace = self
            .find_token_in_range(TokenKind::LBrace, d.name.span.end, d.span.end)
            .map(|t| t.span);
        let lbrace_start = lbrace.map_or(d.name.span.end, |s| s.start);
        let lbrace_end = lbrace.map_or(d.name.span.end, |s| s.end);
        let rbrace_start = d.span.end.saturating_sub(1);

        self.flush_inline_comments(lbrace_start, Some(d.name.span.end), false, false);

        // Decide single-line vs multi-line canonically (depends only on width + interior comments).
        let has_interior_comments = self.has_trivia_in_range(lbrace_end, rbrace_start);
        let single_line_len = self.enum_single_line_width(d);
        let use_single_line = !has_interior_comments && single_line_len <= self.opts.max_width;

        if use_single_line {
            self.push_space_unless_line_indent();
            self.out.push_str("{ ");
            for (i, v) in d.variants.iter().enumerate() {
                if i > 0 {
                    self.out.push_str(", ");
                }
                self.out.push_str(v.name.as_str());
                if let Some(val) = v.value {
                    let _ = write!(self.out, " = {val}");
                }
            }
            self.out.push_str(" }");
            return;
        }

        self.push_space_unless_line_indent();
        self.out.push('{');
        let trail = self.flush_trailing_same_line_comments(lbrace_end, rbrace_start, true);
        self.out.push('\n');

        self.indent += 1;
        let mut prev_end = trail;
        for (i, v) in d.variants.iter().enumerate() {
            let next_start = d
                .variants
                .get(i + 1)
                .map_or(rbrace_start, |nv| nv.span.start);
            self.prepare_item(v.span.start, prev_end, false, i > 0);
            self.write_indent();
            self.out.push_str(v.name.as_str());
            if let Some(val) = v.value {
                self.flush_inline_comments(v.span.end, Some(v.name.span.end), false, false);
                self.push_space_unless_line_indent();
                let _ = write!(self.out, "= {val}");
            }
            let comma_end = if i + 1 < d.variants.len() {
                self.out.push(',');
                self.find_token_in_range(TokenKind::Comma, v.span.end, next_start)
                    .map_or(v.span.end, |t| t.span.end)
            } else {
                v.span.end
            };
            let vtrail = self.flush_trailing_same_line_comments(comma_end, next_start, false);
            self.out.push('\n');
            prev_end = Some(vtrail.unwrap_or(comma_end));
        }

        self.flush_leading_comments(rbrace_start, prev_end, false, prev_end.is_some());
        self.indent -= 1;
        self.write_indent();
        self.out.push('}');
    }

    fn enum_single_line_width(&self, d: &EnumDecl) -> usize {
        // `enum Name { A, B }`
        let mut w = self.indent * self.opts.indent_width + 5 + d.name.as_str().len() + 5;
        for (i, v) in d.variants.iter().enumerate() {
            if i > 0 {
                w += 2;
            }
            w += v.name.as_str().len();
            if let Some(val) = v.value {
                w += 3 + val.to_string().len();
            }
        }
        w
    }

    fn format_event(&mut self, d: &EventDecl) {
        self.write_indent();
        if d.is_ghost {
            self.out.push_str("ghost ");
        }
        self.out.push_str("event ");
        self.flush_inline_comments(d.name.span.start, Some(d.span.start), true, false);
        self.out.push_str(d.name.as_str());
        if let Some(payload) = &d.payload {
            let colon = self
                .find_token_in_range(TokenKind::Colon, d.name.span.end, payload.span().start)
                .map(|t| t.span);
            if let Some(c) = colon {
                self.flush_inline_comments(c.start, Some(d.name.span.end), false, false);
            }
            self.out.push_str(": ");
            self.flush_inline_comments(payload.span().start, colon.map(|s| s.end), true, false);
            self.format_type(payload);
            self.flush_inline_comments(d.span.end, Some(payload.span().end), false, true);
        } else {
            self.flush_inline_comments(d.span.end, Some(d.name.span.end), false, true);
        }
        self.out.push(';');
    }

    fn format_eventset(&mut self, d: &EventSetDecl) {
        self.write_indent();
        self.out.push_str("eventset ");
        self.flush_inline_comments(d.name.span.start, Some(d.span.start + 8), true, false);
        self.out.push_str(d.name.as_str());
        let lbrace = self
            .find_token_in_range(TokenKind::LBrace, d.name.span.end, d.span.end)
            .map(|t| t.span);
        let rbrace = self
            .find_last_token_in_range(TokenKind::RBrace, d.name.span.end, d.span.end)
            .map(|t| t.span);
        if let Some(lb) = lbrace {
            self.flush_inline_comments(lb.start, Some(d.name.span.end), false, false);
        }
        self.push_space_unless_line_indent();
        self.out.push_str("= { ");
        let mut prev_end = lbrace.map(|s| s.end);
        for (i, ev) in d.events.iter().enumerate() {
            if i > 0 {
                self.out.push_str(", ");
            }
            self.flush_inline_comments(ev.span().start, prev_end, true, false);
            self.out.push_str(ev.name());
            prev_end = Some(ev.span().end);
        }
        if let Some(rb) = rbrace {
            self.flush_inline_comments(rb.start, prev_end, false, true);
        }
        self.push_space_unless_line_indent();
        self.out.push('}');
        self.flush_inline_comments(d.span.end, rbrace.map(|s| s.end), false, true);
        self.out.push(';');
    }

    fn format_interface(&mut self, d: &InterfaceDecl) {
        self.write_indent();
        self.out.push_str("interface ");
        self.flush_inline_comments(d.name.span.start, Some(d.span.start + 9), true, false);
        self.out.push_str(d.name.as_str());
        let lparen = self
            .find_token_in_range(TokenKind::LParen, d.name.span.end, d.span.end)
            .map(|t| t.span);
        let rparen = self
            .find_token_in_range(
                TokenKind::RParen,
                d.payload
                    .as_ref()
                    .map_or(lparen.map_or(d.name.span.end, |s| s.end), |p| p.span().end),
                d.span.end,
            )
            .map(|t| t.span);
        if let Some(lp) = lparen {
            self.flush_inline_comments(lp.start, Some(d.name.span.end), false, false);
        }
        self.out.push('(');
        if let Some(payload) = &d.payload {
            self.flush_inline_comments(payload.span().start, lparen.map(|s| s.end), true, false);
            self.format_type(payload);
            if let Some(rp) = rparen {
                self.flush_inline_comments(rp.start, Some(payload.span().end), false, true);
            }
        } else if let Some(rp) = rparen {
            self.flush_inline_comments(rp.start, lparen.map(|s| s.end), false, true);
        }
        self.out.push(')');
        let mut prev_end = rparen.map(|s| s.end);
        if let Some(evs) = &d.receives {
            let rec_tok = self
                .find_token_in_range(
                    TokenKind::Receives,
                    prev_end.unwrap_or(d.name.span.end),
                    d.span.end,
                )
                .map(|t| t.span);
            if let Some(rt) = rec_tok {
                self.flush_inline_comments(rt.start, prev_end, false, false);
            }
            self.push_space_unless_line_indent();
            self.out.push_str("receives");
            prev_end = rec_tok.map(|s| s.end);
            if !evs.is_empty() {
                self.out.push(' ');
                self.format_event_ref_list(evs, prev_end);
                prev_end = evs.last().map(|e| e.span().end);
            }
        }
        self.flush_inline_comments(d.span.end, prev_end, false, true);
        self.out.push(';');
    }

    fn format_machine(&mut self, d: &MachineDecl) {
        self.write_indent();
        let kw = match d.kind {
            MachineKind::Machine => "machine",
            MachineKind::Spec => "spec",
            MachineKind::Scenario => "scenario",
        };
        self.out.push_str(kw);
        self.out.push(' ');
        self.flush_inline_comments(d.name.span.start, Some(d.span.start), true, false);
        self.out.push_str(d.name.as_str());

        let lbrace = self
            .find_token_in_range(TokenKind::LBrace, d.name.span.end, d.span.end)
            .map(|t| t.span);
        let lbrace_start = lbrace.map_or(d.name.span.end, |s| s.start);
        let lbrace_end = lbrace.map_or(d.name.span.end, |s| s.end);
        let rbrace_start = d.span.end.saturating_sub(1);

        let mut header_end = d.name.span.end;
        if let Some(last) = d.params.last() {
            let paren = |kind, from| {
                self.find_token_in_range(kind, from, lbrace_start)
                    .map(|t| t.span)
            };
            let lparen = paren(TokenKind::LParen, header_end);
            let rparen = paren(TokenKind::RParen, last.span.end);
            if let Some(lp) = lparen {
                self.flush_inline_comments(lp.start, Some(header_end), false, false);
            }
            self.out.push('(');
            self.format_param_list(&d.params, lparen.map(|s| s.end));
            header_end = last.span.end;
            if let Some(rp) = rparen {
                self.flush_inline_comments(rp.start, Some(header_end), false, true);
                header_end = rp.end;
            }
            self.out.push(')');
        }
        if let Some(kind) = d.buffer
            && let Some(close) = self
                .find_token_in_range(TokenKind::RBrack, header_end, lbrace_start)
                .map(|t| t.span)
        {
            self.flush_inline_comments(close.end, Some(header_end), false, false);
            self.push_space_unless_line_indent();
            self.out.push_str("[buffer = ");
            self.out.push_str(kind.name());
            self.out.push(']');
            header_end = close.end;
        }

        match d.kind {
            MachineKind::Machine => {
                // Reconstruct original receives/sends clause order from token stream.
                let mut rec_iter = d.receives.iter();
                let mut send_iter = d.sends.iter();
                let idx = self
                    .tokens
                    .partition_point(|t| t.span.start < d.name.span.end);
                let clauses: Vec<(TokenKind, Span)> = self.tokens[idx..]
                    .iter()
                    .take_while(|t| t.span.start < lbrace_start)
                    .filter(|t| matches!(t.kind, TokenKind::Receives | TokenKind::Sends))
                    .map(|t| (t.kind, t.span))
                    .collect();

                for (ckind, cspan) in clauses {
                    self.flush_inline_comments(cspan.start, Some(header_end), false, false);
                    self.push_space_unless_line_indent();
                    let evs = match ckind {
                        TokenKind::Receives => {
                            self.out.push_str("receives");
                            rec_iter.next()
                        }
                        TokenKind::Sends => {
                            self.out.push_str("sends");
                            send_iter.next()
                        }
                        _ => None,
                    };
                    let mut clause_end = cspan.end;
                    if let Some(evs) = evs
                        && !evs.is_empty()
                    {
                        self.out.push(' ');
                        self.format_event_ref_list(evs, Some(cspan.end));
                        if let Some(last) = evs.last() {
                            clause_end = last.span().end;
                        }
                    }
                    let semi = self
                        .find_token_in_range(TokenKind::Semi, clause_end, lbrace_start)
                        .map(|t| t.span);
                    if let Some(s) = semi {
                        self.flush_inline_comments(s.start, Some(clause_end), false, true);
                        header_end = s.end;
                    } else {
                        header_end = clause_end;
                    }
                    self.out.push(';');
                }
            }
            MachineKind::Spec | MachineKind::Scenario => {
                let obs = self
                    .find_token_in_range(TokenKind::Observes, d.name.span.end, lbrace_start)
                    .map(|t| t.span);
                if let Some(o) = obs {
                    self.flush_inline_comments(o.start, Some(header_end), false, false);
                    header_end = o.end;
                }
                self.push_space_unless_line_indent();
                self.out.push_str("observes ");
                self.format_event_ref_list(&d.observes, Some(header_end));
                if let Some(last) = d.observes.last() {
                    header_end = last.span().end;
                }
            }
        }

        self.flush_inline_comments(lbrace_start, Some(header_end), false, false);

        // Collect all body items in original source order by span.start.
        enum MachineItem<'b> {
            Var(&'b VarDecl),
            Fun(&'b FunDecl),
            State(&'b StateDecl),
            Handler(&'b StateItem),
        }
        impl MachineItem<'_> {
            fn span(&self) -> Span {
                match self {
                    MachineItem::Var(v) => v.span,
                    MachineItem::Fun(f) => f.span,
                    MachineItem::State(s) => s.span,
                    MachineItem::Handler(h) => h.span(),
                }
            }
            /// Whether a blank line belongs between this and the `next` item.
            fn is_apart_from(&self, next: &Self) -> bool {
                let is_block = |item: &Self| match item {
                    MachineItem::Var(_) => false,
                    MachineItem::Fun(f) => f.body.is_some(),
                    MachineItem::State(_) | MachineItem::Handler(_) => true,
                };
                let handlers = matches!(
                    (self, next),
                    (MachineItem::Handler(_), MachineItem::Handler(_))
                );
                !handlers && (is_block(self) || is_block(next))
            }
        }

        let mut items = Vec::with_capacity(d.vars.len() + d.funs.len() + d.states.len());
        for v in &d.vars {
            items.push(MachineItem::Var(v));
        }
        for f in &d.funs {
            items.push(MachineItem::Fun(f));
        }
        for s in &d.states {
            if s.is_unnamed {
                items.extend(s.items.iter().map(MachineItem::Handler));
            } else {
                items.push(MachineItem::State(s));
            }
        }
        items.sort_by_key(|it| it.span().start);

        if items.is_empty() && !self.has_trivia_in_range(lbrace_end, rbrace_start) {
            self.push_space_unless_line_indent();
            self.out.push_str("{}");
            return;
        }

        self.push_space_unless_line_indent();
        self.out.push('{');
        let trail = self.flush_trailing_same_line_comments(lbrace_end, rbrace_start, true);
        self.out.push('\n');

        self.indent += 1;
        let mut prev_end = trail;
        for (i, item) in items.iter().enumerate() {
            let sp = item.span();
            let next_start = items.get(i + 1).map_or(rbrace_start, |n| n.span().start);
            let force_blank = i > 0 && items[i - 1].is_apart_from(item);

            self.prepare_item(sp.start, prev_end, force_blank, i > 0);
            match item {
                MachineItem::Var(v) => {
                    self.write_indent();
                    self.format_var_decl(v);
                }
                MachineItem::Fun(f) => self.format_fun_decl(f),
                MachineItem::State(s) => self.format_state_decl(s),
                MachineItem::Handler(h) => self.format_state_item(h),
            }
            let itrail = self.flush_trailing_same_line_comments(sp.end, next_start, false);
            self.out.push('\n');

            prev_end = Some(itrail.unwrap_or(sp.end));
        }

        self.flush_leading_comments(rbrace_start, prev_end, false, prev_end.is_some());
        self.indent -= 1;
        self.write_indent();
        self.out.push('}');
    }

    fn format_var_decl(&mut self, v: &VarDecl) {
        if v.is_ghost {
            self.out.push_str("ghost ");
        }
        self.out.push_str("var ");
        let mut prev_end = Some(v.span.start);
        for (i, name) in v.names.iter().enumerate() {
            if i > 0 {
                self.out.push_str(", ");
            }
            self.flush_inline_comments(name.span.start, prev_end, true, false);
            self.out.push_str(name.as_str());
            prev_end = Some(name.span.end);
        }
        self.format_type_and_value(v.ty.as_ref(), v.init.as_ref(), prev_end, v.span.end);
    }

    /// The rest of a declaration after the name: `: int = 3;`
    fn format_type_and_value(
        &mut self,
        ty: Option<&TypeExpr>,
        value: Option<&Expr>,
        mut prev_end: Option<u32>,
        end: u32,
    ) {
        if let Some(ty) = ty {
            let colon = prev_end.and_then(|pe| {
                self.find_token_in_range(TokenKind::Colon, pe, ty.span().start)
                    .map(|t| t.span)
            });
            if let Some(c) = colon {
                self.flush_inline_comments(c.start, prev_end, false, false);
            }
            self.out.push_str(": ");
            self.flush_inline_comments(ty.span().start, colon.map(|s| s.end), true, false);
            self.format_type(ty);
            prev_end = Some(ty.span().end);
        }
        if let Some(init) = value {
            let eq = prev_end.and_then(|pe| {
                self.find_token_in_range(TokenKind::Eq, pe, init.span().start)
                    .map(|t| t.span)
            });
            if let Some(e) = eq {
                self.flush_inline_comments(e.start, prev_end, false, false);
            }
            self.push_space_unless_line_indent();
            self.out.push_str("= ");
            self.flush_inline_comments(init.span().start, eq.map(|s| s.end), true, false);
            self.format_expr(init, 0, true);
            prev_end = Some(init.span().end);
        }
        self.flush_inline_comments(end, prev_end, false, true);
        self.out.push(';');
    }

    fn format_const(&mut self, d: &ConstDecl) {
        self.write_indent();
        self.out.push_str("const ");
        self.flush_inline_comments(d.name.span.start, Some(d.span.start + 5), true, false);
        self.out.push_str(d.name.as_str());
        let name_end = Some(d.name.span.end);
        self.format_type_and_value(d.ty.as_ref(), d.value.as_ref(), name_end, d.span.end);
    }

    /// `define f(x, y: int) = e;`, without the indentation.
    fn format_definition(&mut self, d: &Definition) {
        self.out.push_str("define ");
        self.flush_inline_comments(d.name.span.start, Some(d.span.start + 6), true, false);
        self.out.push_str(d.name.as_str());
        let mut end = d.name.span.end;
        let value_start = d.value.span().start;
        let after = |p: &Self, kind, from: u32| {
            (p.find_token_in_range(kind, from, value_start)).map_or(from, |tok| tok.span.end)
        };
        if let Some(params) = &d.params {
            let open = after(self, TokenKind::LParen, end);
            self.flush_inline_comments(open, Some(end), false, false);
            self.out.push('(');
            end = open;
            for (i, p) in params.iter().enumerate() {
                if i > 0 {
                    let comma = after(self, TokenKind::Comma, end);
                    self.flush_inline_comments(comma, Some(end), false, false);
                    self.out.push_str(", ");
                    end = comma;
                }
                self.flush_inline_comments(p.name.span.start, Some(end), true, false);
                self.out.push_str(p.name.as_str());
                end = p.name.span.end;
                if let Some(ty) = &p.ty {
                    let colon = after(self, TokenKind::Colon, end);
                    self.flush_inline_comments(colon, Some(end), false, false);
                    self.out.push_str(": ");
                    self.flush_inline_comments(ty.span().start, Some(colon), true, false);
                    self.format_type(ty);
                    end = ty.span().end;
                }
            }
            let close = after(self, TokenKind::RParen, end);
            self.flush_inline_comments(close, Some(end), false, true);
            self.out.push(')');
            end = close;
        }
        self.format_type_and_value(None, Some(&d.value), Some(end), d.span.end);
    }

    fn format_fun_decl(&mut self, f: &FunDecl) {
        self.write_indent();
        self.out.push_str("fun ");
        self.flush_inline_comments(f.name.span.start, Some(f.span.start + 3), true, false);
        self.out.push_str(f.name.as_str());

        let lparen = self
            .find_token_in_range(TokenKind::LParen, f.name.span.end, f.span.end)
            .map(|t| t.span);
        let params_end_hint = f
            .params
            .last()
            .map_or(lparen.map_or(f.name.span.end, |s| s.end), |p| p.span.end);
        let rparen = self
            .find_token_in_range(TokenKind::RParen, params_end_hint, f.span.end)
            .map(|t| t.span);

        if let Some(lp) = lparen {
            self.flush_inline_comments(lp.start, Some(f.name.span.end), false, false);
        }
        self.out.push('(');
        self.format_param_list(&f.params, lparen.map(|s| s.end));
        if let Some(rp) = rparen {
            let last_p = f
                .params
                .last()
                .map(|p| p.span.end)
                .or(lparen.map(|s| s.end));
            self.flush_inline_comments(rp.start, last_p, false, true);
        }
        self.out.push(')');
        let mut cur_end = rparen.map_or(f.name.span.end, |s| s.end);

        // Form 2: Verification contract foreign function
        if f.ret_param.is_some() || !f.requires.is_empty() || !f.ensures.is_empty() {
            let first_clause_start = f
                .ret_param
                .as_ref()
                .map(|p| p.span.start)
                .or_else(|| f.requires.first().map(|e| e.span().start))
                .or_else(|| f.ensures.first().map(|e| e.span().start))
                .unwrap_or(f.span.end);
            let trail = self.flush_trailing_same_line_comments(cur_end, first_clause_start, false);
            self.out.push('\n');
            self.indent += 1;
            let mut prev_end = Some(trail.unwrap_or(cur_end));

            if let Some(rp) = &f.ret_param {
                let ret_tok = self
                    .find_token_in_range(TokenKind::Return, cur_end, rp.span.start)
                    .map(|t| t.span);
                let clause_start = ret_tok.map_or(rp.span.start, |s| s.start);
                self.prepare_item(clause_start, prev_end, false, true);
                self.write_indent();
                self.out.push_str("return (");
                self.flush_inline_comments(rp.span.start, ret_tok.map(|s| s.end), true, false);
                self.format_param(rp);
                let rp_close = self
                    .find_token_in_range(TokenKind::RParen, rp.span.end, f.span.end)
                    .map(|t| t.span);
                if let Some(rc) = rp_close {
                    self.flush_inline_comments(rc.start, Some(rp.span.end), false, true);
                }
                self.out.push(')');
                let semi = self
                    .find_token_in_range(
                        TokenKind::Semi,
                        rp_close.map_or(rp.span.end, |s| s.end),
                        f.span.end,
                    )
                    .map(|t| t.span);
                if let Some(s) = semi {
                    self.flush_inline_comments(
                        s.start,
                        rp_close.map(|c| c.end).or(Some(rp.span.end)),
                        false,
                        true,
                    );
                    cur_end = s.end;
                    prev_end = Some(s.end);
                } else {
                    cur_end = rp.span.end;
                    prev_end = Some(rp.span.end);
                }
                self.out.push(';');
            }

            let mut clauses: Vec<(&str, &Expr, u32)> = Vec::new();
            for req in &f.requires {
                let kw = self
                    .find_token_in_range(TokenKind::Requires, cur_end, req.span().start)
                    .map_or(req.span().start, |t| t.span.start);
                let semi = self
                    .find_token_in_range(TokenKind::Semi, req.span().end, f.span.end)
                    .map_or(req.span().end, |t| t.span.end);
                clauses.push(("requires", req, kw));
                cur_end = semi;
            }
            for ens in &f.ensures {
                let kw = self
                    .find_token_in_range(TokenKind::Ensures, cur_end, ens.span().start)
                    .map_or(ens.span().start, |t| t.span.start);
                let semi = self
                    .find_token_in_range(TokenKind::Semi, ens.span().end, f.span.end)
                    .map_or(ens.span().end, |t| t.span.end);
                clauses.push(("ensures", ens, kw));
                cur_end = semi;
            }

            for (idx, (kw, expr, kw_start)) in clauses.iter().enumerate() {
                if f.ret_param.is_some() || idx > 0 {
                    let next_start = *kw_start;
                    let ctrail = self.flush_trailing_same_line_comments(
                        prev_end.unwrap_or(cur_end),
                        next_start,
                        false,
                    );
                    self.out.push('\n');
                    prev_end = Some(ctrail.unwrap_or(prev_end.unwrap_or(cur_end)));
                }
                self.prepare_item(*kw_start, prev_end, false, true);
                self.write_indent();
                self.out.push_str(kw);
                self.out.push(' ');
                self.flush_inline_comments(expr.span().start, Some(*kw_start), true, false);
                self.format_expr(expr, 0, true);
                let semi = self
                    .find_token_in_range(TokenKind::Semi, expr.span().end, f.span.end)
                    .map(|t| t.span);
                if let Some(s) = semi {
                    self.flush_inline_comments(s.start, Some(expr.span().end), false, true);
                    prev_end = Some(s.end);
                } else {
                    prev_end = Some(expr.span().end);
                }
                self.out.push(';');
            }
            self.indent -= 1;
            return;
        }

        // Form 1: optional `: Ret`
        if let Some(ret) = &f.ret {
            self.flush_inline_comments(ret.span().start, Some(cur_end), false, false);
            self.out.push_str(": ");
            self.format_type(ret);
            cur_end = ret.span().end;
        }

        if let Some(body) = &f.body {
            self.format_fun_body_after_header(body, cur_end);
        } else {
            if let Some(creates) = &f.creates {
                let ctok = self
                    .find_token_in_range(TokenKind::Creates, cur_end, creates.span.start)
                    .map(|t| t.span);
                if let Some(ct) = ctok {
                    self.flush_inline_comments(ct.start, Some(cur_end), false, false);
                }
                self.push_space_unless_line_indent();
                self.out.push_str("creates ");
                self.flush_inline_comments(creates.span.start, ctok.map(|s| s.end), true, false);
                self.out.push_str(creates.as_str());
                cur_end = creates.span.end;
            }
            self.flush_inline_comments(f.span.end, Some(cur_end), false, true);
            self.out.push(';');
        }
    }

    fn format_fun_body_after_header(&mut self, body: &FunBody, header_end: u32) {
        if self.has_trivia_before(body.span.start) {
            let trail = self.flush_trailing_same_line_comments(header_end, body.span.start, false);
            self.out.push('\n');
            self.prepare_item(
                body.span.start,
                Some(trail.unwrap_or(header_end)),
                false,
                true,
            );
            self.write_indent();
            self.format_fun_body(body);
        } else {
            self.push_space_unless_line_indent();
            self.format_fun_body(body);
        }
    }

    fn format_fun_body(&mut self, body: &FunBody) {
        let lbrace_end = body.span.start + 1;
        let rbrace_start = body.span.end.saturating_sub(1);

        if body.vars.is_empty()
            && body.stmts.is_empty()
            && !self.has_trivia_in_range(lbrace_end, rbrace_start)
        {
            self.out.push_str("{}");
            return;
        }

        self.out.push('{');
        let trail = self.flush_trailing_same_line_comments(lbrace_end, rbrace_start, true);
        self.out.push('\n');

        self.indent += 1;
        let mut prev_end = trail;
        let mut first = true;

        for (i, v) in body.vars.iter().enumerate() {
            let next_start = body
                .vars
                .get(i + 1)
                .map(|nv| nv.span.start)
                .or_else(|| body.stmts.first().map(|s| s.span().start))
                .unwrap_or(rbrace_start);
            self.prepare_item(v.span.start, prev_end, false, !first);
            self.write_indent();
            self.format_var_decl(v);
            let vtrail = self.flush_trailing_same_line_comments(v.span.end, next_start, false);
            self.out.push('\n');
            prev_end = Some(vtrail.unwrap_or(v.span.end));
            first = false;
        }

        for (i, st) in body.stmts.iter().enumerate() {
            let sp = st.span();
            let next_start = body
                .stmts
                .get(i + 1)
                .map_or(rbrace_start, |ns| ns.span().start);
            self.prepare_item(sp.start, prev_end, false, !first);
            self.format_stmt(st, next_start, true);
            let strail = self.flush_trailing_same_line_comments(sp.end, next_start, false);
            self.out.push('\n');
            prev_end = Some(strail.unwrap_or(sp.end));
            first = false;
        }

        self.flush_leading_comments(rbrace_start, prev_end, false, prev_end.is_some());
        self.indent -= 1;
        self.write_indent();
        self.out.push('}');
    }

    fn format_pure_decl(&mut self, p: &PureDecl) {
        self.write_indent();
        self.out.push_str("pure ");
        self.flush_inline_comments(p.name.span.start, Some(p.span.start + 4), true, false);
        self.out.push_str(p.name.as_str());

        let lparen = self
            .find_token_in_range(TokenKind::LParen, p.name.span.end, p.ret.span().start)
            .map(|t| t.span);
        let params_end = p
            .params
            .last()
            .map_or(lparen.map_or(p.name.span.end, |s| s.end), |x| x.span.end);
        let rparen = self
            .find_token_in_range(TokenKind::RParen, params_end, p.ret.span().start)
            .map(|t| t.span);
        if let Some(lp) = lparen {
            self.flush_inline_comments(lp.start, Some(p.name.span.end), false, false);
        }
        self.out.push('(');
        self.format_param_list(&p.params, lparen.map(|s| s.end));
        if let Some(rp) = rparen {
            let last_p = p
                .params
                .last()
                .map(|x| x.span.end)
                .or(lparen.map(|s| s.end));
            self.flush_inline_comments(rp.start, last_p, false, true);
        }
        self.out.push(')');

        self.flush_inline_comments(p.ret.span().start, rparen.map(|s| s.end), false, false);
        self.out.push_str(": ");
        self.format_type(&p.ret);

        let mut cur_end = p.ret.span().end;
        if let Some(body) = &p.body {
            let eq = self
                .find_token_in_range(TokenKind::Eq, cur_end, body.span().start)
                .map(|t| t.span);
            if let Some(eqs) = eq {
                self.flush_inline_comments(eqs.start, Some(cur_end), false, false);
            }
            self.push_space_unless_line_indent();
            self.out.push_str("= ");
            self.flush_inline_comments(body.span().start, eq.map(|s| s.end), true, false);
            self.format_expr(body, 0, true);
            cur_end = body.span().end;
        }
        self.flush_inline_comments(p.span.end, Some(cur_end), false, true);
        self.out.push(';');
    }

    fn format_state_decl(&mut self, s: &StateDecl) {
        self.write_indent();
        if s.is_start {
            self.out.push_str("start ");
        }
        match s.temperature {
            Temperature::Warm => {}
            Temperature::Hot => self.out.push_str("hot "),
            Temperature::Cold => self.out.push_str("cold "),
        }
        self.out.push_str("state ");
        self.flush_inline_comments(s.name.span.start, Some(s.span.start), true, false);
        self.out.push_str(s.name.as_str());

        let lbrace = self
            .find_token_in_range(TokenKind::LBrace, s.name.span.end, s.span.end)
            .map(|t| t.span);
        let lbrace_start = lbrace.map_or(s.name.span.end, |sp| sp.start);
        let lbrace_end = lbrace.map_or(s.name.span.end, |sp| sp.end);
        let rbrace_start = s.span.end.saturating_sub(1);

        self.flush_inline_comments(lbrace_start, Some(s.name.span.end), false, false);

        if s.items.is_empty() && !self.has_trivia_in_range(lbrace_end, rbrace_start) {
            self.push_space_unless_line_indent();
            self.out.push_str("{}");
            return;
        }

        self.push_space_unless_line_indent();
        self.out.push('{');
        let trail = self.flush_trailing_same_line_comments(lbrace_end, rbrace_start, true);
        self.out.push('\n');

        self.indent += 1;
        let mut prev_end = trail;
        for (i, item) in s.items.iter().enumerate() {
            let sp = item.span();
            let next_start = s
                .items
                .get(i + 1)
                .map_or(rbrace_start, |ni| ni.span().start);
            self.prepare_item(sp.start, prev_end, false, i > 0);
            self.format_state_item(item);
            let itrail = self.flush_trailing_same_line_comments(sp.end, next_start, false);
            self.out.push('\n');
            prev_end = Some(itrail.unwrap_or(sp.end));
        }

        self.flush_leading_comments(rbrace_start, prev_end, false, prev_end.is_some());
        self.indent -= 1;
        self.write_indent();
        self.out.push('}');
    }

    fn format_state_item(&mut self, item: &StateItem) {
        self.write_indent();
        match item {
            StateItem::Action(action) => self.format_action(action),
            StateItem::Entry(h, sp) => {
                self.out.push_str("entry");
                self.format_handler_ref(h, sp.start + 5, sp.end);
            }
            StateItem::Exit(h, sp) => {
                self.out.push_str("exit");
                self.format_handler_ref(h, sp.start + 4, sp.end);
            }
            StateItem::Defer(evs, sp) => {
                self.out.push_str("defer ");
                self.format_event_ref_list(evs, Some(sp.start + 5));
                let last_end = evs.last().map(|e| e.span().end);
                self.flush_inline_comments(sp.end, last_end, false, true);
                self.out.push(';');
            }
            StateItem::Ignore(evs, sp) => {
                self.out.push_str("ignore ");
                self.format_event_ref_list(evs, Some(sp.start + 6));
                let last_end = evs.last().map(|e| e.span().end);
                self.flush_inline_comments(sp.end, last_end, false, true);
                self.out.push(';');
            }
            StateItem::OnDo {
                events,
                handler,
                span,
            } => {
                self.out.push_str("on ");
                self.format_event_ref_list(events, Some(span.start + 2));
                let ev_end = events.last().map_or(span.start + 2, |e| e.span().end);
                let do_tok = self
                    .find_token_in_range(TokenKind::Do, ev_end, span.end)
                    .map(|t| t.span);
                if let Some(dt) = do_tok {
                    self.flush_inline_comments(dt.start, Some(ev_end), false, false);
                }
                self.push_space_unless_line_indent();
                self.out.push_str("do");
                self.format_handler_ref(handler, do_tok.map_or(ev_end, |s| s.end), span.end);
            }
            StateItem::OnGoto {
                events,
                target,
                handler,
                span,
            } => {
                self.out.push_str("on ");
                self.format_event_ref_list(events, Some(span.start + 2));
                let ev_end = events.last().map_or(span.start + 2, |e| e.span().end);
                let goto_tok = self
                    .find_token_in_range(TokenKind::Goto, ev_end, target.span.start)
                    .map(|t| t.span);
                if let Some(gt) = goto_tok {
                    self.flush_inline_comments(gt.start, Some(ev_end), false, false);
                }
                self.push_space_unless_line_indent();
                self.out.push_str("goto ");
                self.flush_inline_comments(target.span.start, goto_tok.map(|s| s.end), true, false);
                self.out.push_str(target.as_str());
                if let Some(h) = handler {
                    let with_tok = self
                        .find_token_in_range(TokenKind::With, target.span.end, span.end)
                        .map(|t| t.span);
                    if let Some(wt) = with_tok {
                        self.flush_inline_comments(wt.start, Some(target.span.end), false, false);
                    }
                    self.push_space_unless_line_indent();
                    self.out.push_str("with");
                    self.format_handler_ref(
                        h,
                        with_tok.map_or(target.span.end, |s| s.end),
                        span.end,
                    );
                } else {
                    self.flush_inline_comments(span.end, Some(target.span.end), false, true);
                    self.out.push(';');
                }
            }
        }
    }

    fn format_action(&mut self, action: &ActionDecl) {
        // The words are not keywords, so the lexer calls them names.
        let mut end = action.span.start;
        if action.is_fair {
            self.out.push_str("fair ");
            end += 4;
            if let Some(word) =
                self.find_token_in_range(TokenKind::Ident, end, action.name.span.start)
            {
                self.flush_inline_comments(word.span.start, Some(end), true, false);
                end = word.span.end;
            }
        } else {
            end += 6;
        }
        self.out.push_str("action ");
        self.flush_inline_comments(action.name.span.start, Some(end), true, false);
        self.out.push_str(action.name.as_str());
        end = action.name.span.end;
        if let Some(when) = &action.when {
            let start = when.span().start;
            if let Some(word) = self.find_token_in_range(TokenKind::Ident, end, start) {
                self.flush_inline_comments(word.span.start, Some(end), false, false);
                end = word.span.end;
            }
            self.push_space_unless_line_indent();
            self.out.push_str("when ");
            self.flush_inline_comments(start, Some(end), true, false);
            self.format_expr(when, 0, true);
            end = when.span().end;
        }
        self.format_anon_handler(&action.handler, end);
    }

    fn format_handler_ref(&mut self, h: &HandlerRef, kw_end: u32, item_end: u32) {
        match h {
            HandlerRef::Named(id) => {
                self.out.push(' ');
                self.flush_inline_comments(id.span.start, Some(kw_end), true, false);
                self.out.push_str(id.as_str());
                self.flush_inline_comments(item_end, Some(id.span.end), false, true);
                self.out.push(';');
            }
            HandlerRef::Anon(a) => {
                self.format_anon_handler(a, kw_end);
            }
        }
    }

    fn format_anon_handler(&mut self, a: &AnonHandler, prefix_end: u32) {
        let mut cur_end = prefix_end;
        if let Some(p) = &a.param {
            let lparen = self
                .find_token_in_range(TokenKind::LParen, prefix_end, p.span.start)
                .map(|t| t.span);
            let rparen = self
                .find_token_in_range(TokenKind::RParen, p.span.end, a.body.span.start)
                .map(|t| t.span);
            if let Some(lp) = lparen {
                self.flush_inline_comments(lp.start, Some(prefix_end), false, false);
            }
            self.push_space_unless_line_indent();
            self.out.push('(');
            self.flush_inline_comments(p.span.start, lparen.map(|s| s.end), true, false);
            self.out.push_str(p.name.as_str());
            if let Some(ty) = &p.ty {
                self.format_param_type(&p.name, ty);
            }
            if let Some(rp) = rparen {
                self.flush_inline_comments(rp.start, Some(p.span.end), false, true);
                cur_end = rp.end;
            } else {
                cur_end = p.span.end;
            }
            self.out.push(')');
        }
        self.format_fun_body_after_header(&a.body, cur_end);
    }

    // ---- Statements ----

    /// The `in` of a loop header.
    fn format_loop_in(&mut self, var_end: u32, over_start: u32) {
        let in_tok = self
            .find_token_in_range(TokenKind::In, var_end, over_start)
            .map(|t| t.span);
        if let Some(it) = in_tok {
            self.flush_inline_comments(it.start, Some(var_end), false, false);
        }
        self.push_space_unless_line_indent();
        self.out.push_str("in ");
        self.flush_inline_comments(over_start, in_tok.map(|s| s.end), true, false);
    }

    /// What follows `if (`.
    fn format_if_tail(
        &mut self,
        cond: &Expr,
        then_branch: &Stmt,
        else_branch: Option<&Stmt>,
        next_start: u32,
    ) {
        self.format_expr(cond, 0, true);
        let rparen = self
            .find_last_token_in_range(TokenKind::RParen, cond.span().end, then_branch.span().start)
            .map(|t| t.span);
        if let Some(rp) = rparen {
            self.flush_inline_comments(rp.start, Some(cond.span().end), false, true);
        }
        self.out.push(')');
        let rparen_end = rparen.map_or(cond.span().end, |s| s.end);
        let then_next = else_branch.as_ref().map_or(next_start, |eb| {
            self.find_token_in_range(TokenKind::Else, then_branch.span().end, eb.span().start)
                .map_or(eb.span().start, |t| t.span.start)
        });
        self.format_control_body(then_branch, rparen_end, then_next);

        if let Some(eb) = else_branch {
            let else_tok = self
                .find_token_in_range(TokenKind::Else, then_branch.span().end, eb.span().start)
                .map(|t| t.span);
            let else_start = else_tok.map_or(eb.span().start, |s| s.start);
            let else_end = else_tok.map_or(eb.span().start, |s| s.end);

            let then_is_block = matches!(then_branch, Stmt::Block(_, _));
            let has_comment_before_else = self.has_trivia_before(else_start);

            if then_is_block && !has_comment_before_else {
                self.out.push_str(" else");
            } else {
                let trail = self.flush_trailing_same_line_comments(
                    then_branch.span().end,
                    else_start,
                    false,
                );
                self.out.push('\n');
                self.prepare_item(
                    else_start,
                    Some(trail.unwrap_or(then_branch.span().end)),
                    false,
                    true,
                );
                self.write_indent();
                self.out.push_str("else");
            }

            if matches!(eb, Stmt::If { .. } | Stmt::IfVar { .. })
                && !self.has_trivia_before(eb.span().start)
            {
                self.out.push(' ');
                self.format_stmt(eb, next_start, false);
            } else {
                self.format_control_body(eb, else_end, next_start);
            }
        }
    }

    /// The rest of a loop: `)`, the invariants and the body.
    fn format_loop_tail(
        &mut self,
        head_end: u32,
        invariants: &[LoopInvariant],
        body: &Stmt,
        next_start: u32,
    ) {
        let after_coll_bound = invariants
            .first()
            .map_or(body.span().start, |inv| inv.span.start);
        let rparen = self
            .find_last_token_in_range(TokenKind::RParen, head_end, after_coll_bound)
            .map(|t| t.span);
        if let Some(rp) = rparen {
            self.flush_inline_comments(rp.start, Some(head_end), false, true);
        }
        self.out.push(')');
        let cur_end = rparen.map_or(head_end, |s| s.end);

        if !invariants.is_empty() {
            let first_inv = invariants[0].span.start;
            let trail = self.flush_trailing_same_line_comments(cur_end, first_inv, false);
            self.out.push('\n');
            self.indent += 1;
            let mut prev_end = Some(trail.unwrap_or(cur_end));
            for (i, inv) in invariants.iter().enumerate() {
                let next_c = invariants
                    .get(i + 1)
                    .map_or(body.span().start, |ni| ni.span.start);
                self.prepare_item(inv.span.start, prev_end, false, true);
                self.format_loop_invariant(inv);
                let itrail = self.flush_trailing_same_line_comments(inv.span.end, next_c, false);
                self.out.push('\n');
                prev_end = Some(itrail.unwrap_or(inv.span.end));
            }
            self.indent -= 1;
            if matches!(body, Stmt::Block(_, _)) {
                self.prepare_item(body.span().start, prev_end, false, true);
                self.format_stmt(body, next_start, true);
            } else {
                self.indent += 1;
                self.prepare_item(body.span().start, prev_end, false, true);
                self.format_stmt(body, next_start, true);
                self.indent -= 1;
            }
        } else {
            self.format_control_body(body, cur_end, next_start);
        }
    }

    fn format_stmt(&mut self, stmt: &Stmt, next_start: u32, emit_indent: bool) {
        if emit_indent {
            self.write_indent();
        }
        match stmt {
            Stmt::Block(stmts, sp) => self.format_block_stmt(stmts, *sp),
            Stmt::Var(v) => self.format_var_decl(v),
            Stmt::Define(d) => self.format_definition(d),
            Stmt::Assert { cond, msg, span } => {
                self.out.push_str("assert ");
                self.flush_inline_comments(cond.span().start, Some(span.start + 6), true, false);
                self.format_expr(cond, 0, true);
                let mut cur_end = cond.span().end;
                if let Some(m) = msg {
                    let comma = self
                        .find_token_in_range(TokenKind::Comma, cur_end, m.span().start)
                        .map(|t| t.span);
                    if let Some(c) = comma {
                        self.flush_inline_comments(c.start, Some(cur_end), false, false);
                    }
                    self.out.push_str(", ");
                    self.flush_inline_comments(m.span().start, comma.map(|s| s.end), true, false);
                    self.format_expr(m, 0, true);
                    cur_end = m.span().end;
                }
                self.flush_inline_comments(span.end, Some(cur_end), false, true);
                self.out.push(';');
            }
            Stmt::Assume { cond, msg, span } => {
                self.out.push_str("assume ");
                self.flush_inline_comments(cond.span().start, Some(span.start + 6), true, false);
                self.format_expr(cond, 0, true);
                let mut cur_end = cond.span().end;
                if let Some(m) = msg {
                    let comma = self
                        .find_token_in_range(TokenKind::Comma, cur_end, m.span().start)
                        .map(|t| t.span);
                    if let Some(c) = comma {
                        self.flush_inline_comments(c.start, Some(cur_end), false, false);
                    }
                    self.out.push_str(", ");
                    self.flush_inline_comments(m.span().start, comma.map(|s| s.end), true, false);
                    self.format_expr(m, 0, true);
                    cur_end = m.span().end;
                }
                self.flush_inline_comments(span.end, Some(cur_end), false, true);
                self.out.push(';');
            }
            Stmt::Print { msg, span } => {
                self.out.push_str("print ");
                self.flush_inline_comments(msg.span().start, Some(span.start + 5), true, false);
                self.format_expr(msg, 0, true);
                self.flush_inline_comments(span.end, Some(msg.span().end), false, true);
                self.out.push(';');
            }
            Stmt::Return { value, span } => {
                self.out.push_str("return");
                if let Some(v) = value {
                    self.out.push(' ');
                    self.flush_inline_comments(v.span().start, Some(span.start + 6), true, false);
                    self.format_expr(v, 0, true);
                    self.flush_inline_comments(span.end, Some(v.span().end), false, true);
                } else {
                    self.flush_inline_comments(span.end, Some(span.start + 6), false, true);
                }
                self.out.push(';');
            }
            Stmt::Break(span) => {
                self.out.push_str("break");
                self.flush_inline_comments(span.end, Some(span.start + 5), false, true);
                self.out.push(';');
            }
            Stmt::Continue(span) => {
                self.out.push_str("continue");
                self.flush_inline_comments(span.end, Some(span.start + 8), false, true);
                self.out.push(';');
            }
            Stmt::Assign { lhs, rhs, span } => {
                self.format_lvalue(lhs);
                let eq = self
                    .find_token_in_range(TokenKind::Eq, lhs.span().end, rhs.span().start)
                    .map(|t| t.span);
                if let Some(eqs) = eq {
                    self.flush_inline_comments(eqs.start, Some(lhs.span().end), false, false);
                }
                self.push_space_unless_line_indent();
                self.out.push_str("= ");
                self.flush_inline_comments(rhs.span().start, eq.map(|s| s.end), true, false);
                self.format_expr(rhs, 0, true);
                self.flush_inline_comments(span.end, Some(rhs.span().end), false, true);
                self.out.push(';');
            }
            Stmt::OpAssign { op, lhs, rhs, span } => {
                self.format_lvalue(lhs);
                let kind = match op {
                    BinOp::Mul => TokenKind::StarEq,
                    BinOp::Div => TokenKind::SlashEq,
                    BinOp::Mod => TokenKind::PercentEq,
                    _ => TokenKind::PlusEq,
                };
                let eq = self
                    .find_token_in_range(kind, lhs.span().end, rhs.span().start)
                    .map(|t| t.span);
                if let Some(eqs) = eq {
                    self.flush_inline_comments(eqs.start, Some(lhs.span().end), false, false);
                }
                self.push_space_unless_line_indent();
                self.out.push_str(binop_str(*op));
                self.out.push_str("= ");
                self.flush_inline_comments(rhs.span().start, eq.map(|s| s.end), true, false);
                self.format_expr(rhs, 0, true);
                self.flush_inline_comments(span.end, Some(rhs.span().end), false, true);
                self.out.push(';');
            }
            Stmt::Insert {
                lhs,
                index,
                value,
                span,
            } => {
                self.format_lvalue(lhs);
                let peq = self
                    .find_token_in_range(TokenKind::PlusEq, lhs.span().end, index.span().start)
                    .map(|t| t.span);
                if let Some(p) = peq {
                    self.flush_inline_comments(p.start, Some(lhs.span().end), false, false);
                }
                self.push_space_unless_line_indent();
                self.out.push_str("+= (");
                self.flush_inline_comments(index.span().start, peq.map(|s| s.end), true, false);
                self.format_expr(index, 0, true);
                let comma = self
                    .find_token_in_range(TokenKind::Comma, index.span().end, value.span().start)
                    .map(|t| t.span);
                if let Some(c) = comma {
                    self.flush_inline_comments(c.start, Some(index.span().end), false, false);
                }
                self.out.push_str(", ");
                self.flush_inline_comments(value.span().start, comma.map(|s| s.end), true, false);
                self.format_expr(value, 0, true);
                let rparen = self
                    .find_last_token_in_range(TokenKind::RParen, value.span().end, span.end)
                    .map(|t| t.span);
                if let Some(rp) = rparen {
                    self.flush_inline_comments(rp.start, Some(value.span().end), false, true);
                }
                self.out.push(')');
                self.flush_inline_comments(span.end, rparen.map(|s| s.end), false, true);
                self.out.push(';');
            }
            Stmt::Add { lhs, value, span } => {
                self.format_lvalue(lhs);
                let peq = self
                    .find_token_in_range(TokenKind::PlusEq, lhs.span().end, value.span().start)
                    .map(|t| t.span);
                if let Some(p) = peq {
                    self.flush_inline_comments(p.start, Some(lhs.span().end), false, false);
                }
                self.push_space_unless_line_indent();
                self.out.push_str("+= (");
                self.flush_inline_comments(value.span().start, peq.map(|s| s.end), true, false);
                self.format_expr(value, 0, true);
                let rparen = self
                    .find_last_token_in_range(TokenKind::RParen, value.span().end, span.end)
                    .map(|t| t.span);
                if let Some(rp) = rparen {
                    self.flush_inline_comments(rp.start, Some(value.span().end), false, true);
                }
                self.out.push(')');
                self.flush_inline_comments(span.end, rparen.map(|s| s.end), false, true);
                self.out.push(';');
            }
            Stmt::Remove { lhs, key, span } => {
                self.format_lvalue(lhs);
                let meq = self
                    .find_token_in_range(TokenKind::MinusEq, lhs.span().end, key.span().start)
                    .map(|t| t.span);
                if let Some(m) = meq {
                    self.flush_inline_comments(m.start, Some(lhs.span().end), false, false);
                }
                self.push_space_unless_line_indent();
                self.out.push_str("-= ");
                self.flush_inline_comments(key.span().start, meq.map(|s| s.end), true, false);
                self.format_expr(key, 0, true);
                self.flush_inline_comments(span.end, Some(key.span().end), false, true);
                self.out.push(';');
            }
            Stmt::While {
                cond,
                invariants,
                done_with,
                decreasing,
                body,
                span,
            } => {
                self.out.push_str("while (");
                self.flush_inline_comments(cond.span().start, Some(span.start + 5), true, false);
                self.format_expr(cond, 0, true);
                let after_cond_bound = invariants
                    .first()
                    .map(|inv| inv.span.start)
                    .or_else(|| {
                        done_with.as_ref().map(|e| {
                            self.find_token_in_range(
                                TokenKind::Ident,
                                cond.span().end,
                                e.span().start,
                            )
                            .map_or(e.span().start, |t| t.span.start)
                        })
                    })
                    .or_else(|| {
                        decreasing.as_ref().map(|e| {
                            self.find_token_in_range(
                                TokenKind::Ident,
                                cond.span().end,
                                e.span().start,
                            )
                            .map_or(e.span().start, |t| t.span.start)
                        })
                    })
                    .unwrap_or(body.span().start);
                let rparen = self
                    .find_last_token_in_range(TokenKind::RParen, cond.span().end, after_cond_bound)
                    .map(|t| t.span);
                if let Some(rp) = rparen {
                    self.flush_inline_comments(rp.start, Some(cond.span().end), false, true);
                }
                self.out.push(')');
                let mut cur_end = rparen.map_or(cond.span().end, |s| s.end);
                let has_clauses =
                    !invariants.is_empty() || done_with.is_some() || decreasing.is_some();

                if has_clauses {
                    let first_clause_start = invariants
                        .first()
                        .map(|inv| inv.span.start)
                        .or_else(|| done_with.as_ref().map(|e| e.span().start))
                        .or_else(|| decreasing.as_ref().map(|e| e.span().start))
                        .unwrap_or(body.span().start);
                    let trail =
                        self.flush_trailing_same_line_comments(cur_end, first_clause_start, false);
                    self.out.push('\n');
                    self.indent += 1;
                    let mut prev_end = Some(trail.unwrap_or(cur_end));

                    for (i, inv) in invariants.iter().enumerate() {
                        let next_c = invariants
                            .get(i + 1)
                            .map(|ni| ni.span.start)
                            .or_else(|| done_with.as_ref().map(|e| e.span().start))
                            .or_else(|| decreasing.as_ref().map(|e| e.span().start))
                            .unwrap_or(body.span().start);
                        self.prepare_item(inv.span.start, prev_end, false, true);
                        self.format_loop_invariant(inv);
                        let itrail =
                            self.flush_trailing_same_line_comments(inv.span.end, next_c, false);
                        self.out.push('\n');
                        prev_end = Some(itrail.unwrap_or(inv.span.end));
                        cur_end = inv.span.end;
                    }

                    if let Some(dw) = done_with {
                        let kw_start = self
                            .find_token_in_range(TokenKind::Ident, cur_end, dw.span().start)
                            .map_or(dw.span().start, |t| t.span.start);
                        let next_c = decreasing
                            .as_ref()
                            .map_or(body.span().start, |e| e.span().start);
                        self.prepare_item(kw_start, prev_end, false, true);
                        self.write_indent();
                        self.out.push_str("done_with ");
                        self.flush_inline_comments(dw.span().start, Some(kw_start), true, false);
                        self.format_expr(dw, 0, true);
                        let semi = self
                            .find_token_in_range(TokenKind::Semi, dw.span().end, next_c)
                            .map(|t| t.span);
                        if let Some(s) = semi {
                            self.flush_inline_comments(s.start, Some(dw.span().end), false, true);
                            cur_end = s.end;
                        } else {
                            cur_end = dw.span().end;
                        }
                        self.out.push(';');
                        let dtrail = self.flush_trailing_same_line_comments(cur_end, next_c, false);
                        self.out.push('\n');
                        prev_end = Some(dtrail.unwrap_or(cur_end));
                    }

                    if let Some(dec) = decreasing {
                        let kw_start = self
                            .find_token_in_range(TokenKind::Ident, cur_end, dec.span().start)
                            .map_or(dec.span().start, |t| t.span.start);
                        self.prepare_item(kw_start, prev_end, false, true);
                        self.write_indent();
                        self.out.push_str("decreasing ");
                        self.flush_inline_comments(dec.span().start, Some(kw_start), true, false);
                        self.format_expr(dec, 0, true);
                        let semi = self
                            .find_token_in_range(TokenKind::Semi, dec.span().end, body.span().start)
                            .map(|t| t.span);
                        if let Some(s) = semi {
                            self.flush_inline_comments(s.start, Some(dec.span().end), false, true);
                            cur_end = s.end;
                        } else {
                            cur_end = dec.span().end;
                        }
                        self.out.push(';');
                        let dtrail = self.flush_trailing_same_line_comments(
                            cur_end,
                            body.span().start,
                            false,
                        );
                        self.out.push('\n');
                        prev_end = Some(dtrail.unwrap_or(cur_end));
                    }

                    self.indent -= 1;
                    if matches!(body.as_ref(), Stmt::Block(_, _)) {
                        self.prepare_item(body.span().start, prev_end, false, true);
                        self.format_stmt(body, next_start, true);
                    } else {
                        self.indent += 1;
                        self.prepare_item(body.span().start, prev_end, false, true);
                        self.format_stmt(body, next_start, true);
                        self.indent -= 1;
                    }
                } else {
                    self.format_control_body(body, cur_end, next_start);
                }
            }
            Stmt::Foreach {
                item,
                collection,
                invariants,
                body,
                span,
            } => {
                self.out.push_str("foreach (");
                self.flush_inline_comments(item.span.start, Some(span.start + 7), true, false);
                self.out.push_str(item.as_str());
                self.format_loop_in(item.span.end, collection.span().start);
                self.format_expr(collection, 0, true);
                self.format_loop_tail(collection.span().end, invariants, body, next_start);
            }
            Stmt::For {
                vars,
                over,
                invariants,
                body,
                span,
            } => {
                self.out.push_str("for (");
                self.format_in_binder(vars, over, span.start + 3);
                self.format_loop_tail(over.span().end, invariants, body, next_start);
            }
            Stmt::If {
                cond,
                then_branch,
                else_branch,
                span,
            } => {
                self.out.push_str("if (");
                self.flush_inline_comments(cond.span().start, Some(span.start + 2), true, false);
                self.format_if_tail(cond, then_branch, else_branch.as_deref(), next_start);
            }
            Stmt::IfVar {
                name,
                value,
                then_branch,
                else_branch,
                span,
            } => {
                self.out.push_str("if (");
                self.flush_inline_comments(name.span.start, Some(span.start + 2), true, false);
                self.out.push_str("var ");
                self.out.push_str(name.as_str());
                let (after_name, start) = (name.span.end, value.span().start);
                let eq = self
                    .find_token_in_range(TokenKind::Eq, after_name, start)
                    .map_or(after_name, |t| t.span.end);
                self.flush_inline_comments(eq, Some(after_name), false, false);
                self.push_space_unless_line_indent();
                self.out.push_str("= ");
                self.flush_inline_comments(start, Some(eq), true, false);
                self.format_if_tail(value, then_branch, else_branch.as_deref(), next_start);
            }
            Stmt::Ctor {
                interface,
                names,
                args,
                span,
            } => {
                self.out.push_str("new ");
                self.flush_inline_comments(interface.span.start, Some(span.start + 3), true, false);
                self.out.push_str(interface.as_str());
                self.format_named_args(names, args, interface.span.end, span.end);
                self.out.push(';');
            }
            Stmt::MethodCall {
                base,
                method,
                args,
                span,
            } => {
                self.format_lvalue(base);
                self.flush_inline_comments(method.span.start, Some(base.span().end), false, false);
                self.out.push('.');
                self.out.push_str(method.as_str());
                self.format_call_args(args, method.span.end, span.end);
                self.out.push(';');
            }
            Stmt::FunCall { name, args, span } => {
                self.out.push_str(name.as_str());
                self.format_call_args(args, name.span.end, span.end);
                self.out.push(';');
            }
            Stmt::Raise { event, args, span } => {
                self.out.push_str("raise ");
                self.flush_inline_comments(event.span().start, Some(span.start + 5), true, false);
                self.format_expr(event, 0, true);
                let cur_end = self.format_comma_expr_tail(args, event.span().end);
                self.flush_inline_comments(span.end, Some(cur_end), false, true);
                self.out.push(';');
            }
            Stmt::Send {
                is_ghost,
                all,
                target,
                event,
                args,
                span,
            } => {
                if *is_ghost {
                    self.out.push_str("ghost ");
                }
                self.out.push_str("send ");
                let mut from = span.start;
                if let Some(all) = all {
                    self.flush_inline_comments(all.start, Some(from), true, false);
                    self.out.push_str("all ");
                    from = all.end;
                }
                self.flush_inline_comments(target.span().start, Some(from), true, false);
                self.format_expr(target, 0, true);
                let comma = self
                    .find_token_in_range(TokenKind::Comma, target.span().end, event.span().start)
                    .map(|t| t.span);
                if let Some(c) = comma {
                    self.flush_inline_comments(c.start, Some(target.span().end), false, false);
                }
                self.out.push_str(", ");
                self.flush_inline_comments(event.span().start, comma.map(|s| s.end), true, false);
                self.format_expr(event, 0, true);
                let cur_end = self.format_comma_expr_tail(args, event.span().end);
                self.flush_inline_comments(span.end, Some(cur_end), false, true);
                self.out.push(';');
            }
            Stmt::Announce {
                is_ghost,
                event,
                args,
                span,
            } => {
                if *is_ghost {
                    self.out.push_str("ghost ");
                }
                self.out.push_str("announce ");
                self.flush_inline_comments(event.span().start, Some(span.start), true, false);
                self.format_expr(event, 0, true);
                let cur_end = self.format_comma_expr_tail(args, event.span().end);
                self.flush_inline_comments(span.end, Some(cur_end), false, true);
                self.out.push(';');
            }
            Stmt::Goto { target, args, span } => {
                self.out.push_str("goto ");
                self.flush_inline_comments(target.span.start, Some(span.start + 4), true, false);
                self.out.push_str(target.as_str());
                let cur_end = self.format_comma_expr_tail(args, target.span.end);
                self.flush_inline_comments(span.end, Some(cur_end), false, true);
                self.out.push(';');
            }
            Stmt::Switch {
                value,
                cases,
                default,
                span,
            } => self.format_switch(value, cases, default.as_deref(), *span),
            Stmt::Receive { cases, span } => {
                self.out.push_str("receive");
                let lbrace = self
                    .find_token_in_range(TokenKind::LBrace, span.start + 7, span.end)
                    .map(|t| t.span);
                let lbrace_start = lbrace.map_or(span.start + 7, |s| s.start);
                let lbrace_end = lbrace.map_or(span.start + 7, |s| s.end);
                let rbrace_start = span.end.saturating_sub(1);

                self.flush_inline_comments(lbrace_start, Some(span.start + 7), false, false);
                self.push_space_unless_line_indent();
                self.out.push('{');
                let trail = self.flush_trailing_same_line_comments(lbrace_end, rbrace_start, true);
                self.out.push('\n');

                self.indent += 1;
                let mut prev_end = trail;
                for (i, c) in cases.iter().enumerate() {
                    let cnext = cases.get(i + 1).map_or(rbrace_start, |nc| nc.span.start);
                    self.prepare_item(c.span.start, prev_end, false, i > 0);
                    self.write_indent();
                    self.out.push_str("case ");
                    self.format_event_ref_list(&c.events, Some(c.span.start + 4));
                    let ev_end = c.events.last().map_or(c.span.start + 4, |e| e.span().end);
                    let colon = self
                        .find_token_in_range(TokenKind::Colon, ev_end, c.handler.span.start)
                        .map(|t| t.span);
                    if let Some(co) = colon {
                        self.flush_inline_comments(co.start, Some(ev_end), false, false);
                        self.out.push(':');
                    }
                    self.format_anon_handler(&c.handler, colon.map_or(ev_end, |s| s.end));
                    let ctrail = self.flush_trailing_same_line_comments(c.span.end, cnext, false);
                    self.out.push('\n');
                    prev_end = Some(ctrail.unwrap_or(c.span.end));
                }
                self.flush_leading_comments(rbrace_start, prev_end, false, prev_end.is_some());
                self.indent -= 1;
                self.write_indent();
                self.out.push('}');
            }
            Stmt::Empty(_) => {
                self.out.push(';');
            }
            Stmt::Error(_) => {}
        }
    }

    fn format_switch(
        &mut self,
        value: &Expr,
        cases: &[SwitchCase],
        default: Option<&Stmt>,
        span: Span,
    ) {
        self.out.push_str("switch (");
        self.flush_inline_comments(value.span().start, Some(span.start + 6), true, false);
        self.format_expr(value, 0, true);
        let value_end = value.span().end;
        let lbrace = self
            .find_token_in_range(TokenKind::LBrace, value_end, span.end)
            .map_or(value.span(), |t| t.span);
        self.flush_inline_comments(lbrace.start, Some(value_end), false, true);
        self.out.push_str(") {");
        let rbrace_start = span.end.saturating_sub(1);
        let mut prev_end = self.flush_trailing_same_line_comments(lbrace.end, rbrace_start, true);
        self.out.push('\n');
        self.indent += 1;

        // Each part starts with its word, `case` or `default`.
        let mut parts: Vec<(u32, &[Expr], &Stmt)> = (cases.iter())
            .map(|c| (c.span.start, &c.values[..], &c.body))
            .collect();
        if let Some(body) = default {
            let last = cases.last().map_or(lbrace.end, |c| c.span.end);
            let word = self
                .find_token_in_range(TokenKind::Default, last, body.span().start)
                .map_or(body.span().start, |t| t.span.start);
            parts.push((word, &[], body));
        }
        for (i, (start, values, body)) in parts.iter().enumerate() {
            let next = parts.get(i + 1).map_or(rbrace_start, |p| p.0);
            self.prepare_item(*start, prev_end, false, i > 0);
            self.write_indent();
            let mut end = if values.is_empty() {
                self.out.push_str("default");
                start + 7
            } else {
                self.out.push_str("case ");
                start + 4
            };
            for (j, v) in values.iter().enumerate() {
                if j > 0 {
                    let comma = self
                        .find_token_in_range(TokenKind::Comma, end, v.span().start)
                        .map_or(end, |t| t.span.end);
                    self.flush_inline_comments(comma, Some(end), false, true);
                    self.out.push_str(", ");
                    end = comma;
                }
                self.flush_inline_comments(v.span().start, Some(end), true, false);
                self.format_expr(v, 0, true);
                end = v.span().end;
            }
            self.format_control_body(body, end, next);
            let trail = self.flush_trailing_same_line_comments(body.span().end, next, false);
            self.out.push('\n');
            prev_end = Some(trail.unwrap_or(body.span().end));
        }
        self.flush_leading_comments(rbrace_start, prev_end, false, prev_end.is_some());
        self.indent -= 1;
        self.write_indent();
        self.out.push('}');
    }

    fn format_control_body(&mut self, body: &Stmt, header_end: u32, next_start: u32) {
        if let Stmt::Block(stmts, sp) = body {
            if self.has_trivia_before(sp.start) {
                let trail = self.flush_trailing_same_line_comments(header_end, sp.start, false);
                self.out.push('\n');
                self.prepare_item(sp.start, Some(trail.unwrap_or(header_end)), false, true);
                self.write_indent();
                self.format_block_stmt(stmts, *sp);
            } else {
                self.out.push(' ');
                self.format_block_stmt(stmts, *sp);
            }
        } else {
            let bspan = body.span();
            let trail = self.flush_trailing_same_line_comments(header_end, bspan.start, false);
            self.out.push('\n');
            self.indent += 1;
            self.prepare_item(bspan.start, Some(trail.unwrap_or(header_end)), false, true);
            self.format_stmt(body, next_start, true);
            self.indent -= 1;
        }
    }

    fn format_block_stmt(&mut self, stmts: &[Stmt], span: Span) {
        let lbrace_end = span.start + 1;
        let rbrace_start = span.end.saturating_sub(1);

        if stmts.is_empty() && !self.has_trivia_in_range(lbrace_end, rbrace_start) {
            self.out.push_str("{}");
            return;
        }

        self.out.push('{');
        let trail = self.flush_trailing_same_line_comments(lbrace_end, rbrace_start, true);
        self.out.push('\n');

        self.indent += 1;
        let mut prev_end = trail;
        for (i, st) in stmts.iter().enumerate() {
            let sp = st.span();
            let next_start = stmts.get(i + 1).map_or(rbrace_start, |ns| ns.span().start);
            self.prepare_item(sp.start, prev_end, false, i > 0);
            self.format_stmt(st, next_start, true);
            let strail = self.flush_trailing_same_line_comments(sp.end, next_start, false);
            self.out.push('\n');
            prev_end = Some(strail.unwrap_or(sp.end));
        }
        self.flush_leading_comments(rbrace_start, prev_end, false, prev_end.is_some());
        self.indent -= 1;
        self.write_indent();
        self.out.push('}');
    }

    fn format_loop_invariant(&mut self, inv: &LoopInvariant) {
        self.write_indent();
        self.out.push_str("invariant ");
        let mut cur_end = inv.span.start + 9;
        if let Some(name) = &inv.name {
            self.flush_inline_comments(name.span.start, Some(cur_end), true, false);
            self.out.push_str(name.as_str());
            let colon = self
                .find_token_in_range(TokenKind::Colon, name.span.end, inv.body.span().start)
                .map(|t| t.span);
            if let Some(c) = colon {
                self.flush_inline_comments(c.start, Some(name.span.end), false, false);
                cur_end = c.end;
            } else {
                cur_end = name.span.end;
            }
            self.out.push_str(": ");
        }
        self.flush_inline_comments(inv.body.span().start, Some(cur_end), true, false);
        self.format_expr(&inv.body, 0, true);
        self.flush_inline_comments(inv.span.end, Some(inv.body.span().end), false, true);
        self.out.push(';');
    }

    fn format_comma_expr_tail(&mut self, args: &[Expr], mut prev_end: u32) -> u32 {
        for arg in args {
            let comma = self
                .find_token_in_range(TokenKind::Comma, prev_end, arg.span().start)
                .map(|t| t.span);
            if let Some(c) = comma {
                self.flush_inline_comments(c.start, Some(prev_end), false, false);
            }
            self.out.push_str(", ");
            self.flush_inline_comments(arg.span().start, comma.map(|s| s.end), true, false);
            self.format_expr(arg, 0, true);
            prev_end = arg.span().end;
        }
        prev_end
    }

    fn format_call_args(&mut self, args: &[Expr], callee_end: u32, call_end: u32) {
        self.format_named_args(&[], args, callee_end, call_end);
    }

    /// `(a, b)`, or `(x = a, y = b)` with `names`.
    fn format_named_args(
        &mut self,
        names: &[Ident],
        args: &[Expr],
        callee_end: u32,
        call_end: u32,
    ) {
        let lparen = self
            .find_token_in_range(TokenKind::LParen, callee_end, call_end)
            .map(|t| t.span);
        let args_end_hint = args
            .last()
            .map_or(lparen.map_or(callee_end, |s| s.end), |a| a.span().end);
        let rparen = self
            .find_last_token_in_range(TokenKind::RParen, args_end_hint, call_end)
            .map(|t| t.span);

        if let Some(lp) = lparen {
            self.flush_inline_comments(lp.start, Some(callee_end), false, false);
        }
        self.out.push('(');
        let mut prev_end = lparen.map(|s| s.end);
        for (i, arg) in args.iter().enumerate() {
            if i > 0 {
                let comma = prev_end.and_then(|pe| {
                    self.find_token_in_range(TokenKind::Comma, pe, arg.span().start)
                        .map(|t| t.span)
                });
                if let Some(c) = comma {
                    self.flush_inline_comments(c.start, prev_end, false, false);
                    prev_end = Some(c.end);
                }
                self.out.push_str(", ");
            }
            if let Some(name) = names.get(i) {
                self.flush_inline_comments(name.span.start, prev_end, true, false);
                self.out.push_str(name.as_str());
                let eq = self
                    .find_token_in_range(TokenKind::Eq, name.span.end, arg.span().start)
                    .map(|t| t.span);
                if let Some(eq) = eq {
                    self.flush_inline_comments(eq.start, Some(name.span.end), false, false);
                }
                self.out.push_str(" = ");
                prev_end = eq.map(|s| s.end);
            }
            self.flush_inline_comments(arg.span().start, prev_end, true, false);
            self.format_expr(arg, 0, true);
            prev_end = Some(arg.span().end);
        }
        if let Some(rp) = rparen {
            self.flush_inline_comments(rp.start, prev_end, false, true);
        }
        self.out.push(')');
        self.flush_inline_comments(call_end, rparen.map(|s| s.end), false, true);
    }

    /// The elements of a tuple or collection, which start after `prev_end`. Gives their end.
    fn format_elements(&mut self, elems: &[Expr], mut prev_end: u32) -> u32 {
        for (i, e) in elems.iter().enumerate() {
            if i > 0 {
                prev_end = self.format_separator(TokenKind::Comma, prev_end, e);
            }
            self.flush_inline_comments(e.span().start, Some(prev_end), true, false);
            self.format_expr(e, 0, true);
            prev_end = e.span().end;
        }
        prev_end
    }

    /// The `,` or `:` between `prev_end` and `next`. Gives its end.
    fn format_separator(&mut self, kind: TokenKind, prev_end: u32, next: &Expr) -> u32 {
        let found = self
            .find_token_in_range(kind, prev_end, next.span().start)
            .map(|t| t.span);
        if let Some(sep) = found {
            self.flush_inline_comments(sep.start, Some(prev_end), false, false);
        }
        self.out.push_str(match kind {
            TokenKind::Colon => ": ",
            _ => ", ",
        });
        found.map_or(prev_end, |sep| sep.end)
    }

    fn format_lvalue(&mut self, lv: &LValue) {
        match lv {
            LValue::Var(id) => {
                self.out.push_str(id.as_str());
            }
            LValue::NamedField(base, field, _) => {
                self.format_lvalue(base);
                self.flush_inline_comments(field.span.start, Some(base.span().end), false, false);
                self.out.push('.');
                self.out.push_str(field.as_str());
            }
            LValue::TupleIndex(base, idx, sp) => {
                self.format_lvalue(base);
                self.flush_inline_comments(sp.end, Some(base.span().end), false, false);
                let _ = write!(self.out, ".{idx}");
            }
            LValue::Index(base, idx, sp) => {
                self.format_lvalue(base);
                let lbrack = self
                    .find_token_in_range(TokenKind::LBrack, base.span().end, idx.span().start)
                    .map(|t| t.span);
                if let Some(lb) = lbrack {
                    self.flush_inline_comments(lb.start, Some(base.span().end), false, false);
                }
                self.out.push('[');
                self.flush_inline_comments(idx.span().start, lbrack.map(|s| s.end), true, false);
                self.format_expr(idx, 0, true);
                self.flush_inline_comments(sp.end, Some(idx.span().end), false, true);
                self.out.push(']');
            }
        }
    }

    // ---- Types ----

    fn format_type(&mut self, ty: &TypeExpr) {
        match ty {
            TypeExpr::Bool(_) => self.out.push_str("bool"),
            TypeExpr::Int(_) => self.out.push_str("int"),
            TypeExpr::Float(_) => self.out.push_str("float"),
            TypeExpr::String(_) => self.out.push_str("string"),
            TypeExpr::Event(_) => self.out.push_str("event"),
            TypeExpr::Machine(_) => self.out.push_str("machine"),
            TypeExpr::Data(_) => self.out.push_str("data"),
            TypeExpr::Any(_) => self.out.push_str("any"),
            TypeExpr::Named(id) => self.out.push_str(id.as_str()),
            TypeExpr::Seq(inner, sp) => {
                self.out.push_str("seq[");
                self.flush_inline_comments(inner.span().start, Some(sp.start + 3), true, false);
                self.format_type(inner);
                self.flush_inline_comments(sp.end, Some(inner.span().end), false, true);
                self.out.push(']');
            }
            TypeExpr::Set(inner, sp) => {
                self.out.push_str("set[");
                self.flush_inline_comments(inner.span().start, Some(sp.start + 3), true, false);
                self.format_type(inner);
                self.flush_inline_comments(sp.end, Some(inner.span().end), false, true);
                self.out.push(']');
            }
            TypeExpr::Option(inner, sp) => {
                self.out.push_str("option[");
                self.flush_inline_comments(inner.span().start, Some(sp.start + 6), true, false);
                self.format_type(inner);
                self.flush_inline_comments(sp.end, Some(inner.span().end), false, true);
                self.out.push(']');
            }
            TypeExpr::Map(k, v, sp) => {
                self.out.push_str("map[");
                self.flush_inline_comments(k.span().start, Some(sp.start + 3), true, false);
                self.format_type(k);
                let comma = self
                    .find_token_in_range(TokenKind::Comma, k.span().end, v.span().start)
                    .map(|t| t.span);
                if let Some(c) = comma {
                    self.flush_inline_comments(c.start, Some(k.span().end), false, false);
                }
                self.out.push_str(", ");
                self.flush_inline_comments(v.span().start, comma.map(|s| s.end), true, false);
                self.format_type(v);
                self.flush_inline_comments(sp.end, Some(v.span().end), false, true);
                self.out.push(']');
            }
            TypeExpr::Tuple(elems, sp) => {
                self.out.push('(');
                let mut prev_end = Some(sp.start + 1);
                for (i, e) in elems.iter().enumerate() {
                    if i > 0 {
                        let comma = prev_end.and_then(|pe| {
                            self.find_token_in_range(TokenKind::Comma, pe, e.span().start)
                                .map(|t| t.span)
                        });
                        if let Some(c) = comma {
                            self.flush_inline_comments(c.start, prev_end, false, false);
                            prev_end = Some(c.end);
                        }
                        self.out.push_str(", ");
                    }
                    self.flush_inline_comments(e.span().start, prev_end, true, false);
                    self.format_type(e);
                    prev_end = Some(e.span().end);
                }
                self.flush_inline_comments(sp.end, prev_end, false, true);
                self.out.push(')');
            }
            TypeExpr::NamedTuple(fields, sp) => {
                self.out.push('(');
                let mut prev_end = Some(sp.start + 1);
                for (i, (fname, fty)) in fields.iter().enumerate() {
                    if i > 0 {
                        let comma = prev_end.and_then(|pe| {
                            self.find_token_in_range(TokenKind::Comma, pe, fname.span.start)
                                .map(|t| t.span)
                        });
                        if let Some(c) = comma {
                            self.flush_inline_comments(c.start, prev_end, false, false);
                            prev_end = Some(c.end);
                        }
                        self.out.push_str(", ");
                    }
                    self.flush_inline_comments(fname.span.start, prev_end, true, false);
                    self.out.push_str(fname.as_str());
                    self.flush_inline_comments(
                        fty.span().start,
                        Some(fname.span.end),
                        false,
                        false,
                    );
                    self.out.push_str(": ");
                    self.format_type(fty);
                    prev_end = Some(fty.span().end);
                }
                self.flush_inline_comments(sp.end, prev_end, false, true);
                self.out.push(')');
            }
            TypeExpr::Error(_) => {}
        }
    }

    // ---- Expressions ----

    fn format_expr(&mut self, expr: &Expr, parent_min_bp: u8, allow_open_binder: bool) {
        let needs_parens = match expr {
            Expr::Quant { .. } | Expr::NewSends { .. } => !allow_open_binder,
            // `a + (if (c) 1 else 2)` is clearer, even where nothing follows.
            Expr::If { .. } => parent_min_bp > 0 || !allow_open_binder,
            _ => expr_bp(expr) < parent_min_bp,
        };

        if needs_parens {
            self.out.push('(');
            self.format_expr_inner(expr, true);
            self.out.push(')');
        } else {
            self.format_expr_inner(expr, allow_open_binder);
        }
    }

    fn format_expr_inner(&mut self, expr: &Expr, allow_open_binder: bool) {
        match expr {
            Expr::Ident(id) => self.out.push_str(id.as_str()),
            Expr::Bool(b, _) => self.out.push_str(if *b { "true" } else { "false" }),
            Expr::Int(v, _) => {
                let _ = write!(self.out, "{v}");
            }
            Expr::Float(v, sp) => {
                self.format_float_lit(*v, *sp);
            }
            Expr::Null(_) => self.out.push_str("null"),
            Expr::String(s, _) => self.write_escaped_string(s),
            Expr::Format {
                is_fstring: true,
                args,
                span,
                ..
            } => self.format_fstring(args, *span),
            Expr::If {
                cond,
                then,
                other,
                span,
            } => {
                self.out.push_str("if (");
                self.flush_inline_comments(cond.span().start, Some(span.start + 2), true, false);
                self.format_expr(cond, 0, true);
                let (cond_end, then_end) = (cond.span().end, then.span().end);
                let paren = self
                    .find_token_in_range(TokenKind::RParen, cond_end, then.span().start)
                    .map_or(cond_end, |t| t.span.end);
                self.flush_inline_comments(paren, Some(cond_end), false, true);
                self.out.push_str(") ");
                self.flush_inline_comments(then.span().start, Some(paren), true, false);
                self.format_expr(then, 0, true);
                let word = self
                    .find_token_in_range(TokenKind::Else, then_end, other.span().start)
                    .map_or(then_end, |t| t.span.end);
                self.flush_inline_comments(word, Some(then_end), false, false);
                self.push_space_unless_line_indent();
                self.out.push_str("else ");
                self.flush_inline_comments(other.span().start, Some(word), true, false);
                self.format_expr(other, 0, allow_open_binder);
            }
            Expr::With { base, fields, span } => {
                self.format_expr(base, 100, false);
                let paren = (fields.first())
                    .and_then(|(f, _)| {
                        self.find_token_in_range(TokenKind::LParen, base.span().end, f.span.start)
                    })
                    .map_or(base.span().end, |t| t.span.end);
                self.flush_inline_comments(paren, Some(base.span().end), false, false);
                self.push_space_unless_line_indent();
                self.out.push_str("with (");
                let prev_end = self.format_named_values(fields, paren);
                self.flush_inline_comments(span.end, Some(prev_end), false, true);
                self.out.push(')');
            }
            Expr::Format {
                template,
                args,
                span,
                ..
            } => {
                self.out.push_str("format(");
                let tmpl_tok = self
                    .find_token_in_range(TokenKind::StringLit, span.start + 6, span.end)
                    .map(|t| t.span);
                if let Some(tt) = tmpl_tok {
                    self.flush_inline_comments(tt.start, Some(span.start + 6), true, false);
                }
                self.write_escaped_string(template);
                let cur_end =
                    self.format_comma_expr_tail(args, tmpl_tok.map_or(span.start + 6, |s| s.end));
                self.flush_inline_comments(span.end, Some(cur_end), false, true);
                self.out.push(')');
            }
            Expr::This(_) => self.out.push_str("this"),
            Expr::Halt(_) => self.out.push_str("halt"),
            Expr::Nondet(_) => self.out.push('$'),
            Expr::FairNondet(_) => self.out.push_str("$$"),
            Expr::Tuple(elems, sp) => {
                self.out.push('(');
                let prev_end = self.format_elements(elems, sp.start + 1);
                // 1-element tuple REQUIRES trailing comma `(e,)`.
                if elems.len() == 1 {
                    self.out.push(',');
                }
                self.flush_inline_comments(sp.end, Some(prev_end), false, true);
                self.out.push(')');
            }
            Expr::Seq(elems, sp) => {
                self.out.push('[');
                let prev_end = self.format_elements(elems, sp.start + 1);
                self.flush_inline_comments(sp.end, Some(prev_end), false, true);
                self.out.push(']');
            }
            Expr::Set(elems, sp) => {
                self.out.push('{');
                let prev_end = self.format_elements(elems, sp.start + 1);
                self.flush_inline_comments(sp.end, Some(prev_end), false, true);
                self.out.push('}');
            }
            Expr::Map(pairs, sp) => {
                self.out.push('{');
                let mut prev_end = sp.start + 1;
                for (i, (key, value)) in pairs.iter().enumerate() {
                    if i > 0 {
                        prev_end = self.format_separator(TokenKind::Comma, prev_end, key);
                    }
                    self.flush_inline_comments(key.span().start, Some(prev_end), true, false);
                    self.format_expr(key, 0, true);
                    let after = self.format_separator(TokenKind::Colon, key.span().end, value);
                    self.flush_inline_comments(value.span().start, Some(after), true, false);
                    self.format_expr(value, 0, true);
                    prev_end = value.span().end;
                }
                self.flush_inline_comments(sp.end, Some(prev_end), false, true);
                self.out.push('}');
            }
            Expr::NamedTuple(fields, sp) => {
                self.out.push('(');
                let prev_end = self.format_named_values(fields, sp.start + 1);
                self.flush_inline_comments(sp.end, Some(prev_end), false, true);
                self.out.push(')');
            }
            Expr::FieldAccess { base, field, .. } => {
                self.format_expr(base, 100, false);
                self.flush_inline_comments(field.span.start, Some(base.span().end), false, false);
                self.out.push('.');
                self.out.push_str(field.as_str());
            }
            Expr::MethodCall {
                base,
                method,
                args,
                span,
            } => {
                self.format_expr(base, 100, false);
                self.flush_inline_comments(method.span.start, Some(base.span().end), false, false);
                self.out.push('.');
                self.out.push_str(method.as_str());
                self.format_call_args(args, method.span.end, span.end);
            }
            Expr::TupleAccess { base, index, span } => {
                // Guard against `IntLit . IntLit` parsing as a decimal float literal.
                if matches!(base.as_ref(), Expr::Int(_, _)) {
                    self.out.push('(');
                    self.format_expr(base, 0, true);
                    self.out.push(')');
                } else {
                    self.format_expr(base, 100, false);
                }
                self.flush_inline_comments(span.end, Some(base.span().end), false, false);
                let _ = write!(self.out, ".{index}");
            }
            Expr::Index { base, index, span } => {
                self.format_expr(base, 100, false);
                let lbrack = self
                    .find_token_in_range(TokenKind::LBrack, base.span().end, index.span().start)
                    .map(|t| t.span);
                if let Some(lb) = lbrack {
                    self.flush_inline_comments(lb.start, Some(base.span().end), false, false);
                }
                self.out.push('[');
                self.flush_inline_comments(index.span().start, lbrack.map(|s| s.end), true, false);
                self.format_expr(index, 0, true);
                self.flush_inline_comments(span.end, Some(index.span().end), false, true);
                self.out.push(']');
            }
            Expr::Keys(inner, sp) => {
                self.format_unary_builtin("keys", inner, *sp);
            }
            Expr::Values(inner, sp) => {
                self.format_unary_builtin("values", inner, *sp);
            }
            Expr::Sizeof(inner, sp) => {
                self.format_unary_builtin("sizeof", inner, *sp);
            }
            Expr::Default(ty, sp) => {
                self.out.push_str("default(");
                self.flush_inline_comments(ty.span().start, Some(sp.start + 7), true, false);
                self.format_type(ty);
                self.flush_inline_comments(sp.end, Some(ty.span().end), false, true);
                self.out.push(')');
            }
            Expr::New {
                interface,
                names,
                args,
                span,
            } => {
                self.out.push_str("new ");
                self.flush_inline_comments(interface.span.start, Some(span.start + 3), true, false);
                self.out.push_str(interface.as_str());
                self.format_named_args(names, args, interface.span.end, span.end);
            }
            Expr::Call { name, args, span } => {
                self.out.push_str(name.as_str());
                self.format_call_args(args, name.span.end, span.end);
            }
            Expr::Unary { .. } if not_in(expr).is_some() => {
                if let Some((lhs, rhs)) = not_in(expr) {
                    self.format_binary(BinOp::In, lhs, rhs, allow_open_binder, true);
                }
            }
            Expr::Unary { op, expr, span } => {
                let op_str = match op {
                    UnaryOp::Neg => "-",
                    UnaryOp::Not => "!",
                };
                self.out.push_str(op_str);
                self.flush_inline_comments(expr.span().start, Some(span.start + 1), true, false);
                // Without parentheses, `-(-x)` and `!(m is S)` are harder to read.
                let is_unclear = match (op, expr.as_ref()) {
                    (UnaryOp::Neg, Expr::Unary { op, .. }) => *op == UnaryOp::Neg,
                    (UnaryOp::Not, e) => matches!(
                        e,
                        Expr::Is { .. } | Expr::Targets { .. } | Expr::SentBy { .. }
                    ),
                    _ => false,
                };
                if is_unclear {
                    self.out.push('(');
                    self.format_expr(expr, 0, true);
                    self.out.push(')');
                } else {
                    self.format_expr(expr, 80, allow_open_binder);
                }
            }
            Expr::Binary { op, lhs, rhs, .. } => {
                self.format_binary(*op, lhs, rhs, allow_open_binder, false);
            }
            Expr::Cast { expr, kind, ty, .. } => {
                self.format_expr(expr, 50, false);
                let tok_kind = match kind {
                    CastKind::As => TokenKind::As,
                    CastKind::To => TokenKind::To,
                };
                let kw_tok = self
                    .find_token_in_range(tok_kind, expr.span().end, ty.span().start)
                    .map(|t| t.span);
                if let Some(kt) = kw_tok {
                    self.flush_inline_comments(kt.start, Some(expr.span().end), false, false);
                }
                self.push_space_unless_line_indent();
                self.out.push_str(match kind {
                    CastKind::As => "as ",
                    CastKind::To => "to ",
                });
                self.flush_inline_comments(ty.span().start, kw_tok.map(|s| s.end), true, false);
                self.format_type(ty);
            }
            Expr::Choose { arg, span } => {
                self.out.push_str("choose(");
                if let Some(a) = arg {
                    self.flush_inline_comments(a.span().start, Some(span.start + 6), true, false);
                    self.format_expr(a, 0, true);
                    self.flush_inline_comments(span.end, Some(a.span().end), false, true);
                } else {
                    self.flush_inline_comments(span.end, Some(span.start + 6), false, true);
                }
                self.out.push(')');
            }
            Expr::Is { expr, kind, .. } => {
                self.format_expr(expr, 100, false);
                let is_tok = self
                    .find_token_in_range(TokenKind::Is, expr.span().end, kind.span.start)
                    .map(|t| t.span);
                if let Some(it) = is_tok {
                    self.flush_inline_comments(it.start, Some(expr.span().end), false, false);
                }
                self.push_space_unless_line_indent();
                self.out.push_str("is ");
                self.flush_inline_comments(kind.span.start, is_tok.map(|s| s.end), true, false);
                self.out.push_str(kind.as_str());
            }
            Expr::Targets {
                expr: message,
                target: machine,
                ..
            }
            | Expr::SentBy {
                expr: message,
                sender: machine,
                ..
            } => {
                let (word, kind) = match expr {
                    Expr::Targets { .. } => ("targets ", TokenKind::Targets),
                    _ => ("sentBy ", TokenKind::Ident),
                };
                self.format_expr(message, 85, false);
                let tok = self
                    .find_token_in_range(kind, message.span().end, machine.span().start)
                    .map(|t| t.span);
                if let Some(tt) = tok {
                    self.flush_inline_comments(tt.start, Some(message.span().end), false, false);
                }
                self.push_space_unless_line_indent();
                self.out.push_str(word);
                self.flush_inline_comments(machine.span().start, tok.map(|s| s.end), true, false);
                self.format_expr(machine, 86, allow_open_binder);
            }
            Expr::Inflight(inner, sp) => {
                self.out.push_str("inflight ");
                self.flush_inline_comments(inner.span().start, Some(sp.start + 8), true, false);
                self.format_expr(inner, 90, allow_open_binder);
            }
            Expr::Sent(inner, sp) => {
                self.out.push_str("sent ");
                self.flush_inline_comments(inner.span().start, Some(sp.start + 4), true, false);
                self.format_expr(inner, 90, allow_open_binder);
            }
            Expr::Unsent(inner, sp) => {
                self.out.push_str("unsent ");
                self.flush_inline_comments(inner.span().start, Some(sp.start + 6), true, false);
                self.format_expr(inner, 90, allow_open_binder);
            }
            Expr::Received(inner, sp) => {
                self.format_unary_builtin("received", inner, *sp);
            }
            Expr::StateOf(inner, sp) => {
                self.format_unary_builtin("stateOf", inner, *sp);
            }
            Expr::NewSends { binder, body, span } => {
                self.out.push_str("new_sends ");
                self.flush_inline_comments(binder.span.start, Some(span.start + 9), true, false);
                self.out.push_str(binder.as_str());
                let arrow = self
                    .find_token_in_range(TokenKind::FatArrow, binder.span.end, body.span().start)
                    .map(|t| t.span);
                if let Some(a) = arrow {
                    self.flush_inline_comments(a.start, Some(binder.span.end), false, false);
                }
                self.push_space_unless_line_indent();
                self.out.push_str("=> ");
                self.flush_inline_comments(body.span().start, arrow.map(|s| s.end), true, false);
                self.format_expr(body, 0, true);
            }
            Expr::Quant {
                kind,
                diff,
                binders,
                body,
                span,
            } => {
                self.out.push_str(match kind {
                    QuantKind::Forall => "forall",
                    QuantKind::Exists => "exists",
                });
                if *diff {
                    self.out.push_str(" new");
                }
                let lparen = self
                    .find_token_in_range(TokenKind::LParen, span.start, body.span().start)
                    .map(|t| t.span);
                let binders_end = binders
                    .last()
                    .map_or(lparen.map_or(span.start, |s| s.end), |b| b.span().end);
                let rparen = self
                    .find_token_in_range(TokenKind::RParen, binders_end, body.span().start)
                    .map(|t| t.span);
                if let Some(lp) = lparen {
                    self.flush_inline_comments(lp.start, Some(span.start), false, false);
                }
                self.push_space_unless_line_indent();
                self.out.push('(');
                self.format_quant_binders(binders, lparen.map_or(span.start, |s| s.end));
                if let Some(rp) = rparen {
                    let last_b = binders
                        .last()
                        .map(|b| b.span().end)
                        .or(lparen.map(|s| s.end));
                    self.flush_inline_comments(rp.start, last_b, false, true);
                }
                self.out.push(')');
                let first_colon = self
                    .find_token_in_range(
                        TokenKind::Colon,
                        rparen.map_or(binders_end, |s| s.end),
                        body.span().start,
                    )
                    .map(|t| t.span);
                if let Some(fc) = first_colon {
                    self.flush_inline_comments(fc.start, rparen.map(|s| s.end), false, false);
                }
                self.push_space_unless_line_indent();
                self.out.push_str(":: ");
                self.flush_inline_comments(
                    body.span().start,
                    first_colon.map(|s| s.end + 1),
                    true,
                    false,
                );
                self.format_expr(body, 0, true);
            }
            Expr::Build {
                is_seq,
                element,
                binder,
                cond,
                span,
            } => {
                let (open, close) = if *is_seq { ('[', ']') } else { ('{', '}') };
                self.out.push(open);
                let start = element.span().start;
                self.flush_inline_comments(start, Some(span.start + 1), true, false);
                self.format_expr(element, 0, true);
                // `for` is an identifier to the lexer.
                let before = binder.span.start;
                let word = self
                    .find_token_in_range(TokenKind::Ident, element.span().end, before)
                    .map_or(before, |t| t.span.end);
                self.flush_inline_comments(word, Some(element.span().end), false, false);
                self.push_space_unless_line_indent();
                self.out.push_str("for ");
                self.format_in_binder(&binder.vars, &binder.over, word);
                let mut end = binder.span.end;
                if let Some(cond) = cond {
                    let start = cond.span().start;
                    let word = self
                        .find_token_in_range(TokenKind::If, end, start)
                        .map_or(end, |t| t.span.end);
                    self.flush_inline_comments(word, Some(end), false, false);
                    self.push_space_unless_line_indent();
                    self.out.push_str("if ");
                    self.flush_inline_comments(start, Some(word), true, false);
                    self.format_expr(cond, 0, true);
                    end = cond.span().end;
                }
                self.flush_inline_comments(span.end, Some(end), false, true);
                self.out.push(close);
            }
            Expr::Error(_) => {}
        }
    }

    fn format_quant_binders(&mut self, binders: &[QuantBinder], mut prev: u32) {
        for (i, b) in binders.iter().enumerate() {
            if i > 0 {
                let comma = (self.find_token_in_range(TokenKind::Comma, prev, b.span().start))
                    .map_or(prev, |t| t.span.end);
                self.flush_inline_comments(comma, Some(prev), false, false);
                self.out.push_str(", ");
                prev = comma;
            }
            match b {
                QuantBinder::Typed(p) => {
                    self.flush_inline_comments(p.span.start, Some(prev), true, false);
                    self.format_param(p);
                }
                QuantBinder::In(b) => self.format_in_binder(&b.vars, &b.over, prev),
            }
            prev = b.span().end;
        }
    }

    /// `x in s`, `k, v in m` or `i in 0 ..< n`. `prev` is where the token before it ends.
    fn format_in_binder(&mut self, vars: &[Ident], over: &ForOver, mut prev: u32) {
        for (i, var) in vars.iter().enumerate() {
            if i > 0 {
                let comma = self
                    .find_token_in_range(TokenKind::Comma, prev, var.span.start)
                    .map_or(prev, |t| t.span.end);
                self.flush_inline_comments(comma, Some(prev), false, true);
                self.out.push_str(", ");
                prev = comma;
            }
            self.flush_inline_comments(var.span.start, Some(prev), true, false);
            self.out.push_str(var.as_str());
            prev = var.span.end;
        }
        self.format_loop_in(prev, over.span().start);
        match over {
            ForOver::Collection(e) => self.format_expr(e, 0, true),
            ForOver::Range(lo, hi) => {
                self.format_expr(lo, 0, true);
                let dots = self
                    .find_token_in_range(TokenKind::DotDotLt, lo.span().end, hi.span().start)
                    .map(|t| t.span);
                if let Some(d) = dots {
                    self.flush_inline_comments(d.start, Some(lo.span().end), false, false);
                }
                self.push_space_unless_line_indent();
                self.out.push_str("..< ");
                let after = dots.map(|s| s.end);
                self.flush_inline_comments(hi.span().start, after, true, false);
                self.format_expr(hi, 0, true);
            }
        }
    }

    fn format_unary_builtin(&mut self, name: &str, inner: &Expr, span: Span) {
        self.out.push_str(name);
        self.out.push('(');
        let lparen_end = span.start + name.len() as u32 + 1;
        self.flush_inline_comments(inner.span().start, Some(lparen_end), true, false);
        self.format_expr(inner, 0, true);
        self.flush_inline_comments(span.end, Some(inner.span().end), false, true);
        self.out.push(')');
    }

    fn format_float_lit(&mut self, val: f64, span: Span) {
        let raw = self.slice(span);
        if let Some((a, b)) = raw.split_once('.') {
            let at = a.trim();
            let bt = b.trim();
            if !bt.is_empty()
                && at.bytes().all(|c| c.is_ascii_digit())
                && bt.bytes().all(|c| c.is_ascii_digit())
            {
                if at.is_empty() {
                    self.out.push('0');
                } else {
                    self.out.push_str(at);
                }
                self.out.push('.');
                self.out.push_str(bt);
                return;
            }
        }
        let s = format!("{val}");
        self.out.push_str(&s);
        if !s.contains('.') {
            self.out.push_str(".0");
        }
    }

    fn write_escaped_string(&mut self, s: &str) {
        self.out.push('"');
        for ch in s.chars() {
            match ch {
                '\\' => self.out.push_str("\\\\"),
                '"' => self.out.push_str("\\\""),
                '\n' => self.out.push_str("\\n"),
                '\r' => self.out.push_str("\\r"),
                '\t' => self.out.push_str("\\t"),
                c => self.out.push(c),
            }
        }
        self.out.push('"');
    }

    // ---- Module System & Tests ----

    fn format_named_module(&mut self, d: &NamedModuleDecl) {
        self.write_indent();
        self.out.push_str("module ");
        self.flush_inline_comments(d.name.span.start, Some(d.span.start + 6), true, false);
        self.out.push_str(d.name.as_str());
        let eq = self
            .find_token_in_range(TokenKind::Eq, d.name.span.end, d.expr.span().start)
            .map(|t| t.span);
        if let Some(eqs) = eq {
            self.flush_inline_comments(eqs.start, Some(d.name.span.end), false, false);
        }
        self.push_space_unless_line_indent();
        self.out.push_str("= ");
        self.flush_inline_comments(d.expr.span().start, eq.map(|s| s.end), true, false);
        self.format_mod_expr(&d.expr, false);
        self.flush_inline_comments(d.span.end, Some(d.expr.span().end), false, true);
        self.out.push(';');
    }

    fn format_spec_group(&mut self, d: &SpecGroupDecl) {
        self.write_indent();
        self.out.push_str("specs ");
        self.flush_inline_comments(d.name.span.start, Some(d.span.start + 5), true, false);
        self.out.push_str(d.name.as_str());
        let from = d.name.span.end;
        let eq = (self.find_token_in_range(TokenKind::Eq, from, d.span.end))
            .map_or(from, |t| t.span.end);
        self.flush_inline_comments(eq, Some(from), false, false);
        self.push_space_unless_line_indent();
        self.out.push_str("= ");
        let last = self.format_test_uses(&d.specs, eq);
        self.flush_inline_comments(d.span.end, Some(last), false, true);
        self.out.push(';');
    }

    /// Writes a list of specs and returns where it ends in the source.
    fn format_test_uses(&mut self, specs: &[TestUse], prev_end: u32) -> u32 {
        let mut end = prev_end;
        for (i, spec) in specs.iter().enumerate() {
            if i > 0 {
                let comma = (self.find_token_in_range(TokenKind::Comma, end, spec.span.start))
                    .map_or(end, |t| t.span.end);
                self.flush_inline_comments(comma, Some(end), false, false);
                self.out.push_str(", ");
                end = comma;
            }
            self.format_test_use(spec, end);
            end = spec.span.end;
        }
        end
    }

    fn format_mod_expr(&mut self, expr: &ModExpr, in_list: bool) {
        let needs_parens = in_list && !matches!(expr, ModExpr::Primitive(_, _) | ModExpr::Named(_));
        if needs_parens {
            self.out.push('(');
            self.format_mod_expr_inner(expr);
            self.out.push(')');
        } else {
            self.format_mod_expr_inner(expr);
        }
    }

    fn format_mod_expr_inner(&mut self, expr: &ModExpr) {
        match expr {
            ModExpr::Primitive(binds, sp) => {
                self.out.push_str("{ ");
                let mut prev_end = Some(sp.start + 1);
                for (i, b) in binds.iter().enumerate() {
                    if i > 0 {
                        let comma = prev_end.and_then(|pe| {
                            self.find_token_in_range(TokenKind::Comma, pe, b.span.start)
                                .map(|t| t.span)
                        });
                        if let Some(c) = comma {
                            self.flush_inline_comments(c.start, prev_end, false, false);
                            prev_end = Some(c.end);
                        }
                        self.out.push_str(", ");
                    }
                    self.flush_inline_comments(b.machine.span.start, prev_end, true, false);
                    self.out.push_str(b.machine.as_str());
                    if let Some(iface) = &b.interface {
                        let arrow = self
                            .find_token_in_range(
                                TokenKind::RArrow,
                                b.machine.span.end,
                                iface.span.start,
                            )
                            .map(|t| t.span);
                        if let Some(a) = arrow {
                            self.flush_inline_comments(
                                a.start,
                                Some(b.machine.span.end),
                                false,
                                false,
                            );
                        }
                        self.push_space_unless_line_indent();
                        self.out.push_str("-> ");
                        self.flush_inline_comments(
                            iface.span.start,
                            arrow.map(|s| s.end),
                            true,
                            false,
                        );
                        self.out.push_str(iface.as_str());
                    }
                    prev_end = Some(b.span.end);
                }
                self.flush_inline_comments(sp.end, prev_end, false, true);
                self.push_space_unless_line_indent();
                self.out.push('}');
            }
            ModExpr::Named(id) => self.out.push_str(id.as_str()),
            ModExpr::Compose(parts, sp) => {
                self.out.push_str("compose ");
                self.format_mod_expr_list(parts, sp.start + 7);
            }
            ModExpr::Union(parts, sp) => {
                self.out.push_str("union ");
                self.format_mod_expr_list(parts, sp.start + 5);
            }
            ModExpr::HideEvents(evs, inner, sp) => {
                self.out.push_str("hidee ");
                self.format_event_ref_list(evs, Some(sp.start + 5));
                let ev_end = evs.last().map_or(sp.start + 5, |e| e.span().end);
                let in_tok = self
                    .find_token_in_range(TokenKind::In, ev_end, inner.span().start)
                    .map(|t| t.span);
                if let Some(it) = in_tok {
                    self.flush_inline_comments(it.start, Some(ev_end), false, false);
                }
                self.push_space_unless_line_indent();
                self.out.push_str("in ");
                self.flush_inline_comments(inner.span().start, in_tok.map(|s| s.end), true, false);
                self.format_mod_expr(inner, false);
            }
            ModExpr::HideInterfaces(ids, inner, sp) => {
                self.out.push_str("hidei ");
                self.format_ident_list(ids, Some(sp.start + 5));
                let id_end = ids.last().map_or(sp.start + 5, |i| i.span.end);
                let in_tok = self
                    .find_token_in_range(TokenKind::In, id_end, inner.span().start)
                    .map(|t| t.span);
                if let Some(it) = in_tok {
                    self.flush_inline_comments(it.start, Some(id_end), false, false);
                }
                self.push_space_unless_line_indent();
                self.out.push_str("in ");
                self.flush_inline_comments(inner.span().start, in_tok.map(|s| s.end), true, false);
                self.format_mod_expr(inner, false);
            }
            ModExpr::Assert(ids, inner, sp) => {
                self.out.push_str("assert ");
                self.format_ident_list(ids, Some(sp.start + 6));
                let id_end = ids.last().map_or(sp.start + 6, |i| i.span.end);
                let in_tok = self
                    .find_token_in_range(TokenKind::In, id_end, inner.span().start)
                    .map(|t| t.span);
                if let Some(it) = in_tok {
                    self.flush_inline_comments(it.start, Some(id_end), false, false);
                }
                self.push_space_unless_line_indent();
                self.out.push_str("in ");
                self.flush_inline_comments(inner.span().start, in_tok.map(|s| s.end), true, false);
                self.format_mod_expr(inner, false);
            }
            ModExpr::Rename {
                old,
                new,
                inner,
                span,
            }
            | ModExpr::Replace {
                old,
                new,
                inner,
                span,
            } => {
                let (word, to_word, to_kind) = match expr {
                    ModExpr::Replace { .. } => ("replace", "with", TokenKind::With),
                    _ => ("rename", "to", TokenKind::To),
                };
                self.out.push_str(word);
                self.out.push(' ');
                let word_end = span.start + word.len() as u32;
                self.flush_inline_comments(old.span.start, Some(word_end), true, false);
                self.out.push_str(old.as_str());
                let to_tok = self
                    .find_token_in_range(to_kind, old.span.end, new.span.start)
                    .map(|t| t.span);
                if let Some(tt) = to_tok {
                    self.flush_inline_comments(tt.start, Some(old.span.end), false, false);
                }
                self.push_space_unless_line_indent();
                self.out.push_str(to_word);
                self.out.push(' ');
                self.flush_inline_comments(new.span.start, to_tok.map(|s| s.end), true, false);
                self.out.push_str(new.as_str());
                let in_tok = self
                    .find_token_in_range(TokenKind::In, new.span.end, inner.span().start)
                    .map(|t| t.span);
                if let Some(it) = in_tok {
                    self.flush_inline_comments(it.start, Some(new.span.end), false, false);
                }
                self.push_space_unless_line_indent();
                self.out.push_str("in ");
                self.flush_inline_comments(inner.span().start, in_tok.map(|s| s.end), true, false);
                self.format_mod_expr(inner, false);
            }
            ModExpr::Main { main, inner, span } => {
                self.out.push_str("main ");
                self.flush_inline_comments(main.span.start, Some(span.start + 4), true, false);
                self.out.push_str(main.as_str());
                let in_tok = self
                    .find_token_in_range(TokenKind::In, main.span.end, inner.span().start)
                    .map(|t| t.span);
                if let Some(it) = in_tok {
                    self.flush_inline_comments(it.start, Some(main.span.end), false, false);
                }
                self.push_space_unless_line_indent();
                self.out.push_str("in ");
                self.flush_inline_comments(inner.span().start, in_tok.map(|s| s.end), true, false);
                self.format_mod_expr(inner, false);
            }
            ModExpr::Error(_) => {}
        }
    }

    fn format_mod_expr_list(&mut self, parts: &[ModExpr], kw_end: u32) {
        let mut prev_end = Some(kw_end);
        for (i, part) in parts.iter().enumerate() {
            if i > 0 {
                let comma = prev_end.and_then(|pe| {
                    self.find_token_in_range(TokenKind::Comma, pe, part.span().start)
                        .map(|t| t.span)
                });
                if let Some(c) = comma {
                    self.flush_inline_comments(c.start, prev_end, false, false);
                    prev_end = Some(c.end);
                }
                self.out.push_str(", ");
            }
            self.flush_inline_comments(part.span().start, prev_end, true, false);
            self.format_mod_expr(part, true);
            prev_end = Some(part.span().end);
        }
    }

    fn format_global_param(&mut self, p: &GlobalParamDecl) {
        self.write_indent();
        self.out.push_str("param ");
        self.format_ident_list(&p.names, Some(p.span.start + 5));
        let last_end = p.names.last().map(|n| n.span.end);
        self.flush_inline_comments(p.ty.span().start, last_end, false, false);
        self.out.push_str(": ");
        self.format_type(&p.ty);
        self.flush_inline_comments(p.span.end, Some(p.ty.span().end), false, true);
        self.out.push(';');
    }

    /// `n in [1, 2], ...` or `n: int in [1, 2], ...`. Returns where the last one ends.
    fn format_param_bindings(
        &mut self,
        params: &[ParamBinding],
        mut prev: Option<u32>,
    ) -> Option<u32> {
        for (i, pb) in params.iter().enumerate() {
            if i > 0 {
                let comma = prev.and_then(|pe| {
                    self.find_token_in_range(TokenKind::Comma, pe, pb.span.start)
                        .map(|tok| tok.span)
                });
                if let Some(c) = comma {
                    self.flush_inline_comments(c.start, prev, false, false);
                    prev = Some(c.end);
                }
                self.out.push_str(", ");
            }
            self.flush_inline_comments(pb.name.span.start, prev, true, false);
            self.out.push_str(pb.name.as_str());
            if let Some(ty) = &pb.ty {
                self.out.push_str(": ");
                self.flush_inline_comments(ty.span().start, Some(pb.name.span.end), true, false);
                self.format_type(ty);
                prev = Some(ty.span().end);
            }
            self.out.push_str(" in [");
            for (j, val) in pb.values.iter().enumerate() {
                if j > 0 {
                    self.out.push_str(", ");
                }
                let (text, span) = match val {
                    ParamVal::Bool(b, sp) => (b.to_string(), sp),
                    ParamVal::Int(v, sp) => (v.to_string(), sp),
                    ParamVal::Const(name) => (name.as_str().to_string(), &name.span),
                };
                self.flush_inline_comments(span.start, prev, true, false);
                self.out.push_str(&text);
                prev = Some(span.end);
            }
            self.flush_inline_comments(pb.span.end, prev, false, true);
            self.out.push(']');
            prev = Some(pb.span.end);
        }
        prev
    }

    fn format_test_block(&mut self, t: &TestDecl, block: &TestBlock) {
        self.write_indent();
        self.out.push_str("test ");
        self.flush_inline_comments(t.name.span.start, Some(t.span.start + 4), true, false);
        self.out.push_str(t.name.as_str());
        let mut end = t.name.span.end;
        let token = |p: &Self, kind, from, to| {
            (p.find_token_in_range(kind, from, to)).map_or(from, |tok| tok.span.end)
        };
        let first_item = (block.order.first()).map_or(t.span.end, |item| item.span().start);

        if let Some(last) = t.params.last() {
            let open = token(self, TokenKind::LParen, end, t.params[0].span.start);
            self.flush_inline_comments(open, Some(end), false, false);
            self.out.push('(');
            self.format_param_bindings(&t.params, Some(open));
            end = token(self, TokenKind::RParen, last.span.end, first_item);
            self.flush_inline_comments(end, Some(last.span.end), false, true);
            self.out.push(')');
        }
        if let Some(cond) = &t.assume {
            let start = cond.span().start;
            let word = token(self, TokenKind::Ident, end, start);
            self.flush_inline_comments(word, Some(end), false, false);
            self.push_space_unless_line_indent();
            self.out.push_str("where ");
            self.flush_inline_comments(start, Some(word), true, false);
            self.format_expr(cond, 0, true);
            end = cond.span().end;
        }
        if let Some(TWise::Wise(k)) = t.twise {
            let number = token(self, TokenKind::IntLit, end, first_item);
            self.flush_inline_comments(number, Some(end), false, false);
            self.push_space_unless_line_indent();
            let _ = write!(self.out, "cover {k}");
            end = number;
        }

        let lbrace_end = token(self, TokenKind::LBrace, end, first_item);
        let rbrace_start = t.span.end.saturating_sub(1);
        self.flush_inline_comments(lbrace_end, Some(end), false, false);
        self.push_space_unless_line_indent();
        self.out.push('{');
        let trail = self.flush_trailing_same_line_comments(lbrace_end, rbrace_start, true);
        self.out.push('\n');

        self.indent += 1;
        let mut prev_end = trail;
        let mut checks = block.checks.iter();
        let mut defines = block.defines.iter();
        let mut reachables = block.reachables.iter();
        for (i, item) in block.order.iter().enumerate() {
            let next_start = (block.order.get(i + 1)).map_or(rbrace_start, |n| n.span().start);
            let span = item.span();
            self.prepare_item(span.start, prev_end, false, i > 0);
            if !matches!(item, TestItem::Reachable(_)) {
                self.write_indent();
            }
            let last = match item {
                TestItem::System(_) => {
                    self.out.push_str("system ");
                    let start = t.expr.span().start;
                    self.flush_inline_comments(start, Some(span.start + 6), true, false);
                    self.format_mod_expr(&t.expr, false);
                    t.expr.span().end
                }
                TestItem::Main(_) => {
                    self.out.push_str("main ");
                    self.format_test_use(&block.main, span.start + 4);
                    block.main.span.end
                }
                TestItem::Check(_) => {
                    self.out.push_str("check ");
                    let clause = checks.next().expect("one clause for each item");
                    let end = self.format_test_uses(&clause.specs, span.start + 5);
                    if let Some(module) = &clause.within {
                        let start = module.span().start;
                        let word = token(self, TokenKind::In, end, start);
                        self.flush_inline_comments(word, Some(end), false, false);
                        self.push_space_unless_line_indent();
                        self.out.push_str("in ");
                        self.flush_inline_comments(start, Some(word), true, false);
                        self.format_mod_expr(module, false);
                        module.span().end
                    } else {
                        end
                    }
                }
                TestItem::Expect(_) => {
                    let name = block.expect.as_ref().expect("there is such an item");
                    self.out.push_str("expect ");
                    let word = token(self, TokenKind::Ident, span.start + 6, name.span.start);
                    let start = word - "violation".len() as u32;
                    self.flush_inline_comments(start, Some(span.start + 6), true, false);
                    self.out.push_str("violation ");
                    self.flush_inline_comments(name.span.start, Some(word), true, false);
                    self.out.push_str(name.as_str());
                    name.span.end
                }
                TestItem::Define(_) | TestItem::Reachable(_) => {
                    if matches!(item, TestItem::Define(_)) {
                        self.format_definition(defines.next().expect("one for each item"));
                    } else {
                        let property = reachables.next().expect("one for each item");
                        self.format_named_property("reachable", property);
                    }
                    let trail = self.flush_trailing_same_line_comments(span.end, next_start, false);
                    self.out.push('\n');
                    prev_end = Some(trail.unwrap_or(span.end));
                    continue;
                }
            };
            self.flush_inline_comments(span.end, Some(last), false, true);
            self.out.push(';');
            let trail = self.flush_trailing_same_line_comments(span.end, next_start, false);
            self.out.push('\n');
            prev_end = Some(trail.unwrap_or(span.end));
        }

        self.flush_leading_comments(rbrace_start, prev_end, false, prev_end.is_some());
        self.indent -= 1;
        self.write_indent();
        self.out.push('}');
    }

    fn format_test_use(&mut self, used: &TestUse, prev_end: u32) {
        let name = &used.machine;
        self.flush_inline_comments(name.span.start, Some(prev_end), true, false);
        self.out.push_str(name.as_str());
        if !used.args.is_empty() {
            self.format_named_args(&used.names, &used.args, name.span.end, used.span.end);
        }
    }

    fn format_test_decl(&mut self, t: &TestDecl) {
        if let Some(block) = &t.block {
            return self.format_test_block(t, block);
        }
        self.write_indent();
        self.out.push_str("test");
        let mut cur_end = t.span.start + 4;

        if !t.params.is_empty() {
            let ptok = self
                .find_token_in_range(TokenKind::Param, cur_end, t.params[0].span.start)
                .map(|tok| tok.span);
            if let Some(pt) = ptok {
                self.flush_inline_comments(pt.start, Some(cur_end), false, false);
            }
            self.push_space_unless_line_indent();
            self.out.push_str("param (");
            let mut p_prev = ptok.map(|s| s.end);
            p_prev = self.format_param_bindings(&t.params, p_prev);
            let rparen = self
                .find_token_in_range(
                    TokenKind::RParen,
                    p_prev.unwrap_or(cur_end),
                    t.name.span.start,
                )
                .map(|tok| tok.span);
            if let Some(rp) = rparen {
                self.flush_inline_comments(rp.start, p_prev, false, true);
                cur_end = rp.end;
            } else {
                cur_end = p_prev.unwrap_or(cur_end);
            }
            self.out.push(')');
        }

        if let Some(assume) = &t.assume {
            let atok = self
                .find_token_in_range(TokenKind::Assume, cur_end, assume.span().start)
                .map(|tok| tok.span);
            if let Some(at) = atok {
                self.flush_inline_comments(at.start, Some(cur_end), false, false);
            }
            self.push_space_unless_line_indent();
            self.out.push_str("assume ");
            self.flush_inline_comments(assume.span().start, atok.map(|s| s.end), true, false);
            // Wrap in parens if followed by `(k wise)` (to avoid `ident(k wise)` call ambiguity)
            // or if `assume` ends with bare `received` (to avoid `received tc` prefix ambiguity).
            if matches!(t.twise, Some(TWise::Wise(_))) || expr_ends_with_received(assume) {
                self.out.push('(');
                self.format_expr(assume, 0, true);
                self.out.push(')');
            } else {
                self.format_expr(assume, 0, true);
            }
            cur_end = assume.span().end;
        }

        if let Some(tw) = t.twise {
            match tw {
                TWise::Pairwise => {
                    let ptok = self
                        .find_token_in_range(TokenKind::Pairwise, cur_end, t.name.span.start)
                        .map(|tok| tok.span);
                    if let Some(pt) = ptok {
                        self.flush_inline_comments(pt.start, Some(cur_end), false, false);
                        cur_end = pt.end;
                    }
                    self.push_space_unless_line_indent();
                    self.out.push_str("pairwise");
                }
                TWise::Wise(k) => {
                    let lp = self
                        .find_token_in_range(TokenKind::LParen, cur_end, t.name.span.start)
                        .map(|tok| tok.span);
                    let rp = self
                        .find_token_in_range(
                            TokenKind::RParen,
                            lp.map_or(cur_end, |s| s.end),
                            t.name.span.start,
                        )
                        .map(|tok| tok.span);
                    if let Some(l) = lp {
                        self.flush_inline_comments(l.start, Some(cur_end), false, false);
                    }
                    self.push_space_unless_line_indent();
                    let _ = write!(self.out, "({k} wise)");
                    cur_end = rp.map_or(cur_end, |s| s.end);
                }
            }
        }

        self.flush_inline_comments(t.name.span.start, Some(cur_end), false, false);
        self.push_space_unless_line_indent();
        self.out.push_str(t.name.as_str());
        let lbrack = self
            .find_token_in_range(TokenKind::LBrack, t.name.span.end, t.main.span.start)
            .map(|tok| tok.span);
        if let Some(lb) = lbrack {
            self.flush_inline_comments(lb.start, Some(t.name.span.end), false, false);
        }
        self.push_space_unless_line_indent();
        self.out.push_str("[main = ");
        self.flush_inline_comments(t.main.span.start, lbrack.map(|s| s.end), true, false);
        self.out.push_str(t.main.as_str());
        let rbrack = self
            .find_token_in_range(TokenKind::RBrack, t.main.span.end, t.expr.span().start)
            .map(|tok| tok.span);
        if let Some(rb) = rbrack {
            self.flush_inline_comments(rb.start, Some(t.main.span.end), false, true);
        }
        self.out.push_str("]: ");
        self.flush_inline_comments(t.expr.span().start, rbrack.map(|s| s.end), true, false);
        self.format_mod_expr(&t.expr, false);
        self.flush_inline_comments(t.span.end, Some(t.expr.span().end), false, true);
        self.out.push(';');
    }

    fn format_impl_decl(&mut self, d: &ImplDecl) {
        self.write_indent();
        self.out.push_str("implementation ");
        self.flush_inline_comments(d.name.span.start, Some(d.span.start + 14), true, false);
        self.out.push_str(d.name.as_str());
        let mut cur_end = d.name.span.end;
        if let Some(main) = &d.main {
            let lbrack = self
                .find_token_in_range(TokenKind::LBrack, cur_end, main.span.start)
                .map(|t| t.span);
            if let Some(lb) = lbrack {
                self.flush_inline_comments(lb.start, Some(cur_end), false, false);
            }
            self.push_space_unless_line_indent();
            self.out.push_str("[main = ");
            self.flush_inline_comments(main.span.start, lbrack.map(|s| s.end), true, false);
            self.out.push_str(main.as_str());
            let rbrack = self
                .find_token_in_range(TokenKind::RBrack, main.span.end, d.expr.span().start)
                .map(|t| t.span);
            if let Some(rb) = rbrack {
                self.flush_inline_comments(rb.start, Some(main.span.end), false, true);
                cur_end = rb.end;
            } else {
                cur_end = main.span.end;
            }
            self.out.push(']');
        }
        let colon = self
            .find_token_in_range(TokenKind::Colon, cur_end, d.expr.span().start)
            .map(|t| t.span);
        if let Some(c) = colon {
            self.flush_inline_comments(c.start, Some(cur_end), false, false);
        }
        self.out.push_str(": ");
        self.flush_inline_comments(d.expr.span().start, colon.map(|s| s.end), true, false);
        self.format_mod_expr(&d.expr, false);
        self.flush_inline_comments(d.span.end, Some(d.expr.span().end), false, true);
        self.out.push(';');
    }

    // ---- Verification / PLean Declarations ----

    fn format_named_property(&mut self, keyword: &str, d: &InvariantDecl) {
        self.write_indent();
        self.out.push_str(keyword);
        self.out.push(' ');
        let keyword_end = d.span.start + keyword.len() as u32;
        self.flush_inline_comments(d.name.span.start, Some(keyword_end), true, false);
        self.out.push_str(d.name.as_str());
        let colon = self
            .find_token_in_range(TokenKind::Colon, d.name.span.end, d.body.span().start)
            .map(|t| t.span);
        if let Some(c) = colon {
            self.flush_inline_comments(c.start, Some(d.name.span.end), false, false);
        }
        self.out.push_str(": ");
        self.flush_inline_comments(d.body.span().start, colon.map(|s| s.end), true, false);
        self.format_expr(&d.body, 0, true);
        self.flush_inline_comments(d.span.end, Some(d.body.span().end), false, true);
        self.out.push(';');
    }

    fn format_invariant_group(&mut self, d: &InvariantGroupDecl) {
        self.write_indent();
        // `Lemma` and `Theorem` are the old names.
        let keyword = match d.kind {
            InvariantGroupKind::Lemma => &self.src[d.span.start as usize..][..5],
            InvariantGroupKind::Theorem => &self.src[d.span.start as usize..][..7],
        };
        self.out.push_str(keyword);
        self.out.push(' ');
        self.flush_inline_comments(d.name.span.start, Some(d.span.start), true, false);
        self.out.push_str(d.name.as_str());

        let lbrace = self
            .find_token_in_range(TokenKind::LBrace, d.name.span.end, d.span.end)
            .map(|t| t.span);
        let lbrace_start = lbrace.map_or(d.name.span.end, |s| s.start);
        let lbrace_end = lbrace.map_or(d.name.span.end, |s| s.end);
        let rbrace_start = d.span.end.saturating_sub(1);

        self.flush_inline_comments(lbrace_start, Some(d.name.span.end), false, false);

        if d.invariants.is_empty() && !self.has_trivia_in_range(lbrace_end, rbrace_start) {
            self.push_space_unless_line_indent();
            self.out.push_str("{}");
            return;
        }

        self.push_space_unless_line_indent();
        self.out.push('{');
        let trail = self.flush_trailing_same_line_comments(lbrace_end, rbrace_start, true);
        self.out.push('\n');

        self.indent += 1;
        let mut prev_end = trail;
        for (i, inv) in d.invariants.iter().enumerate() {
            let next_start = d
                .invariants
                .get(i + 1)
                .map_or(rbrace_start, |ni| ni.span.start);
            self.prepare_item(inv.span.start, prev_end, false, i > 0);
            self.format_named_property("invariant", inv);
            let itrail = self.flush_trailing_same_line_comments(inv.span.end, next_start, false);
            self.out.push('\n');
            prev_end = Some(itrail.unwrap_or(inv.span.end));
        }

        self.flush_leading_comments(rbrace_start, prev_end, false, prev_end.is_some());
        self.indent -= 1;
        self.write_indent();
        self.out.push('}');
    }

    fn format_axiom(&mut self, d: &AxiomDecl) {
        self.write_indent();
        let src_start = &self.src[(d.span.start as usize)..];
        let kw = if src_start.starts_with("paxiom") {
            "paxiom"
        } else {
            "axiom"
        };
        self.out.push_str(kw);
        self.out.push(' ');
        let mut cur_end = d.span.start + kw.len() as u32;
        if let Some(name) = &d.name {
            self.flush_inline_comments(name.span.start, Some(cur_end), true, false);
            self.out.push_str(name.as_str());
            let colon = self
                .find_token_in_range(TokenKind::Colon, name.span.end, d.body.span().start)
                .map(|t| t.span);
            if let Some(c) = colon {
                self.flush_inline_comments(c.start, Some(name.span.end), false, false);
                cur_end = c.end;
            } else {
                cur_end = name.span.end;
            }
            self.out.push_str(": ");
        }
        self.flush_inline_comments(d.body.span().start, Some(cur_end), true, false);
        self.format_expr(&d.body, 0, true);
        self.flush_inline_comments(d.span.end, Some(d.body.span().end), false, true);
        self.out.push(';');
    }

    fn format_init_condition(&mut self, d: &InitConditionDecl) {
        self.write_indent();
        let src_start = &self.src[(d.span.start as usize)..];
        let kw = if src_start.starts_with("init-holds") {
            "init-holds"
        } else if src_start.starts_with("init-condition") {
            "init-condition"
        } else {
            "init"
        };
        self.out.push_str(kw);
        self.out.push(' ');
        self.flush_inline_comments(
            d.body.span().start,
            Some(d.span.start + kw.len() as u32),
            true,
            false,
        );
        self.format_expr(&d.body, 0, true);
        self.flush_inline_comments(d.span.end, Some(d.body.span().end), false, true);
        self.out.push(';');
    }

    fn format_proof_block(&mut self, d: &ProofBlockDecl) {
        self.write_indent();
        self.out
            .push_str(&self.src[d.span.start as usize..][.."proof".len()]);
        let mut header_end = d.span.start + 5;
        if let Some(name) = &d.name {
            self.out.push(' ');
            self.flush_inline_comments(name.span.start, Some(header_end), true, false);
            self.out.push_str(name.as_str());
            header_end = name.span.end;
        }

        let lbrace = self
            .find_token_in_range(TokenKind::LBrace, header_end, d.span.end)
            .map(|t| t.span);
        let lbrace_start = lbrace.map_or(header_end, |s| s.start);
        let lbrace_end = lbrace.map_or(header_end, |s| s.end);
        let rbrace_start = d.span.end.saturating_sub(1);

        self.flush_inline_comments(lbrace_start, Some(header_end), false, false);

        if d.items.is_empty() && !self.has_trivia_in_range(lbrace_end, rbrace_start) {
            self.push_space_unless_line_indent();
            self.out.push_str("{}");
            return;
        }

        self.push_space_unless_line_indent();
        self.out.push('{');
        let trail = self.flush_trailing_same_line_comments(lbrace_end, rbrace_start, true);
        self.out.push('\n');

        self.indent += 1;
        let mut prev_end = trail;
        for (i, item) in d.items.iter().enumerate() {
            let next_start = d.items.get(i + 1).map_or(rbrace_start, |ni| ni.span.start);
            self.prepare_item(item.span.start, prev_end, false, i > 0);
            self.format_proof_item(item);
            let itrail = self.flush_trailing_same_line_comments(item.span.end, next_start, false);
            self.out.push('\n');
            prev_end = Some(itrail.unwrap_or(item.span.end));
        }

        self.flush_leading_comments(rbrace_start, prev_end, false, prev_end.is_some());
        self.indent -= 1;
        self.write_indent();
        self.out.push('}');
    }

    fn format_proof_item(&mut self, item: &ProofItem) {
        self.write_indent();
        self.out.push_str("prove ");
        let mut cur_end = item.span.start + 5;
        match &item.targets {
            ProofTarget::All => {
                if let Some(st) = self.find_token_in_range(TokenKind::Star, cur_end, item.span.end)
                {
                    self.flush_inline_comments(st.span.start, Some(cur_end), true, false);
                    cur_end = st.span.end;
                }
                self.out.push('*');
            }
            ProofTarget::Default => {
                if let Some(dt) =
                    self.find_token_in_range(TokenKind::Default, cur_end, item.span.end)
                {
                    self.flush_inline_comments(dt.span.start, Some(cur_end), true, false);
                    cur_end = dt.span.end;
                }
                self.out.push_str("default");
            }
            ProofTarget::Exprs(exprs) => {
                cur_end = self.format_expr_list(exprs, cur_end);
            }
        }

        if let Some(premises) = &item.premises {
            let utok = self
                .find_token_in_range(TokenKind::Using, cur_end, item.span.end)
                .map(|t| t.span);
            if let Some(ut) = utok {
                self.flush_inline_comments(ut.start, Some(cur_end), false, false);
                cur_end = ut.end;
            }
            self.push_space_unless_line_indent();
            self.out.push_str("using ");
            match premises {
                ProofPremises::All => {
                    if let Some(st) =
                        self.find_token_in_range(TokenKind::Star, cur_end, item.span.end)
                    {
                        self.flush_inline_comments(st.span.start, Some(cur_end), true, false);
                        cur_end = st.span.end;
                    }
                    self.out.push('*');
                }
                ProofPremises::Exprs(exprs) => {
                    cur_end = self.format_expr_list(exprs, cur_end);
                }
            }
        }

        if !item.excludes.is_empty() {
            let etok = self
                .find_token_in_range(TokenKind::Except, cur_end, item.excludes[0].span().start)
                .map(|t| t.span);
            if let Some(et) = etok {
                self.flush_inline_comments(et.start, Some(cur_end), false, false);
                cur_end = et.end;
            }
            self.push_space_unless_line_indent();
            self.out.push_str("except ");
            cur_end = self.format_expr_list(&item.excludes, cur_end);
        }

        self.flush_inline_comments(item.span.end, Some(cur_end), false, true);
        self.out.push(';');
    }

    // ---- Shared List Helpers ----

    fn format_expr_list(&mut self, exprs: &[Expr], start_after: u32) -> u32 {
        let mut prev_end = start_after;
        for (i, e) in exprs.iter().enumerate() {
            if i > 0 {
                let comma = self
                    .find_token_in_range(TokenKind::Comma, prev_end, e.span().start)
                    .map(|t| t.span);
                if let Some(c) = comma {
                    self.flush_inline_comments(c.start, Some(prev_end), false, false);
                    prev_end = c.end;
                }
                self.out.push_str(", ");
            }
            self.flush_inline_comments(e.span().start, Some(prev_end), true, false);
            self.format_expr(e, 0, true);
            prev_end = e.span().end;
        }
        prev_end
    }

    fn format_param_list(&mut self, params: &[Param], mut prev_end: Option<u32>) {
        for (i, p) in params.iter().enumerate() {
            if i > 0 {
                let comma = prev_end.and_then(|pe| {
                    self.find_token_in_range(TokenKind::Comma, pe, p.span.start)
                        .map(|t| t.span)
                });
                if let Some(c) = comma {
                    self.flush_inline_comments(c.start, prev_end, false, false);
                    prev_end = Some(c.end);
                }
                self.out.push_str(", ");
            }
            self.flush_inline_comments(p.span.start, prev_end, true, false);
            self.format_param(p);
            prev_end = Some(p.span.end);
        }
    }

    /// The text of an f-string stays as it is, and the values in it are formatted.
    fn format_fstring(&mut self, args: &[Expr], span: Span) {
        let mut pos = span.start;
        for arg in args {
            let kinds = [TokenKind::FStringOpen, TokenKind::FStringMiddle];
            let text = (kinds.into_iter())
                .find_map(|kind| self.find_token_in_range(kind, pos, arg.span().start));
            if let Some(text) = text {
                let raw = self.slice(text.span).to_string();
                self.out.push_str(&raw);
            }
            // `{{` would be a brace in the text.
            let value = self.out.len();
            self.format_expr(arg, 0, true);
            if self.out[value..].starts_with('{') {
                self.out.insert(value, ' ');
                self.out.push(' ');
            }
            pos = arg.span().end;
        }
        let kind = match args.is_empty() {
            true => TokenKind::FStringLit,
            false => TokenKind::FStringClose,
        };
        if let Some(text) = self.find_token_in_range(kind, pos, span.end) {
            let raw = self.slice(text.span).to_string();
            self.out.push_str(&raw);
        }
    }

    /// `a = 1, b = 2`. Gives the end of the last value.
    fn format_named_values(&mut self, fields: &[(Ident, Expr)], start_after: u32) -> u32 {
        let mut prev_end = start_after;
        for (i, (fname, val)) in fields.iter().enumerate() {
            if i > 0 {
                let comma = self
                    .find_token_in_range(TokenKind::Comma, prev_end, fname.span.start)
                    .map(|t| t.span);
                if let Some(c) = comma {
                    self.flush_inline_comments(c.start, Some(prev_end), false, false);
                    prev_end = c.end;
                }
                self.out.push_str(", ");
            }
            self.flush_inline_comments(fname.span.start, Some(prev_end), true, false);
            self.out.push_str(fname.as_str());
            let eq = self
                .find_token_in_range(TokenKind::Eq, fname.span.end, val.span().start)
                .map(|t| t.span);
            if let Some(eqs) = eq {
                self.flush_inline_comments(eqs.start, Some(fname.span.end), false, false);
            }
            self.push_space_unless_line_indent();
            self.out.push_str("= ");
            self.flush_inline_comments(val.span().start, eq.map(|s| s.end), true, false);
            self.format_expr(val, 0, true);
            prev_end = val.span().end;
        }
        prev_end
    }

    fn format_binary(
        &mut self,
        op: BinOp,
        lhs: &Expr,
        rhs: &Expr,
        allow_open_binder: bool,
        is_not: bool,
    ) {
        let (l_bp, r_bp) = binop_bp(op);
        self.format_expr(lhs, l_bp, false);

        let (start, end) = (lhs.span().end, rhs.span().start);
        let op_tok = if self.has_trivia_before(end) || op == BinOp::Precedes {
            self.find_token_in_range(binop_token_kind(op), start, end)
                .or_else(|| self.find_token_in_range(TokenKind::Ident, start, end))
        } else {
            None
        };

        if let Some(ot) = op_tok {
            self.flush_inline_comments(ot.span.start, Some(lhs.span().end), false, false);
        }

        let op_str = match op {
            BinOp::Precedes => op_tok.map_or("before", |t| self.slice(t.span)),
            _ if is_not => "!in",
            _ => binop_str(op),
        };

        self.push_space_unless_line_indent();
        self.out.push_str(op_str);
        self.out.push(' ');

        self.flush_inline_comments(
            rhs.span().start,
            op_tok.map(|t| t.span.end).or(Some(lhs.span().end)),
            true,
            false,
        );
        self.format_expr(rhs, r_bp, allow_open_binder);
    }

    fn format_param(&mut self, p: &Param) {
        self.out.push_str(p.name.as_str());
        self.format_param_type(&p.name, &p.ty);
    }

    fn format_param_type(&mut self, name: &Ident, ty: &TypeExpr) {
        let colon = self
            .find_token_in_range(TokenKind::Colon, name.span.end, ty.span().start)
            .map(|t| t.span);
        if let Some(c) = colon {
            self.flush_inline_comments(c.start, Some(name.span.end), false, false);
        }
        self.out.push_str(": ");
        self.flush_inline_comments(ty.span().start, colon.map(|s| s.end), true, false);
        self.format_type(ty);
    }

    fn format_ident_list(&mut self, ids: &[Ident], mut prev_end: Option<u32>) {
        for (i, id) in ids.iter().enumerate() {
            if i > 0 {
                let comma = prev_end.and_then(|pe| {
                    self.find_token_in_range(TokenKind::Comma, pe, id.span.start)
                        .map(|t| t.span)
                });
                if let Some(c) = comma {
                    self.flush_inline_comments(c.start, prev_end, false, false);
                    prev_end = Some(c.end);
                }
                self.out.push_str(", ");
            }
            self.flush_inline_comments(id.span.start, prev_end, true, false);
            self.out.push_str(id.as_str());
            prev_end = Some(id.span.end);
        }
    }

    fn format_event_ref_list(&mut self, evs: &[EventRef], mut prev_end: Option<u32>) {
        for (i, ev) in evs.iter().enumerate() {
            if i > 0 {
                let comma = prev_end.and_then(|pe| {
                    self.find_token_in_range(TokenKind::Comma, pe, ev.span().start)
                        .map(|t| t.span)
                });
                if let Some(c) = comma {
                    self.flush_inline_comments(c.start, prev_end, false, false);
                    prev_end = Some(c.end);
                }
                self.out.push_str(", ");
            }
            self.flush_inline_comments(ev.span().start, prev_end, true, false);
            self.out.push_str(ev.name());
            prev_end = Some(ev.span().end);
        }
    }
}

// ---- Precedence & AST Classification Helpers ----

fn top_decl_is_block(decl: &TopDecl) -> bool {
    match decl {
        TopDecl::Test(TestDecl { block: Some(_), .. })
        | TopDecl::Machine(_)
        | TopDecl::InvariantGroup(_)
        | TopDecl::ProofBlock(_)
        | TopDecl::Enum(_) => true,
        TopDecl::Fun(f) => {
            f.body.is_some()
                || f.ret_param.is_some()
                || !f.requires.is_empty()
                || !f.ensures.is_empty()
        }
        _ => false,
    }
}

fn binop_bp(op: BinOp) -> (u8, u8) {
    match op {
        BinOp::Mul | BinOp::Div | BinOp::Mod => (70, 71),
        BinOp::Add | BinOp::Sub => (60, 61),
        BinOp::Lt | BinOp::Gt | BinOp::Le | BinOp::Ge | BinOp::In | BinOp::Precedes => (40, 41),
        BinOp::Eq | BinOp::Ne => (30, 31),
        BinOp::And => (20, 21),
        BinOp::Or => (15, 16),
        BinOp::Implies => (10, 11),
        BinOp::Iff => (5, 6),
    }
}

fn binop_str(op: BinOp) -> &'static str {
    match op {
        BinOp::Mul => "*",
        BinOp::Div => "/",
        BinOp::Mod => "%",
        BinOp::Add => "+",
        BinOp::Sub => "-",
        BinOp::Lt => "<",
        BinOp::Gt => ">",
        BinOp::Le => "<=",
        BinOp::Ge => ">=",
        BinOp::In => "in",
        BinOp::Precedes => "≺",
        BinOp::Eq => "==",
        BinOp::Ne => "!=",
        BinOp::And => "&&",
        BinOp::Or => "||",
        BinOp::Implies => "==>",
        BinOp::Iff => "<==>",
    }
}

fn binop_token_kind(op: BinOp) -> TokenKind {
    match op {
        BinOp::Mul => TokenKind::Star,
        BinOp::Div => TokenKind::Slash,
        BinOp::Mod => TokenKind::Percent,
        BinOp::Add => TokenKind::Plus,
        BinOp::Sub => TokenKind::Minus,
        BinOp::Lt => TokenKind::Lt,
        BinOp::Gt => TokenKind::Gt,
        BinOp::Le => TokenKind::Le,
        BinOp::Ge => TokenKind::Ge,
        BinOp::In => TokenKind::In,
        BinOp::Precedes => TokenKind::Precedes,
        BinOp::Eq => TokenKind::EqEq,
        BinOp::Ne => TokenKind::NotEq,
        BinOp::And => TokenKind::AndAnd,
        BinOp::Or => TokenKind::OrOr,
        BinOp::Implies => TokenKind::Implies,
        BinOp::Iff => TokenKind::Iff,
    }
}

/// The two sides of `x !in s`.
fn not_in(expr: &Expr) -> Option<(&Expr, &Expr)> {
    let Expr::Unary {
        op: UnaryOp::Not,
        expr: inner,
        span,
    } = expr
    else {
        return None;
    };
    match &**inner {
        Expr::Binary {
            op: BinOp::In,
            lhs,
            rhs,
            span: whole,
        } if whole == span => Some((lhs, rhs)),
        _ => None,
    }
}

fn expr_bp(expr: &Expr) -> u8 {
    match expr {
        _ if not_in(expr).is_some() => binop_bp(BinOp::In).0,
        Expr::Binary { op, .. } => binop_bp(*op).0,
        Expr::Cast { .. } => 50,
        Expr::Unary { .. } => 80,
        Expr::Targets { .. } | Expr::SentBy { .. } => 85,
        Expr::Inflight(_, _) | Expr::Sent(_, _) | Expr::Unsent(_, _) => 90,
        Expr::FieldAccess { .. }
        | Expr::MethodCall { .. }
        | Expr::TupleAccess { .. }
        | Expr::Index { .. }
        | Expr::With { .. }
        | Expr::Is { .. } => 100,
        Expr::Quant { .. } | Expr::NewSends { .. } | Expr::If { .. } => 0,
        _ => 110,
    }
}

fn expr_ends_with_received(expr: &Expr) -> bool {
    match expr {
        Expr::Ident(id) => matches!(id.as_str(), "received" | "unsent"),
        Expr::Unary { expr, .. }
        | Expr::Inflight(expr, _)
        | Expr::Sent(expr, _)
        | Expr::NewSends { body: expr, .. }
        | Expr::If { other: expr, .. }
        | Expr::Quant { body: expr, .. } => expr_ends_with_received(expr),
        Expr::Binary { rhs, .. } => expr_ends_with_received(rhs),
        Expr::Targets { target: e, .. } | Expr::SentBy { sender: e, .. } => {
            expr_ends_with_received(e)
        }
        _ => false,
    }
}
