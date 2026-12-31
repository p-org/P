//! Which project a command works on, and what its `p.toml` says about `p check`.

use p_diag::Diagnostic;
use p_project::{
    LoadError, LoadOptions, Manifest, PROJECT_FILE, ResolvedProject, Text, discover_from_paths,
    find_project, find_project_of, load_manifest, load_project,
};
use p_syntax::TokenKind;

use crate::check::{CheckCliOptions, parse_check_args};
use crate::compile::CompileOptions;
use crate::host::{Host, HostProjectFs};

impl CompileOptions {
    /// Reads `args[*i]` and what belongs to it, if it says which project or which files to compile,
    /// and moves `i` behind it. All commands take these in the same way. An argument that starts
    /// with `-` and is something else gives `false`.
    pub fn take_project_arg(&mut self, args: &[String], i: &mut usize) -> Result<bool, String> {
        let arg = args[*i].as_str();
        *i += 1;
        match arg {
            "--project" | "--pproj" | "-pp" => {
                let path = args.get(*i).filter(|v| !v.starts_with('-'));
                let path = path.ok_or_else(|| format!("{arg} requires a path argument"))?;
                *i += 1;
                self.set_project(path)?;
            }
            "--pfiles" | "-pf" => {
                let files = args[*i..].iter().take_while(|v| !v.starts_with('-'));
                let before = self.pfiles.len();
                self.pfiles.extend(files.cloned());
                *i += self.pfiles.len() - before;
                if self.pfiles.len() == before {
                    return Err(format!(
                        "{arg} requires at least one file or directory path"
                    ));
                }
            }
            _ if arg.starts_with('-') => {
                *i -= 1;
                return Ok(false);
            }
            _ if arg.ends_with(".p") => self.pfiles.push(arg.to_string()),
            _ => self.set_project(arg)?,
        }
        if self.pproj.is_some() && !self.pfiles.is_empty() {
            return Err("name a project or .p files, not both".to_string());
        }
        Ok(true)
    }

    fn set_project(&mut self, path: &str) -> Result<(), String> {
        match self.pproj.replace(path.to_string()) {
            Some(first) => Err(format!("two projects: '{first}' and '{path}'")),
            None => Ok(()),
        }
    }
}

/// Finds and loads the project or the files that `opts` name. Without a name, it is the project of
/// the current folder, or of the nearest one above it with a `p.toml`.
pub(crate) fn load(host: &dyn Host, opts: &CompileOptions) -> Result<ResolvedProject, LoadError> {
    let fs = HostProjectFs(host);
    let load_opts = LoadOptions {
        ignore_foreign_files: opts.ignore_foreign_files,
    };
    if !opts.pfiles.is_empty() {
        return discover_from_paths(&fs, &opts.pfiles, &load_opts);
    }
    match project_path(host, opts)? {
        Some(path) => {
            let project = load_project(&fs, &path, &load_opts)?;
            for package in &project.packages {
                check_name(&package.manifest)?;
            }
            Ok(project)
        }
        None => {
            let text = format!("no {PROJECT_FILE} here or in a folder above");
            let help = "name a project or .p files, or create a project with `p new`";
            let error = Diagnostic::bare_error(text).with_code(p_diag::codes::P_MISSING_PATH);
            Err(error.with_help(help).into())
        }
    }
}

/// Other projects write the name in front of a `.`, so it cannot be a word that P reserves.
fn check_name(manifest: &Manifest) -> Result<(), LoadError> {
    let reserved = |name: &&Text| TokenKind::keyword(&name.text).is_some();
    let Some(name) = manifest.file.name.as_ref().filter(reserved) else {
        return Ok(());
    };
    let text = format!(
        "'{}' is a word of P, so it cannot be the name of a project",
        name.text
    );
    let error = Diagnostic::error(name.span, text).with_code(p_diag::codes::P_INVALID_TOML);
    Err(LoadError {
        diagnostics: vec![error],
        source_map: manifest.source_map.clone(),
    })
}

fn project_path(host: &dyn Host, opts: &CompileOptions) -> Result<Option<String>, Diagnostic> {
    match &opts.pproj {
        Some(path) => Ok(Some(path.clone())),
        None => find_project(&HostProjectFs(host)),
    }
}

/// The file or folder of the project that `opts` name, or of the one that is found without a name.
pub fn project_file(host: &dyn Host, opts: &CompileOptions) -> Option<String> {
    project_path(host, opts).ok()?
}

/// The projects whose names this file can use, as `common.Timer`. It belongs to the nearest project
/// above it.
pub fn projects_used_by(host: &dyn Host, file: &str) -> Result<Vec<String>, LoadError> {
    projects_used_in(host, find_project_of(&HostProjectFs(host), file))
}

/// The projects whose names a file of the current folder can use.
pub(crate) fn projects_used_here(host: &dyn Host) -> Result<Vec<String>, LoadError> {
    projects_used_in(host, find_project(&HostProjectFs(host))?)
}

fn projects_used_in(host: &dyn Host, project: Option<String>) -> Result<Vec<String>, LoadError> {
    let manifest = match project {
        Some(path) => load_manifest(&HostProjectFs(host), &path)?,
        None => None,
    };
    let listed = manifest.into_iter().flat_map(|m| m.file.dependencies);
    let listed = listed.map(|dependency| dependency.name.text);
    Ok(listed.chain([p_diag::STD.to_string()]).collect())
}

/// The `.rs` files of the project, for the runner of foreign code. Empty if there is no project;
/// compiling it says why.
pub fn foreign_rs_files(host: &dyn Host, opts: &CompileOptions) -> Vec<String> {
    let opts = CompileOptions {
        ignore_foreign_files: true,
        ..opts.clone()
    };
    load(host, &opts).map_or(Vec::new(), |project| project.rust_foreign_files)
}

/// Why `p check` cannot start on a project.
pub(crate) enum Refused {
    /// The command is wrong.
    Usage(String),
    /// The project is.
    Project(LoadError),
}

/// What a `p.toml` says about `p check`.
#[derive(Default)]
pub(crate) struct ProjectSettings {
    /// The name of the project. `None` for a `.pproj` and for loose files.
    pub project: Option<String>,
    /// The options that its settings stand for.
    pub args: Vec<String>,
}

/// The settings of the project that `opts` name, with those of their profile.
pub(crate) fn settings(
    host: &dyn Host,
    opts: &CheckCliOptions,
) -> Result<ProjectSettings, Refused> {
    let profile = opts.profile.as_deref();
    let Some(manifest) = manifest(host, &opts.compile).map_err(Refused::Project)? else {
        return match profile {
            Some(_) => {
                let text = format!("--profile needs a project with a {PROJECT_FILE}");
                Err(Refused::Usage(text))
            }
            None => Ok(ProjectSettings::default()),
        };
    };
    check_name(&manifest).map_err(Refused::Project)?;
    let project = manifest.file.name.as_ref().map(|name| name.text.clone());
    let check = &manifest.file.check;
    let Some(settings) = check.with_profile(profile) else {
        let known: Vec<&str> = (check.profiles.iter())
            .map(|(name, _)| name.text.as_str())
            .collect();
        let known = match known[..] {
            [] => format!("its {PROJECT_FILE} has none"),
            _ => format!("it has {}", known.join(", ")),
        };
        return Err(Refused::Usage(format!(
            "project '{}' has no profile '{}'; {known}",
            project.unwrap_or_default(),
            profile.unwrap_or_default()
        )));
    };
    // The option knows which values are right.
    let mistakes: Vec<Diagnostic> = (settings.iter())
        .filter_map(|setting| {
            let text = parse_check_args(&setting.args).err()?;
            Some(Diagnostic::error(setting.span, text).with_code(p_diag::codes::P_INVALID_TOML))
        })
        .collect();
    let args = settings.iter().flat_map(|setting| setting.args.clone());
    let args = args.collect();
    match mistakes.is_empty() {
        true => Ok(ProjectSettings { project, args }),
        false => Err(Refused::Project(LoadError {
            diagnostics: mistakes,
            source_map: manifest.source_map,
        })),
    }
}

/// The `p.toml` of the project that `opts` name.
fn manifest(host: &dyn Host, opts: &CompileOptions) -> Result<Option<Manifest>, LoadError> {
    if !opts.pfiles.is_empty() {
        return Ok(None);
    }
    match project_path(host, opts)? {
        Some(path) => load_manifest(&HostProjectFs(host), &path),
        None => Ok(None),
    }
}
