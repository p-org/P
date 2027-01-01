//! `p migrate`: rewrites a model from the syntax of P 3 to that of P 4.

use std::collections::{BTreeMap, BTreeSet};

use p_diag::{Diagnostic, codes};
use p_migrate::{Facts, Options};
use p_project::PROJECT_FILE;
use p_span::{SourceMap, Span};

use crate::compile::{CompileOptions, CompileOutput, compile};
use crate::host::Host;
use crate::migrate_project::{Moved, new_projects};

const USAGE: &str = "Usage: p migrate [PROJECT... | FILE.p...] [--check] [--default-buffer]

Rewrites the files of a P 3 model to the syntax of P 4, in place. The model has to compile. What each
file does stays the same, and so do its layout and its comments. What has no counterpart that is
always right, such as `null`, stays as it is, and p says where a person has to look. A .pproj becomes
a p.toml, and its files move to src/, spec/ and test/.

PROJECT is a folder with a p.toml, or a .pproj file. Without one, p looks for a p.toml in the current
folder and then in the folders above it. Name all .pproj files that include the same project in one
command, because that project changes too.

  --check           Change nothing, and exit with 1 if a file would change
  --default-buffer  Do not add `[buffer = queue]` to the machines
";

/// The new texts of the files of a model that change, and what a person has to look at.
pub struct Migrated {
    pub texts: BTreeMap<String, String>,
    pub notes: Vec<Diagnostic>,
    /// What the text does not show.
    pub hints: Vec<Diagnostic>,
    /// The files that stay as they are.
    pub kept: BTreeSet<String>,
    /// What it does with the machines that it may share with others.
    pub facts: Facts,
    pub source_map: SourceMap,
    /// The model in its new form.
    pub output: CompileOutput,
}

/// Migrates a model that compiles. Otherwise returns its errors as text.
pub fn migrate(
    host: &dyn Host,
    opts: &CompileOptions,
    mut options: Options,
) -> Result<Migrated, String> {
    let out = compile(host, opts);
    let render = |diagnostics: &[Diagnostic], sm: &SourceMap| -> String {
        diagnostics.iter().map(|d| d.render_pretty(sm)).collect()
    };
    let (true, Some(project), Some(program)) = (out.ok, &out.project, &out.program) else {
        return Err(render(&out.diagnostics, &out.source_map));
    };
    // Not those of other projects.
    let own = project.files().into_iter();
    let own = own.filter(|(_, package, _)| package.is_none_or(|p| p.name == project.name));
    let files: Vec<_> = own
        .filter_map(|(path, package, _)| {
            let others = package.iter().flat_map(|p| p.dependencies());
            let others: Vec<&str> = others.chain([p_diag::STD]).collect();
            let file = out.source_map.files().iter().find(|f| f.name == path)?;
            Some(p_syntax::parse_with_projects(file.id, &file.text, &others).file)
        })
        .collect();
    loop {
        let new = p_migrate::migrate(&out.source_map, &files, program, &options);
        let texts = new.texts.into_iter();
        let texts: BTreeMap<String, String> = texts
            .map(|(file, text)| (out.source_map.file(file).name.clone(), text))
            .collect();
        let changed = Changed {
            host,
            texts: &texts,
        };
        let again = compile(&changed, opts);
        if again.ok {
            let mut hints: Vec<Diagnostic> = project
                .ignored_foreign_files
                .iter()
                .map(|f| foreign(f))
                .collect();
            if !texts.is_empty() {
                hints.extend(number_choices(&new.number_choices));
                hints.extend(project.included_projects.first().map(|p| included(p)));
            }
            let names = files.iter().map(|f| &out.source_map.file(f.file).name);
            let kept = names.filter(|name| !texts.contains_key(*name));
            return Ok(Migrated {
                kept: kept.cloned().collect(),
                facts: new.facts,
                texts,
                notes: new.notes,
                hints,
                source_map: out.source_map,
                output: again,
            });
        }
        let known = options.open_tests.len();
        options.open_tests.extend(open_tests(&again));
        if options.open_tests.len() == known {
            let mut text = render(&again.diagnostics, &again.source_map);
            text += "error: `p migrate` would write a model with these errors, so it changed \
                     nothing. This is a mistake in p.\n";
            return Err(text);
        }
    }
}

fn foreign(path: &str) -> Diagnostic {
    let text = format!("P 4 cannot run '{path}'");
    let hint = Diagnostic::bare_warning(text).with_code(codes::P_UNSUPPORTED_FOREIGN);
    hint.with_help("write its functions in P or in Rust")
}

fn included(path: &str) -> Diagnostic {
    let text = format!("this also changes '{path}'");
    Diagnostic::bare_warning(text).with_help(
        "if other projects include it too, undo this and name them all in one command: `p migrate \
         A.pproj B.pproj`",
    )
}

/// Migrates projects that may share files, and returns what each of them says.
fn migrate_all(
    host: &dyn Host,
    projects: &[CompileOptions],
    options: &Options,
) -> Result<Vec<Migrated>, String> {
    let run = |options: &Options| -> Result<Vec<Migrated>, String> {
        let projects = projects.iter();
        projects
            .map(|p| migrate(host, p, options.clone()))
            .collect()
    };
    let mut all = run(options)?;
    let mut others = Facts::default();
    all.iter().for_each(|m| others.merge(&m.facts));
    if all.iter().any(|m| m.facts != others) {
        all = run(&Options {
            others,
            ..options.clone()
        })?;
    }
    for (n, a) in all.iter().enumerate() {
        for (path, text) in &a.texts {
            let differs = |b: &Migrated| {
                b.kept.contains(path) || b.texts.get(path).is_some_and(|other| other != text)
            };
            if let Some(b) = all.iter().position(differs) {
                let name = |n: usize| projects[n].pproj.as_deref().unwrap_or("");
                return Err(format!(
                    "error: '{path}' would have to become something else for '{}' than for '{}'\n",
                    name(n),
                    name(b)
                ));
            }
        }
    }
    if projects.len() > 1 {
        let is_shared = |hint: &Diagnostic| hint.message.starts_with("this also changes");
        all.iter_mut()
            .for_each(|m| m.hints.retain(|hint| !is_shared(hint)));
    }
    Ok(all)
}

/// Whether the model already counts on this cannot be seen, so it stays as it is.
fn number_choices(places: &[Span]) -> Option<Diagnostic> {
    let first = places.first()?;
    let text = "`choose(n)` can be `n` in P 4, but not in P 3";
    let text = match places.len() {
        1 => text.to_string(),
        n => format!("{text}; this is the first of {n} places"),
    };
    let hint = Diagnostic::warning(*first, text).with_code(codes::E_DEPRECATED_SYNTAX);
    Some(hint.with_help("write `choose(n - 1)` for the numbers of P 3"))
}

/// The tests that do not define something that the model leaves open. The old form of a test cannot
/// do that, and is only refused when it runs.
fn open_tests(out: &CompileOutput) -> Vec<String> {
    let missing = out.diagnostics.iter();
    let missing = missing.filter(|d| d.code == Some(codes::E_MISSING_DEFINITION));
    let texts: Vec<&str> = missing.map(|d| d.message.as_str()).collect();
    let tests = out.program.iter().flat_map(|p| &p.tests);
    let is_open = |name: &&str| texts.iter().any(|t| t.contains(&format!("test '{name}'")));
    let names = tests.map(|t| t.name.as_str()).filter(is_open);
    names.map(String::from).collect()
}

/// The files with their new texts.
struct Changed<'a> {
    host: &'a dyn Host,
    texts: &'a BTreeMap<String, String>,
}

impl Host for Changed<'_> {
    fn read_to_string(&self, path: &str) -> Result<String, String> {
        match self.texts.get(path) {
            Some(text) => Ok(text.clone()),
            None => self.host.read_to_string(path),
        }
    }

    fn exists(&self, path: &str) -> bool {
        self.host.exists(path)
    }

    fn is_dir(&self, path: &str) -> bool {
        self.host.is_dir(path)
    }

    fn read_dir(&self, dir: &str) -> Result<Vec<String>, String> {
        self.host.read_dir(dir)
    }

    fn canonicalize(&self, path: &str) -> Result<String, String> {
        self.host.canonicalize(path)
    }

    fn write_file(&mut self, path: &str, _: &str) -> Result<(), String> {
        Err(format!("'{path}' is only read here"))
    }

    fn write_stdout(&mut self, _: &str) {}

    fn write_stderr(&mut self, _: &str) {}
}

pub fn run_migrate_cmd(args: &[String], host: &mut dyn Host) -> i32 {
    let empty = CompileOptions {
        ignore_foreign_files: true,
        ..CompileOptions::default()
    };
    let mut projects = vec![empty.clone()];
    let mut options = Options::default();
    let mut is_check = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                host.write_stdout(USAGE);
                return 0;
            }
            "--check" => {
                is_check = true;
                i += 1;
            }
            "--default-buffer" => {
                options.keep_queues = false;
                i += 1;
            }
            arg => {
                let mut last = projects.len() - 1;
                let is_project = match arg.starts_with('-') {
                    true => matches!(arg, "--project" | "--pproj" | "-pp"),
                    false => !arg.ends_with(".p"),
                };
                if is_project && projects[last].pproj.is_some() {
                    projects.push(empty.clone());
                    last += 1;
                }
                let problem = match projects[last].take_project_arg(args, &mut i) {
                    Ok(true) => continue,
                    Ok(false) => format!("unrecognized option '{arg}'"),
                    Err(text) => text,
                };
                host.write_stderr(&format!("error: {problem}\n"));
                return 2;
            }
        }
    }

    let all = match migrate_all(host, &projects, &options) {
        Ok(all) => all,
        Err(text) => {
            host.write_stderr(&text);
            return 1;
        }
    };
    let texts: BTreeMap<&String, &String> = all.iter().flat_map(|m| &m.texts).collect();
    let roots = all.iter().filter_map(|m| {
        let root_file = m.output.project.as_ref()?.root_file.clone()?;
        root_file
            .to_ascii_lowercase()
            .ends_with(".pproj")
            .then_some((root_file, &m.output))
    });
    let roots: Vec<(String, &CompileOutput)> = roots.collect();
    let (moved, stays) = match new_projects(host, &roots) {
        Ok(moved) => (moved, None),
        Err(why) => (Moved::default(), Some(old_project(&roots[0].0, &why))),
    };
    let changed = match write(host, &texts, &moved, is_check) {
        Ok(changed) => changed,
        Err(text) => {
            host.write_stderr(&text);
            return 1;
        }
    };
    // What two projects say about the file that they share is said once.
    let render = |new: &Migrated, notes: &[Diagnostic]| -> Vec<String> {
        // The files have their new places by now.
        let mut sm = SourceMap::new();
        for file in new.source_map.files() {
            let place = moved.places.get(&file.name).filter(|_| !is_check);
            sm.add_file(place.unwrap_or(&file.name), file.text.as_str());
        }
        notes.iter().map(|n| n.render_pretty(&sm)).collect()
    };
    let mut said = BTreeSet::new();
    let stays = stays.map(|note| note.render_pretty(&SourceMap::new()));
    let notes = all
        .iter()
        .flat_map(|new| render(new, &new.notes))
        .chain(stays);
    let notes: Vec<String> = notes.filter(|note| said.insert(note.clone())).collect();
    let hints = all.iter().flat_map(|new| render(new, &new.hints));
    let hints: Vec<String> = hints.filter(|hint| said.insert(hint.clone())).collect();
    notes
        .iter()
        .chain(&hints)
        .for_each(|n| host.write_stderr(n));

    let files = |n: usize| {
        if n == 1 {
            "1 file".to_string()
        } else {
            format!("{n} files")
        }
    };
    let summary = match (changed, is_check) {
        (0, _) => "Nothing to rewrite".to_string(),
        (n, true) => format!("{} would change", files(n)),
        (n, false) => format!("Rewrote {}", files(n)),
    };
    let left = match notes.len() {
        0 => String::new(),
        1 => "; 1 place needs a person".to_string(),
        n => format!("; {n} places need a person"),
    };
    host.write_stdout(&format!("{summary}{left}\n"));
    i32::from(is_check && changed > 0)
}

/// Writes the new texts, each at its new place, and says so. Returns how many files change.
fn write(
    host: &mut dyn Host,
    texts: &BTreeMap<&String, &String>,
    moved: &Moved,
    is_check: bool,
) -> Result<usize, String> {
    let olds = texts.keys().copied().chain(moved.places.keys());
    let olds: BTreeSet<&String> = olds.chain(moved.projects.keys()).collect();
    let place = |old: &String| moved.places.get(old).or_else(|| moved.projects.get(old));
    if is_check {
        for old in &olds {
            let text = match place(old).filter(|new| new != old) {
                Some(new) => format!("{old} would become {new}\n"),
                None => format!("{old} is in the syntax of P 3\n"),
            };
            host.write_stdout(&text);
        }
        return Ok(olds.len());
    }
    // Everything has its new place before something goes.
    for old in &olds {
        let new = place(old).unwrap_or(old);
        let text = moved.texts.get(new).unwrap_or_else(|| texts[old]);
        host.write_file(new, text)
            .map_err(|e| format!("error: could not write '{new}': {e}\n"))?;
    }
    // `Src/A.p` and `src/A.p` can be the same file.
    let new_files = olds.iter().map(|old| place(old).unwrap_or(old));
    let new_files: Vec<_> = new_files.map(|new| host.canonicalize(new)).collect();
    for old in &olds {
        let Some(new) = place(old).filter(|new| new != old) else {
            host.write_stdout(&format!("{old}\n"));
            continue;
        };
        if !new_files.contains(&host.canonicalize(old)) {
            host.remove_file(old)
                .map_err(|e| format!("error: could not remove '{old}': {e}\n"))?;
        }
        host.write_stdout(&format!("{old} -> {new}\n"));
    }
    Ok(olds.len())
}

fn old_project(path: &str, why: &str) -> Diagnostic {
    let text = format!("'{path}' does not become a {PROJECT_FILE}: {why}");
    let note = Diagnostic::bare_warning(text).with_code(codes::E_DEPRECATED_SYNTAX);
    note.with_help(
        "a P 4 project is a folder with a `p.toml`, and with `src/`, `spec/` and `test/`",
    )
}
