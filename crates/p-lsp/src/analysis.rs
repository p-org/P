//! Overlay workspace state, project discovery, and full-project analysis snapshots.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use p_diag::{Diagnostic, STD};
use p_driver::library::{LIBRARY, LibraryFile};
use p_driver::{CompileOptions, Host, HostProjectFs, compile};
use p_ir::CoreProgram;
use p_project::{LoadOptions, PROJECT_FILE, Package, ResolvedProject, load_project};
use p_sema::Program;
use p_span::{FileId, SourceFile, SourceMap};
use p_syntax::ast::TopDecl;
use rustc_hash::FxHashMap;

use crate::protocol::{
    TextDocumentContentChangeEvent, normalize_path, path_to_uri, position_to_offset, uri_to_path,
};

/// An open unsaved document tracked by the LSP server.
#[derive(Debug, Clone)]
pub struct OpenDoc {
    pub uri: String,
    pub path: String,
    pub version: i64,
    pub text: String,
}

/// Immutable snapshot of the most recent whole-project compilation + lint pass.
pub struct AnalysisSnapshot {
    pub trigger_uri: Option<String>,
    pub source_map: SourceMap,
    pub project: Option<ResolvedProject>,
    pub program: Option<Program>,
    pub core_ir: Option<CoreProgram>,
    pub diagnostics: Vec<Diagnostic>,
    pub lints: Vec<Diagnostic>,
    pub file_to_uri: FxHashMap<FileId, String>,
    pub uri_to_file: FxHashMap<String, FileId>,
}

impl AnalysisSnapshot {
    pub fn file_id_for_uri(&self, uri: &str) -> Option<FileId> {
        if let Some(&fid) = self.uri_to_file.get(uri) {
            return Some(fid);
        }
        let target_path = uri_to_path(uri).map(|p| canonical_or_normalized(&p))?;
        self.source_map
            .files()
            .iter()
            .find(|sf| canonical_or_normalized(&sf.name) == target_path)
            .map(|sf| sf.id)
    }

    /// The names of the projects that this file can use, with the library.
    pub fn projects_used_in(&self, file: &SourceFile) -> Vec<&str> {
        let mut packages = self.project.iter().flat_map(|p| &p.packages);
        let own = packages.find(|p| {
            let mut files = p.shared_files.iter().chain(&p.test_files);
            files.any(|path| *path == file.name)
        });
        let listed = own.into_iter().flat_map(Package::dependencies);
        listed.chain([STD]).collect()
    }

    /// What another project or the library declares, for the files that can use it.
    pub fn declarations_of(&self, project: &str) -> Vec<TopDecl> {
        let parse = |file, text: &str, others: &[&str]| {
            let parsed = p_syntax::parse_with_projects(file, text, others);
            parsed.file.decls
        };
        if project == STD {
            let files = LIBRARY.iter();
            return files.flat_map(|f| parse(FileId(0), f.text, &[])).collect();
        }
        let mut packages = self.project.iter().flat_map(|p| &p.packages);
        let Some(package) = packages.find(|p| p.name == project) else {
            return Vec::new();
        };
        let others: Vec<&str> = package.dependencies().chain([STD]).collect();
        let files = self.source_map.files().iter();
        files
            .filter(|file| package.shared_files.contains(&file.name))
            .flat_map(|file| parse(file.id, &file.text, &others))
            .collect()
    }

    pub fn uri_for_file(&self, fid: FileId) -> Option<&str> {
        self.file_to_uri.get(&fid).map(String::as_str)
    }
}

/// [`p_driver::Host`] adapter that overlays open unsaved LSP buffers on top of the local filesystem.
pub struct OverlayHost {
    overlays: FxHashMap<String, String>,
    overlay_dirs: BTreeSet<String>,
}

impl OverlayHost {
    pub fn from_open_docs(open_docs: &FxHashMap<String, OpenDoc>) -> Self {
        let mut overlays = FxHashMap::default();
        let mut overlay_dirs = BTreeSet::new();

        for doc in open_docs.values() {
            let norm = normalize_path(&doc.path);
            let canon = canonical_or_normalized(&norm);
            add_ancestor_dirs(&norm, &mut overlay_dirs);
            add_ancestor_dirs(&canon, &mut overlay_dirs);
            overlays.insert(norm, doc.text.clone());
            overlays.insert(canon, doc.text.clone());
        }

        Self {
            overlays,
            overlay_dirs,
        }
    }

    fn lookup_overlay(&self, path: &str) -> Option<&String> {
        let norm = normalize_path(path);
        if let Some(text) = self.overlays.get(&norm) {
            return Some(text);
        }
        let canon = canonical_or_normalized(&norm);
        if let Some(text) = self.overlays.get(&canon) {
            return Some(text);
        }
        None
    }

    fn is_overlay_dir(&self, path: &str) -> bool {
        let norm = normalize_path(path);
        if self.overlay_dirs.contains(&norm) {
            return true;
        }
        let canon = canonical_or_normalized(&norm);
        self.overlay_dirs.contains(&canon)
    }
}

impl Host for OverlayHost {
    fn read_to_string(&self, path: &str) -> Result<String, String> {
        if let Some(text) = self.lookup_overlay(path) {
            return Ok(text.clone());
        }
        std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))
    }

    fn exists(&self, path: &str) -> bool {
        if self.lookup_overlay(path).is_some() || self.is_overlay_dir(path) {
            return true;
        }
        Path::new(path).exists()
    }

    fn is_dir(&self, path: &str) -> bool {
        if self.is_overlay_dir(path) {
            return true;
        }
        Path::new(path).is_dir()
    }

    fn read_dir(&self, dir: &str) -> Result<Vec<String>, String> {
        let norm = normalize_path(dir);
        let mut entries = BTreeSet::new();
        let mut any_ok = false;

        if let Ok(rd) = std::fs::read_dir(&norm) {
            any_ok = true;
            for entry in rd.flatten() {
                entries.insert(normalize_path(&entry.path().to_string_lossy()));
            }
        }

        let canon = canonical_or_normalized(&norm);
        if self.overlay_dirs.contains(&norm) || self.overlay_dirs.contains(&canon) {
            any_ok = true;
            for base in [&norm, &canon] {
                let prefix = if base == "/" {
                    "/".to_string()
                } else {
                    format!("{base}/")
                };
                for p in self.overlays.keys().chain(self.overlay_dirs.iter()) {
                    if let Some(rest) = p.strip_prefix(&prefix)
                        && !rest.is_empty()
                    {
                        let child = rest.split('/').next().unwrap();
                        let joined = if norm == "/" {
                            format!("/{child}")
                        } else {
                            format!("{norm}/{child}")
                        };
                        entries.insert(joined);
                    }
                }
            }
        }

        if !any_ok {
            return Err(format!("failed to read directory '{norm}'"));
        }
        Ok(entries.into_iter().collect())
    }

    fn canonicalize(&self, path: &str) -> Result<String, String> {
        if let Ok(canon) = std::fs::canonicalize(path) {
            return Ok(normalize_path(&canon.to_string_lossy()));
        }
        if self.exists(path) {
            return Ok(canonical_or_normalized(path));
        }
        Err(format!("path does not exist: {path}"))
    }

    fn write_file(&mut self, _path: &str, _contents: &str) -> Result<(), String> {
        Err("OverlayHost is read-only".to_string())
    }

    fn write_stdout(&mut self, _text: &str) {}

    fn write_stderr(&mut self, _text: &str) {}
}

/// Manages open documents, workspace roots, diagnostic publication tracking, and analysis snapshots.
#[derive(Default)]
pub struct WorkspaceState {
    pub workspace_roots: Vec<String>,
    pub open_docs: FxHashMap<String, OpenDoc>,
    pub path_to_uri: FxHashMap<String, String>,
    pub published_uris: BTreeSet<String>,
    pub snapshot: Option<AnalysisSnapshot>,
    /// Where the files of the library are written, so that an editor can show them.
    pub library_folder: Option<PathBuf>,
}

impl WorkspaceState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_workspace_roots(&mut self, roots: Vec<String>) {
        self.workspace_roots = roots
            .into_iter()
            .map(|r| canonical_or_normalized(&r))
            .collect();
    }

    pub fn open_document(&mut self, uri: String, version: i64, text: String) {
        let path = uri_to_path(&uri).unwrap_or_else(|| uri.clone());
        let norm = normalize_path(&path);
        let canon = canonical_or_normalized(&norm);
        self.path_to_uri.insert(norm.clone(), uri.clone());
        self.path_to_uri.insert(canon, uri.clone());
        self.open_docs.insert(
            uri.clone(),
            OpenDoc {
                uri,
                path: norm,
                version,
                text,
            },
        );
    }

    /// Applies LSP content changes to an open document (or opens it if a full-text change arrives).
    ///
    /// Returns `false` when incremental (`range.is_some()`) changes arrive for an unopened URI.
    pub fn change_document(
        &mut self,
        uri: &str,
        version: i64,
        changes: &[TextDocumentContentChangeEvent],
    ) -> bool {
        if let Some(doc) = self.open_docs.get_mut(uri) {
            doc.version = version;
            for change in changes {
                apply_content_change(doc, change);
            }
            true
        } else if let Some(full_idx) = changes.iter().rposition(|c| c.range.is_none()) {
            self.open_document(uri.to_string(), version, changes[full_idx].text.clone());
            if let Some(doc) = self.open_docs.get_mut(uri) {
                for change in &changes[full_idx + 1..] {
                    apply_content_change(doc, change);
                }
            }
            true
        } else {
            // Incremental `didChange` on an unopened URI has no base text; ignore cleanly.
            false
        }
    }

    pub fn save_document(&mut self, uri: &str, text: Option<String>) {
        if let Some(new_text) = text
            && let Some(doc) = self.open_docs.get_mut(uri)
        {
            doc.text = new_text;
        }
    }

    pub fn close_document(&mut self, uri: &str) {
        if self.open_docs.remove(uri).is_some() {
            self.rebuild_path_to_uri();
        }
    }

    fn rebuild_path_to_uri(&mut self) {
        self.path_to_uri.clear();
        let mut docs: Vec<&OpenDoc> = self.open_docs.values().collect();
        docs.sort_by(|a, b| a.uri.cmp(&b.uri));
        for doc in docs {
            let norm = normalize_path(&doc.path);
            let canon = canonical_or_normalized(&norm);
            self.path_to_uri.insert(norm, doc.uri.clone());
            self.path_to_uri.insert(canon, doc.uri.clone());
        }
    }

    /// Returns the latest text of `uri` (preferring open unsaved buffers, then snapshot, then disk).
    pub fn document_text(&self, uri: &str) -> Option<String> {
        if let Some(doc) = self.open_docs.get(uri) {
            return Some(doc.text.clone());
        }
        if let Some(snap) = &self.snapshot
            && let Some(fid) = snap.file_id_for_uri(uri)
        {
            return Some(snap.source_map.file(fid).text.clone());
        }
        let path = uri_to_path(uri)?;
        std::fs::read_to_string(path).ok()
    }

    /// Writes a file of the library, unless it is there, and says where.
    fn write_library_file(&self, file: &LibraryFile) -> Option<String> {
        let folder = self.library_folder.as_ref()?;
        let path = folder.join(file.path.rsplit('/').next()?);
        if std::fs::read_to_string(&path).ok().as_deref() != Some(file.text) {
            std::fs::create_dir_all(folder).ok()?;
            std::fs::write(&path, file.text).ok()?;
        }
        Some(path.to_string_lossy().into_owned())
    }

    /// The projects whose names the document can use. `None`: its `p.toml` is wrong.
    pub fn projects_used_by(&self, uri: &str) -> Option<Vec<String>> {
        let Some(path) = uri_to_path(uri) else {
            return Some(Vec::new());
        };
        let host = OverlayHost::from_open_docs(&self.open_docs);
        p_driver::projects_used_by(&host, &path).ok()
    }

    pub fn document_version(&self, uri: &str) -> Option<i64> {
        self.open_docs.get(uri).map(|d| d.version)
    }

    /// Re-analyzes the project containing `trigger_uri` (or all open `.p` files if standalone)
    /// and caches the resulting [`AnalysisSnapshot`].
    pub fn analyze(&mut self, trigger_uri: Option<&str>) -> &AnalysisSnapshot {
        let host = OverlayHost::from_open_docs(&self.open_docs);

        let trigger_path = trigger_uri.and_then(|u| {
            self.open_docs
                .get(u)
                .map(|d| d.path.clone())
                .or_else(|| uri_to_path(u))
        });

        let opts = match trigger_path.as_deref() {
            Some(path) => self.discover_compile_options(&host, path),
            None => self.fallback_compile_options(&host),
        };

        let mut snapshot = if opts.pproj.is_none() && opts.pfiles.is_empty() {
            AnalysisSnapshot {
                trigger_uri: trigger_uri.map(String::from),
                source_map: SourceMap::new(),
                project: None,
                program: None,
                core_ir: None,
                diagnostics: Vec::new(),
                lints: Vec::new(),
                file_to_uri: FxHashMap::default(),
                uri_to_file: FxHashMap::default(),
            }
        } else {
            let out = compile(&host, &opts);
            let lints = out
                .core_ir
                .as_ref()
                .map(p_lint::lint_program)
                .unwrap_or_default();

            let mut file_to_uri = FxHashMap::default();
            let mut uri_to_file = FxHashMap::default();
            for sf in out.source_map.files() {
                if let Some(file) = LIBRARY.iter().find(|file| file.path == sf.name) {
                    if let Some(path) = self.write_library_file(file) {
                        file_to_uri.insert(sf.id, path_to_uri(&path));
                    }
                    continue;
                }
                let norm = normalize_path(&sf.name);
                let canon = canonical_or_normalized(&norm);
                let uri = self
                    .path_to_uri
                    .get(&norm)
                    .or_else(|| self.path_to_uri.get(&canon))
                    .cloned()
                    .unwrap_or_else(|| path_to_uri(&sf.name));
                file_to_uri.insert(sf.id, uri.clone());
                uri_to_file.insert(uri, sf.id);
            }

            AnalysisSnapshot {
                trigger_uri: trigger_uri.map(String::from),
                source_map: out.source_map,
                project: out.project,
                program: out.program,
                core_ir: out.core_ir,
                diagnostics: out.diagnostics,
                lints,
                file_to_uri,
                uri_to_file,
            }
        };

        // Ensure trigger_uri is mapped if it was present under a slightly different path spelling.
        if let Some(tu) = trigger_uri
            && !snapshot.uri_to_file.contains_key(tu)
            && let Some(fid) = snapshot.file_id_for_uri(tu)
        {
            snapshot.uri_to_file.insert(tu.to_string(), fid);
            snapshot.file_to_uri.insert(fid, tu.to_string());
        }

        self.snapshot = Some(snapshot);
        self.snapshot.as_ref().expect("snapshot just stored")
    }

    fn discover_compile_options(&self, host: &OverlayHost, trigger_path: &str) -> CompileOptions {
        let trigger_canon = canonical_or_normalized(trigger_path);
        let load_opts = LoadOptions {
            ignore_foreign_files: true,
        };
        let fs = HostProjectFs(host);

        // Determine the upper-bound stop directory if a workspace root encloses trigger_canon.
        let stop_root = self
            .workspace_roots
            .iter()
            .filter(|r| is_path_within(&trigger_canon, r))
            .max_by_key(|r| r.len())
            .cloned();

        // Walk upward from the file's parent directory looking for a project that includes it.
        let mut cur = parent_of(&trigger_canon).map(String::from);
        let mut steps = 0usize;
        while let Some(dir) = cur {
            for project in project_files_in(host, &dir) {
                let includes_trigger = match load_project(&fs, &project, &load_opts) {
                    Ok(resolved) => (resolved.p_files.iter())
                        .any(|f| canonical_or_normalized(f) == trigger_canon),
                    // The mistake is inside of a `p.toml`, and the user should see it.
                    Err(failed) => !failed.source_map.files().is_empty(),
                };
                if includes_trigger {
                    return CompileOptions {
                        pproj: Some(project),
                        ignore_foreign_files: true,
                        ..CompileOptions::default()
                    };
                }
            }

            if let Some(ref root) = stop_root
                && dir == *root
            {
                break;
            }
            if dir == "/" || steps >= 16 {
                break;
            }
            cur = parent_of(&dir).map(String::from);
            steps += 1;
        }

        // No enclosing project includes this file: compile open `.p` files in the same directory
        // (always including the trigger file itself).
        let trigger_dir = parent_of(&trigger_canon).map(String::from);
        let mut pfiles: BTreeSet<String> = BTreeSet::new();
        pfiles.insert(trigger_path.to_string());
        for doc in self.open_docs.values() {
            if doc.path.ends_with(".p") {
                let doc_canon = canonical_or_normalized(&doc.path);
                if parent_of(&doc_canon).map(String::from) == trigger_dir {
                    pfiles.insert(doc.path.clone());
                }
            }
        }

        CompileOptions {
            pfiles: pfiles.into_iter().collect(),
            ignore_foreign_files: true,
            ..CompileOptions::default()
        }
    }

    fn fallback_compile_options(&self, host: &OverlayHost) -> CompileOptions {
        for root in &self.workspace_roots {
            if let Some(project) = project_files_in(host, root).into_iter().next() {
                return CompileOptions {
                    pproj: Some(project),
                    ignore_foreign_files: true,
                    ..CompileOptions::default()
                };
            }
        }
        let pfiles: Vec<String> = self
            .open_docs
            .values()
            .filter(|d| d.path.ends_with(".p"))
            .map(|d| d.path.clone())
            .collect();
        CompileOptions {
            pfiles,
            ignore_foreign_files: true,
            ..CompileOptions::default()
        }
    }
}

/// The `p.toml` of a folder, and then its `.pproj` files.
fn project_files_in(host: &OverlayHost, dir: &str) -> Vec<String> {
    let mut files = host.read_dir(dir).unwrap_or_default();
    files.retain(|path| path.ends_with(".pproj") || is_project_file(path));
    files.sort_by_key(|path| (!is_project_file(path), path.clone()));
    files
}

fn is_project_file(path: &str) -> bool {
    path.rsplit('/').next() == Some(PROJECT_FILE)
}

fn apply_content_change(doc: &mut OpenDoc, change: &TextDocumentContentChangeEvent) {
    match change.range {
        None => {
            doc.text = change.text.clone();
        }
        Some(range) => {
            let sf = SourceFile::new(FileId(0), doc.path.clone(), doc.text.clone());
            let mut start = (position_to_offset(&sf, range.start) as usize).min(doc.text.len());
            while start > 0 && !doc.text.is_char_boundary(start) {
                start -= 1;
            }
            let mut end =
                (position_to_offset(&sf, range.end) as usize).clamp(start, doc.text.len());
            while end > start && !doc.text.is_char_boundary(end) {
                end -= 1;
            }
            doc.text.replace_range(start..end, &change.text);
        }
    }
}

pub fn canonical_or_normalized(path: &str) -> String {
    if let Ok(canon) = std::fs::canonicalize(path) {
        return normalize_path(&canon.to_string_lossy());
    }
    let norm = normalize_path(path);
    let mut tail: Vec<&str> = Vec::new();
    let mut cur = norm.as_str();
    while let Some((parent, name)) = split_last_segment(cur) {
        tail.push(name);
        if let Ok(canon_parent) = std::fs::canonicalize(parent) {
            let mut joined = normalize_path(&canon_parent.to_string_lossy());
            for seg in tail.iter().rev() {
                if !joined.ends_with('/') {
                    joined.push('/');
                }
                joined.push_str(seg);
            }
            return normalize_path(&joined);
        }
        if parent == "/" || parent == cur {
            break;
        }
        cur = parent;
    }
    norm
}

fn split_last_segment(path: &str) -> Option<(&str, &str)> {
    let trimmed = path.trim_end_matches('/');
    let (parent, name) = trimmed.rsplit_once('/')?;
    if name.is_empty() {
        return None;
    }
    let parent_dir = if parent.is_empty() && trimmed.starts_with('/') {
        "/"
    } else if parent.is_empty() {
        return None;
    } else {
        parent
    };
    Some((parent_dir, name))
}

fn parent_of(path: &str) -> Option<&str> {
    let trimmed = path.trim_end_matches('/');
    trimmed.rsplit_once('/').map(|(p, _)| {
        if p.is_empty() && trimmed.starts_with('/') {
            "/"
        } else {
            p
        }
    })
}

fn add_ancestor_dirs(path: &str, dirs: &mut BTreeSet<String>) {
    let mut cur = parent_of(path);
    while let Some(d) = cur {
        if d.is_empty() {
            break;
        }
        dirs.insert(d.to_string());
        if d == "/" {
            break;
        }
        cur = parent_of(d);
    }
}

fn is_path_within(path: &str, root: &str) -> bool {
    if path == root {
        return true;
    }
    let prefix = if root == "/" {
        "/".to_string()
    } else {
        format!("{}/", root.trim_end_matches('/'))
    };
    path.starts_with(&prefix)
}
