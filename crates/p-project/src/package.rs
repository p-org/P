//! A project with a `p.toml`, and the projects that it depends on.

use p_diag::{Diagnostic, codes};

use crate::manifest::{Dependency, PROJECT_FILE};
use crate::{
    FOREIGN_FOLDER, LoadError, LoadOptions, LoaderState, Manifest, ProjectFs, existing_file,
    join_lexical, parent_dir, read_manifest,
};

/// The folders with the P code that other projects can use, in the order in which they are read.
pub const SHARED_FOLDERS: [&str; 2] = ["src", "spec"];
/// The folder with the tests. Only the project itself can use what is in there.
pub const TEST_FOLDER: &str = "test";

/// One of the projects that are compiled together, each with its own names.
#[derive(Debug, Clone)]
pub struct Package {
    pub name: String,
    /// Its `p.toml`.
    pub root_file: String,
    pub manifest: Manifest,
    /// The files in `src/` and `spec/`.
    pub shared_files: Vec<String>,
    /// The files in `test/`. Those of a dependency are left out.
    pub test_files: Vec<String>,
    pub rust_foreign_files: Vec<String>,
    pub ignored_foreign_files: Vec<String>,
}

impl Package {
    /// The names of the projects whose names it can use, as `common.Timer`.
    pub fn dependencies(&self) -> impl Iterator<Item = &str> {
        let listed = self.manifest.file.dependencies.iter();
        listed.map(|dependency| dependency.name.text.as_str())
    }

    fn folder(&self) -> &str {
        parent_dir(&self.root_file).unwrap_or(".")
    }

    /// Reads a project without the ones that it depends on.
    fn read(
        fs: &dyn ProjectFs,
        root_file: String,
        is_dependency: bool,
        opts: &LoadOptions,
    ) -> Result<Self, LoadError> {
        let manifest = read_manifest(fs, &root_file)?;
        let Some(name) = manifest.file.name.as_ref().map(|name| name.text.clone()) else {
            let text = format!("'{root_file}' only lists other projects");
            let error = Diagnostic::bare_error(text).with_code(codes::P_MISSING_PATH);
            let help = "check them all with `p check --all`, or name the folder of one of them";
            return Err(error.with_help(help).into());
        };
        let folder = parent_dir(&root_file).unwrap_or(".");
        let mut found = LoaderState::new(opts);
        found.collect_folders(fs, folder, &SHARED_FOLDERS);
        let shared_files = std::mem::take(&mut found.p_files);
        if !is_dependency {
            found.collect_folders(fs, folder, &[TEST_FOLDER]);
        }
        let test_files = std::mem::take(&mut found.p_files);
        found.collect_folders(fs, folder, &[FOREIGN_FOLDER]);
        if !found.errors.is_empty() {
            return Err(found.errors.into());
        }
        Ok(Self {
            name,
            root_file,
            manifest,
            shared_files,
            test_files,
            rust_foreign_files: found.rust_foreign_files,
            ignored_foreign_files: found.ignored_foreign_files,
        })
    }

    /// An error at a place in the `p.toml`.
    fn error(&self, span: p_span::Span, code: &'static str, text: String, help: &str) -> LoadError {
        let error = Diagnostic::error(span, text).with_code(code);
        LoadError {
            diagnostics: vec![match help {
                "" => error,
                help => error.with_help(help),
            }],
            source_map: self.manifest.source_map.clone(),
        }
    }
}

/// Reads the project of this `p.toml` and all that it depends on, each once. The project itself is
/// the first.
pub(crate) fn load_packages(
    fs: &dyn ProjectFs,
    root_file: String,
    opts: &LoadOptions,
) -> Result<Vec<Package>, LoadError> {
    let mut packages = vec![Package::read(fs, root_file, false, opts)?];
    load_dependencies(fs, opts, &mut vec![0], &mut packages)?;
    Ok(packages)
}

/// `chain` leads from the project itself to the one whose dependencies are read.
fn load_dependencies(
    fs: &dyn ProjectFs,
    opts: &LoadOptions,
    chain: &mut Vec<usize>,
    packages: &mut Vec<Package>,
) -> Result<(), LoadError> {
    let user = chain[chain.len() - 1];
    for wanted in packages[user].manifest.file.dependencies.clone() {
        let root_file = find_dependency(fs, &packages[user], &wanted)?;
        let known = packages.iter().position(|p| p.root_file == root_file);
        if let Some(start) = chain.iter().position(|&i| Some(i) == known) {
            let names: Vec<&str> = (chain[start..].iter().chain([&chain[start]]))
                .map(|&i| packages[i].name.as_str())
                .collect();
            let text = match names.len() {
                2 => format!("the project '{}' depends on itself", names[0]),
                _ => format!(
                    "these projects depend on each other: {}",
                    names.join(" -> ")
                ),
            };
            let help = "move what both need into a third project";
            let help = if names.len() == 2 { "" } else { help };
            return Err(packages[user].error(wanted.name.span, codes::P_DEPENDENCY, text, help));
        }
        let index = match known {
            Some(index) => index,
            None => {
                packages.push(Package::read(fs, root_file, true, opts)?);
                packages.len() - 1
            }
        };
        check_dependency(opts, &packages[user], &wanted, &packages[index], packages)?;
        if known.is_none() {
            chain.push(index);
            load_dependencies(fs, opts, chain, packages)?;
            chain.pop();
        }
    }
    Ok(())
}

/// The `p.toml` that the path of a dependency stands for.
fn find_dependency(
    fs: &dyn ProjectFs,
    user: &Package,
    wanted: &Dependency,
) -> Result<String, LoadError> {
    let path = &wanted.path;
    if path.text.starts_with('/') {
        let text = format!("'{}' is only right on this computer", path.text);
        let help = "write the path from the folder of this file, such as `../common`";
        return Err(user.error(path.span, codes::P_DEPENDENCY, text, help));
    }
    let folder = join_lexical(user.folder(), &path.text);
    match existing_file(fs, &join_lexical(&folder, PROJECT_FILE)) {
        Some(file) => Ok(fs.canonicalize(&file).unwrap_or(file)),
        None => {
            let text = format!("no {PROJECT_FILE} in '{folder}'");
            Err(user.error(path.span, codes::P_MISSING_PATH, text, ""))
        }
    }
}

/// Whether `user` can use `other`, which it lists as `wanted`.
fn check_dependency(
    opts: &LoadOptions,
    user: &Package,
    wanted: &Dependency,
    other: &Package,
    all: &[Package],
) -> Result<(), LoadError> {
    let Package { name, .. } = other;
    let error = |text: String, help: &str| {
        Err(user.error(wanted.name.span, codes::P_DEPENDENCY, text, help))
    };
    if *name != wanted.name.text {
        let text = format!("the project in '{}' is called '{name}'", wanted.path.text);
        let help = format!("write `{name} = {{ path = \"{}\" }}`", wanted.path.text);
        return error(text, &help);
    }
    let is_other = |p: &&Package| p.name == *name && p.root_file != other.root_file;
    if let Some(same_name) = all.iter().find(is_other) {
        let (one, two) = (same_name.folder(), other.folder());
        let text = format!("two projects have the name '{name}': '{one}' and '{two}'");
        return error(text, "");
    }
    if other.shared_files.is_empty() {
        let text = format!("the project '{name}' has no .p file in src/ or spec/");
        return error(text, "");
    }
    let is_twice = |file: &&String| {
        let mut others = all.iter().filter(|p| p.root_file != other.root_file);
        others.any(|p| p.shared_files.contains(file) || p.test_files.contains(file))
    };
    if let Some(file) = other.shared_files.iter().find(is_twice) {
        let text = format!("'{file}' belongs to '{name}' and to another project");
        return error(text, "put the folders of projects next to each other");
    }
    match other.rust_foreign_files.first() {
        Some(file) if !opts.ignore_foreign_files => {
            let text = format!("the project '{name}' has Rust code: '{file}'");
            error(
                text,
                "Rust code only works in the project itself, not in a dependency",
            )
        }
        _ => Ok(()),
    }
}
