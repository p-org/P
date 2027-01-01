//! `p migrate` for a `.pproj`: it becomes a `p.toml`, and its files move to `src/`, `spec/`, `test/`
//! and `foreign/`. A project that it includes gets a `p.toml` too, and its names get the name of the
//! project in front.

use std::collections::{BTreeMap, BTreeSet};

use p_diag::Severity;
use p_project::{
    FOREIGN_FOLDER, LoadOptions, OldProject, PROJECT_FILE, SHARED_FOLDERS, TEST_FOLDER,
    is_project_name, old_projects,
};
use p_sema::{Program, SymbolRef};
use p_span::{SourceMap, Span};
use p_syntax::TokenKind;

use crate::compile::{CompileOptions, CompileOutput, compile};
use crate::host::{Host, HostProjectFs, MemHost};

const SRC: &str = SHARED_FOLDERS[0];
const SPEC: &str = SHARED_FOLDERS[1];

/// What becomes of the files of some projects.
#[derive(Debug, Default)]
pub(crate) struct Moved {
    /// Where each file goes.
    pub places: BTreeMap<String, String>,
    /// The texts at the new places, also of each `p.toml`.
    pub texts: BTreeMap<String, String>,
    /// Each `.pproj`, and the `p.toml` that replaces it.
    pub projects: BTreeMap<String, String>,
}

/// A use of a name from another project.
struct Use {
    file: String,
    start: u32,
    from: usize,
}

/// The new projects for these `.pproj` files, each with its program in the new syntax. `Err`: why
/// they have to stay.
pub(crate) fn new_projects(
    host: &dyn Host,
    roots: &[(String, &CompileOutput)],
) -> Result<Moved, String> {
    let root_files: Vec<String> = roots.iter().map(|(path, _)| path.clone()).collect();
    let options = LoadOptions {
        ignore_foreign_files: true,
    };
    let projects = old_projects(&HostProjectFs(host), &root_files, &options);
    let projects = projects.map_err(|e| match e.diagnostics.into_iter().next() {
        Some(d) => d.message,
        None => "it cannot be read".to_string(),
    })?;
    let owners = owners(host, &projects)?;

    // Which names each project takes from others, and which files nobody else can see.
    let mut uses = Vec::new();
    let mut seen_from = BTreeSet::new();
    for (_, output) in roots {
        let Some(program) = &output.program else {
            continue;
        };
        for (used, declared) in names_used(program, &output.source_map) {
            let (user, file) = (name_of(output, used), name_of(output, declared));
            let (Some(&by), Some(&from)) = (owners.get(user), owners.get(file)) else {
                continue;
            };
            seen_from.insert((user, file));
            if by != from {
                uses.push(Use {
                    file: user.to_string(),
                    start: used.start,
                    from,
                });
            }
        }
    }
    let mut folders: BTreeMap<&str, (&str, String)> = BTreeMap::new();
    for (file, &owner) in &owners {
        folders.insert(file, new_place(&projects[owner], file)?);
    }
    loop {
        let is_test = |file: &str| folders[file].0 == TEST_FOLDER;
        let hidden = seen_from.iter().find(|(user, file)| {
            is_test(file) && (owners[*user] != owners[*file] || !is_test(user))
        });
        let Some((_, file)) = hidden else {
            break;
        };
        folders.entry(file).and_modify(|place| place.0 = SRC);
    }

    let mut needs: Vec<BTreeSet<usize>> = Vec::new();
    for (n, project) in projects.iter().enumerate() {
        let is_included = |p: &OldProject| project.included_projects.contains(&p.root_file);
        let included = (0..projects.len()).filter(|&other| is_included(&projects[other]));
        let used = uses.iter().filter(|u| owners[&*u.file] == n);
        needs.push(included.chain(used.map(|u| u.from)).collect());
    }
    let all_needs = with_further(&needs);
    let mut pairs = needs
        .iter()
        .enumerate()
        .flat_map(|(a, n)| n.iter().map(move |&b| (a, b)));
    if let Some((a, b)) = pairs.find(|&(a, b)| all_needs[b].contains(&a)) {
        let (a, b) = (&projects[a].root_file, &projects[b].root_file);
        return Err(format!("'{a}' and '{b}' use names of each other"));
    }
    for project in needs.iter().flatten().map(|&n| &projects[n]) {
        if let Some(file) = project.rust_foreign_files.first() {
            let user = "a project that others use cannot have Rust code";
            return Err(format!("{user}, such as '{file}'"));
        }
    }
    let names = names(&projects, &needs, &all_needs, roots, &owners);

    let mut moved = Moved::default();
    for (n, project) in projects.iter().enumerate() {
        let folder = project.folder();
        let mut text = format!("[project]\nname = \"{}\"\n", names[n]);
        if !needs[n].is_empty() {
            text += "\n[dependencies]\n";
        }
        for &other in &needs[n] {
            let path = path_between(folder, projects[other].folder());
            text += &format!("{} = {{ path = \"{path}\" }}\n", names[other]);
        }
        let toml = format!("{folder}/{PROJECT_FILE}");
        moved.texts.insert(toml.clone(), text);
        moved.projects.insert(project.root_file.clone(), toml);
    }
    for (file, (role, rest)) in &folders {
        let project = &projects[owners[*file]];
        let place = format!("{}/{role}/{rest}", project.folder());
        let old = roots.iter().find_map(|(_, output)| {
            let mut files = output.source_map.files().iter();
            files.find(|f| f.name == *file).map(|f| f.text.clone())
        });
        let mut text = match old {
            Some(text) => text,
            None => host.read_to_string(file)?,
        };
        let places = uses.iter().filter(|u| u.file == *file);
        let places: BTreeMap<u32, usize> = places.map(|u| (u.start, u.from)).collect();
        for (start, from) in places.into_iter().rev() {
            text.insert_str(start as usize, &format!("{}.", names[from]));
        }
        if let Some(first) = moved.places.iter().find(|(_, other)| **other == place) {
            return Err(format!(
                "'{file}' and '{}' would both be '{place}'",
                first.0
            ));
        }
        moved.places.insert(file.to_string(), place.clone());
        moved.texts.insert(place, text);
    }
    is_right(host, &projects, &moved)?;
    Ok(moved)
}

/// The project that each file belongs to.
fn owners(host: &dyn Host, projects: &[OldProject]) -> Result<BTreeMap<String, usize>, String> {
    let mut owners = BTreeMap::new();
    for (n, project) in projects.iter().enumerate() {
        let (folder, root_file) = (project.folder(), &project.root_file);
        if let Some(other) = projects[..n].iter().find(|p| p.folder() == folder) {
            let both = format!("'{}' and '{root_file}'", other.root_file);
            return Err(format!("{both} are in the same folder"));
        }
        if host.exists(&format!("{folder}/{PROJECT_FILE}")) {
            return Err(format!("'{folder}' has a {PROJECT_FILE} already"));
        }
        for file in project.p_files.iter().chain(&project.rust_foreign_files) {
            if let Some(other) = owners.insert(file.clone(), n) {
                let other: &OldProject = &projects[other];
                let both = format!("'{}' and to '{root_file}'", other.root_file);
                return Err(format!("'{file}' belongs to {both}"));
            }
        }
    }
    Ok(owners)
}

fn name_of(output: &CompileOutput, place: Span) -> &str {
    &output.source_map.file(place.file).name
}

/// Each use of a name that is declared outside of machines, and its declaration.
fn names_used(program: &Program, sm: &SourceMap) -> Vec<(Span, Span)> {
    let index = &program.index;
    let symbols = index.span_to_symbol.iter();
    symbols
        .filter_map(|&(used, symbol)| {
            let declared = match symbol {
                // `new M()` names the machine.
                SymbolRef::Interface(id) => program.interfaces[id.0 as usize].span,
                // `n` in `new M(n = 1)` belongs to the machine.
                SymbolRef::State(..) | SymbolRef::Var(_) => return None,
                _ => index.definition_of(symbol)?,
            };
            // In `Color.RED`, only `Color` is a name to look up.
            let before = &sm.file(used.file).text[..used.start as usize];
            (!before.trim_end().ends_with('.')).then_some((used, declared))
        })
        .collect()
}

/// The new folder of a file, and its path in there. The names of the folders tell what is in them:
/// `PSrc`, `PSpec`, `PTst`.
fn new_place(project: &OldProject, file: &str) -> Result<(&'static str, String), String> {
    let folder = format!("{}/", project.folder().trim_end_matches('/'));
    let Some(path) = file.strip_prefix(&folder) else {
        let root_file = &project.root_file;
        return Err(format!("'{file}' is not in the folder of '{root_file}'"));
    };
    if file.to_ascii_lowercase().ends_with(".rs") {
        let name = path.rsplit('/').next().unwrap_or(path);
        return Ok((FOREIGN_FOLDER, name.to_string()));
    }
    let mut rest = path;
    while let Some((first, inside)) = rest.split_once('/') {
        let name = first.to_ascii_lowercase();
        let role = match name.strip_prefix('p').unwrap_or(&name) {
            "src" => Some(SRC),
            "spec" | "specs" => Some(SPEC),
            "tst" | "test" | "tests" => Some(TEST_FOLDER),
            _ => None,
        };
        if let Some(role) = role {
            return Ok((role, inside.to_string()));
        }
        rest = inside;
    }
    Ok((SRC, path.to_string()))
}

/// The projects that each one needs, also through others.
fn with_further(needs: &[BTreeSet<usize>]) -> Vec<BTreeSet<usize>> {
    let mut all = needs.to_vec();
    for between in 0..all.len() {
        let further = all[between].clone();
        let users = all.iter_mut().filter(|n| n.contains(&between));
        users.for_each(|n| n.extend(&further));
    }
    all
}

/// The names of the new projects. Projects that are used together have different names, and nothing in
/// a project can have the name of one that it uses.
fn names(
    projects: &[OldProject],
    needs: &[BTreeSet<usize>],
    all_needs: &[BTreeSet<usize>],
    roots: &[(String, &CompileOutput)],
    owners: &BTreeMap<String, usize>,
) -> Vec<String> {
    // The names in each project.
    let mut declared = vec![BTreeSet::new(); projects.len()];
    for (_, output) in roots {
        let Some(program) = &output.program else {
            continue;
        };
        for &(at, symbol) in &program.index.span_to_symbol {
            let is_declared = program.index.definition_of(symbol) == Some(at);
            if let Some(&owner) = owners.get(name_of(output, at)).filter(|_| is_declared) {
                declared[owner].insert(output.source_map.file(at.file).slice(at));
            }
        }
    }
    let is_together = |a: usize, b: usize| {
        let mut users = all_needs.iter().enumerate();
        users.any(|(user, needs)| [a, b].iter().all(|n| user == *n || needs.contains(n)))
    };
    let mut names: Vec<String> = Vec::new();
    for (n, project) in projects.iter().enumerate() {
        let folder = project.folder().rsplit('/').next().unwrap_or_default();
        let mut own = [&project.name, folder].into_iter().map(as_name);
        let own = own.find(|name| is_project_name(name));
        let mut name = own.unwrap_or_else(|| "Project".to_string());
        let users = needs
            .iter()
            .zip(&declared)
            .filter(|(n2, _)| n2.contains(&n));
        let users: Vec<_> = users.map(|(_, names)| names).collect();
        let others = names.iter().enumerate();
        let others = others.filter(|(other, _)| is_together(*other, n));
        let others: Vec<&String> = others.map(|(_, name)| name).collect();
        while others.contains(&&name)
            || name == p_diag::STD
            || TokenKind::keyword(&name).is_some()
            || users.iter().any(|names| names.contains(&*name))
        {
            name += "Project";
        }
        names.push(name);
    }
    names
}

fn as_name(text: &str) -> String {
    let is_part = |c: char| c.is_ascii_alphanumeric() || c == '_';
    text.replace(|c| !is_part(c), "_")
}

/// The path to one folder from another one.
fn path_between(from: &str, to: &str) -> String {
    let (from, to): (Vec<&str>, Vec<&str>) = (from.split('/').collect(), to.split('/').collect());
    let same = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    let up = std::iter::repeat_n("..", from.len() - same);
    let path: Vec<&str> = up.chain(to[same..].iter().copied()).collect();
    path.join("/")
}

/// Compiles the new projects, and looks for files that would become a part of them.
fn is_right(host: &dyn Host, projects: &[OldProject], moved: &Moved) -> Result<(), String> {
    let mut new = MemHost::new();
    for (path, text) in &moved.texts {
        new.add_file(path, text.as_str());
    }
    // `Spec/A.p` and `spec/A.p` can be the same file.
    let own: BTreeSet<_> = (moved.places.keys())
        .map(|f| host.canonicalize(f))
        .collect();
    for project in projects {
        for role in [SRC, SPEC, TEST_FOLDER, FOREIGN_FOLDER] {
            let mut todo = vec![format!("{}/{role}", project.folder())];
            while let Some(path) = todo.pop() {
                if host.is_dir(&path) {
                    todo.extend(host.read_dir(&path)?);
                } else if [".p", ".rs"].iter().any(|end| path.ends_with(end))
                    && host.exists(&path)
                    && !own.contains(&host.canonicalize(&path))
                {
                    return Err(format!("'{path}' is not in '{}'", project.root_file));
                }
            }
        }
    }
    for (old, toml) in &moved.projects {
        let options = CompileOptions {
            pproj: Some(toml.clone()),
            ..CompileOptions::default()
        };
        let output = compile(&new, &options);
        let mut errors = output.diagnostics.iter();
        if let Some(error) = errors.find(|d| d.severity == Severity::Error) {
            return Err(format!("'{old}' would have this error: {}", error.message));
        }
    }
    Ok(())
}
