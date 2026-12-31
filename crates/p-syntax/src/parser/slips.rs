//! What to write instead of a common mistake. Most of them are the way in which another language,
//! or an older version of P, writes the same thing.
//!
//! All of this runs after the parser has found an error, and only looks at the tokens around it. A
//! wrong guess can give a useless hint, but never an error for a correct program.

use super::Parser;
use crate::lexer::NO_IMPORTS;
use crate::token::Token;
use crate::token::TokenKind::{self, *};

/// What the parser was looking for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Wanted {
    Token(TokenKind),
    /// `=` or `+=`, after the variable at the start of a statement.
    Assignment,
    Statement,
    Expression,
    Type,
    /// The machines of a test or a module.
    Module,
    Name,
    /// `do` or `goto`, after the events of a handler.
    Do,
    /// The end of the first line of a function.
    Signature,
    /// The `::` after the variables of `forall`.
    TwoColons,
    StateItem,
    Member,
    Declaration,
}

const DECLARE: &str = "a variable is declared with `var`, and its name comes first";
const FUNCTION: &str = "a function is written `fun f(x: int): int { .. }`";
pub(super) const FOR: &str = "write `for (x in s) { .. }`, or `for (i in 0 ..< n) { .. }` to count";
const SWITCH: &str = "write `switch (x) { case 1 { .. } default { .. } }`";
const NO_EXCEPTIONS: &str = "there are no exceptions; `assert` says what must hold";
const IN_HANDLER: &str = "code belongs in a handler, such as `entry { .. }`";
const IN_FUNCTION: &str = "code belongs in a handler, such as `entry { .. }`, or in a function";
const NO_LAMBDAS: &str =
    "there are no functions without a name; `[x + 1 for x in s]` builds a collection";
const SEND: &str = "write `send target, event;` or `send target, event, payload;`";

impl Parser<'_> {
    /// The kind of the token `i` places after the current one.
    fn kind(&self, i: isize) -> TokenKind {
        let at = self.pos.checked_add_signed(i);
        at.and_then(|at| self.tokens.get(at))
            .map_or(Eof, |t| t.kind)
    }

    /// The text of the token `i` places after the current one.
    fn word(&self, i: isize) -> &str {
        let at = self.pos.checked_add_signed(i);
        at.and_then(|at| self.tokens.get(at))
            .map_or("", |t| self.slice(t.span))
    }

    /// Whether nothing stands between the token `i` places from here and the one before it.
    fn joined(&self, i: isize) -> bool {
        let span = |i| {
            let at = self.pos.checked_add_signed(i)?;
            self.tokens.get(at).map(|t| t.span)
        };
        matches!((span(i - 1), span(i)), (Some(a), Some(b)) if a.end == b.start)
    }

    /// The source from one token up to, but not with, another one. A long one becomes `..`.
    pub(super) fn source(&self, tokens: std::ops::Range<usize>) -> String {
        let Some(tokens) = self.tokens.get(tokens).filter(|tokens| !tokens.is_empty()) else {
            return "..".to_string();
        };
        let text = self.slice(tokens[0].span.merge(tokens[tokens.len() - 1].span));
        match text.len() > 40 || text.contains('\n') {
            true => "..".to_string(),
            false => text.to_string(),
        }
    }

    /// The kind of the token that starts this statement or declaration.
    fn first(&self) -> TokenKind {
        self.tokens[self.start].kind
    }

    pub(super) fn slip(&self, wanted: Wanted) -> Option<String> {
        self.slip_of_operator(wanted).or_else(|| match wanted {
            Wanted::Token(kind) => self.slip_before(kind),
            Wanted::Assignment => self.slip_in_assignment(),
            Wanted::Statement => self.slip_in_statement(),
            Wanted::Expression => self.slip_in_expression(),
            Wanted::Type => {
                (self.kind(0) == LBrace).then(|| "a record is written `(x: int, y: int)`".into())
            }
            Wanted::Module => (self.kind(0) == Eq).then(|| "leave out '='".into()),
            Wanted::Name => self.slip_in_name(),
            Wanted::Do => self.slip_in_handler(),
            Wanted::Signature => (matches!(self.kind(0), RArrow | FatArrow)
                || self.word(0) == "returns")
                .then(|| "the type of the result comes after a colon: `fun f(): int`".into()),
            Wanted::TwoColons => Some(format!(
                "write two colons: `{} :: ..`",
                self.source(self.start..self.pos)
            )),
            Wanted::StateItem => self.slip_in_state(),
            Wanted::Member => self.slip_in_machine(),
            Wanted::Declaration => self.slip_at_top(),
        })
    }

    /// Operators that P does not have or writes in another way.
    fn slip_of_operator(&self, wanted: Wanted) -> Option<String> {
        let (before, found, after) = (self.kind(-1), self.kind(0), self.kind(1));
        let is_twice = |a, b| a == b && matches!(a, Plus | Minus);
        let hint = match wanted {
            Wanted::Assignment if is_twice(found, after) => {
                let variable = self.source(self.start..self.pos);
                return Some(format!("write `{variable} {}= 1;`", self.word(0)));
            }
            Wanted::Statement if is_twice(found, after) => {
                let rest = &self.tokens[self.pos + 2..];
                let end = rest.iter().position(|t| t.kind == Semi)?;
                let in_variable =
                    |t: &Token| matches!(t.kind, Ident | IntLit | Dot | LBrack | RBrack);
                if !rest[..end].iter().all(in_variable) {
                    return None;
                }
                let variable = self.source(self.pos + 2..self.pos + 2 + end);
                return Some(format!("write `{variable} {}= 1;`", self.word(0)));
            }
            Wanted::Expression => match (before, found) {
                (Plus, Plus) if self.starts_value(1) => "write `a + b`, also for lists",
                (Plus, Plus) => "write `x += 1;` in a statement of its own",
                (Minus, _) if self.kind(-2) == Minus => "write `x -= 1;` in a statement of its own",
                (EqEq, Eq) => "write `==`",
                (NotEq, Eq) | (Lt, Gt) => "write `!=`",
                // `x = +1` means something else.
                (Eq, Plus) if self.joined(0) => "write `x += 1;`",
                (Star, Star) => "there is no operator for powers",
                _ => return None,
            },
            Wanted::Token(end) => match (self.word(-1), self.word(0)) {
                (_, "and") => "write `&&`",
                (_, "or") => "write `||`",
                ("not", _) => "write `!`",
                (_, "=") if after == Lt => "write `<=`",
                (_, "=") if matches!(self.first(), If | While | Assert | Assume | Return) => {
                    "write `==` to compare"
                }
                (_, "=>") if matches!(self.first(), If | While | Assert | Assume) => "write `>=`",
                (_, "=>" | "->") if matches!(end, RParen | Semi) => NO_LAMBDAS,
                _ => return None,
            },
            _ => return None,
        };
        Some(hint.to_string())
    }

    /// Whether the token `i` places from here can start a value.
    fn starts_value(&self, i: isize) -> bool {
        matches!(
            self.kind(i),
            Ident | IntLit | StringLit | FStringLit | FStringOpen | LParen | LBrack | LBrace | This
        )
    }

    /// One certain token is missing.
    fn slip_before(&self, wanted: TokenKind) -> Option<String> {
        let (before, found) = (self.kind(-1), self.kind(0));
        let hint = match (wanted, self.first()) {
            (Semi, _) => return self.slip_at_end(),
            (LParen, _) if before == New || self.kind(-2) == New => {
                return Some(format!("write `new {}()`", self.word(-1)));
            }
            (LParen, Fun) => return Some(format!("write `fun {}() {{ .. }}`", self.word(-1))),
            (LParen, _) if matches!(before, If | While) => {
                return Some(format!("write `{} (..) {{ .. }}`", self.word(-1)));
            }
            (LParen, _) if self.word(-1) == "switch" => SWITCH,
            // After `seq`, `set`, `map` or `option`.
            (LBrack, _) => return Some(format!("write `{}`", self.type_in_p(self.pos - 1))),
            (LBrace, _) if matches!(before, Entry | Exit) => {
                return Some(format!("write `{} {{ .. }}`", self.word(-1)));
            }
            (LBrace, Spec) if found == Ident => {
                "write commas between the events: `spec S observes e1, e2 { .. }`"
            }
            (LBrace, _) if self.kind(1) == LBrace => {
                return Some(format!("leave out '{}'", self.word(0)));
            }
            (Comma, Send) => match self.tokens[self.start + 1].kind {
                LParen if found == Semi && before == RParen => {
                    let inside = self.source(self.start + 2..self.pos - 1);
                    return Some(format!("write `send {inside};`"));
                }
                _ if self.kind(-2) == To && found == Semi => {
                    let (event, target) =
                        (self.source(self.start + 1..self.pos - 2), self.word(-1));
                    return Some(format!("write `send {target}, {event};`"));
                }
                _ => SEND,
            },
            (RParen, _) if found == Colon && before == Ident => {
                "a record has '=' between name and value: `(x = 1, y = 2)`"
            }
            (RBrace, Enum) if matches!(found, Semi | Ident) => {
                "write commas between the names: `{ A, B }`"
            }
            (RBrace, Enum) => return None,
            (RBrace, _) if found == Eq && before == Ident => {
                "a record is written `(x = 1, y = 2)`, and a map `{key: value}`"
            }
            (RBrace, _) if matches!(found, Eq | FatArrow | RArrow) => {
                "a map is written `{key: value}`"
            }
            (RParen, Type | Event) if matches!(found, Semi | Ident) => {
                "write commas between the fields"
            }
            (RParen, Fun) if matches!(found, Semi | Ident) => "write commas between the parameters",
            (Colon, Invariant) if matches!(before, Forall | Exists) => {
                "an invariant needs a name: `invariant small: ..;`"
            }
            (Observes, _) => "say which events it sees: `spec S observes e1, e2 { .. }`",
            (State, _) if found == Ident => {
                return Some(format!("write `start state {} {{ .. }}`", self.word(0)));
            }
            _ => return None,
        };
        Some(hint.to_string())
    }

    /// A `;` is missing, so there is something that does not belong to the statement.
    fn slip_at_end(&self) -> Option<String> {
        let (before, found) = (self.kind(-1), self.kind(0));
        let words: &str = self.slice(self.tokens[self.start].span);
        let hint = match (self.first(), found) {
            _ if before == IntLit && found == Ident && self.joined(0) => {
                "a number has only the digits 0 to 9"
            }
            _ if before == Nondet && found == StringLit => "write `f\"a {x}\"`",
            (Ident, LBrace) if matches!(words, "elif" | "elseif" | "elsif") => {
                "write `else if (..) { .. }`"
            }
            (Goto, LParen | Comma | With | Colon) => "write `goto S;` or `goto S, payload;`",
            (Assert | Assume, Colon | StringLit | FStringLit | FStringOpen) => {
                "the message comes after a comma: `assert ok, \"text\";`"
            }
            (Send, _) if self.on_same_line() => SEND,
            (Event, LParen | LBrace) => {
                "the type of the payload comes after a colon: `event e: (x: int);`"
            }
            (Event, Comma) if self.pos == self.start + 2 => "declare each event on its own",
            (Event, Comma) => "an event has one payload: `event e: (x: int, ok: bool);`",
            (Var, Comma) => "declare each variable on its own",
            (Type, LParen | LBrace) => "write `type T = (x: int, y: int);`",
            (On, LBrace) if self.kind(-2) == Do => {
                return Some(format!("write `do ({}) {{ .. }}`", self.word(-1)));
            }
            _ => return None,
        };
        Some(hint.to_string())
    }

    fn on_same_line(&self) -> bool {
        self.pos > 0 && !self.is_after_line_end()
    }

    /// `word x ..` or `word { .. }` at the start of a statement, where `word` is not a variable.
    fn slip_in_assignment(&self) -> Option<String> {
        let found = self.kind(0);
        let is_one_word = self.pos == self.start + 1;
        let first = self.slice(self.tokens[self.start].span);
        let variable = self.source(self.start..self.pos);
        let hint = match (first, found) {
            (_, Colon) if self.kind(1) == Eq => return Some(format!("write `{variable} = ..;`")),
            (_, EqEq) => return Some(format!("write `{variable} = ..;` to assign")),
            (_, Comma) => "assign to one variable at a time",
            _ if !is_one_word => return None,
            (_, Colon) => return Some(format!("write `var {first}: ..;` to declare it")),
            ("let" | "val" | "const" | "auto" | "final" | "mut", Ident) => {
                return Some(format!("write `var {} = ..;`", self.word(0)));
            }
            ("for", _) => FOR,
            ("switch" | "match", _) => SWITCH,
            ("try" | "throw" | "catch", _) => NO_EXCEPTIONS,
            ("loop", _) => "write `while (true) { .. }`",
            ("pass", Semi) => "leave it out: `{ }` is an empty block",
            ("delete" | "del", _) => "write `m.remove(key);` or `s.removeAt(index);`",
            ("become" | "transition", Ident) => {
                return Some(format!("write `goto {};`", self.word(0)));
            }
            (_, Bang) => return Some(format!("write `send {first}, {};`", self.word(1))),
            (_, Semi) => return Some(format!("write `{first}();` to call a function")),
            (_, Ident) if matches!(self.kind(1), Eq | Semi) => {
                return Some(format!("write `var {}: {first};`", self.word(0)));
            }
            _ => return None,
        };
        Some(hint.to_string())
    }

    fn slip_in_statement(&self) -> Option<String> {
        let hint = match self.kind(0) {
            Int | Bool | StringKw | Float | Any | Data | Machine | Event
                if self.kind(1) == Ident =>
            {
                let value = match self.kind(2) {
                    Eq => " = ..",
                    _ => "",
                };
                return Some(format!(
                    "write `var {}: {}{value};`",
                    self.word(1),
                    self.word(0)
                ));
            }
            Seq | Set | Map => DECLARE,
            This if self.kind(1) == Dot => {
                return Some(format!("write `{}`, without `this`", self.word(2)));
            }
            Do => "write `while (true) { .. if (done) { break; } }`",
            On | Entry | Exit | Defer | Ignore | State | Start | Hot | Cold | Fun => {
                "this cannot stand inside other code; is a '}' missing above?"
            }
            _ => return None,
        };
        Some(hint.to_string())
    }

    fn slip_in_expression(&self) -> Option<String> {
        let hint = match self.kind(0) {
            Int | Float => {
                return Some(format!("write `x to {}` to convert a number", self.word(0)));
            }
            StringKw => "write `f\"{x}\"` to get the text of a value",
            Seq => "a list is written `[1, 2]`",
            Set => "a set is written `{1, 2}`",
            Map => "a map is written `{key: value}`",
            _ => return None,
        };
        Some(hint.to_string())
    }

    fn slip_in_name(&self) -> Option<String> {
        let (before, found) = (self.kind(-1), self.kind(0));
        let hint = match (self.first(), found) {
            (On, Entry | Exit) => {
                return Some(format!("write `{} {{ .. }}`, without `on`", self.word(0)));
            }
            (On | Entry | Exit, RParen) if before == LParen => "leave out the empty parentheses",
            (Spec, Colon) if before == Observes => "leave out ':'",
            (On | Defer | Ignore, Star) => "write the name of each event",
            (_, State) if before == Goto => {
                return Some(format!("write `goto {};`", self.word(1)));
            }
            // A new declaration behind a missing '}'.
            (Enum, _) => return None,
            (Main, Eq | New) => return Some(format!("leave out {}", found.describe())),
            (_, Int | Bool | StringKw | Float | Any | Data | Machine | Event)
                if self.kind(1) == Ident =>
            {
                return Some(format!("write `{}: {}`", self.word(1), self.word(0)));
            }
            _ => return None,
        };
        Some(hint.to_string())
    }

    /// After `on e`.
    fn slip_in_handler(&self) -> Option<String> {
        let on = self.source(self.start..self.pos);
        Some(match self.kind(0) {
            LBrace | FatArrow | RArrow | Colon => format!("write `{on} do {{ .. }}`"),
            LParen => format!("write `{on} do (x: int) {{ .. }}`"),
            If => NO_GUARDS.to_string(),
            Ident if matches!(self.word(0), "when" | "where") => NO_GUARDS.to_string(),
            Ident if self.kind(1) == Semi => format!("write `{on} do {};`", self.word(0)),
            _ => return None,
        })
    }

    fn slip_in_state(&self) -> Option<String> {
        let hint = match self.kind(0) {
            State | Start | Hot | Cold => "a state cannot contain another one",
            Var => "declare variables in the machine, before its states",
            Fun => "move the function out of the state",
            Default => "name the other events, each with `ignore` or `defer`",
            Ident if self.kind(1).is_assignment() => IN_HANDLER,
            Ident => match self.word(0) {
                "onEntry" | "onentry" | "on_entry" => "write `entry { .. }`",
                "onExit" | "onexit" | "on_exit" => "write `exit { .. }`",
                event if matches!(self.kind(1), Do | Goto | LBrace | LParen) => {
                    return Some(format!("write `on {event} do {{ .. }}`"));
                }
                _ => return None,
            },
            Send | Raise | Goto | Assert | Print | If | While | Return | Receive => IN_HANDLER,
            _ => return None,
        };
        Some(hint.to_string())
    }

    /// In a machine, outside of its states.
    fn slip_in_machine(&self) -> Option<String> {
        let hint = match self.kind(0) {
            Ident if self.kind(1).is_assignment() => IN_FUNCTION,
            Ident => match self.word(0) {
                "function" | "func" | "fn" | "def" | "void" => FUNCTION,
                "initial" | "init" if self.kind(1) == State => {
                    return Some(format!("write `start state {} {{ .. }}`", self.word(2)));
                }
                word @ ("private" | "public" | "static") => {
                    return Some(format!("leave out `{word}`"));
                }
                "const" => "write constants outside of machines",
                "let" | "val" => return Some(format!("write `var {}: ..;`", self.word(1))),
                name if self.kind(1) == LBrace => {
                    return Some(format!("write `state {name} {{ .. }}`"));
                }
                name if self.kind(1) == Colon => return Some(format!("write `var {name}: ..;`")),
                _ => return None,
            },
            Event | Enum | Type | EventSet => "write this outside of machines",
            Int | Bool | StringKw | Float | Any | Data | Machine if self.kind(1) == Ident => {
                match self.kind(2) {
                    LParen => FUNCTION,
                    _ => return Some(format!("write `var {}: {};`", self.word(1), self.word(0))),
                }
            }
            Seq | Set | Map => DECLARE,
            Send | Raise | Goto | Assert | Print | If | While | Return | Receive => IN_FUNCTION,
            _ => return None,
        };
        Some(hint.to_string())
    }

    /// Outside of everything.
    fn slip_at_top(&self) -> Option<String> {
        let hint = match self.kind(0) {
            Ident => match self.word(0) {
                "struct" | "record" => "write `type T = (x: int, y: int);`",
                "class" | "actor" | "process" => "write `machine M { .. }`",
                "monitor" => "write `spec S observes e1, e2 { .. }`",
                "import" | "include" | "using" | "from" => NO_IMPORTS,
                "function" | "func" | "fn" | "def" | "void" => FUNCTION,
                word @ ("static" | "public" | "private") => {
                    return Some(format!("leave out `{word}`"));
                }
                "let" | "val" | "final" => "write `const n = 3;`",
                _ => return None,
            },
            Var => "a variable belongs to a machine; for a fixed value, write `const n = 3;`",
            Int | Bool | StringKw | Float | Any | Data => FUNCTION,
            Start | State | On | Entry | Exit | Defer | Ignore => {
                "this belongs in a machine; is there a '}' too many above?"
            }
            RBrace => "there is one '}' too many above",
            _ => return None,
        };
        Some(hint.to_string())
    }

    /// How P writes a type such as `List<int>`, whose name is the token at `start`.
    pub(super) fn type_in_p(&self, start: usize) -> String {
        let (mut text, mut depth) = (String::new(), 0);
        let has_brackets = matches!(self.tokens[start + 1].kind, LBrack | Lt);
        for token in self.tokens[start..].iter().filter(|_| has_brackets) {
            match token.kind {
                LBrack | Lt => {
                    text.push('[');
                    depth += 1;
                }
                RBrack | Gt => {
                    text.push(']');
                    depth -= 1;
                    if depth == 0 {
                        return text;
                    }
                }
                Comma => text.push_str(", "),
                Colon => text.push_str(": "),
                Semi | LBrace | Eof => break,
                _ => {
                    let word = self.slice(token.span);
                    text.push_str(foreign_type(word).unwrap_or(word));
                }
            }
        }
        let name = self.slice(self.tokens[start].span);
        format!("{}[..]", foreign_type(name).unwrap_or(name))
    }
}

const NO_GUARDS: &str = "a handler has no condition of its own; put an `if` into its body";

/// The type of P for a generic type of another language.
pub(super) fn foreign_type(name: &str) -> Option<&'static str> {
    Some(match name {
        "list" | "List" | "array" | "Array" | "vector" | "Vector" | "Vec" | "Seq" | "sequence" => {
            "seq"
        }
        "Set" | "HashSet" => "set",
        "Map" | "dict" | "Dict" | "Dictionary" | "HashMap" => "map",
        "Option" | "Optional" | "optional" | "Maybe" => "option",
        _ => return None,
    })
}
