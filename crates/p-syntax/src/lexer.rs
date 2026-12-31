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
}

impl<'a> Lexer<'a> {
    fn run(&mut self) {
        while self.pos < self.bytes.len() {
            self.consume_ws_and_comments();
            if self.pos >= self.bytes.len() {
                break;
            }
            let start = self.pos;
            let b = self.bytes[self.pos];
            match b {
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
                _ => {
                    let ch = self.src[self.pos..].chars().next().unwrap();
                    self.pos += ch.len_utf8();
                    if ch == '≺' {
                        self.push(TokenKind::Precedes, start);
                    } else {
                        self.errors.push(
                            Diagnostic::error(
                                Span::new(self.file, start as u32, self.pos as u32),
                                format!("unexpected character '{ch}'"),
                            )
                            .with_code("E0001"),
                        );
                    }
                }
            }
        }
        let end = self.bytes.len() as u32;
        self.tokens.push(Token {
            kind: TokenKind::Eof,
            span: Span::new(self.file, end, end),
        });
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
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b == b'"' {
                self.pos += 1;
                self.push(TokenKind::StringLit, start);
                return;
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
        self.errors.push(
            Diagnostic::error(
                Span::new(self.file, start as u32, self.pos as u32),
                "unterminated string literal",
            )
            .with_code("E0003")
            .with_help("add a closing `\"` to terminate the string literal"),
        );
        self.push(TokenKind::StringLit, start);
    }
}

fn is_ident_cont(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}
