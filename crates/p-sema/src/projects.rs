//! Which project each file belongs to, and what a name in it stands for.
//!
//! Each project has its own names. The tables of a [`Program`](crate::Program) have the names of the
//! project itself as they are written, and those of the others in full: `common.Timer`.

use p_diag::{Diagnostic, DiagnosticBag, STD, StrictAbort, codes, did_you_mean};
use p_span::{FileId, SourceMap, Span};
use p_syntax::ast::{Ident, ImportDecl, ProgramFile, TopDecl};
use rustc_hash::FxHashMap;
use smol_str::{SmolStr, format_smolstr};

use crate::hir::Program;
use crate::index::SymbolRef;

/// The projects that are compiled together. Files that are not listed belong to the project itself.
#[derive(Debug, Clone, Default)]
pub struct Projects {
    /// The project itself is the first.
    projects: Vec<Project>,
    files: FxHashMap<FileId, FileOwner>,
    /// The full name of each short name that a file imports.
    imports: FxHashMap<(FileId, SmolStr), SmolStr>,
    /// Where these short names are, with the full ones.
    imported: Vec<(Span, SmolStr)>,
    /// Everything that is declared outside of machines, by its full name. A module can have the
    /// name of a machine.
    declared: FxHashMap<SmolStr, Vec<Span>>,
    /// The full names of what the library also has, in files that nobody uses here.
    not_loaded: Vec<SmolStr>,
}

#[derive(Debug, Clone)]
struct Project {
    name: SmolStr,
    dependencies: Vec<SmolStr>,
}

#[derive(Debug, Clone, Copy)]
struct FileOwner {
    project: usize,
    is_test: bool,
}

impl Projects {
    /// Adds a file of a project that can use the projects `others`. The first file belongs to the
    /// project itself. `is_test`: only other tests can use its names.
    pub fn add_file(&mut self, project: &str, others: &[&str], file: FileId, is_test: bool) {
        let known = self.projects.iter().position(|p| p.name == project);
        let project = known.unwrap_or_else(|| {
            self.projects.push(Project {
                name: project.into(),
                dependencies: others.iter().map(SmolStr::new).collect(),
            });
            self.projects.len() - 1
        });
        self.files.insert(file, FileOwner { project, is_test });
    }

    /// Names that would be there if their file was, such as `std.Timer`. Only for messages.
    pub fn add_unused_name(&mut self, full_name: &str) {
        self.not_loaded.push(full_name.into());
    }

    /// The project of a file, if it is not the project itself.
    fn other_project(&self, file: FileId) -> Option<&Project> {
        match self.files.get(&file)?.project {
            0 => None,
            other => Some(&self.projects[other]),
        }
    }

    /// Whether the file is of another project, which this one uses.
    pub fn is_of_other_project(&self, file: FileId) -> bool {
        self.other_project(file).is_some()
    }

    /// The name of the project of a file, if it is not the project itself.
    pub fn name_of_other(&self, file: FileId) -> Option<&str> {
        Some(&self.other_project(file)?.name)
    }

    pub fn files_of_others(&self) -> Vec<FileId> {
        let files = self.files.keys().copied();
        files.filter(|&f| self.is_of_other_project(f)).collect()
    }

    /// Whether the file imports the short form of `full_name`, such as `Timer` for `common.Timer`.
    pub fn is_imported(&self, file: FileId, full_name: &str) -> bool {
        let short = SmolStr::new(split_project(full_name).1);
        self.imports
            .get(&(file, short))
            .is_some_and(|f| f == full_name)
    }

    /// The projects that a file can use.
    pub fn visible_from(&self, file: FileId) -> &[SmolStr] {
        match self.files.get(&file) {
            Some(owner) => &self.projects[owner.project].dependencies,
            None => &[],
        }
    }

    /// The full name for a short one that is declared or used in `file`.
    fn in_project_of(&self, file: FileId, name: &SmolStr) -> SmolStr {
        match self.other_project(file) {
            Some(other) => format_smolstr!("{}.{name}", other.name),
            None => name.clone(),
        }
    }

    /// The full name of what `name` stands for where it is written. Nothing has the full name of
    /// something that the file cannot use.
    pub fn full_name(&self, name: &Ident) -> SmolStr {
        let file = name.span.file;
        if let Some((project, _)) = name.name.split_once('.') {
            let is_visible = self.visible_from(file).iter().any(|p| p == project);
            return match is_visible {
                true => name.name.clone(),
                false => SmolStr::default(),
            };
        }
        match self.imports.get(&(file, name.name.clone())) {
            Some(full) => full.clone(),
            None => self.in_project_of(file, &name.name),
        }
    }

    /// Gives everything that the other projects declare its full name, and reads the imports.
    pub(crate) fn enter(
        &mut self,
        files: &mut [ProgramFile],
        diag: &mut DiagnosticBag,
    ) -> Result<(), StrictAbort> {
        for file in files.iter_mut() {
            if self.other_project(file.file).is_some() {
                // They say something about the other project, and not about this one.
                file.decls.retain(|decl| {
                    !matches!(
                        decl,
                        TopDecl::Test(_)
                            | TopDecl::Implementation(_)
                            | TopDecl::Reachable(_)
                            | TopDecl::ProofBlock(_)
                    )
                });
            }
            for name in file.decls.iter_mut().flat_map(declared_names) {
                name.name = self.in_project_of(file.file, &name.name);
                let known = self.declared.entry(name.name.clone()).or_default();
                known.push(name.span);
            }
            // An enum value keeps its short name, as part of the enum.
            for decl in &file.decls {
                if let TopDecl::Enum(decl) = decl {
                    for value in &decl.variants {
                        let full = self.in_project_of(file.file, &value.name.name);
                        let known = self.declared.entry(full).or_default();
                        known.push(value.name.span);
                    }
                }
            }
        }
        for file in files {
            for decl in &file.decls {
                if let TopDecl::Import(import) = decl {
                    self.enter_import(import, diag)?;
                }
            }
        }
        Ok(())
    }

    fn enter_import(
        &mut self,
        import: &ImportDecl,
        diag: &mut DiagnosticBag,
    ) -> Result<(), StrictAbort> {
        let (file, project) = (import.span.file, &import.project);
        let visible = self.visible_from(file);
        if !visible.contains(&project.name) {
            let text = format!("unknown project '{}'", project.name);
            let error = Diagnostic::error(project.span, text).with_code(codes::E_UNDEF_VAR);
            let help = help_for_project(&project.name, visible, str::to_string);
            return diag.report(error.with_help(help));
        }
        for name in &import.names {
            let full = format_smolstr!("{}.{}", project.name, name.name);
            if !self.declared.contains_key(&full) {
                let text = format!("the project '{}' has no '{}'", project.name, name.name);
                let error = Diagnostic::error(name.span, text).with_code(codes::E_UNDEF_VAR);
                let names = self.names_of(&project.name);
                let help = did_you_mean(&name.name, names.iter().copied());
                diag.report(error.with_hint(help.map(|h| format!("did you mean '{h}'?"))))?;
                continue;
            }
            let own = self.declared.get(&self.in_project_of(file, &name.name));
            if let Some(own) = own {
                let text = format!("this project has a '{}' of its own", name.name);
                let error = Diagnostic::error(name.span, text)
                    .with_code(codes::E_DUP_DECL)
                    .with_secondary(own[0], "declared here")
                    .with_help(format!("write `{full}` for the other one"));
                diag.report(error)?;
                continue;
            }
            self.imported.push((name.span, full.clone()));
            let before = self.imports.insert((file, name.name.clone()), full.clone());
            if let Some(before) = before {
                let text = format!("'{}' is imported twice", name.name);
                let error = Diagnostic::error(name.span, text).with_code(codes::E_DUP_DECL);
                let help = format!("write `{full}` for this one");
                diag.report(error.with_hint((before != full).then_some(help)))?;
            }
        }
        Ok(())
    }

    /// Why nothing in the files of this project can get the name `name`, if other projects have it.
    pub fn taken(&self, name: &str) -> Option<String> {
        let is_project = |p: &Project| p.name == name || p.dependencies.iter().any(|d| d == name);
        if self.projects.iter().any(is_project) {
            return Some(format!("'{name}' is the name of a project"));
        }
        let mut imported = self.imports.iter();
        let (_, full) = imported.find(|((_, short), _)| short == name)?;
        Some(format!("a file imports '{full}'"))
    }

    /// The short names of what a project declares.
    fn names_of(&self, project: &str) -> Vec<&str> {
        let mut names: Vec<&str> = (self.declared.keys().chain(&self.not_loaded))
            .filter_map(|full| full.strip_prefix(project)?.strip_prefix('.'))
            .collect();
        names.sort_unstable();
        names
    }

    /// After the analysis: says what was meant by a name that is not found.
    pub(crate) fn explain(&self, sm: &SourceMap, errors: &mut [Diagnostic]) {
        for error in errors {
            let is_undefined = matches!(
                error.code,
                Some(
                    codes::E_UNDEF_VAR
                        | codes::E_UNDEF_EVENT
                        | codes::E_UNDEF_TYPE
                        | codes::E_UNDEF_FUN
                        | codes::E_UNDEF_MACHINE
                        | codes::E_UNDEF_INTERFACE
                        | codes::E_UNDEF_MODULE
                        | codes::E_INVALID_MAIN
                        | codes::E_EXPECTATION
                        | codes::E_PROOF_ERROR
                )
            );
            if is_undefined
                && let Some(span) = error.primary_span()
                && let Some(help) = self.what_was_meant(sm.file(span.file).slice(span), span)
            {
                error.help = Some(help);
            }
        }
    }

    fn what_was_meant(&self, name: &str, span: Span) -> Option<String> {
        let full = self.full_name(&Ident::new(name, span));
        if self.declared.contains_key(&full) {
            // There is such a name, so something else is wrong with it.
            return None;
        }
        let file = span.file;
        let visible = self.visible_from(file);
        let is_name = |text: &str| p_syntax::is_name(text);
        if let Some((project, name)) = name.split_once('.') {
            if !is_name(project) || !is_name(name) {
                return None;
            }
            if !visible.iter().any(|p| p == project) {
                let help = |meant: &str| format!("{meant}.{name}");
                // Without a p.toml, or in a program without other projects, it can be anything.
                let has_others = visible.iter().any(|p| p != STD);
                let is_near = did_you_mean(project, visible.iter().map(SmolStr::as_str)).is_some();
                return (has_others || is_near).then(|| help_for_project(project, visible, help));
            }
            let meant = did_you_mean(name, self.names_of(project))?;
            return Some(format!("did you mean '{project}.{meant}'?"));
        }
        if !is_name(name) {
            return None;
        }
        let in_other = (visible.iter())
            .map(|project| format_smolstr!("{project}.{name}"))
            .find(|full| self.declared.contains_key(full) || self.not_loaded.contains(full));
        if let Some(full) = in_other {
            return Some(format!("write `{full}`"));
        }
        let own = self.other_project(file)?;
        let meant = did_you_mean(name, self.names_of(&own.name))?;
        Some(format!("did you mean '{meant}'?"))
    }
}

/// `common.Timer` is `Timer` of the project `common`. What this project declares has no `.`.
pub fn split_project(full_name: &str) -> (Option<&str>, &str) {
    match full_name.split_once('.') {
        Some((project, name)) => (Some(project), name),
        None => (None, full_name),
    }
}

/// `shown`: what to write with the right name of the project.
fn help_for_project(name: &str, visible: &[SmolStr], shown: impl Fn(&str) -> String) -> String {
    match did_you_mean(name, visible.iter().map(SmolStr::as_str)) {
        Some(meant) => format!("did you mean '{}'?", shown(meant)),
        None => format!("'{name}' is not in the [dependencies] of the p.toml"),
    }
}

/// The names that a declaration gives to something outside of machines. Those of the values of an
/// enum are left out.
fn declared_names(decl: &mut TopDecl) -> Vec<&mut Ident> {
    match decl {
        TopDecl::TypeDef(d) => vec![&mut d.name],
        TopDecl::Enum(d) => vec![&mut d.name],
        TopDecl::Event(d) => vec![&mut d.name],
        TopDecl::EventSet(d) => vec![&mut d.name],
        TopDecl::Interface(d) => vec![&mut d.name],
        TopDecl::Machine(d) => vec![&mut d.name],
        TopDecl::Fun(d) => vec![&mut d.name],
        TopDecl::Pure(d) => vec![&mut d.name],
        TopDecl::NamedModule(d) => vec![&mut d.name],
        TopDecl::SpecGroup(d) => vec![&mut d.name],
        TopDecl::Const(d) => vec![&mut d.name],
        TopDecl::Invariant(d) | TopDecl::Reachable(d) => vec![&mut d.name],
        TopDecl::InvariantGroup(d) => {
            let members = d.invariants.iter_mut().map(|i| &mut i.name);
            std::iter::once(&mut d.name).chain(members).collect()
        }
        TopDecl::Test(d) => vec![&mut d.name],
        TopDecl::Implementation(d) => vec![&mut d.name],
        TopDecl::GlobalParam(d) => d.names.iter_mut().collect(),
        TopDecl::Axiom(d) => d.name.iter_mut().collect(),
        TopDecl::ProofBlock(d) => d.name.iter_mut().collect(),
        TopDecl::InitCondition(_) | TopDecl::Import(_) | TopDecl::Error(_) => Vec::new(),
    }
}

/// What a file declares outside of machines, with the values of its enums.
pub fn names_declared_in(mut file: ProgramFile) -> Vec<String> {
    let mut names = Vec::new();
    for decl in &mut file.decls {
        names.extend(
            declared_names(decl)
                .into_iter()
                .map(|name| name.name.to_string()),
        );
        if let TopDecl::Enum(decl) = decl {
            names.extend(
                decl.variants
                    .iter()
                    .map(|value| value.name.name.to_string()),
            );
        }
    }
    names
}

/// Each name in an import is a use of what it stands for.
pub(crate) fn record_imports(prog: &mut Program) {
    if prog.projects.imported.is_empty() {
        return;
    }
    let mut symbols: FxHashMap<Span, Vec<SymbolRef>> = FxHashMap::default();
    for (&symbol, &span) in &prog.index.def_spans {
        symbols.entry(span).or_default().push(symbol);
    }
    for (used, full) in &prog.projects.imported {
        let declared = prog.projects.declared.get(full).into_iter().flatten();
        for &symbol in declared.filter_map(|span| symbols.get(span)).flatten() {
            prog.index.record_ref(symbol, *used);
        }
    }
}

/// Users of a project do not get its `test/`, so nothing else in it may need a name from there.
pub(crate) fn check_use_of_tests(
    prog: &Program,
    diag: &mut DiagnosticBag,
) -> Result<(), StrictAbort> {
    let is_test = |file| prog.projects.files.get(&file).is_some_and(|f| f.is_test);
    let mut uses: Vec<(Span, Span)> = (prog.index.span_to_symbol.iter())
        .filter(|(used, _)| !is_test(used.file) && prog.projects.files.contains_key(&used.file))
        .filter_map(|(used, symbol)| Some((*used, prog.index.definition_of(*symbol)?)))
        .filter(|(_, declared)| is_test(declared.file))
        .collect();
    uses.dedup();
    for (used, declared) in uses {
        let error = Diagnostic::error(used, "this name is declared in test/")
            .with_code(codes::E_NAME_IN_TEST)
            .with_secondary(declared, "declared here")
            .with_help("other projects use src/ and spec/ without test/; move the declaration");
        diag.report(error)?;
    }
    Ok(())
}
