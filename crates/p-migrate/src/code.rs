//! Statements and expressions.

use p_sema::SymbolRef;
use p_sema::hir::VarRole;
use p_sema::ty::PType;
use p_span::Span;
use p_syntax::ast::{
    AnonHandler, BinOp, EventRef, Expr, ForOver, FunBody, Ident, InBinder, LValue, LoopInvariant,
    QuantBinder, RecvCase, Stmt, TypeExpr, UnaryOp, VarDecl,
};
use p_syntax::{Token, TokenKind};

use crate::Migrator;
use crate::edits::{add_comment, on_one_line};
use crate::loops::LoopVar;

impl Migrator<'_> {
    pub(crate) fn body(&mut self, body: &FunBody) {
        for decl in &body.vars {
            self.var_decl(decl);
        }
        for stmt in &body.stmts {
            self.stmt(stmt);
        }
    }

    pub(crate) fn handler(&mut self, handler: &AnonHandler) {
        if let Some(ty) = handler.param.as_ref().and_then(|p| p.ty.as_ref()) {
            self.type_expr(ty);
        }
        self.body(&handler.body);
    }

    pub(crate) fn var_decl(&mut self, decl: &VarDecl) {
        if let Some(ty) = &decl.ty {
            self.type_expr(ty);
        }
        if let Some(init) = &decl.init {
            self.expr(init);
        }
    }

    fn stmt(&mut self, stmt: &Stmt) {
        match stmt {
            Stmt::Block(stmts, _) => stmts.iter().for_each(|s| self.stmt(s)),
            Stmt::Var(decl) => self.var_decl(decl),
            Stmt::Define(d) => self.expr(&d.value),
            Stmt::Assert { cond, msg, .. } | Stmt::Assume { cond, msg, .. } => {
                self.expr(cond);
                msg.iter().for_each(|m| self.expr(m));
            }
            Stmt::Print { msg, .. } => self.expr(msg),
            Stmt::Return { value, .. } => value.iter().for_each(|v| self.expr(v)),
            Stmt::Break(_) | Stmt::Continue(_) | Stmt::Empty(_) | Stmt::Error(_) => {}
            Stmt::Assign { lhs, rhs, .. } | Stmt::OpAssign { lhs, rhs, .. } => {
                self.lvalue(lhs);
                self.expr(rhs);
            }
            Stmt::Insert {
                lhs,
                index,
                value,
                span,
            } => {
                self.lvalue(lhs);
                self.expr(index);
                self.expr(value);
                self.insert(lhs, index, value, *span);
            }
            Stmt::Add { lhs, value, span } => {
                self.lvalue(lhs);
                self.expr(value);
                if let Some(PType::Set(_)) = self.type_of(lhs.span()) {
                    self.method(lhs, "add", value, *span);
                }
            }
            Stmt::Remove { lhs, key, span } => {
                self.lvalue(lhs);
                self.expr(key);
                match self.type_of(lhs.span()) {
                    Some(PType::Seq(_)) => self.method(lhs, "removeAt", key, *span),
                    Some(PType::Set(_) | PType::Map(..)) => {
                        self.method(lhs, "remove", key, *span);
                    }
                    _ => {}
                }
            }
            Stmt::MethodCall { base, args, .. } => {
                self.lvalue(base);
                args.iter().for_each(|a| self.expr(a));
            }
            Stmt::While {
                cond,
                invariants,
                done_with,
                decreasing,
                body,
                ..
            } => {
                self.expr(cond);
                self.loop_invariants(invariants);
                done_with
                    .iter()
                    .chain(decreasing)
                    .for_each(|e| self.expr(e));
                self.stmt(body);
            }
            Stmt::Foreach {
                collection,
                invariants,
                body,
                span,
                ..
            } => {
                let var = self.loop_vars.remove(span);
                // First, as other changes take the name with them.
                if let Some(LoopVar::Renamed { name, uses }) = &var {
                    for used in uses {
                        self.edits.replace(used.start, used.end, name);
                    }
                }
                self.collection(collection);
                self.loop_invariants(invariants);
                self.stmt(body);
                if let Some(var) = var {
                    self.foreach(stmt, var);
                }
            }
            Stmt::For {
                over,
                invariants,
                body,
                ..
            } => {
                self.for_over(over);
                self.loop_invariants(invariants);
                self.stmt(body);
            }
            Stmt::If {
                cond: value,
                then_branch,
                else_branch,
                ..
            }
            | Stmt::IfVar {
                value,
                then_branch,
                else_branch,
                ..
            } => {
                self.expr(value);
                self.stmt(then_branch);
                else_branch.iter().for_each(|s| self.stmt(s));
            }
            Stmt::Switch {
                value,
                cases,
                default,
                ..
            } => {
                self.expr(value);
                for case in cases {
                    case.values.iter().for_each(|v| self.expr(v));
                    self.stmt(&case.body);
                }
                default.iter().for_each(|s| self.stmt(s));
            }
            Stmt::Ctor {
                interface, args, ..
            } => self.new_machine(interface, args),
            Stmt::FunCall { args, .. } => args.iter().for_each(|a| self.expr(a)),
            Stmt::Goto { args, .. } => {
                args.iter().for_each(|a| self.expr(a));
                self.pack(args);
            }
            Stmt::Raise { event, args, .. } | Stmt::Announce { event, args, .. } => {
                self.message(event, args);
            }
            Stmt::Send {
                target,
                event,
                args,
                ..
            } => {
                self.expr(target);
                self.message(event, args);
            }
            Stmt::Receive { cases, .. } => cases.iter().for_each(|c| self.receive_case(c)),
        }
    }

    fn receive_case(&mut self, case: &RecvCase) {
        case.events.iter().for_each(|e| self.event_ref(e));
        let end = case.events.last().map_or(case.span.start, |e| e.span().end);
        // The colon is not needed any more.
        let next = self.edits.next_token(end);
        if let Some(colon) = next.filter(|t| t.kind == TokenKind::Colon) {
            self.edits.replace(end, colon.span.end, "");
        }
        self.handler(&case.handler);
    }

    pub(crate) fn event_ref(&mut self, event: &EventRef) {
        if let EventRef::Null(span) = event
            && self.edits.slice(*span) == "null"
        {
            self.edits.replace(span.start, span.end, "idle");
        }
    }

    /// `event, args` in `send`, `raise` and `announce`.
    fn message(&mut self, event: &Expr, args: &[Expr]) {
        self.expr(event);
        let is_empty = match self.symbol_of(event.span()) {
            Some(SymbolRef::Event(id)) => self.program.events[id.0 as usize].payload == PType::Null,
            _ => false,
        };
        if let [Expr::Null(null)] = args
            && is_empty
        {
            self.edits.replace(self.outside(event).end, null.end, "");
            return;
        }
        args.iter().for_each(|a| self.expr(a));
        self.pack(args);
    }

    fn new_machine(&mut self, name: &Ident, args: &[Expr]) {
        args.iter().for_each(|a| self.expr(a));
        let machine = match self.symbol_of(name.span) {
            Some(SymbolRef::Interface(id)) => {
                self.program.interfaces[id.0 as usize].implicit_machine
            }
            Some(SymbolRef::Machine(id)) => Some(id),
            _ => None,
        };
        match machine {
            Some(m) if !self.program.machines[m.0 as usize].params.is_empty() => {}
            Some(m) => self.created(m, args),
            _ => self.pack(args),
        }
    }

    /// A payload is one value.
    pub(crate) fn pack(&mut self, args: &[Expr]) {
        if let [first, .., last] = args {
            let (start, end) = (self.outside(first).start, self.outside(last).end);
            self.edits.insert_before(start, "(");
            self.edits.insert_after(end, ")");
        }
    }

    /// The place of an expression. That of `(a) + b` in the syntax tree has only one parenthesis.
    pub(crate) fn place(&self, e: &Expr) -> Span {
        self.edits.balanced(e.span())
    }

    /// The place of an argument with the parentheses around it, which it does not know.
    pub(crate) fn outside(&self, e: &Expr) -> Span {
        // In `new M(x)` and `send(m, e, x)`, they belong to what is in front.
        self.edits.grouped(self.place(e), |before| {
            use TokenKind::*;
            matches!(before, Comma | LParen | Eq | Raise | Announce)
        })
    }

    fn lvalue(&mut self, lvalue: &LValue) {
        match lvalue {
            LValue::Var(_) => {}
            LValue::NamedField(base, ..) => self.lvalue(base),
            LValue::TupleIndex(base, 0, span) => {
                self.lvalue(base);
                self.only_field(base.span(), *span);
            }
            LValue::TupleIndex(base, ..) => self.lvalue(base),
            LValue::Index(base, index, _) => {
                self.lvalue(base);
                self.expr(index);
            }
        }
    }

    /// `x.0` where `x` is an unnamed tuple with one field: that is just the field now.
    fn only_field(&mut self, base: Span, whole: Span) {
        if let Some(PType::Tuple(fields)) = self.type_of(base)
            && fields.len() == 1
        {
            let dot = self
                .edits
                .token_before(whole.end)
                .and_then(|index| self.edits.token_before(index.span.start));
            let dot = dot.expect("a dot in front of the index");
            self.edits.replace(dot.span.start, whole.end, "");
        }
    }

    /// `lhs += (index, value);`
    fn insert(&mut self, lhs: &LValue, index: &Expr, value: &Expr, span: Span) {
        let start = lhs.span().end;
        let (index_place, value_place) = (self.place(index), self.place(value));
        let method = match self.type_of(lhs.span()) {
            Some(PType::Seq(_)) if is_size_of(index, lhs) && !self.may_change(lhs, value) => {
                self.edits.take(index_place);
                self.edits.replace(start, value_place.start, ".append(");
                self.edits.replace(value_place.end, span.end, ");");
                return;
            }
            Some(PType::Seq(_)) => ".insert(",
            Some(PType::Map(..)) => ".insertNew(",
            _ => return,
        };
        self.edits.replace(start, index_place.start, method);
        self.edits.replace(index_place.end, value_place.start, ", ");
        self.edits.replace(value_place.end, span.end, ");");
    }

    /// `lhs += (value);` or `lhs -= (value);`
    fn method(&mut self, lhs: &LValue, name: &str, value: &Expr, span: Span) {
        let (start, value) = (lhs.span().end, self.place(value));
        self.edits.replace(start, value.start, &format!(".{name}("));
        self.edits.replace(value.end, span.end, ");");
    }

    /// Whether a function that `value` calls can change a field of the machine that `lhs` names.
    fn may_change(&self, lhs: &LValue, value: &Expr) -> bool {
        let is_field = |t: &Token| match self.symbol_of(t.span) {
            Some(SymbolRef::Var(id)) => self.program.vars[id.0 as usize].role == VarRole::Field,
            _ => false,
        };
        let is_function = |t: &Token| matches!(self.symbol_of(t.span), Some(SymbolRef::Fun(_)));
        let (lhs, value) = (lhs.span(), self.place(value));
        let tokens = |span: Span| self.edits.tokens_in(span.start, span.end).iter();
        tokens(lhs).any(is_field) && tokens(value).any(is_function)
    }

    fn loop_invariants(&mut self, invariants: &[LoopInvariant]) {
        invariants.iter().for_each(|i| self.expr(&i.body));
    }

    /// `foreach (x in c) body`, which now declares its variable.
    fn foreach(&mut self, stmt: &Stmt, var: LoopVar) {
        let Stmt::Foreach {
            item, body, span, ..
        } = stmt
        else {
            return;
        };
        let word = span.start + "foreach".len() as u32;
        self.edits.replace(span.start, word, "for");
        match var {
            LoopVar::Same | LoopVar::Renamed { .. } => {}
            LoopVar::Copied(name) => {
                self.edits.replace(item.span.start, item.span.end, &name);
                let copy = format!("{} = {name};", item.as_str());
                match &**body {
                    Stmt::Block(stmts, block) => match stmts.first().map(|s| s.span().start) {
                        Some(first) => {
                            let space = self.space_before(block.start + 1, first);
                            self.edits.insert_before(first, &format!("{copy}{space}"));
                        }
                        None => self
                            .edits
                            .insert_after(block.start + 1, &format!(" {copy} ")),
                    },
                    other => {
                        self.edits
                            .insert_before(other.span().start, &format!("{{ {copy} "));
                        self.edits.insert_after(other.span().end, " }");
                    }
                }
            }
        }
    }

    /// What separates two statements that stand like the one at `at`, in the block from `start` on.
    pub(crate) fn space_before(&self, start: u32, at: u32) -> &str {
        let text = &self.edits.text[start as usize..at as usize];
        let line = text.rfind('\n').map_or(" ", |n| &text[n..]);
        if line.trim().is_empty() { line } else { " " }
    }

    pub(crate) fn type_expr(&mut self, ty: &TypeExpr) {
        match ty {
            TypeExpr::Seq(t, _) | TypeExpr::Set(t, _) | TypeExpr::Option(t, _) => {
                self.type_expr(t);
            }
            TypeExpr::Map(k, v, _) => {
                self.type_expr(k);
                self.type_expr(v);
            }
            TypeExpr::Tuple(fields, span) => {
                fields.iter().for_each(|t| self.type_expr(t));
                if let [only] = &fields[..] {
                    let only = only.span();
                    self.edits.replace(span.start, only.start, "");
                    self.edits.replace(only.end, span.end, "");
                }
            }
            TypeExpr::NamedTuple(fields, _) => {
                fields.iter().for_each(|(_, t)| self.type_expr(t));
            }
            _ => {}
        }
    }

    fn for_over(&mut self, over: &ForOver) {
        match over {
            ForOver::Collection(c) => self.collection(c),
            ForOver::Range(lo, hi) => {
                self.expr(lo);
                self.expr(hi);
            }
        }
    }

    fn in_binder(&mut self, binder: &InBinder) {
        self.for_over(&binder.over);
    }

    /// An expression that is only looked at, so that a set is as good as a sequence.
    fn collection(&mut self, e: &Expr) {
        match e {
            Expr::Keys(map, span) => {
                self.expr(map);
                self.word_to_method(map, *span, "keys");
            }
            _ => self.expr(e),
        }
    }

    /// `keys(m)` to `m`, where a map stands for its keys.
    fn unwrap_keys(&mut self, map: &Expr, whole: Span) {
        self.expr(map);
        let inner = self.place(map);
        let (open, close) = if is_primary(map) {
            ("", "")
        } else {
            ("(", ")")
        };
        self.edits.replace(whole.start, inner.start, open);
        self.edits.replace(inner.end, whole.end, close);
    }

    /// `word(c)` to `c.method()`.
    fn word_to_method(&mut self, c: &Expr, whole: Span, method: &str) {
        let inner = self.place(c);
        let (open, close) = if is_primary(c) { ("", "") } else { ("(", ")") };
        self.edits.replace(whole.start, inner.start, open);
        let end = format!("{close}.{method}()");
        self.edits.replace(inner.end, whole.end, &end);
    }

    /// Puts parentheses around `e` if the source has none and `next` follows.
    fn parenthesize_before(&mut self, e: &Expr, next: &[TokenKind]) {
        let span = self.place(e);
        let follows = self.edits.next_token(span.end);
        if follows.is_some_and(|t| next.contains(&t.kind)) {
            self.edits.insert_before(span.start, "(");
            self.edits.insert_after(span.end, ")");
        }
    }

    pub(crate) fn expr(&mut self, e: &Expr) {
        match e {
            Expr::Ident(_)
            | Expr::Bool(..)
            | Expr::Int(..)
            | Expr::Float(..)
            | Expr::String(..)
            | Expr::This(_)
            | Expr::Halt(_)
            | Expr::Nondet(_)
            | Expr::FairNondet(_)
            | Expr::Error(_) => {}
            Expr::Null(span) => self.note(
                *span,
                "P 4 has no `null`",
                "give the variable the type `option[T]`, and write `none`",
            ),
            Expr::Format {
                args,
                is_fstring,
                span,
                ..
            } => {
                if *is_fstring {
                    args.iter().for_each(|a| self.expr(a));
                } else {
                    args.iter().for_each(|a| self.collection(a));
                    self.format(args, *span);
                }
            }
            Expr::If {
                cond, then, other, ..
            } => [cond, then, other].into_iter().for_each(|e| self.expr(e)),
            Expr::With { base, fields, .. } => {
                self.expr(base);
                fields.iter().for_each(|(_, v)| self.expr(v));
            }
            Expr::Tuple(values, span) => {
                values.iter().for_each(|v| self.expr(v));
                if let [only] = &values[..] {
                    let only_place = self.place(only);
                    let is_alone =
                        is_primary(only) || matches!(only, Expr::Int(..) | Expr::Float(..));
                    let (open, close) = if is_alone { ("", "") } else { ("(", ")") };
                    self.edits.replace(span.start, only_place.start, open);
                    self.edits.replace(only_place.end, span.end, close);
                }
            }
            Expr::NamedTuple(fields, _) => fields.iter().for_each(|(_, v)| self.expr(v)),
            Expr::Seq(values, _) | Expr::Set(values, _) => {
                values.iter().for_each(|v| self.expr(v));
            }
            Expr::Map(entries, _) => {
                for (key, value) in entries {
                    self.expr(key);
                    self.expr(value);
                }
            }
            Expr::FieldAccess { base, .. } => self.expr(base),
            Expr::MethodCall { base, args, .. } => {
                self.expr(base);
                args.iter().for_each(|a| self.expr(a));
            }
            Expr::TupleAccess { base, index, span } => {
                self.expr(base);
                if *index == 0 {
                    self.only_field(base.span(), *span);
                }
            }
            Expr::Index { base, index, .. } => {
                self.collection(base);
                self.expr(index);
            }
            Expr::Keys(map, span) => {
                self.expr(map);
                self.note(
                    *span,
                    "`keys(m)` is a sequence, and `m.keys()` is a set",
                    "use a set here, or add the keys to a sequence in a loop",
                );
            }
            Expr::Values(map, span) => {
                self.expr(map);
                self.word_to_method(map, *span, "values");
            }
            Expr::Sizeof(c, span) => {
                let c = match &**c {
                    Expr::Keys(map, _) => map,
                    _ => c,
                };
                self.expr(c);
                self.word_to_method(c, *span, "size");
            }
            Expr::Default(ty, _) => self.type_expr(ty),
            Expr::New {
                interface, args, ..
            } => self.new_machine(interface, args),
            Expr::Call { args, .. } => args.iter().for_each(|a| self.expr(a)),
            Expr::Unary { expr, .. } => self.expr(expr),
            Expr::Binary { op, lhs, rhs, .. } => self.binary(*op, lhs, rhs),
            Expr::Cast { expr, ty, .. } => {
                self.expr(expr);
                self.type_expr(ty);
                // `a + b to float` is going to be `a + (b to float)`.
                if matches!(**expr, Expr::Binary { .. }) {
                    self.parenthesize_before(expr, &[TokenKind::As, TokenKind::To]);
                }
            }
            Expr::Choose { arg, span } => {
                if let Some(arg) = arg {
                    self.collection(arg);
                    if self.type_of(arg.span()) == Some(&PType::Int) {
                        self.number_choices.push(*span);
                    }
                }
            }
            Expr::Is { expr, .. } => self.expr(expr),
            Expr::Targets {
                expr: a, target: b, ..
            }
            | Expr::SentBy {
                expr: a, sender: b, ..
            } => {
                self.expr(a);
                self.expr(b);
            }
            Expr::Inflight(e, _) | Expr::Sent(e, _) | Expr::Received(e, _) | Expr::Unsent(e, _) => {
                self.expr(e);
            }
            Expr::StateOf(m, span) => {
                self.expr(m);
                self.note(
                    *span,
                    "P 4 has no `stateOf`",
                    "write `m is State` for each state that this is about",
                );
            }
            Expr::NewSends { binder, body, span } => {
                self.expr(body);
                self.new_sends(binder.span, *span);
            }
            Expr::Quant { binders, body, .. } => {
                for binder in binders {
                    match binder {
                        QuantBinder::Typed(p) => self.type_expr(&p.ty),
                        QuantBinder::In(b) => self.in_binder(b),
                    }
                }
                self.expr(body);
            }
            Expr::Build {
                element,
                binder,
                cond,
                ..
            } => {
                self.expr(element);
                self.in_binder(binder);
                cond.iter().for_each(|c| self.expr(c));
            }
        }
    }

    fn binary(&mut self, op: BinOp, lhs: &Expr, rhs: &Expr) {
        self.expr(lhs);
        match (op, rhs) {
            (BinOp::In, Expr::Keys(map, keys)) => self.unwrap_keys(map, *keys),
            _ => self.expr(rhs),
        }
        match op {
            BinOp::Precedes => {
                let sign = self
                    .edits
                    .next_token_of(lhs.span().end, TokenKind::Precedes);
                if let Some(sign) = sign {
                    self.edits.replace(sign.span.start, sign.span.end, "before");
                }
            }
            // `a ==> b ==> c` is going to be `a ==> (b ==> c)`.
            BinOp::Implies
                if matches!(
                    lhs,
                    Expr::Binary {
                        op: BinOp::Implies,
                        ..
                    }
                ) =>
            {
                self.parenthesize_before(lhs, &[TokenKind::Implies]);
            }
            _ => {}
        }
    }

    /// `new_sends e => P` to `forall new (e: event) :: P`.
    fn new_sends(&mut self, binder: Span, whole: Span) {
        let name = self.edits.slice(binder);
        let arrow = self.edits.next_token(binder.end);
        let end = arrow.map_or(binder.end, |t| t.span.end);
        let new = format!("forall new ({name}: event) ::");
        self.edits.replace(whole.start, end, &new);
    }

    /// `format("{0} of {1}", a, b)` to `f"{a} of {b}"`. The arguments have been migrated.
    fn format(&mut self, args: &[Expr], span: Span) {
        let Some(template) = self.edits.next_token_of(span.start, TokenKind::StringLit) else {
            return;
        };
        let raw = self.edits.slice(template.span);
        let raw = &raw[1..raw.len() - 1];
        let mut parts = Vec::new();
        let mut rest = raw;
        while let Some(at) = rest.find('{') {
            if let Some(after) = rest[at + 1..].strip_prefix('{') {
                parts.push((&rest[..at + 2], None));
                rest = after;
                continue;
            }
            let end = at + rest[at..].find('}').unwrap_or(rest.len() - at - 1);
            parts.push((&rest[..at], rest[at + 1..end].trim().parse::<usize>().ok()));
            rest = &rest[end + 1..];
        }
        let used: Vec<usize> = parts.iter().filter_map(|(_, n)| *n).collect();
        let is_in_order = used.iter().copied().eq(0..args.len());
        if !is_in_order && !args.iter().all(is_plain_value) {
            self.note(
                span,
                "`format` uses its values in another order, and one of them does something",
                "put that value into a variable first",
            );
            return;
        }
        let mut values = Vec::new();
        for arg in args {
            let text = on_one_line(&self.edits.take(self.place(arg)));
            // `{{` would be a brace of the text.
            let open = if text.starts_with('{') { " " } else { "" };
            let close = if text.ends_with('}') { " " } else { "" };
            values.push(format!("{{{open}{text}{close}}}"));
        }
        let mut text = String::new();
        for (before, value) in parts {
            text += before;
            if let Some(n) = value {
                text += &values[n];
            }
        }
        text += rest;
        let text = text.replace("\r\n", "\\n").replace('\n', "\\n");
        let mut new = if raw.contains(['{', '}']) {
            format!("f\"{text}\"")
        } else {
            format!("\"{text}\"")
        };
        let comments = self.edits.comments_in(span.start, span.end);
        comments.for_each(|c| add_comment(&mut new, c));
        self.edits.replace_all(span, new);
    }
}

/// Whether `.size()` right behind the text of `e` is about all of `e`.
pub(crate) fn is_primary(e: &Expr) -> bool {
    !matches!(
        e,
        Expr::Unary { .. }
            | Expr::Binary { .. }
            | Expr::If { .. }
            | Expr::With { .. }
            | Expr::Cast { .. }
            | Expr::Int(..)
            | Expr::Float(..)
            | Expr::New { .. }
            | Expr::Is { .. }
            | Expr::Targets { .. }
            | Expr::SentBy { .. }
            | Expr::Inflight(..)
            | Expr::Sent(..)
            | Expr::Received(..)
            | Expr::Unsent(..)
            | Expr::NewSends { .. }
            | Expr::Quant { .. }
    )
}

/// Whether it makes no difference how often and when `e` is evaluated.
fn is_plain_value(e: &Expr) -> bool {
    match e {
        Expr::Ident(_)
        | Expr::Bool(..)
        | Expr::Int(..)
        | Expr::Float(..)
        | Expr::Null(_)
        | Expr::String(..)
        | Expr::This(_)
        | Expr::Default(..) => true,
        Expr::FieldAccess { base, .. } | Expr::TupleAccess { base, .. } => is_plain_value(base),
        Expr::Keys(e, _) | Expr::Values(e, _) | Expr::Sizeof(e, _) => is_plain_value(e),
        Expr::Unary {
            op: UnaryOp::Not | UnaryOp::Neg,
            expr,
            ..
        } => is_plain_value(expr),
        Expr::Tuple(values, _) => values.iter().all(is_plain_value),
        Expr::NamedTuple(fields, _) => fields.iter().all(|(_, v)| is_plain_value(v)),
        _ => false,
    }
}

/// Whether `e` is the size of `lhs`, so that `lhs += (e, x)` appends.
fn is_size_of(e: &Expr, lhs: &LValue) -> bool {
    match e {
        Expr::Sizeof(of, _) => is_same_place(of, lhs),
        _ => false,
    }
}

/// Whether `e` reads just what `lvalue` names.
fn is_same_place(e: &Expr, lvalue: &LValue) -> bool {
    match (e, lvalue) {
        (Expr::Ident(a), LValue::Var(b)) => a.name == b.name,
        (Expr::FieldAccess { base, field, .. }, LValue::NamedField(of, name, _)) => {
            field.name == name.name && is_same_place(base, of)
        }
        (Expr::TupleAccess { base, index, .. }, LValue::TupleIndex(of, n, _)) => {
            index == n && is_same_place(base, of)
        }
        (Expr::Index { base, index, .. }, LValue::Index(of, at, _)) => {
            is_same_place(base, of) && is_same_value(index, at)
        }
        _ => false,
    }
}

/// Whether the two are written the same, and one always gives the value of the other.
fn is_same_value(a: &Expr, b: &Expr) -> bool {
    match (a, b) {
        (Expr::Ident(a), Expr::Ident(b)) => a.name == b.name,
        (Expr::Int(a, _), Expr::Int(b, _)) => a == b,
        (Expr::String(a, _), Expr::String(b, _)) => a == b,
        (Expr::This(_), Expr::This(_)) => true,
        (
            Expr::FieldAccess {
                base: a, field: f, ..
            },
            Expr::FieldAccess {
                base: b, field: g, ..
            },
        ) => f.name == g.name && is_same_value(a, b),
        (
            Expr::TupleAccess {
                base: a, index: i, ..
            },
            Expr::TupleAccess {
                base: b, index: j, ..
            },
        ) => i == j && is_same_value(a, b),
        (
            Expr::Index {
                base: a, index: i, ..
            },
            Expr::Index {
                base: b, index: j, ..
            },
        ) => is_same_value(a, b) && is_same_value(i, j),
        (
            Expr::Binary {
                op: a,
                lhs: l,
                rhs: r,
                ..
            },
            Expr::Binary {
                op: b,
                lhs: m,
                rhs: s,
                ..
            },
        ) => a == b && is_same_value(l, m) && is_same_value(r, s),
        _ => false,
    }
}
