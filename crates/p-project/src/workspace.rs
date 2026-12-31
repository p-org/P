//! Several projects in one repository: a `p.toml` above them lists their folders.

use p_diag::{Diagnostic, codes};

use crate::manifest::{PROJECT_FILE, Text};
use crate::{
    LoadError, Manifest, ProjectFs, basename, existing_file, folders_above, is_hidden_basename,
    join_lexical, parent_dir, read_manifest,
};

/// The projects that a `p.toml` lists.
#[derive(Debug, Clone)]
pub struct Workspace {
    /// The `p.toml` with the list.
    pub root_file: String,
    /// The `p.toml` of each project, each once, in the order of the list, and for a `*` by name. If
    /// the one with the list is a project, too, it is the first.
    pub projects: Vec<String>,
}

/// Finds the projects of a workspace. `path` is its folder or `p.toml`. Without a path, it is the
/// nearest one that lists projects, from the current folder upwards.
pub fn find_workspace(fs: &dyn ProjectFs, path: Option<&str>) -> Result<Workspace, LoadError> {
    let missing = |text: String| {
        let help =
            "a workspace has a table `[workspace]` with `projects = [\"client\", \"server\"]`";
        let error = Diagnostic::bare_error(text).with_code(codes::P_MISSING_PATH);
        LoadError::from(error.with_help(help))
    };
    if let Some(path) = path {
        let file = match basename(path) == PROJECT_FILE {
            true => path.to_string(),
            false => join_lexical(path, PROJECT_FILE),
        };
        let file = fs.canonicalize(&file).unwrap_or(file);
        if existing_file(fs, &file).is_none() {
            return Err(missing(format!("no {PROJECT_FILE} in '{path}'")));
        }
        let manifest = read_manifest(fs, &file)?;
        return match &manifest.file.workspace {
            Some(folders) => expand(fs, &file, folders, &manifest),
            None => Err(missing(format!("'{file}' lists no projects"))),
        };
    }
    let here = fs.canonicalize(".").unwrap_or_else(|_| ".".to_string());
    for dir in std::iter::once(here.as_str()).chain(folders_above(&here)) {
        let Some(file) = existing_file(fs, &join_lexical(dir, PROJECT_FILE)) else {
            continue;
        };
        let manifest = read_manifest(fs, &file)?;
        if let Some(folders) = &manifest.file.workspace {
            return expand(fs, &file, folders, &manifest);
        }
    }
    Err(missing(format!(
        "no {PROJECT_FILE} here or in a folder above lists projects"
    )))
}

fn expand(
    fs: &dyn ProjectFs,
    root_file: &str,
    folders: &[Text],
    manifest: &Manifest,
) -> Result<Workspace, LoadError> {
    let base = parent_dir(root_file).unwrap_or(".");
    let (mut projects, mut errors) = (Vec::new(), Vec::new());
    if manifest.file.name.is_some() {
        projects.push(root_file.to_string());
    }
    for wanted in folders {
        let mut found = vec![base.to_string()];
        for part in wanted.text.split('/').filter(|part| !part.is_empty()) {
            found = match part {
                "*" => found.iter().flat_map(|dir| folders_in(fs, dir)).collect(),
                _ => found.iter().map(|dir| join_lexical(dir, part)).collect(),
            };
        }
        let files: Vec<String> = (found.iter())
            .filter_map(|dir| existing_file(fs, &join_lexical(dir, PROJECT_FILE)))
            .map(|file| fs.canonicalize(&file).unwrap_or(file))
            .collect();
        let problem = if wanted.text.starts_with('/') {
            Some("the folder of a project has to be below the workspace")
        } else if wanted
            .text
            .split('/')
            .any(|part| part != "*" && part.contains('*'))
        {
            Some("'*' stands for a whole name of a folder")
        } else if files.is_empty() {
            Some("no project there: no folder with a p.toml")
        } else {
            None
        };
        if let Some(problem) = problem {
            let text = format!("'{}': {problem}", wanted.text);
            errors.push(Diagnostic::error(wanted.span, text).with_code(codes::P_MISSING_PATH));
        }
        for file in files {
            if !projects.contains(&file) {
                projects.push(file);
            }
        }
    }
    if !errors.is_empty() {
        return Err(LoadError {
            diagnostics: errors,
            source_map: manifest.source_map.clone(),
        });
    }
    Ok(Workspace {
        root_file: root_file.to_string(),
        projects,
    })
}

/// The folders directly in `dir`, by name.
fn folders_in(fs: &dyn ProjectFs, dir: &str) -> Vec<String> {
    let mut folders = fs.read_dir(dir).unwrap_or_default();
    folders.retain(|path| !is_hidden_basename(path));
    folders.sort();
    folders
}
