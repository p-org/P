#![forbid(unsafe_code)]
//! P project (`.pproj`) XML loader and host-abstracted source discovery.
//!
//! Strictly decoupled from `p-syntax` and `std::fs` (WASM-safe pure crate).

pub mod fs;

use std::collections::BTreeSet;

use p_diag::{Diagnostic, codes};

pub use crate::fs::ProjectFs;

/// Parsed representation of a single `.pproj` XML manifest (no filesystem I/O).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectManifest {
    pub name: String,
    pub output_dir: Option<String>,
    pub target: Option<String>,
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

/// Fully resolved project file graph after expanding `<IncludeProject>` and directory entries.
#[derive(Debug, Clone, Default)]
pub struct ResolvedProject {
    pub name: String,
    pub root_pproj: Option<String>,
    pub output_dir: Option<String>,
    pub target: Option<String>,
    pub p_files: Vec<String>,
    pub rust_foreign_files: Vec<String>,
    pub ignored_foreign_files: Vec<String>,
    pub included_projects: Vec<String>,
}

/// Parses a `.pproj` XML document from text.
///
/// Supports `<ProjectName>`, `<OutputDir>`, `<Target>`, `<InputFiles>` (`<PFile>` and
/// `<InputFileName>`), and `<IncludeProject>`, while tolerating unknown legacy tags such as
/// `<pobserve-package>`.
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
            "OutputDir" => {
                let text = element_text(node);
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    manifest.output_dir = Some(trimmed.to_string());
                }
            }
            "Target" => {
                let text = element_text(node);
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    manifest.target = Some(trimmed.to_string());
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

/// Resolves a `.pproj` manifest, its transitive `<IncludeProject>` dependencies, and all `.p`
/// source files through the zero-I/O [`ProjectFs`] abstraction.
pub fn load_project(
    fs: &dyn ProjectFs,
    pproj_path: &str,
    opts: &LoadOptions,
) -> Result<ResolvedProject, Vec<Diagnostic>> {
    let mut state = LoaderState::new(opts);
    let root_canon = match resolve_existing_path(fs, None, pproj_path) {
        Ok(p) => p,
        Err(d) => return Err(vec![d]),
    };

    let root_manifest = state.visit_pproj(fs, &root_canon);
    if !state.errors.is_empty() {
        return Err(state.errors);
    }

    let (name, output_dir, target) = match root_manifest {
        Some(m) => (m.name, m.output_dir, m.target),
        None => (String::new(), None, None),
    };

    Ok(ResolvedProject {
        name,
        root_pproj: Some(root_canon),
        output_dir,
        target,
        p_files: state.p_files,
        rust_foreign_files: state.rust_foreign_files,
        ignored_foreign_files: state.ignored_foreign_files,
        included_projects: state.included_projects,
    })
}

/// Discovers `.p` files directly from CLI-provided file or directory paths (`-pf`).
pub fn discover_from_paths(
    fs: &dyn ProjectFs,
    paths: &[String],
    opts: &LoadOptions,
) -> Result<ResolvedProject, Vec<Diagnostic>> {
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
        return Err(state.errors);
    }
    Ok(ResolvedProject {
        name: "Default".to_string(),
        root_pproj: None,
        output_dir: None,
        target: None,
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
        assert_eq!(m.output_dir.as_deref(), Some("./PGenerated/"));
        assert_eq!(m.target.as_deref(), Some("PVerifier"));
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
        let errs = load_project(&fs, "/proj/A.pproj", &LoadOptions::default()).unwrap_err();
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

        let errs = load_project(&fs, "/app/App.pproj", &LoadOptions::default()).unwrap_err();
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
  <OutputDir><!-- out -->./Out/</OutputDir>
  <Target><!-- tgt -->PChecker</Target>
  <IncludeProject><!-- inc -->../Shared/Shared.pproj</IncludeProject>
</Project>"#;
        let m = parse_pproj(xml).expect("valid pproj with comments");
        assert_eq!(m.name, "MyApp");
        assert_eq!(m.input_files, vec!["./PSrc/", "./PSrc/Main.p"]);
        assert_eq!(m.output_dir.as_deref(), Some("./Out/"));
        assert_eq!(m.target.as_deref(), Some("PChecker"));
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
        let errs = load_project(&fs, "/app/Bad.pproj", &LoadOptions::default()).unwrap_err();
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
