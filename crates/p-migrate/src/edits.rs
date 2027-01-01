//! Changes to the text of a file. What is not changed stays as it is, with its comments.

use p_span::Span;
use p_syntax::{LexOutput, Token, TokenKind, lex};

/// What stands in front of what at the same place of the text.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Order {
    /// Closes something that ends here.
    After,
    /// Opens something that starts here.
    Before,
    /// Replaces the text from here on.
    Replaced,
}

struct Edit {
    start: usize,
    end: usize,
    order: Order,
    text: String,
}

pub struct Edits<'a> {
    pub text: &'a str,
    lexed: LexOutput,
    edits: Vec<Edit>,
    /// What is gone, so that changes in there do not matter.
    removed: Vec<(usize, usize)>,
}

impl<'a> Edits<'a> {
    pub fn new(text: &'a str, lexed: LexOutput) -> Self {
        Self {
            text,
            lexed,
            edits: Vec::new(),
            removed: Vec::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.edits.is_empty()
    }

    pub fn slice(&self, span: Span) -> &'a str {
        &self.text[span.start as usize..span.end as usize]
    }

    /// The number of tokens that start before this place.
    fn before(&self, at: u32) -> usize {
        let tokens = &self.lexed.tokens;
        tokens.partition_point(|t| t.span.start < at)
    }

    /// The tokens that start in this part.
    pub fn tokens_in(&self, start: u32, end: u32) -> &[Token] {
        &self.lexed.tokens[self.before(start)..self.before(end)]
    }

    /// The first token of this kind from `start` on.
    pub fn next_token_of(&self, start: u32, kind: TokenKind) -> Option<Token> {
        let mut tokens = self.lexed.tokens[self.before(start)..].iter();
        tokens.find(|t| t.kind == kind).copied()
    }

    /// The first token at or after `start`.
    pub fn next_token(&self, start: u32) -> Option<Token> {
        self.lexed.tokens.get(self.before(start)).copied()
    }

    /// The last token that starts before `end`.
    pub fn token_before(&self, end: u32) -> Option<Token> {
        let number = self.before(end).checked_sub(1)?;
        Some(self.lexed.tokens[number])
    }

    /// The part with the brackets that it opens or closes. The place of `(a) + b` in the syntax
    /// tree goes from `a` to `b`.
    pub fn balanced(&self, span: Span) -> Span {
        use TokenKind::*;
        let step = |kind| match kind {
            LParen | LBrack | LBrace => 1,
            RParen | RBrack | RBrace => -1,
            _ => 0,
        };
        let tokens = &self.lexed.tokens;
        let (first, last) = (self.before(span.start), self.before(span.end));
        let (mut open, mut missing) = (0, 0);
        for token in &tokens[first..last] {
            open += step(token.kind);
            if open < 0 {
                missing += 1;
                open = 0;
            }
        }
        let mut out = span;
        // Those are right in front.
        if missing > 0 {
            out.start = tokens[first - missing].span.start;
        }
        for token in &tokens[last..] {
            if open == 0 {
                break;
            }
            open += step(token.kind);
            out.end = token.span.end;
        }
        out
    }

    /// This place with the parentheses around it. `is_group` tells from the token in front of a
    /// parenthesis whether it only groups.
    pub fn grouped(&self, mut span: Span, is_group: impl Fn(TokenKind) -> bool) -> Span {
        while let (Some(open), Some(close)) =
            (self.token_before(span.start), self.next_token(span.end))
        {
            let before = self.token_before(open.span.start);
            if (open.kind, close.kind) != (TokenKind::LParen, TokenKind::RParen)
                || !before.is_some_and(|t| is_group(t.kind))
            {
                break;
            }
            span = open.span.merge(close.span);
        }
        span
    }

    /// The comments that start in this part.
    pub fn comments_in(&self, start: u32, end: u32) -> impl Iterator<Item = &'a str> + '_ {
        let comments = self.lexed.trivia.in_range(start, end);
        comments.iter().map(|c| self.slice(c.span))
    }

    fn push(&mut self, start: u32, end: u32, order: Order, text: String) {
        let (start, end) = (start as usize, end as usize);
        let is_gone = |(from, to): &(usize, usize)| match order {
            Order::After => *from < start && end <= *to,
            Order::Before => *from <= start && end < *to,
            Order::Replaced => *from <= start && end <= *to,
        };
        if !self.removed.iter().any(is_gone) {
            // Of those with the same place and order, the first one comes first.
            let number = match order {
                Order::Before => 0,
                Order::Replaced | Order::After => self.edits.len(),
            };
            let edit = Edit {
                start,
                end,
                order,
                text,
            };
            self.edits.insert(number, edit);
        }
    }

    /// Replaces this part. The comments in it move behind the new text.
    pub fn replace(&mut self, start: u32, end: u32, text: &str) {
        let mut text = text.to_string();
        let is_space = |c: Option<char>| c.is_none_or(char::is_whitespace);
        if text.is_empty() && !is_space(self.text[..start as usize].chars().next_back()) {
            // Comments keep a distance to what stands in front.
            text.extend(self.comments_in(start, end).next().map(|_| ' '));
        }
        self.comments_in(start, end)
            .for_each(|c| add_comment(&mut text, c));
        let next = self.text[end as usize..].chars().next();
        if text.ends_with("*/") && next.is_some_and(|c| !c.is_whitespace() && !";),".contains(c)) {
            text.push(' ');
        }
        self.push(start, end, Order::Replaced, text);
    }

    /// Replaces this part, and ignores later changes in it.
    pub fn replace_for_good(&mut self, start: u32, end: u32, text: &str) {
        self.replace(start, end, text);
        self.removed.push((start as usize, end as usize));
    }

    /// Replaces this part, with its comments.
    pub fn replace_all(&mut self, span: Span, text: String) {
        self.push(span.start, span.end, Order::Replaced, text);
    }

    /// Removes this part, and its line if nothing else is on it. Later changes in it are ignored.
    pub fn remove_line(&mut self, span: Span) {
        let (start, end) = (span.start as usize, span.end as usize);
        let is_space = |c: char| c == ' ' || c == '\t';
        let before = self.text[..start].trim_end_matches(is_space);
        let after = self.text[end..].trim_start_matches(is_space);
        let line_end = after
            .strip_prefix("\r\n")
            .or_else(|| after.strip_prefix('\n'));
        match line_end {
            Some(rest) if before.ends_with('\n') => {
                let end = self.text.len() - rest.len();
                self.replace(before.len() as u32, end as u32, "");
            }
            // Only one of the spaces around it stays.
            _ if self.text[..start].ends_with([' ', '\t', '\n']) => {
                let end = self.text.len() - after.len();
                self.replace(span.start, end as u32, "");
            }
            _ => self.replace(span.start, span.end, ""),
        }
        self.removed.push((start, end));
    }

    /// Puts something in front of what starts here. What was put there before is a part of that.
    pub fn insert_before(&mut self, at: u32, text: &str) {
        self.push(at, at, Order::Before, text.to_string());
    }

    /// Puts something behind what ends here, and behind what was put there before.
    pub fn insert_after(&mut self, at: u32, text: &str) {
        self.push(at, at, Order::After, text.to_string());
    }

    /// The new text of this part, whose changes are then gone.
    pub fn take(&mut self, span: Span) -> String {
        let (start, end) = (span.start as usize, span.end as usize);
        let is_inside = |edit: &Edit| match edit.order {
            // At the start, this belongs to something in front.
            Order::After => start < edit.start && edit.start <= end,
            Order::Before => start <= edit.start && edit.start < end,
            Order::Replaced => start <= edit.start && edit.end <= end,
        };
        let (inside, rest) = std::mem::take(&mut self.edits)
            .into_iter()
            .partition(is_inside);
        self.edits = rest;
        rendered(self.text, start, end, inside)
    }

    pub fn finish(self) -> String {
        rendered(self.text, 0, self.text.len(), self.edits)
    }
}

fn rendered(source: &str, start: usize, end: usize, mut edits: Vec<Edit>) -> String {
    edits.sort_by_key(|edit| (edit.start, edit.order));
    let mut out = String::new();
    let mut at = start;
    for edit in edits {
        debug_assert!(at <= edit.start, "two changes of the same text");
        out += &source[at..edit.start];
        out += &edit.text;
        at = edit.end;
    }
    out += &source[at..end];
    out
}

/// Adds a comment that stood somewhere else.
pub fn add_comment(text: &mut String, comment: &str) {
    if !text.is_empty() && !text.ends_with(['\n', ' ']) {
        text.push(' ');
    }
    text.push_str(comment);
    if comment.starts_with("//") {
        text.push('\n');
    }
}

/// The text without line ends and comments, for a value in an f-string.
pub fn on_one_line(text: &str) -> String {
    let lexed = lex(p_span::FileId(0), text);
    let mut out = String::new();
    let mut at = 0;
    for token in lexed.tokens.iter().filter(|t| t.kind != TokenKind::Eof) {
        let start = token.span.start as usize;
        let between = &text[at.min(start)..start];
        let has_comment = !lexed
            .trivia
            .in_range(at as u32, token.span.start)
            .is_empty();
        match has_comment || between.contains('\n') {
            true => out.push(' '),
            false => out += between,
        }
        at = token.span.end as usize;
        out += &text[start..at];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use p_span::FileId;

    fn edits(text: &str) -> Edits<'_> {
        Edits::new(text, p_syntax::lex(FileId(0), text))
    }

    /// The place of `part`, which is there once.
    fn place(text: &str, part: &str) -> Span {
        assert_eq!(text.matches(part).count(), 1, "{part}");
        let start = text.find(part).unwrap() as u32;
        Span::new(FileId(0), start, start + part.len() as u32)
    }

    #[test]
    fn what_is_put_at_the_same_place_has_an_order() {
        let text = "a b";
        let mut e = edits(text);
        // `b` gets a pair of parentheses, then another one around it.
        for (open, close) in [("(", ")"), ("[", "]")] {
            e.insert_before(2, open);
            e.insert_after(3, close);
        }
        e.replace(2, 3, "c");
        assert_eq!(e.finish(), "a [(c)]");
        // What closes `a` stands in front of what opens `b`.
        let mut e = edits("ab");
        e.insert_before(1, "<");
        e.insert_after(1, ">");
        assert_eq!(e.finish(), "a><b");
    }

    #[test]
    fn a_part_is_taken_with_what_belongs_to_it() {
        let mut e = edits("abc");
        for at in [1, 2] {
            e.insert_after(at, ")");
            e.insert_before(at, "(");
        }
        e.replace(1, 2, "x");
        let part = Span::new(FileId(0), 1, 2);
        assert_eq!(e.take(part), "(x)");
        e.replace_all(part, "y".to_string());
        assert_eq!(e.finish(), "a)y(c");
    }

    #[test]
    fn comments_stay_when_their_place_changes() {
        for (text, old, new, expected) in [
            (
                "f(a /* one */ , b);",
                "a /* one */ ,",
                "c",
                "f(c /* one */ b);",
            ),
            ("f(a /* one */);", "a /* one */", "c", "f(c /* one */);"),
            ("f(a /* one */x);", "a /* one */", "c", "f(c /* one */ x);"),
            ("f /* one */(a);", " /* one */", "", "f /* one */ (a);"),
            ("f(a, // one\n b);", "a, // one\n b", "c", "f(c // one\n);"),
        ] {
            let mut e = edits(text);
            let at = place(text, old);
            e.replace(at.start, at.end, new);
            assert_eq!(e.finish(), expected, "{text}");
        }
    }

    #[test]
    fn a_removed_part_takes_its_line_or_one_space() {
        for (text, part, expected) in [
            ("a;\n  b;\n  c;", "b;", "a;\n  c;"),
            ("a;\r\n  b;\r\n  c;", "b;", "a;\r\n  c;"),
            ("a;\n  b;", "b;", "a;\n  "),
            ("b;\nc;", "b;", "\nc;"),
            ("a; b; c;", "b;", "a; c;"),
            ("a;\n b; c;", "b;", "a;\n c;"),
            ("a; b;\nc;", "b;", "a; \nc;"),
            ("{b; c;", "b;", "{ c;"),
        ] {
            let mut e = edits(text);
            let at = place(text, part);
            e.remove_line(at);
            // Nobody sees this any more.
            e.replace(at.start, at.start + 1, "x");
            assert_eq!(e.finish(), expected, "{text:?}");
        }
    }

    #[test]
    fn places_have_all_their_brackets() {
        for (text, part, expected) in [
            ("x = (a) + b;", "a) + b", "(a) + b"),
            ("x = ((a) + b) * c;", "a) + b) * c", "((a) + b) * c"),
            ("x = a + (b[c]);", "a + (b", "a + (b[c])"),
            ("x = (a) + (b);", "a) + (b", "(a) + (b)"),
            ("x = a;", "a", "a"),
        ] {
            let e = edits(text);
            assert_eq!(e.slice(e.balanced(place(text, part))), expected);
        }
    }

    #[test]
    fn parentheses_that_only_group_belong_to_a_place() {
        let is_group = |kind| matches!(kind, TokenKind::Eq | TokenKind::LParen);
        for (text, expected) in [
            ("x = ((a));", "((a))"),
            ("x = f((a));", "(a)"),
            ("x = f(a);", "a"),
            ("x = (a, b);", "a"),
        ] {
            let e = edits(text);
            assert_eq!(e.slice(e.grouped(place(text, "a"), is_group)), expected);
        }
    }

    #[test]
    fn text_on_one_line_has_no_comments() {
        assert_eq!(on_one_line("a +\n   b"), "a + b");
        assert_eq!(on_one_line("a /* one */ + b"), "a + b");
        assert_eq!(on_one_line("a  +  b"), "a  +  b");
    }
}
