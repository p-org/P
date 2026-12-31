//! Hand-written lossless-trivia lexer for the P modeling language.

use p_diag::Diagnostic;
use p_span::{FileId, Span};

use crate::token::{Token, TokenKind, Trivia, TriviaKind, TriviaMap};

pub struct LexOutput {
    pub tokens: Vec<Token>,
    pub trivia: TriviaMap,
    pub errors: Vec<Diagnostic>,
}

pub fn lex(file: FileId, src: &str) -> LexOutput {
    let mut lexer = Lexer {
        file,
        src,
        bytes: src.as_bytes(),
        pos: 0,
        tokens: Vec::new(),
        trivia: TriviaMap::new(),
        errors: Vec::new(),
        fstrings: 0,
    };
    if lexer.bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        lexer.pos = 3;
    }
    lexer.run();
    LexOutput {
        tokens: lexer.tokens,
        trivia: lexer.trivia,
        errors: lexer.errors,
    }
}

struct Lexer<'a> {
    file: FileId,
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    tokens: Vec<Token>,
    trivia: TriviaMap,
    errors: Vec<Diagnostic>,
    /// How many f-strings `pos` is in.
    fstrings: u32,
}

impl<'a> Lexer<'a> {
    fn run(&mut self) {
        while self.pos < self.bytes.len() {
            self.consume_ws_and_comments();
            if self.pos >= self.bytes.len() {
                break;
            }
            self.lex_token();
        }
        let end = self.bytes.len() as u32;
        self.tokens.push(Token {
            kind: TokenKind::Eof,
            span: Span::new(self.file, end, end),
        });
    }

    fn lex_token(&mut self) {
        let start = self.pos;
        let b = self.bytes[self.pos];
        match b {
            b'f' if self.peek_at(1) == Some(b'"') => self.lex_fstring(),
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => self.lex_ident_or_keyword(),
            b'0'..=b'9' => self.lex_int(),
            b'"' => self.lex_string(),
            b'$' => {
                if self.peek_at(1) == Some(b'$') {
                    self.pos += 2;
                    self.push(TokenKind::FairNondet, start);
                } else {
                    self.pos += 1;
                    self.push(TokenKind::Nondet, start);
                }
            }
            b'!' => {
                if self.peek_at(1) == Some(b'=') {
                    self.pos += 2;
                    self.push(TokenKind::NotEq, start);
                } else {
                    self.pos += 1;
                    self.push(TokenKind::Bang, start);
                }
            }
            b'&' if self.peek_at(1) == Some(b'&') => {
                self.pos += 2;
                self.push(TokenKind::AndAnd, start);
            }
            b'|' if self.peek_at(1) == Some(b'|') => {
                self.pos += 2;
                self.push(TokenKind::OrOr, start);
            }
            b'=' => {
                if self.peek_at(1) == Some(b'=') && self.peek_at(2) == Some(b'>') {
                    self.pos += 3;
                    self.push(TokenKind::Implies, start);
                } else if self.peek_at(1) == Some(b'=') {
                    self.pos += 2;
                    self.push(TokenKind::EqEq, start);
                } else if self.peek_at(1) == Some(b'>') {
                    self.pos += 2;
                    self.push(TokenKind::FatArrow, start);
                } else {
                    self.pos += 1;
                    self.push(TokenKind::Eq, start);
                }
            }
            b'<' => {
                if self.bytes[self.pos..].starts_with(b"<==>") {
                    self.pos += 4;
                    self.push(TokenKind::Iff, start);
                } else if self.peek_at(1) == Some(b'~') {
                    self.pos += 2;
                    self.push(TokenKind::Precedes, start);
                } else if self.peek_at(1) == Some(b'=') {
                    self.pos += 2;
                    self.push(TokenKind::Le, start);
                } else {
                    self.pos += 1;
                    self.push(TokenKind::Lt, start);
                }
            }
            b'>' => {
                if self.peek_at(1) == Some(b'=') {
                    self.pos += 2;
                    self.push(TokenKind::Ge, start);
                } else {
                    self.pos += 1;
                    self.push(TokenKind::Gt, start);
                }
            }
            b'-' => {
                if self.peek_at(1) == Some(b'>') {
                    self.pos += 2;
                    self.push(TokenKind::RArrow, start);
                } else if self.peek_at(1) == Some(b'=') {
                    self.pos += 2;
                    self.push(TokenKind::MinusEq, start);
                } else {
                    self.pos += 1;
                    self.push(TokenKind::Minus, start);
                }
            }
            b'+' => {
                if self.peek_at(1) == Some(b'=') {
                    self.pos += 2;
                    self.push(TokenKind::PlusEq, start);
                } else {
                    self.pos += 1;
                    self.push(TokenKind::Plus, start);
                }
            }
            b'*' => {
                if self.peek_at(1) == Some(b'=') {
                    self.pos += 2;
                    self.push(TokenKind::StarEq, start);
                } else {
                    self.pos += 1;
                    self.push(TokenKind::Star, start);
                }
            }
            b'/' => {
                if self.peek_at(1) == Some(b'=') {
                    self.pos += 2;
                    self.push(TokenKind::SlashEq, start);
                } else {
                    self.pos += 1;
                    self.push(TokenKind::Slash, start);
                }
            }
            b'%' => {
                if self.peek_at(1) == Some(b'=') {
                    self.pos += 2;
                    self.push(TokenKind::PercentEq, start);
                } else {
                    self.pos += 1;
                    self.push(TokenKind::Percent, start);
                }
            }
            b'{' => {
                self.pos += 1;
                self.push(TokenKind::LBrace, start);
            }
            b'}' => {
                self.pos += 1;
                self.push(TokenKind::RBrace, start);
            }
            b'[' => {
                self.pos += 1;
                self.push(TokenKind::LBrack, start);
            }
            b']' => {
                self.pos += 1;
                self.push(TokenKind::RBrack, start);
            }
            b'(' => {
                self.pos += 1;
                self.push(TokenKind::LParen, start);
            }
            b')' => {
                self.pos += 1;
                self.push(TokenKind::RParen, start);
            }
            b';' => {
                self.pos += 1;
                self.push(TokenKind::Semi, start);
            }
            b',' => {
                self.pos += 1;
                self.push(TokenKind::Comma, start);
            }
            b'.' => {
                if self.bytes[self.pos..].starts_with(b"..<") {
                    self.pos += 3;
                    self.push(TokenKind::DotDotLt, start);
                } else if self.peek_at(1) == Some(b'.') {
                    self.pos += 2;
                    self.push(TokenKind::DotDot, start);
                } else {
                    self.pos += 1;
                    self.push(TokenKind::Dot, start);
                }
            }
            b':' => {
                self.pos += 1;
                self.push(TokenKind::Colon, start);
            }
            b'?' => {
                self.pos += 1;
                self.push(TokenKind::Question, start);
            }
            _ => self.lex_other(),
        }
    }

    /// A character that P does not use. If it is clear what was meant, the lexer says so and goes
    /// on with it, so that the parser does not report the same mistake again.
    fn lex_other(&mut self) {
        let start = self.pos;
        let ch = self.src[start..].chars().next().unwrap();
        self.pos += ch.len_utf8();
        if ch == '≺' {
            return self.push(TokenKind::Precedes, start);
        }
        let rest = &self.src[self.pos..self.end_of_line(self.pos)];
        let quote = match ch {
            '\'' => Some('\''),
            '“' | '”' => Some('”'),
            '‘' | '’' => Some('’'),
            _ => None,
        };
        let (help, token) = if ch == '#' {
            self.pos += rest.len();
            let is_include = rest.trim_start().starts_with("include");
            let help = match is_include {
                true => NO_IMPORTS.to_string(),
                false => "a comment starts with `//`".to_string(),
            };
            (Some(help), None)
        } else if let Some(end) = quote.and_then(|quote| rest.find(quote)) {
            let text = &rest[..end];
            self.pos += end + rest[end..].chars().next().map_or(0, char::len_utf8);
            let help = format!("a string is in double quotes: `\"{text}\"`");
            (Some(help), Some(TokenKind::StringLit))
        } else if ch.is_whitespace() || matches!(ch, '\u{200b}'..='\u{200d}' | '\u{feff}') {
            let text = format!("invisible character U+{:04X}", ch as u32);
            self.report_character(start, text, Some("write a normal space".to_string()));
            return;
        } else {
            let meant = match ch {
                '&' | '∧' => Some(("&&", TokenKind::AndAnd)),
                '|' | '∨' => Some(("||", TokenKind::OrOr)),
                '¬' => Some(("!", TokenKind::Bang)),
                '≠' => Some(("!=", TokenKind::NotEq)),
                '≤' => Some(("<=", TokenKind::Le)),
                '≥' => Some((">=", TokenKind::Ge)),
                '→' | '⇒' => Some(("==>", TokenKind::Implies)),
                '↔' | '⇔' => Some(("<==>", TokenKind::Iff)),
                '∀' => Some(("forall", TokenKind::Forall)),
                '∃' => Some(("exists", TokenKind::Exists)),
                '∈' => Some(("in", TokenKind::In)),
                _ => None,
            };
            let help = meant.map(|(text, _)| format!("write `{text}`"));
            (help, meant.map(|(_, token)| token))
        };
        self.report_character(start, format!("unexpected character '{ch}'"), help);
        if let Some(token) = token {
            self.push(token, start);
        }
    }

    fn report_character(&mut self, start: usize, text: String, help: Option<String>) {
        let span = Span::new(self.file, start as u32, self.pos as u32);
        let error = Diagnostic::error(span, text).with_code(p_diag::codes::E_INVALID_CHAR);
        self.errors.push(error.with_hint(help));
    }

    fn peek_at(&self, delta: usize) -> Option<u8> {
        self.bytes.get(self.pos + delta).copied()
    }

    fn push(&mut self, kind: TokenKind, start: usize) {
        self.tokens.push(Token {
            kind,
            span: Span::new(self.file, start as u32, self.pos as u32),
        });
    }

    fn consume_ws_and_comments(&mut self) {
        loop {
            while self.pos < self.bytes.len()
                && matches!(self.bytes[self.pos], b' ' | b'\t' | b'\r' | b'\n' | 0x0C)
            {
                self.pos += 1;
            }
            if self.bytes[self.pos..].starts_with(b"//") {
                let start = self.pos;
                self.pos += 2;
                while self.pos < self.bytes.len() && !matches!(self.bytes[self.pos], b'\n' | b'\r')
                {
                    self.pos += 1;
                }
                self.trivia.push(Trivia {
                    kind: TriviaKind::LineComment,
                    span: Span::new(self.file, start as u32, self.pos as u32),
                });
                continue;
            }
            if self.bytes[self.pos..].starts_with(b"/*") {
                let start = self.pos;
                self.pos += 2;
                let mut closed = false;
                while self.pos + 1 < self.bytes.len() {
                    if self.bytes[self.pos] == b'*' && self.bytes[self.pos + 1] == b'/' {
                        self.pos += 2;
                        closed = true;
                        break;
                    }
                    self.pos += 1;
                }
                if !closed {
                    self.pos = self.bytes.len();
                    self.errors.push(
                        Diagnostic::error(
                            Span::new(self.file, start as u32, self.pos as u32),
                            "unterminated block comment",
                        )
                        .with_code("E0002")
                        .with_help("close the comment with `*/`"),
                    );
                }
                self.trivia.push(Trivia {
                    kind: TriviaKind::BlockComment,
                    span: Span::new(self.file, start as u32, self.pos as u32),
                });
                continue;
            }
            break;
        }
    }

    fn lex_ident_or_keyword(&mut self) {
        let start = self.pos;
        self.pos += 1;
        while self.pos < self.bytes.len() && is_ident_cont(self.bytes[self.pos]) {
            self.pos += 1;
        }
        let text = &self.src[start..self.pos];
        let kind = TokenKind::keyword(text).unwrap_or(TokenKind::Ident);
        self.push(kind, start);
    }

    fn lex_int(&mut self) {
        let start = self.pos;
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
            self.pos += 1;
        }
        self.push(TokenKind::IntLit, start);
    }

    /// Lexes a double-quoted string literal, permitting multiline strings (matching `PLexer.g4`).
    fn lex_string(&mut self) {
        let start = self.pos;
        self.pos += 1; // opening '"'
        let mut terminated = false;
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b == b'"' {
                self.pos += 1;
                terminated = true;
                break;
            }
            if b == b'\\' {
                self.pos += 1;
                if self.pos < self.bytes.len() {
                    let ch = self.src[self.pos..].chars().next().unwrap();
                    self.pos += ch.len_utf8();
                } else {
                    break;
                }
                continue;
            }
            self.pos += 1;
        }
        if !terminated {
            self.report_unterminated(start);
        }
        self.push(TokenKind::StringLit, start);
    }

    fn report_unterminated(&mut self, start: usize) {
        self.errors.push(
            Diagnostic::error(
                Span::new(self.file, start as u32, self.pos as u32),
                "unterminated string literal",
            )
            .with_code("E0003")
            .with_help("add a closing `\"` to terminate the string literal"),
        );
    }

    /// `f"a {x} b {y} c"` becomes the tokens `f"a {`, `x`, `} b {`, `y` and `} c"`. After an error,
    /// it is one token without values, so that the parser finds no more errors in it.
    fn lex_fstring(&mut self) {
        let start = self.pos;
        let first_token = self.tokens.len();
        let line_end = self.end_of_line(start);
        self.fstrings += 1;
        self.pos += 2;
        if self.lex_text_and_values(start, line_end).is_none() {
            self.tokens.truncate(first_token);
            self.push(TokenKind::FStringLit, start);
        }
        self.fstrings -= 1;
    }

    /// Gives nothing after an error, which it reports. Then `pos` is where the string probably ends.
    fn lex_text_and_values(&mut self, start: usize, line_end: usize) -> Option<()> {
        // The text before the next value, with the `f"` or the `}` in front of it.
        let mut text = start;
        let mut is_right = true;
        loop {
            if self.pos >= line_end {
                let line = &self.src[start + 2..line_end];
                let text = line.trim_end_matches([';', ',', ')', ' ', '\t', '\r']);
                self.pos = start + 2 + text.len();
                self.report_unterminated(start);
                return None;
            }
            match (self.bytes[self.pos], self.peek_at(1)) {
                (b'"', _) => break,
                (b'{', Some(b'{')) | (b'}', Some(b'}')) => self.pos += 2,
                (b'\\', Some(b'{' | b'}')) => {
                    let at = self.pos..self.pos + 2;
                    let help = "write `{{` or `}}` for a brace";
                    self.report_in_string(at, "a `\\` does not turn a brace into text", help);
                    is_right = false;
                    self.pos += 2;
                }
                (b'\\', Some(b)) if b.is_ascii() => self.pos += 2,
                (b'}', _) => {
                    let at = self.pos..self.pos + 1;
                    self.report_in_string(
                        at,
                        "this `}` has no `{` before it",
                        "write `}}` for a brace",
                    );
                    is_right = false;
                    self.pos += 1;
                }
                (b'{', _) => {
                    self.pos += 1;
                    let kind = match text == start {
                        true => TokenKind::FStringOpen,
                        false => TokenKind::FStringMiddle,
                    };
                    self.push(kind, text);
                    self.lex_value(line_end)?;
                    text = self.pos;
                    self.pos += 1;
                }
                _ => self.pos += 1,
            }
        }
        self.pos += 1;
        let kind = match text == start {
            true => TokenKind::FStringLit,
            false => TokenKind::FStringClose,
        };
        self.push(kind, text);
        is_right.then_some(())
    }

    /// Lexes the value after a `{`, up to the `}` that ends it.
    fn lex_value(&mut self, line_end: usize) -> Option<()> {
        let open = self.pos - 1;
        let first_token = self.tokens.len();
        let mut braces = 0;
        loop {
            while self.pos < line_end && self.bytes[self.pos].is_ascii_whitespace() {
                self.pos += 1;
            }
            let rest = &self.src[self.pos..line_end];
            let is_string = rest.starts_with('"') || rest.starts_with("f\"");
            let (at, message, help) = if rest.is_empty()
                || rest.starts_with(';')
                || (is_string && !has_whole_string(rest))
            {
                (
                    open..open + 1,
                    "this `{` has no `}` after it",
                    "write `{{` for a brace",
                )
            } else if rest.starts_with("//") || rest.starts_with("/*") {
                let message = "a value in a string cannot contain a comment";
                (
                    self.pos..self.pos + 2,
                    message,
                    "put it before the statement",
                )
            } else if rest.starts_with('\\') {
                let help = "write a string in a value like any other string: `{m[\"key\"]}`";
                (self.pos..self.pos + 1, "unexpected `\\` in a value", help)
            } else if rest.starts_with("f\"") && self.fstrings >= MAX_FSTRINGS {
                let message = "too many strings inside each other";
                (
                    self.pos..self.pos + 2,
                    message,
                    "use a variable for the inner ones",
                )
            } else if rest.starts_with('}') && self.tokens.len() == first_token {
                let message = "there is no value between `{` and `}`";
                (open..self.pos + 1, message, "write `{{}}` for braces")
            } else {
                let errors = self.errors.len();
                match rest.as_bytes()[0] {
                    b'}' if braces == 0 => return Some(()),
                    b'}' => braces -= 1,
                    b'{' => braces += 1,
                    _ => {}
                }
                self.lex_token();
                if is_string && self.errors.len() > errors {
                    // The end of the inner string is a guess, so do not go on from there.
                    self.pos += (self.src[self.pos..line_end].rfind('"')).map_or(0, |i| i + 1);
                    return None;
                }
                continue;
            };
            self.report_in_string(at.clone(), message, help);
            let line = &self.src[at.start..line_end];
            let first = string_length(line);
            // In `{x"`, the `"` ends the text. In `{"a} b"` and `{x + "a} b"`, another one does.
            let ends_text = |b: u8| is_ident_cont(b) || matches!(b, b')' | b']' | b'}');
            let before = line[..first].trim_end_matches('"').trim_end();
            self.pos = at.start
                + match before.bytes().last().is_some_and(ends_text) {
                    true => first,
                    false => line.rfind('"').map_or(first, |i| i + 1),
                };
            return None;
        }
    }

    fn report_in_string(&mut self, at: std::ops::Range<usize>, message: &str, help: &str) {
        let span = Span::new(self.file, at.start as u32, at.end as u32);
        let error = Diagnostic::error(span, message).with_code("E0004");
        self.errors.push(error.with_help(help));
    }

    fn end_of_line(&self, pos: usize) -> usize {
        let len = self.bytes[pos..].iter().position(|b| *b == b'\n');
        len.map_or(self.bytes.len(), |len| pos + len)
    }
}

/// Whether `text` is one word that can be a name.
pub fn is_name(text: &str) -> bool {
    let lexed = lex(FileId(0), text);
    let is_all =
        |token: &Token| token.kind == TokenKind::Ident && token.span.end as usize == text.len();
    lexed.errors.is_empty() && lexed.tokens.first().is_some_and(is_all)
}

/// What to say when a file asks for another one.
pub(crate) const NO_IMPORTS: &str = "all files of a project see each other; another project has to be in the [dependencies] of the p.toml";

/// How many f-strings can be inside each other. The lexer calls itself for each of them.
const MAX_FSTRINGS: u32 = 8;

/// The length of `text` up to the `"` that ends the string that it is in, or up to its end.
fn string_length(text: &str) -> usize {
    let mut bytes = text.bytes().enumerate();
    while let Some((i, b)) = bytes.next() {
        match b {
            b'"' => return i + 1,
            b'\\' => _ = bytes.next(),
            _ => {}
        }
    }
    text.len()
}

/// Whether the string at the start of `text`, or `f"..."`, ends in it.
fn has_whole_string(text: &str) -> bool {
    let inner = text.trim_start_matches('f').trim_start_matches('"');
    text.len() - inner.len() > 2 || inner.contains('"')
}

fn is_ident_cont(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}
