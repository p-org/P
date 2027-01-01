//! What becomes of the variable of a `foreach`. It is declared outside of the loop and keeps the
//! last element, but a `for` declares its variable, and nobody can assign it.

use p_sema::SymbolRef;
use p_sema::hir::{VarId, VarRole};
use p_sema::ty::{PType, is_same_type};
use p_span::Span;
use p_syntax::ast::{Expr, FunBody, Ident, LValue, LoopInvariant, Stmt, VarDecl};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::Migrator;

pub enum LoopVar {
    /// The loop declares it, and nothing else does.
    Same,
    /// Another name in the loop, because something else has this one.
    Renamed { name: String, uses: Vec<Span> },
    /// The loop has a variable of this name, and copies each element to the declared one.
    Copied(String),
}

struct Loop<'a> {
    item: &'a Ident,
    collection: &'a Expr,
    invariants: &'a [LoopInvariant],
    body: Span,
    span: Span,
    /// The blocks and loops around it, the innermost one last.
    around: Vec<Around>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Around {
    span: Span,
    is_loop: bool,
}

/// What the code of one function does with variables.
#[derive(Default)]
struct Found<'a> {
    loops: Vec<Loop<'a>>,
    /// Where a variable gets a new value as a whole, with the block that does it.
    assigned: Vec<(Span, Span)>,
    /// Where a variable or a part of it changes, the loops that assign it included.
    changed: Vec<Span>,
    /// Each `break` and `continue`. After a `return`, `goto` or `raise`, nobody reads a variable.
    exits: Vec<Span>,
    around: Vec<Around>,
}

impl<'a> Found<'a> {
    fn inside(&mut self, span: Span, is_loop: bool, stmt: &'a Stmt) {
        self.around.push(Around { span, is_loop });
        self.stmt(stmt);
        self.around.pop();
    }

    fn change(&mut self, lvalue: &LValue) {
        match lvalue {
            LValue::Var(name) => self.changed.push(name.span),
            LValue::NamedField(base, ..) | LValue::TupleIndex(base, ..) => self.change(base),
            LValue::Index(base, ..) => self.change(base),
        }
    }

    fn stmt(&mut self, stmt: &'a Stmt) {
        match stmt {
            Stmt::Block(stmts, span) => {
                self.around.push(Around {
                    span: *span,
                    is_loop: false,
                });
                stmts.iter().for_each(|s| self.stmt(s));
                self.around.pop();
            }
            Stmt::Assign { lhs, .. } => {
                if let (LValue::Var(name), Some(block)) = (lhs, self.around.last()) {
                    self.assigned.push((name.span, block.span));
                }
                self.change(lhs);
            }
            Stmt::OpAssign { lhs, .. }
            | Stmt::Insert { lhs, .. }
            | Stmt::Add { lhs, .. }
            | Stmt::Remove { lhs, .. }
            | Stmt::MethodCall { base: lhs, .. } => self.change(lhs),
            Stmt::While { body, span, .. } | Stmt::For { body, span, .. } => {
                self.inside(*span, true, body);
            }
            Stmt::Foreach {
                item,
                collection,
                invariants,
                body,
                span,
            } => {
                self.changed.push(item.span);
                self.loops.push(Loop {
                    item,
                    collection,
                    invariants,
                    body: body.span(),
                    span: *span,
                    around: self.around.clone(),
                });
                self.inside(*span, true, body);
            }
            Stmt::If {
                then_branch,
                else_branch,
                ..
            }
            | Stmt::IfVar {
                then_branch,
                else_branch,
                ..
            } => {
                for branch in std::iter::once(then_branch).chain(else_branch) {
                    self.inside(branch.span(), false, branch);
                }
            }
            Stmt::Switch { cases, default, .. } => {
                let bodies = cases.iter().map(|c| &c.body);
                for body in bodies.chain(default.as_deref()) {
                    self.inside(body.span(), false, body);
                }
            }
            Stmt::Receive { cases, .. } => {
                for case in cases {
                    self.body(&case.handler.body);
                }
            }
            Stmt::Break(span) | Stmt::Continue(span) => self.exits.push(*span),
            _ => {}
        }
    }

    fn body(&mut self, body: &'a FunBody) {
        self.around.push(Around {
            span: body.span,
            is_loop: false,
        });
        body.stmts.iter().for_each(|s| self.stmt(s));
        self.around.pop();
    }
}

/// Where this code changes a variable or a part of it.
pub fn changed_in(body: &FunBody) -> Vec<Span> {
    let mut found = Found::default();
    found.body(body);
    found.changed
}

fn contains(outer: Span, inner: Span) -> bool {
    outer.file == inner.file && outer.start <= inner.start && inner.end <= outer.end
}

/// All declarations of the function, those of its `receive` cases included.
fn declarations<'a>(body: &'a FunBody, out: &mut Vec<&'a VarDecl>) {
    fn of_stmt<'a>(stmt: &'a Stmt, out: &mut Vec<&'a VarDecl>) {
        match stmt {
            Stmt::Block(stmts, _) => stmts.iter().for_each(|s| of_stmt(s, out)),
            Stmt::Var(decl) => out.push(decl),
            Stmt::While { body, .. } | Stmt::For { body, .. } | Stmt::Foreach { body, .. } => {
                of_stmt(body, out);
            }
            Stmt::If {
                then_branch,
                else_branch,
                ..
            }
            | Stmt::IfVar {
                then_branch,
                else_branch,
                ..
            } => {
                of_stmt(then_branch, out);
                else_branch.iter().for_each(|s| of_stmt(s, out));
            }
            Stmt::Switch { cases, default, .. } => {
                cases.iter().for_each(|c| of_stmt(&c.body, out));
                default.iter().for_each(|s| of_stmt(s, out));
            }
            Stmt::Receive { cases, .. } => {
                cases
                    .iter()
                    .for_each(|c| declarations(&c.handler.body, out));
            }
            _ => {}
        }
    }
    out.extend(&body.vars);
    body.stmts.iter().for_each(|s| of_stmt(s, out));
}

impl Migrator<'_> {
    /// Decides for each `foreach` in this function, and removes the declarations that are not used
    /// any more.
    pub(crate) fn plan_loops(&mut self, body: &FunBody) {
        let mut found = Found::default();
        found.body(body);
        if found.loops.is_empty() {
            return;
        }
        let mut loops_of: FxHashMap<VarId, Vec<&Loop>> = FxHashMap::default();
        for l in &found.loops {
            if let Some(SymbolRef::Var(var)) = self.symbol_of(l.item.span) {
                loops_of.entry(var).or_default().push(l);
            }
        }
        let mut all = Vec::new();
        declarations(body, &mut all);
        let mut unused = FxHashSet::default();
        for (id, loops) in loops_of {
            let var = &self.program.vars[id.0 as usize];
            let is_it = |decl: &&&VarDecl| decl.names.iter().any(|n| n.span == var.span);
            let has_value = all.iter().find(is_it).is_none_or(|d| d.init.is_some());
            if self.plan_variable(id, &loops, &found, has_value) {
                unused.insert(var.span);
            }
        }
        for decl in all {
            self.drop_names(decl, &unused);
        }
    }

    /// Returns whether the loops are all that needed the declaration. `has_value` if that also gives
    /// the variable a value.
    fn plan_variable(
        &mut self,
        id: VarId,
        loops: &[&Loop],
        found: &Found,
        has_value: bool,
    ) -> bool {
        let var = &self.program.vars[id.0 as usize];
        let uses = self.program.index.references_of(SymbolRef::Var(id));
        let in_loop = |l: &Loop, at: Span| at == l.item.span || contains(l.body, at);
        let others = || uses.iter().copied().filter(|at| *at != var.span);
        // Where the variable has the value that `l` left there. Another loop sets it first.
        let after = |l: &Loop| -> Vec<Span> {
            let is_apart = |o: &&&Loop| !contains(o.span, l.span) && !contains(l.span, o.span);
            let is_set = |at: Span| loops.iter().filter(is_apart).any(|o| in_loop(o, at));
            others()
                .filter(|at| !in_loop(l, *at) && !is_set(*at))
                .collect()
        };
        let is_outside = others().any(|at| !loops.iter().any(|l| in_loop(l, at)));

        let must_copy = |l: &Loop| {
            let changes = |at: &Span| *at != l.item.span && in_loop(l, *at);
            let is_used = |inv: &LoopInvariant| uses.iter().any(|at| contains(inv.span, *at));
            let element = match self.type_of(l.collection.span()) {
                Some(PType::Seq(t) | PType::Set(t) | PType::Map(t, _)) => Some(&**t),
                _ => None,
            };
            var.role != VarRole::Local
                || element.is_none_or(|t| !is_same_type(t, &var.ty, self.program))
                || (found.changed.iter().filter(|at| uses.contains(at))).any(changes)
                || l.invariants.iter().any(is_used)
                || is_read_after(l, &after(l), found)
        };
        let copied: Vec<bool> = loops.iter().map(|l| must_copy(l)).collect();
        let is_unused = !has_value && !is_outside && !copied.contains(&true);
        let is_free = is_unused && !self.is_taken(id);
        for (l, is_copied) in loops.iter().zip(copied) {
            let plan = if is_free {
                LoopVar::Same
            } else {
                let name = self.new_name(l.item.as_str());
                let of_loop = |at: &Span| in_loop(l, *at);
                match is_copied {
                    true => LoopVar::Copied(name),
                    false => LoopVar::Renamed {
                        name,
                        uses: uses.iter().copied().filter(of_loop).collect(),
                    },
                }
            };
            self.loop_vars.insert(l.span, plan);
        }
        is_unused
    }

    /// Whether something else has the name of this variable, which only a declaration at the start
    /// of a function may hide. No variable can have the name of a constant.
    fn is_taken(&self, id: VarId) -> bool {
        let var = &self.program.vars[id.0 as usize];
        let field = var.owner_machine.is_some_and(|m| {
            let fields = &self.program.machines[m.0 as usize].var_by_name;
            fields.contains_key(&var.name)
        });
        field
            || self.program.event_by_name.contains_key(&var.name)
            || self.program.enum_elem_by_name.contains_key(&var.name)
    }

    /// `var x, y: int;` without the names that are declared at these places.
    pub(crate) fn drop_names(&mut self, decl: &VarDecl, unused: &FxHashSet<Span>) {
        let is_used = |name: &&Ident| !unused.contains(&name.span);
        let kept: Vec<&str> = (decl.names.iter().filter(is_used))
            .map(Ident::as_str)
            .collect();
        if kept.is_empty() {
            self.edits.remove_line(decl.span);
        } else if let [first, .., last] = &decl.names[..]
            && kept.len() < decl.names.len()
        {
            let (start, end) = (first.span.start, last.span.end);
            self.edits.replace(start, end, &kept.join(", "));
        }
    }
}

/// Whether the function may read the variable after the loop and before it gets a new value.
fn is_read_after(l: &Loop, outside: &[Span], found: &Found) -> bool {
    let repeated = l.around.iter().find(|a| a.is_loop);
    let start = repeated.map_or(l.span.end, |a| a.span.start);
    let mut later: Vec<Span> = (outside.iter().copied())
        .filter(|at| at.start >= start)
        .collect();
    // The next use sets it, and nothing leads around that.
    later.sort();
    let next = later.iter().find(|at| at.start >= l.span.end);
    let sets_it = next.is_some_and(|next| {
        let is_here = |(at, block): &&(Span, Span)| at == next && contains(*block, l.span);
        let between = |at: &&Span| at.start >= l.span.end && at.end <= next.start;
        found.assigned.iter().any(|a| is_here(&a)) && !found.exits.iter().any(|at| between(&at))
    });
    !later.is_empty() && !sets_it
}
