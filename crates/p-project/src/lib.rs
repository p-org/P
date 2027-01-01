#![forbid(unsafe_code)]
//! P projects: reads `p.toml` and `.pproj`, and finds the source files, without direct file access.
//!
//! Strictly decoupled from `p-syntax` and `std::fs` (WASM-safe pure crate).

pub mod fs;
mod manifest;
mod package;
mod workspace;

use std::collections::{BTreeSet, VecDeque};

use p_diag::{Diagnostic, codes};
use p_span::SourceMap;

pub use crate::fs::ProjectFs;
pub use crate::manifest::{
    CheckSettings, Dependency, PROJECT_FILE, ProjectFile, Setting, Text, is_project_name,
    setting_names,
};
pub use crate::package::{Package, SHARED_FOLDERS, TEST_FOLDER};
pub use crate::workspace::{Workspace, find_workspace};

/// Parsed representation of a single `.pproj` XML manifest (no filesystem I/O).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectManifest {
    pub name: String,
    pub input_files: Vec<String>,
    pub include_projects: Vec<String>,
    pub foreign_files: Vec<String>,
    pub rust_foreign_files: Vec<String>,
}

/// Options controlling project discovery and foreign-file enforcement.
#[derive(Debug, Clone, Default)]
pub struct LoadOptions {
    /// If true, `.cs` and `.java` files are recorded in `ignored_foreign_files` instead of
    /// emitting a `P0004` error.
    pub ignore_foreign_files: bool,
}

/// The folder with the Rust code of a project with a `p.toml`.
pub const FOREIGN_FOLDER: &str = "foreign";

/// A project with the paths of all its files.
#[derive(Debug, Clone, Default)]
pub struct ResolvedProject {
    pub name: String,
    /// The `p.toml` or `.pproj`. A list of `.p` files has none.
    pub root_file: Option<String>,
    /// The project itself, followed by those that it depends on. Empty without a `p.toml`: then
    /// all files share their names.
    pub packages: Vec<Package>,
    /// Things to tell the user that are no errors.
    pub warnings: Vec<Diagnostic>,
    /// The files of all packages.
    pub p_files: Vec<String>,
    pub rust_foreign_files: Vec<String>,
    pub ignored_foreign_files: Vec<String>,
    pub included_projects: Vec<String>,
}

impl ResolvedProject {
    /// All files, each with the package that it belongs to and whether only the files of that
    /// package can use what it declares.
    pub fn files(&self) -> Vec<(&str, Option<&Package>, bool)> {
        if self.packages.is_empty() {
            return self.p_files.iter().map(|f| (&**f, None, false)).collect();
        }
        let mut files = Vec::with_capacity(self.p_files.len());
        for package in &self.packages {
            for (list, is_test) in [(&package.shared_files, false), (&package.test_files, true)] {
                files.extend(list.iter().map(|f| (&**f, Some(package), is_test)));
            }
        }
        files
    }
}

/// A `p.toml` that was read, with its text, which the places of its settings refer to.
#[derive(Debug, Clone)]
pub struct Manifest {
    pub file: ProjectFile,
    pub source_map: SourceMap,
}

/// Why there is no project to compile.
#[derive(Debug, Clone, Default)]
pub struct LoadError {
    pub diagnostics: Vec<Diagnostic>,
    /// The `p.toml` files that the diagnostics refer to.
    pub source_map: SourceMap,
}

impl From<Vec<Diagnostic>> for LoadError {
    fn from(diagnostics: Vec<Diagnostic>) -> Self {
        Self {
            diagnostics,
            source_map: SourceMap::new(),
        }
    }
}

impl From<Diagnostic> for LoadError {
    fn from(diagnostic: Diagnostic) -> Self {
        vec![diagnostic].into()
    }
}

/// Parses a `.pproj` XML document from text.
///
/// Supports `<ProjectName>`, `<InputFiles>` (`<PFile>` and `<InputFileName>`), and
/// `<IncludeProject>`. Other tags are ignored, such as `<OutputDir>`, `<Target>` and
/// `<pobserve-package>` in P 3 projects.
pub fn parse_pproj(xml: &str) -> Result<ProjectManifest, Diagnostic> {
    let doc = roxmltree::Document::parse(xml).map_err(|e| {
        Diagnostic::bare_error(format!("invalid .pproj XML: {e}")).with_code(codes::P_INVALID_XML)
    })?;
    let mut manifest = ProjectManifest::default();
    for node in doc.descendants().filter(|n| n.is_element()) {
        match node.tag_name().name() {
            "ProjectName" => {
                let text = element_text(node);
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    manifest.name = trimmed.to_string();
                }
            }
            "PFile" | "InputFileName" => {
                let text = element_text(node);
                let trimmed = text.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if is_legacy_foreign_path(trimmed) {
                    manifest.foreign_files.push(trimmed.to_string());
                } else if has_ext_ignore_case(trimmed, ".rs") {
                    manifest.rust_foreign_files.push(trimmed.to_string());
                } else {
                    manifest.input_files.push(trimmed.to_string());
                }
            }
            "IncludeProject" => {
                let text = element_text(node);
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    manifest.include_projects.push(trimmed.to_string());
                }
            }
            _ => {}
        }
    }
    Ok(manifest)
}

fn element_text(node: roxmltree::Node<'_, '_>) -> String {
    node.children()
        .filter(|c| c.is_text())
        .filter_map(|c| c.text())
        .collect()
}

/// The project file for a command without one: the `p.toml` of the current folder or of the nearest
/// folder above it, or else the only `.pproj` of the current folder.
pub fn find_project(fs: &dyn ProjectFs) -> Result<Option<String>, Diagnostic> {
    let here = fs.canonicalize(".").unwrap_or_else(|_| ".".to_string());
    if let Some(found) = project_file_in(fs, &here)? {
        return Ok(Some(found));
    }
    let mut folders = folders_above(&here);
    Ok(folders.find_map(|dir| existing_file(fs, &join_lexical(dir, PROJECT_FILE))))
}

/// The `p.toml` of the nearest folder that contains this file and has one, if the file is in one of
/// its folders.
pub fn find_project_of(fs: &dyn ProjectFs, file: &str) -> Option<String> {
    let file = fs.canonicalize(file).unwrap_or_else(|_| file.to_string());
    let root_file =
        folders_above(&file).find_map(|dir| existing_file(fs, &join_lexical(dir, PROJECT_FILE)))?;
    let folder = parent_dir(&root_file)?;
    let mut folders = package::SHARED_FOLDERS
        .iter()
        .chain([&package::TEST_FOLDER]);
    let is_inside = folders.any(|name| file.starts_with(&(join_lexical(folder, name) + "/")));
    is_inside.then_some(root_file)
}

/// The folders that contain `dir`, the nearest one first.
fn folders_above(dir: &str) -> impl Iterator<Item = &str> {
    std::iter::successors(parent_dir(dir), |dir| match *dir {
        "/" => None,
        dir => parent_dir(dir),
    })
}

fn existing_file(fs: &dyn ProjectFs, path: &str) -> Option<String> {
    (fs.exists(path) && !fs.is_dir(path)).then(|| path.to_string())
}

/// The `p.toml` of a folder, or else its only `.pproj`.
fn project_file_in(fs: &dyn ProjectFs, dir: &str) -> Result<Option<String>, Diagnostic> {
    if let Some(found) = existing_file(fs, &join_lexical(dir, PROJECT_FILE)) {
        return Ok(Some(found));
    }
    let mut pprojs = fs.read_dir(dir).unwrap_or_default();
    pprojs.retain(|path| has_ext_ignore_case(path, ".pproj") && !is_hidden_basename(path));
    pprojs.sort();
    match pprojs.len() {
        0 | 1 => Ok(pprojs.pop()),
        n => Err(Diagnostic::bare_error(format!(
            "'{dir}' has {n} .pproj files; name the one that you want"
        ))
        .with_code(codes::P_MISSING_PATH)),
    }
}

/// Loads the project that `path` stands for: a `p.toml`, a `.pproj`, or a folder with one of them.
/// A `.pproj` brings the files of all projects that it includes.
pub fn load_project(
    fs: &dyn ProjectFs,
    path: &str,
    opts: &LoadOptions,
) -> Result<ResolvedProject, LoadError> {
    let mut state = LoaderState::new(opts);
    let mut root_canon = resolve_existing_path(fs, None, path)?;
    if fs.is_dir(&root_canon) {
        root_canon = project_file_in(fs, &root_canon)?.ok_or_else(|| {
            let text = format!("no {PROJECT_FILE} in '{path}'");
            Diagnostic::bare_error(text)
                .with_code(codes::P_MISSING_PATH)
                .with_help("`p new` creates a project; for loose files, use `-pf`")
        })?;
    }
    if basename(&root_canon) == PROJECT_FILE {
        return load_toml(fs, root_canon, opts);
    }
    if !has_ext_ignore_case(&root_canon, ".pproj") {
        let text = format!("'{path}' is no project: name a {PROJECT_FILE}, its folder or a .pproj");
        return Err(Diagnostic::bare_error(text)
            .with_code(codes::P_MISSING_PATH)
            .into());
    }

    let root_manifest = state.visit_pproj(fs, &root_canon);
    if !state.errors.is_empty() {
        return Err(state.errors.into());
    }

    let name = root_manifest.map(|m| m.name).unwrap_or_default();

    Ok(ResolvedProject {
        name,
        root_file: Some(root_canon),
        packages: Vec::new(),
        warnings: Vec::new(),
        p_files: state.p_files,
        rust_foreign_files: state.rust_foreign_files,
        ignored_foreign_files: state.ignored_foreign_files,
        included_projects: state.included_projects,
    })
}

/// A `.pproj` with its own files, without those of the projects that it includes.
#[derive(Debug, Clone)]
pub struct OldProject {
    pub root_file: String,
    pub name: String,
    pub p_files: Vec<String>,
    pub rust_foreign_files: Vec<String>,
    pub included_projects: Vec<String>,
}

impl OldProject {
    pub fn folder(&self) -> &str {
        parent_dir(&self.root_file).unwrap_or(".")
    }
}

/// These `.pproj` files and all that they include, each once.
pub fn old_projects(
    fs: &dyn ProjectFs,
    root_files: &[String],
    opts: &LoadOptions,
) -> Result<Vec<OldProject>, LoadError> {
    let mut found: Vec<OldProject> = Vec::new();
    let mut todo: VecDeque<String> = root_files.iter().cloned().collect();
    while let Some(root_file) = todo.pop_front() {
        if found.iter().any(|p| p.root_file == root_file) {
            continue;
        }
        let text = fs.read_to_string(&root_file).map_err(|e| {
            let text = format!("failed to read '{root_file}': {e}");
            Diagnostic::bare_error(text).with_code(codes::P_MISSING_PATH)
        })?;
        let manifest = parse_pproj(&text)?;
        let folder = parent_dir(&root_file);
        let mut own = LoaderState::new(opts);
        own.collect_inputs(fs, folder, &manifest);
        if !own.errors.is_empty() {
            return Err(own.errors.into());
        }
        let included = manifest.include_projects.iter();
        let included = included.map(|p| resolve_existing_path(fs, folder, p));
        let included_projects = included.collect::<Result<Vec<_>, _>>()?;
        todo.extend(included_projects.iter().cloned());
        found.push(OldProject {
            root_file,
            name: manifest.name,
            p_files: own.p_files,
            rust_foreign_files: own.rust_foreign_files,
            included_projects,
        });
    }
    Ok(found)
}

/// Loads the project of a `p.toml` with the ones that it depends on.
fn load_toml(
    fs: &dyn ProjectFs,
    path: String,
    opts: &LoadOptions,
) -> Result<ResolvedProject, LoadError> {
    let packages = package::load_packages(fs, path, opts)?;
    let own = &packages[0];
    let dir = parent_dir(&own.root_file).unwrap_or(".");
    let folders = "src/, spec/ or test/";
    let mut outside = fs.read_dir(dir).unwrap_or_default();
    outside.retain(|p| has_ext_ignore_case(p, ".p") && !is_hidden_basename(p) && !fs.is_dir(p));
    outside.sort();
    if own.shared_files.is_empty() && own.test_files.is_empty() {
        let text = format!("the project '{}' has no .p file in {folders}", own.name);
        let error = Diagnostic::bare_error(text).with_code(codes::P_MISSING_PATH);
        return Err(match outside.first() {
            Some(file) => error.with_help(format!("move '{}' there", basename(file))),
            None => error,
        }
        .into());
    }
    let warnings = (outside.iter())
        .map(|file| {
            let text =
                format!("'{file}' is not in {folders}, so it does not belong to the project");
            Diagnostic::bare_warning(text).with_code(codes::P_FILE_OUTSIDE)
        })
        .collect();
    let files = |package: &Package| [&package.shared_files[..], &package.test_files].concat();
    Ok(ResolvedProject {
        name: own.name.clone(),
        root_file: Some(own.root_file.clone()),
        warnings,
        p_files: packages.iter().flat_map(files).collect(),
        rust_foreign_files: own.rust_foreign_files.clone(),
        ignored_foreign_files: own.ignored_foreign_files.clone(),
        included_projects: Vec::new(),
        packages,
    })
}

/// Discovers `.p` files directly from CLI-provided file or directory paths (`-pf`).
pub fn discover_from_paths(
    fs: &dyn ProjectFs,
    paths: &[String],
    opts: &LoadOptions,
) -> Result<ResolvedProject, LoadError> {
    let mut state = LoaderState::new(opts);
    for raw in paths {
        if is_legacy_foreign_path(raw) {
            state.record_legacy_foreign(raw);
            continue;
        }
        match resolve_existing_path(fs, None, raw) {
            Ok(canon) => state.collect_entry(fs, &canon, true),
            Err(d) => state.errors.push(d),
        }
    }
    if !state.errors.is_empty() {
        return Err(state.errors.into());
    }
    Ok(ResolvedProject {
        name: "Default".to_string(),
        root_file: None,
        packages: Vec::new(),
        warnings: Vec::new(),
        p_files: state.p_files,
        rust_foreign_files: state.rust_foreign_files,
        ignored_foreign_files: state.ignored_foreign_files,
        included_projects: Vec::new(),
    })
}

struct LoaderState<'a> {
    opts: &'a LoadOptions,
    active_stack: Vec<String>,
    visited_pprojs: BTreeSet<String>,
    visited_dirs: BTreeSet<String>,
    seen_p_files: BTreeSet<String>,
    seen_rust_files: BTreeSet<String>,
    seen_foreign_files: BTreeSet<String>,
    p_files: Vec<String>,
    rust_foreign_files: Vec<String>,
    ignored_foreign_files: Vec<String>,
    included_projects: Vec<String>,
    errors: Vec<Diagnostic>,
}

impl<'a> LoaderState<'a> {
    fn new(opts: &'a LoadOptions) -> Self {
        Self {
            opts,
            active_stack: Vec::new(),
            visited_pprojs: BTreeSet::new(),
            visited_dirs: BTreeSet::new(),
            seen_p_files: BTreeSet::new(),
            seen_rust_files: BTreeSet::new(),
            seen_foreign_files: BTreeSet::new(),
            p_files: Vec::new(),
            rust_foreign_files: Vec::new(),
            ignored_foreign_files: Vec::new(),
            included_projects: Vec::new(),
            errors: Vec::new(),
        }
    }

    /// Finds all files in these folders of a project. Nobody has to list them, and no folder has to
    /// exist.
    fn collect_folders(&mut self, fs: &dyn ProjectFs, dir: &str, folders: &[&str]) {
        for folder in folders {
            let folder = join_lexical(dir, folder);
            if fs.is_dir(&folder) {
                self.collect_entry(fs, &folder, true);
            }
        }
    }

    fn visit_pproj(&mut self, fs: &dyn ProjectFs, canon_pproj: &str) -> Option<ProjectManifest> {
        if let Some(pos) = self.active_stack.iter().position(|p| p == canon_pproj) {
            let mut chain: Vec<&str> = self.active_stack[pos..]
                .iter()
                .map(String::as_str)
                .collect();
            chain.push(canon_pproj);
            self.errors.push(
                Diagnostic::bare_error(format!(
                    "cyclic <IncludeProject> detected: {}",
                    chain.join(" -> ")
                ))
                .with_code(codes::P_INCLUDE_CYCLE),
            );
            return None;
        }
        if !self.visited_pprojs.insert(canon_pproj.to_string()) {
            return None;
        }

        let xml = match fs.read_to_string(canon_pproj) {
            Ok(s) => s,
            Err(e) => {
                self.errors.push(
                    Diagnostic::bare_error(format!("failed to read '{canon_pproj}': {e}"))
                        .with_code(codes::P_MISSING_PATH),
                );
                return None;
            }
        };

        let manifest = match parse_pproj(&xml) {
            Ok(m) => m,
            Err(d) => {
                self.errors.push(d);
                return None;
            }
        };

        self.active_stack.push(canon_pproj.to_string());
        let base_dir = parent_dir(canon_pproj);
        self.collect_inputs(fs, base_dir, &manifest);

        // Recursively resolve <IncludeProject> relative to this .pproj first, then CWD.
        for inc in &manifest.include_projects {
            match resolve_existing_path(fs, base_dir, inc) {
                Ok(inc_canon) => {
                    if !self.included_projects.contains(&inc_canon) {
                        self.included_projects.push(inc_canon.clone());
                    }
                    self.visit_pproj(fs, &inc_canon);
                }
                Err(d) => self.errors.push(d),
            }
        }

        self.active_stack.pop();
        Some(manifest)
    }

    /// Collects the files that this `.pproj` lists itself.
    fn collect_inputs(
        &mut self,
        fs: &dyn ProjectFs,
        base_dir: Option<&str>,
        manifest: &ProjectManifest,
    ) {
        // Enforce foreign-file policy on explicit manifest entries first.
        for foreign in &manifest.foreign_files {
            let resolved = resolve_candidate(fs, base_dir, foreign);
            self.record_legacy_foreign(&resolved);
        }

        for rust_file in &manifest.rust_foreign_files {
            match resolve_existing_path(fs, base_dir, rust_file) {
                Ok(canon) => {
                    if self.seen_rust_files.insert(canon.clone()) {
                        self.rust_foreign_files.push(canon);
                    }
                }
                Err(d) => self.errors.push(d),
            }
        }

        // Collect input files/directories declared in this manifest.
        for entry in &manifest.input_files {
            match resolve_existing_path(fs, base_dir, entry) {
                Ok(canon) => self.collect_entry(fs, &canon, true),
                Err(d) => self.errors.push(d),
            }
        }
    }

    fn collect_entry(&mut self, fs: &dyn ProjectFs, path: &str, explicit: bool) {
        if fs.is_dir(path) {
            let dir_key = fs.canonicalize(path).unwrap_or_else(|_| path.to_string());
            if !self.visited_dirs.insert(dir_key) {
                return;
            }
            let mut children = match fs.read_dir(path) {
                Ok(c) => c,
                Err(e) => {
                    self.errors.push(
                        Diagnostic::bare_error(format!("failed to read directory '{path}': {e}"))
                            .with_code(codes::P_MISSING_PATH),
                    );
                    return;
                }
            };
            children.sort();
            for child in children {
                if is_hidden_basename(&child) {
                    continue;
                }
                let canon = fs.canonicalize(&child).unwrap_or(child);
                self.collect_entry(fs, &canon, false);
            }
            return;
        }

        if is_hidden_basename(path) && !explicit {
            return;
        }

        if has_ext_ignore_case(path, ".p") {
            if self.seen_p_files.insert(path.to_string()) {
                self.p_files.push(path.to_string());
            }
        } else if is_legacy_foreign_path(path) {
            self.record_legacy_foreign(path);
        } else if has_ext_ignore_case(path, ".rs") {
            if self.seen_rust_files.insert(path.to_string()) {
                self.rust_foreign_files.push(path.to_string());
            }
        } else if has_ext_ignore_case(path, ".pproj") {
            // Recognized project manifest extension; nothing to collect as a source file here.
        } else if explicit {
            self.errors.push(
                Diagnostic::bare_error(format!(
                    "unrecognized project input file '{path}'; expected a directory or a '.p', '.pproj', or '.rs' file"
                ))
                .with_code(codes::P_MISSING_PATH),
            );
        }
    }

    fn record_legacy_foreign(&mut self, path: &str) {
        if !self.seen_foreign_files.insert(path.to_string()) {
            return;
        }
        if self.opts.ignore_foreign_files {
            self.ignored_foreign_files.push(path.to_string());
        } else {
            self.errors.push(
                Diagnostic::bare_error(format!(
                    "unsupported legacy C#/Java foreign file '{path}'; P 4.0 supports Rust foreign code only"
                ))
                .with_code(codes::P_UNSUPPORTED_FOREIGN)
                .with_help("pass --ignore-foreign-files to compile the P model without legacy .cs/.java files, or migrate the foreign code to Rust"),
            );
        }
    }
}

/// Reads the `p.toml` that `path` stands for: the file, or its folder. `None` for anything else.
pub fn load_manifest(fs: &dyn ProjectFs, path: &str) -> Result<Option<Manifest>, LoadError> {
    let file = match fs.is_dir(path) {
        true => join_lexical(path, PROJECT_FILE),
        false => path.to_string(),
    };
    let is_there = basename(&file) == PROJECT_FILE && fs.exists(&file);
    is_there.then(|| read_manifest(fs, &file)).transpose()
}

fn read_manifest(fs: &dyn ProjectFs, path: &str) -> Result<Manifest, LoadError> {
    let text = fs.read_to_string(path).map_err(|e| {
        let text = format!("failed to read '{path}': {e}");
        Diagnostic::bare_error(text).with_code(codes::P_MISSING_PATH)
    })?;
    let mut source_map = SourceMap::new();
    let id = source_map.add_file(path, text.as_str());
    match ProjectFile::parse(id, &text) {
        Ok(file) => Ok(Manifest { file, source_map }),
        Err(diagnostics) => Err(LoadError {
            diagnostics,
            source_map,
        }),
    }
}

fn resolve_candidate(fs: &dyn ProjectFs, base_dir: Option<&str>, raw: &str) -> String {
    let norm = normalize_slashes(raw);
    if !is_absolute(&norm)
        && let Some(dir) = base_dir
    {
        let joined = join_lexical(dir, &norm);
        if fs.exists(&joined) {
            return fs.canonicalize(&joined).unwrap_or(joined);
        }
    }
    if fs.exists(&norm) {
        return fs.canonicalize(&norm).unwrap_or(norm);
    }
    if let Some(dir) = base_dir
        && !is_absolute(&norm)
    {
        return join_lexical(dir, &norm);
    }
    norm
}

fn resolve_existing_path(
    fs: &dyn ProjectFs,
    base_dir: Option<&str>,
    raw: &str,
) -> Result<String, Diagnostic> {
    let norm = normalize_slashes(raw);
    if !is_absolute(&norm)
        && let Some(dir) = base_dir
    {
        let joined = join_lexical(dir, &norm);
        if fs.exists(&joined) {
            return fs.canonicalize(&joined).map_err(|e| {
                Diagnostic::bare_error(format!("failed to canonicalize '{joined}': {e}"))
                    .with_code(codes::P_MISSING_PATH)
            });
        }
    }
    if fs.exists(&norm) {
        return fs.canonicalize(&norm).map_err(|e| {
            Diagnostic::bare_error(format!("failed to canonicalize '{norm}': {e}"))
                .with_code(codes::P_MISSING_PATH)
        });
    }
    Err(
        Diagnostic::bare_error(format!("project input path not found: '{raw}'"))
            .with_code(codes::P_MISSING_PATH),
    )
}

fn normalize_slashes(path: &str) -> String {
    path.replace('\\', "/")
}

fn is_absolute(path: &str) -> bool {
    path.starts_with('/') || (path.len() >= 2 && path.as_bytes()[1] == b':')
}

fn parent_dir(path: &str) -> Option<&str> {
    let trimmed = path.trim_end_matches('/');
    trimmed.rsplit_once('/').map(|(parent, _)| {
        if parent.is_empty() && trimmed.starts_with('/') {
            "/"
        } else {
            parent
        }
    })
}

fn join_lexical(base: &str, rel: &str) -> String {
    let combined = if base == "/" {
        format!("/{rel}")
    } else if base.is_empty() {
        rel.to_string()
    } else {
        format!("{}/{rel}", base.trim_end_matches('/'))
    };
    normalize_lexical(&combined)
}

fn normalize_lexical(path: &str) -> String {
    let bytes = path.as_bytes();
    let (drive, rest) = if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        (Some(&path[..2]), &path[2..])
    } else {
        (None, path)
    };
    let abs = rest.starts_with('/');
    let mut stack: Vec<&str> = Vec::new();
    for seg in rest.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if let Some(last) = stack.last()
                    && *last != ".."
                {
                    stack.pop();
                    continue;
                }
                if !abs {
                    stack.push("..");
                }
            }
            s => stack.push(s),
        }
    }
    let joined = stack.join("/");
    match (drive, abs) {
        (Some(d), true) => format!("{d}/{joined}"),
        (Some(d), false) if joined.is_empty() => format!("{d}."),
        (Some(d), false) => format!("{d}{joined}"),
        (None, true) => format!("/{joined}"),
        (None, false) if joined.is_empty() => ".".to_string(),
        (None, false) => joined,
    }
}

fn basename(path: &str) -> &str {
    let trimmed = path.trim_end_matches('/');
    trimmed.rsplit('/').next().unwrap_or(trimmed)
}

fn is_hidden_basename(path: &str) -> bool {
    let name = basename(path);
    name.starts_with('.') && name != "." && name != ".."
}

fn has_ext_ignore_case(path: &str, ext: &str) -> bool {
    let pb = path.as_bytes();
    let eb = ext.as_bytes();
    if pb.len() < eb.len() {
        return false;
    }
    pb[pb.len() - eb.len()..].eq_ignore_ascii_case(eb)
}

fn is_legacy_foreign_path(path: &str) -> bool {
    has_ext_ignore_case(path, ".cs") || has_ext_ignore_case(path, ".java")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    struct MemFs {
        files: BTreeMap<String, String>,
        dirs: BTreeSet<String>,
        symlinks: BTreeMap<String, String>,
    }

    impl MemFs {
        fn new() -> Self {
            Self {
                files: BTreeMap::new(),
                dirs: BTreeSet::new(),
                symlinks: BTreeMap::new(),
            }
        }

        fn add_file(&mut self, path: &str, content: &str) {
            let norm = normalize_lexical(path);
            let mut cur = parent_dir(&norm);
            while let Some(d) = cur {
                if d.is_empty() {
                    break;
                }
                self.dirs.insert(d.to_string());
                if d == "/" {
                    break;
                }
                cur = parent_dir(d);
            }
            self.files.insert(norm, content.to_string());
        }

        fn add_dir_symlink(&mut self, link_path: &str, target_dir: &str) {
            let norm_link = normalize_lexical(link_path);
            let norm_target = normalize_lexical(target_dir);
            let mut cur = parent_dir(&norm_link);
            while let Some(d) = cur {
                if d.is_empty() {
                    break;
                }
                self.dirs.insert(d.to_string());
                if d == "/" {
                    break;
                }
                cur = parent_dir(d);
            }
            self.dirs.insert(norm_target.clone());
            self.symlinks.insert(norm_link, norm_target);
        }

        fn resolve_link(&self, path: &str) -> String {
            let norm = normalize_lexical(path);
            self.symlinks.get(&norm).cloned().unwrap_or(norm)
        }
    }

    impl ProjectFs for MemFs {
        fn read_to_string(&self, path: &str) -> Result<String, String> {
            let norm = self.resolve_link(path);
            self.files
                .get(&norm)
                .cloned()
                .ok_or_else(|| format!("missing file: {norm}"))
        }

        fn exists(&self, path: &str) -> bool {
            let norm = self.resolve_link(path);
            self.files.contains_key(&norm) || self.dirs.contains(&norm)
        }

        fn is_dir(&self, path: &str) -> bool {
            let norm = self.resolve_link(path);
            self.dirs.contains(&norm)
        }

        fn read_dir(&self, dir: &str) -> Result<Vec<String>, String> {
            let norm = self.resolve_link(dir);
            if !self.dirs.contains(&norm) {
                return Err(format!("not a directory: {norm}"));
            }
            let prefix = if norm == "/" {
                "/".to_string()
            } else {
                format!("{norm}/")
            };
            let mut out = BTreeSet::new();
            for p in self
                .files
                .keys()
                .chain(self.dirs.iter())
                .chain(self.symlinks.keys())
            {
                if let Some(rest) = p.strip_prefix(&prefix)
                    && !rest.is_empty()
                {
                    let child = rest.split('/').next().unwrap();
                    out.insert(format!("{prefix}{child}"));
                }
            }
            Ok(out.into_iter().collect())
        }

        fn canonicalize(&self, path: &str) -> Result<String, String> {
            Ok(self.resolve_link(path))
        }
    }

    #[test]
    fn parses_pfile_input_filename_and_unknown_tags() {
        let xml = r#"
<Project>
  <ProjectName>ClientServer</ProjectName>
  <InputFiles>
    <PFile>./PSrc/</PFile>
    <InputFileName>./PSrc/Server.p</InputFileName>
    <InputFileName>./Foreign/Helper.cs</InputFileName>
  </InputFiles>
  <OutputDir>./PGenerated/</OutputDir>
  <Target>PVerifier</Target>
  <pobserve-package>legacy.pkg</pobserve-package>
  <IncludeProject>../Shared/Shared.pproj</IncludeProject>
</Project>"#;
        let m = parse_pproj(xml).expect("valid pproj");
        assert_eq!(m.name, "ClientServer");
        assert_eq!(m.input_files, vec!["./PSrc/", "./PSrc/Server.p"]);
        assert_eq!(m.foreign_files, vec!["./Foreign/Helper.cs"]);
        assert_eq!(m.include_projects, vec!["../Shared/Shared.pproj"]);
    }

    #[test]
    fn detects_include_cycle() {
        let mut fs = MemFs::new();
        fs.add_file(
            "/proj/A.pproj",
            "<Project><ProjectName>A</ProjectName><IncludeProject>./B.pproj</IncludeProject></Project>",
        );
        fs.add_file(
            "/proj/B.pproj",
            "<Project><ProjectName>B</ProjectName><IncludeProject>./A.pproj</IncludeProject></Project>",
        );
        let errs = load_project(&fs, "/proj/A.pproj", &LoadOptions::default())
            .unwrap_err()
            .diagnostics;
        assert!(errs.iter().any(|e| e.code == Some(codes::P_INCLUDE_CYCLE)));
    }

    #[test]
    fn skips_hidden_dotfiles_and_rejects_foreign_unless_ignored() {
        let mut fs = MemFs::new();
        fs.add_file(
            "/app/App.pproj",
            "<Project><ProjectName>App</ProjectName><InputFiles><PFile>./PSrc/</PFile></InputFiles></Project>",
        );
        fs.add_file("/app/PSrc/Main.p", "machine M {}");
        fs.add_file("/app/PSrc/._Main.p", "appledouble garbage");
        fs.add_file("/app/PSrc/Helper.cs", "class Helper {}");

        let errs = load_project(&fs, "/app/App.pproj", &LoadOptions::default())
            .unwrap_err()
            .diagnostics;
        assert!(
            errs.iter()
                .any(|e| e.code == Some(codes::P_UNSUPPORTED_FOREIGN))
        );

        let proj = load_project(
            &fs,
            "/app/App.pproj",
            &LoadOptions {
                ignore_foreign_files: true,
            },
        )
        .expect("should succeed with ignore_foreign_files");
        assert_eq!(proj.p_files, vec!["/app/PSrc/Main.p"]);
        assert_eq!(proj.ignored_foreign_files, vec!["/app/PSrc/Helper.cs"]);
    }

    #[test]
    fn handles_multibyte_utf8_paths_without_slicing_panic() {
        assert!(has_ext_ignore_case("café.p", ".p"));
        assert!(has_ext_ignore_case("αβ.CS", ".cs"));
        assert!(!has_ext_ignore_case("café", ".cs"));
        assert!(!has_ext_ignore_case("é", ".java"));
        assert!(!has_ext_ignore_case("日本語", ".p"));
    }

    #[test]
    fn handles_directory_symlink_cycle_without_stack_overflow() {
        let mut fs = MemFs::new();
        fs.add_file(
            "/app/App.pproj",
            "<Project><ProjectName>App</ProjectName><InputFiles><PFile>./PSrc/</PFile></InputFiles></Project>",
        );
        fs.add_file("/app/PSrc/Main.p", "machine M {}");
        fs.add_file("/app/PSrc/sub/Sub.p", "machine S {}");
        // Direct self-loop and mutual parent loop
        fs.add_dir_symlink("/app/PSrc/self_loop", "/app/PSrc");
        fs.add_dir_symlink("/app/PSrc/sub/back_to_parent", "/app/PSrc");

        let proj = load_project(&fs, "/app/App.pproj", &LoadOptions::default())
            .expect("directory cycle must terminate cleanly");
        assert_eq!(
            proj.p_files,
            vec!["/app/PSrc/Main.p", "/app/PSrc/sub/Sub.p"]
        );
    }

    #[test]
    fn parses_xml_comments_inside_pproj_elements() {
        let xml = r#"
<Project>
  <ProjectName><!-- leading -->My<!-- mid -->App<!-- tail --></ProjectName>
  <InputFiles>
    <PFile><!-- comment -->./PSrc/</PFile>
    <InputFileName>./PSrc/<!-- nested -->Main.p</InputFileName>
  </InputFiles>
  <IncludeProject><!-- inc -->../Shared/Shared.pproj</IncludeProject>
</Project>"#;
        let m = parse_pproj(xml).expect("valid pproj with comments");
        assert_eq!(m.name, "MyApp");
        assert_eq!(m.input_files, vec!["./PSrc/", "./PSrc/Main.p"]);
        assert_eq!(m.include_projects, vec!["../Shared/Shared.pproj"]);
    }

    #[test]
    fn normalizes_windows_drive_prefixes_without_popping_drive() {
        assert_eq!(normalize_lexical("C:/a/../../b"), "C:/b");
        assert_eq!(normalize_lexical("C:/a/.."), "C:/");
        assert_eq!(normalize_lexical("C:/"), "C:/");
        assert_eq!(normalize_lexical("d:/x/./y/../z.p"), "d:/x/z.p");
        assert_eq!(normalize_lexical("C:a/../../b"), "C:../b");
        assert_eq!(normalize_lexical("/a/../../b"), "/b");
        assert_eq!(normalize_lexical("a/../../b"), "../b");
    }

    #[test]
    fn diagnoses_explicit_unrecognized_input_extension_but_ignores_dir_junk() {
        let mut fs = MemFs::new();
        fs.add_file(
            "/app/Bad.pproj",
            "<Project><ProjectName>Bad</ProjectName><InputFiles><PFile>./README.txt</PFile></InputFiles></Project>",
        );
        fs.add_file("/app/README.txt", "not a p file");
        let errs = load_project(&fs, "/app/Bad.pproj", &LoadOptions::default())
            .unwrap_err()
            .diagnostics;
        assert!(
            errs.iter()
                .any(|e| e.message.contains("unrecognized project input file")),
            "expected diagnostic for explicit unrecognized extension, got: {errs:?}"
        );

        // Non-explicit junk inside a directory is still silently skipped.
        let mut fs2 = MemFs::new();
        fs2.add_file(
            "/app/Good.pproj",
            "<Project><ProjectName>Good</ProjectName><InputFiles><PFile>./PSrc/</PFile></InputFiles></Project>",
        );
        fs2.add_file("/app/PSrc/Main.p", "machine M {}");
        fs2.add_file("/app/PSrc/README.txt", "notes");
        let proj = load_project(&fs2, "/app/Good.pproj", &LoadOptions::default())
            .expect("directory non-.p files should be ignored");
        assert_eq!(proj.p_files, vec!["/app/PSrc/Main.p"]);
    }
}
