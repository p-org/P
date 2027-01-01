//! `test T [main = D]: assert S in M;` becomes a block, and a global `param` becomes a constant
//! that each test defines.

use p_sema::module_algebra::can_replace;
use p_span::{FileId, SourceMap, Span};
use p_syntax::TokenKind;
use p_syntax::ast::{
    BindExpr, GlobalParamDecl, Ident, ModExpr, NamedModuleDecl, ProgramFile, TWise, TestDecl,
    TopDecl,
};
use rustc_hash::FxHashMap;

use crate::Migrator;
use crate::edits::{Edits, add_comment, on_one_line};

/// The modules with a name, as specs can be attached in there.
pub struct Modules<'a> {
    by_name: FxHashMap<&'a str, &'a ModExpr>,
    /// The files as they were: a test can use the modules of another file.
    sources: FxHashMap<FileId, Edits<'a>>,
}

impl<'a> Modules<'a> {
    pub fn new(sm: &'a SourceMap, files: &'a [ProgramFile]) -> Self {
        let decls = files.iter().flat_map(|f| &f.decls);
        let module = |d: &'a TopDecl| match d {
            TopDecl::NamedModule(m) => Some((m.name.as_str(), &m.expr)),
            _ => None,
        };
        let source = |f: &ProgramFile| {
            let text = &sm.file(f.file).text;
            (f.file, Edits::new(text, p_syntax::lex(f.file, text)))
        };
        Self {
            by_name: decls.filter_map(module).collect(),
            sources: files.iter().map(source).collect(),
        }
    }

    fn source(&self, e: &ModExpr) -> &Edits<'a> {
        self.source_of(e.span().file)
    }

    pub(crate) fn source_of(&self, file: FileId) -> &Edits<'a> {
        &self.sources[&file]
    }
}

/// Whether the text of a module goes on after a comma, so that it needs parentheses in a list.
fn is_list(text: &str) -> bool {
    use TokenKind::*;
    let mut depth = 0;
    p_syntax::lex(FileId(0), text).tokens.iter().any(|t| {
        match t.kind {
            LParen => depth += 1,
            RParen => depth -= 1,
            _ => {}
        }
        depth == 0 && matches!(t.kind, Union | Compose)
    })
}

/// `check specs in within;`
struct Check {
    specs: Vec<String>,
    within: Option<String>,
}

/// What becomes of a machine in `{ A, B -> I }`.
enum Binding {
    Kept,
    /// `A -> A` is just `A`.
    Same,
    /// `B -> A`, where `A` is a machine too: `replace A with B in { A }`.
    Replaced,
    /// Nothing says the same.
    Interface,
}

/// The names in the text of a module, in their order.
fn named_modules<'a>(e: &'a ModExpr, out: &mut Vec<&'a Ident>) {
    match e {
        ModExpr::Primitive(..) | ModExpr::Error(_) => {}
        ModExpr::Named(name) => out.push(name),
        ModExpr::Compose(parts, _) | ModExpr::Union(parts, _) => {
            parts.iter().for_each(|p| named_modules(p, out));
        }
        ModExpr::Assert(_, inner, _)
        | ModExpr::HideEvents(_, inner, _)
        | ModExpr::HideInterfaces(_, inner, _)
        | ModExpr::Rename { inner, .. }
        | ModExpr::Replace { inner, .. }
        | ModExpr::Main { inner, .. } => named_modules(inner, out),
    }
}

impl Migrator<'_> {
    fn binding(&self, bind: &BindExpr) -> Binding {
        let Some(interface) = &bind.interface else {
            return Binding::Kept;
        };
        if interface.name == bind.machine.name {
            return Binding::Same;
        }
        let machine = |name: &Ident| {
            let name = self.program.full_name(name);
            self.program.machine_by_name.get(&name).copied()
        };
        match (machine(interface), machine(&bind.machine)) {
            (Some(old), Some(new)) if can_replace(self.program, old, new) => Binding::Replaced,
            _ => Binding::Interface,
        }
    }

    pub(crate) fn module(&mut self, d: &NamedModuleDecl) {
        self.bindings(&d.expr);
        self.module_notes(&d.expr);
        if self.is_changed(&d.expr) {
            let text = self.module_text(&d.expr);
            let mut span = self.outside_module(&d.expr);
            // Its parentheses are not needed behind the `=`.
            span.end = span.end.max(d.expr.span().end);
            self.edits.replace(span.start, span.end, &text);
        }
    }

    pub(crate) fn test(&mut self, d: &TestDecl) {
        self.bindings(&d.expr);
        if let Some(block) = &d.block {
            // `where` only takes simple conditions, which have no old form.
            block.defines.iter().for_each(|def| self.expr(&def.value));
            block.reachables.iter().for_each(|r| self.expr(&r.body));
            let uses = block.checks.iter().flat_map(|c| &c.specs);
            for used in uses.chain([&block.main]) {
                used.args.iter().for_each(|a| self.expr(a));
            }
            self.module_notes(&d.expr);
            for within in block.checks.iter().filter_map(|c| c.within.as_ref()) {
                self.module_notes(within);
            }
            return;
        }
        if self.options.open_tests.contains(d.name.as_str()) {
            self.keep_test(
                d,
                "a test has to define what the model leaves open".to_string(),
                "write this test as `test T { system M; main D; define f(x) = ..; }`, or remove it \
                 if the model is only for proofs",
            );
            return;
        }
        if let Some(module) = self.checked_elsewhere(&d.expr) {
            self.keep_test(
                d,
                format!("the module '{module}' of another project attaches specs"),
                "remove the `assert` there, and write this test as `test T { system M; main D; \
                 check S; }`",
            );
            return;
        }
        self.module_notes(&d.expr);
        let mut checks = Vec::new();
        self.checks(&d.expr, true, &mut checks);

        let line = self.edits.text[..d.span.start as usize].rsplit('\n').next();
        let line = line.unwrap_or("");
        let indent = &line[..line.len() - line.trim_start().len()];
        let mut text = format!("test {}", d.name.as_str());
        let mut defines = String::new();
        let mut new_names = FxHashMap::default();
        if !d.params.is_empty() {
            let mut params = Vec::new();
            for p in &d.params {
                let (name, ty) = self.name_of_value(&p.name);
                let open = self.edits.next_token_of(p.name.span.end, TokenKind::LBrack);
                let start = open.map_or(p.span.start, |t| t.span.start);
                let values = Span { start, ..p.span };
                params.push(format!("{name}: {ty} in {}", self.edits.slice(values)));
                defines += &format!("{indent}  define {} = {name};\n", p.name.as_str());
                new_names.insert(p.name.as_str(), name);
            }
            text += &format!("({})", params.join(", "));
        }
        if let Some(e) = &d.assume {
            self.expr(e);
            let span = self.outside(e);
            for token in self.edits.tokens_in(span.start, span.end).to_vec() {
                if let Some(new) = new_names.get(self.edits.slice(token.span)) {
                    let new = new.clone();
                    self.edits.replace(token.span.start, token.span.end, &new);
                }
            }
            text += &format!(" where {}", self.edits.take(self.place(e)));
        }
        match d.twise {
            Some(TWise::Pairwise) => text += " cover 2",
            Some(TWise::Wise(k)) => text += &format!(" cover {k}"),
            None => {}
        }
        text += " {\n";

        let system = self.module_text(&d.expr);
        let mut kept = system.clone();
        for comment in self.edits.comments_in(d.span.start, d.span.end) {
            if kept.contains(comment) {
                kept = kept.replacen(comment, "", 1);
                continue;
            }
            let mut line = format!("{indent}  ");
            add_comment(&mut line, comment);
            text += line.trim_end_matches('\n');
            text += "\n";
        }
        text += &format!("{indent}  system {system};\n");
        text += &format!("{indent}  main {};\n", d.main.as_str());
        for check in checks {
            text += &format!("{indent}  check {}", check.specs.join(", "));
            if let Some(within) = check.within {
                text += &format!(" in {within}");
            }
            text += ";\n";
        }
        text += &defines;
        text += &format!("{indent}}}");
        self.edits.replace_all(d.span, text);
    }

    /// Leaves a test in its old form. The modules that it uses lose their specs, so they come here.
    fn keep_test(&mut self, d: &TestDecl, message: String, help: &str) {
        self.note(d.name.span, message, help);
        let place = self.edits.balanced(d.expr.span());
        let text = self.expanded(&d.expr);
        if text != self.edits.slice(place) {
            self.edits.replace_all(place, text);
        }
    }

    fn own_module(&self, name: &Ident) -> Option<&ModExpr> {
        let name = self.program.full_name(name);
        self.modules.by_name.get(name.as_str()).copied()
    }

    /// The text of a module, with that of each module that attaches specs in place of its name.
    fn expanded(&self, e: &ModExpr) -> String {
        let source = self.modules.source(e);
        let mut place = source.balanced(e.span());
        let mut text = String::new();
        let mut names = Vec::new();
        named_modules(e, &mut names);
        for name in names {
            let mut checks = Vec::new();
            let module = self.own_module(name);
            module
                .iter()
                .for_each(|m| self.checks(m, true, &mut checks));
            if let Some(module) = module.filter(|_| !checks.is_empty()) {
                let end = name.span.start;
                text += source.slice(Span { end, ..place });
                text += &format!("({})", self.expanded(module));
                place.start = name.span.end;
            }
        }
        text + source.slice(place)
    }

    /// A module of another project that attaches specs, if this one uses any.
    fn checked_elsewhere(&self, e: &ModExpr) -> Option<String> {
        let mut names = Vec::new();
        named_modules(e, &mut names);
        names.into_iter().find_map(|name| {
            if let Some(module) = self.own_module(name) {
                return self.checked_elsewhere(module);
            }
            let name = self.program.full_name(name);
            let id = self.program.module_by_name.get(&name)?;
            let info = self.program.modules[id.0 as usize].info.as_ref()?;
            (!info.monitor_map.is_empty()).then(|| name.to_string())
        })
    }

    /// The name and the type of the test parameter that gives a global `param` its value.
    fn name_of_value(&mut self, param: &Ident) -> (String, String) {
        let name = param.as_str();
        let new = match self.param_names.get(name) {
            Some(new) => new.clone(),
            None => {
                let new = self.new_name(&format!("{name}_value"));
                self.param_names.insert(name.to_string(), new.clone());
                new
            }
        };
        let var = self.program.global_param_by_name.get(name);
        let ty = var.map(|v| &self.program.vars[v.0 as usize].ty);
        let ty = ty.map_or_else(String::new, |t| p_sema::ty::format_type(t, self.program));
        (new, ty)
    }

    /// `param a, b: int;` to `const a: int;` and `const b: int;`
    pub(crate) fn global_param(&mut self, d: &GlobalParamDecl) {
        // `int` or `bool`.
        let ty = self.edits.slice(d.ty.span());
        let names = d
            .names
            .iter()
            .map(|n| format!("const {}: {ty};", n.as_str()));
        let text = names.collect::<Vec<_>>().join("\n");
        self.edits.replace(d.span.start, d.span.end, &text);
    }

    /// The specs that a module attaches. `is_all` if the module is all that the test runs.
    fn checks(&self, e: &ModExpr, is_all: bool, out: &mut Vec<Check>) {
        match e {
            ModExpr::Primitive(..) | ModExpr::Error(_) => {}
            ModExpr::Named(name) => {
                let module = self.own_module(name);
                module.iter().for_each(|m| self.checks(m, is_all, out));
            }
            ModExpr::Compose(parts, _) | ModExpr::Union(parts, _) => {
                parts.iter().for_each(|p| self.checks(p, false, out));
            }
            ModExpr::Assert(specs, inner, _) => {
                let within = (!is_all).then(|| on_one_line(&self.module_text(inner)));
                let specs = specs.iter().map(|s| s.as_str().to_string());
                match out.last_mut().filter(|last| last.within == within) {
                    Some(last) => last.specs.extend(specs),
                    None => out.push(Check {
                        specs: specs.collect(),
                        within,
                    }),
                }
                self.checks(inner, is_all, out);
            }
            ModExpr::HideEvents(_, inner, _)
            | ModExpr::HideInterfaces(_, inner, _)
            | ModExpr::Rename { inner, .. }
            | ModExpr::Replace { inner, .. }
            | ModExpr::Main { inner, .. } => self.checks(inner, is_all, out),
        }
    }

    /// The module without the specs that it attaches.
    fn module_text(&self, e: &ModExpr) -> String {
        let source = self.modules.source(e);
        if !self.is_changed(e) {
            return source.slice(source.balanced(e.span())).to_string();
        }
        let part = |e: &ModExpr| {
            let text = self.module_text(e);
            match is_list(&text) {
                true => format!("({text})"),
                false => text,
            }
        };
        let list = |parts: &[ModExpr]| parts.iter().map(part).collect::<Vec<_>>().join(", ");
        match e {
            ModExpr::Primitive(machines, _) => {
                let mut replaced = String::new();
                let mut names = Vec::new();
                for m in machines {
                    let text = |name: &Ident| source.slice(name.span);
                    names.push(match (self.binding(m), &m.interface) {
                        (Binding::Replaced, Some(old)) => {
                            let (old, new) = (text(old), text(&m.machine));
                            replaced += &format!("replace {old} with {new} in ");
                            old
                        }
                        (Binding::Interface, _) => source.slice(m.span),
                        _ => text(&m.machine),
                    });
                }
                format!("{replaced}{{ {} }}", names.join(", "))
            }
            ModExpr::Compose(parts, _) => format!("compose {}", list(parts)),
            ModExpr::Union(parts, _) => format!("union {}", list(parts)),
            ModExpr::Assert(_, inner, _) => self.module_text(inner),
            ModExpr::HideEvents(_, inner, span)
            | ModExpr::HideInterfaces(_, inner, span)
            | ModExpr::Rename { inner, span, .. }
            | ModExpr::Replace { inner, span, .. }
            | ModExpr::Main { inner, span, .. } => {
                let start = Span::new(span.file, span.start, self.outside_module(inner).start);
                format!("{}{}", source.slice(start), part(inner))
            }
            ModExpr::Named(_) | ModExpr::Error(_) => unreachable!("nothing changes in a name"),
        }
    }

    /// The place of a module with the parentheses around it.
    fn outside_module(&self, e: &ModExpr) -> Span {
        let source = self.modules.source(e);
        source.grouped(source.balanced(e.span()), |_| true)
    }

    /// What P 4 cannot say about modules.
    fn module_notes(&mut self, e: &ModExpr) {
        match e {
            ModExpr::Primitive(machines, _) => {
                for m in machines {
                    if matches!(self.binding(m), Binding::Interface) {
                        self.note(
                            m.span,
                            "P 4 has no `A -> I`",
                            "use the machine itself, and `replace A with B in M` to put another \
                             machine in its place",
                        );
                    }
                }
            }
            ModExpr::Named(_) | ModExpr::Error(_) => {}
            ModExpr::Compose(parts, _) | ModExpr::Union(parts, _) => {
                parts.iter().for_each(|p| self.module_notes(p));
            }
            ModExpr::Assert(_, inner, _) | ModExpr::Replace { inner, .. } => {
                self.module_notes(inner);
            }
            ModExpr::HideEvents(_, inner, span) | ModExpr::HideInterfaces(_, inner, span) => {
                self.note(
                    *span,
                    "P 4 cannot hide events or machines",
                    "remove `hidee` or `hidei`, and give names that clash another name",
                );
                self.module_notes(inner);
            }
            ModExpr::Rename { inner, span, .. } => {
                self.note(
                    *span,
                    "P 4 has no `rename` for modules",
                    "write `replace A with B in M` to put machine `B` in the place of `A`",
                );
                self.module_notes(inner);
            }
            ModExpr::Main { inner, span, .. } => {
                self.note(
                    *span,
                    "P 4 has no `main` in a module",
                    "a test names the machine that starts",
                );
                self.module_notes(inner);
            }
        }
    }

    /// Whether the text of a module has something that is written in another way.
    fn is_changed(&self, e: &ModExpr) -> bool {
        match e {
            ModExpr::Primitive(machines, _) => {
                let is_new = |m| matches!(self.binding(m), Binding::Same | Binding::Replaced);
                machines.iter().any(is_new)
            }
            ModExpr::Named(_) | ModExpr::Error(_) => false,
            ModExpr::Compose(parts, _) | ModExpr::Union(parts, _) => {
                parts.iter().any(|p| self.is_changed(p))
            }
            ModExpr::Assert(..) => true,
            ModExpr::HideEvents(_, inner, _)
            | ModExpr::HideInterfaces(_, inner, _)
            | ModExpr::Rename { inner, .. }
            | ModExpr::Replace { inner, .. }
            | ModExpr::Main { inner, .. } => self.is_changed(inner),
        }
    }
}
