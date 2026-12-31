//! End-to-end pure P compilation pipeline (`p-project` -> `p-syntax` -> `p-sema` -> `p-ir`).

use std::collections::BTreeSet;

use p_diag::{Diagnostic, JsonDiagnostic, STD, Severity, codes};
use p_ir::{CoreProgram, LowerOptions};
use p_project::ResolvedProject;
use p_sema::{Program, Projects};
use p_span::SourceMap;
use serde::Serialize;

use crate::JSON_SCHEMA_VERSION;
use crate::host::Host;
use crate::{library, project};

/// Options controlling `p compile`.
#[derive(Debug, Clone, Default)]
pub struct CompileOptions {
    /// The project: a `p.toml`, a `.pproj`, or a folder with one of them. Without it and without
    /// `pfiles`, the project of the current folder.
    pub pproj: Option<String>,
    /// Single `.p` files, or folders with such files.
    pub pfiles: Vec<String>,
    pub project_name: Option<String>,
    pub output_dir: Option<String>,
    pub strict_errors: bool,
    pub json: bool,
    pub ignore_foreign_files: bool,
    pub inline_helpers: bool,
}

/// Versioned JSON compile report (Contract 2, `schema_version = 1`).
#[derive(Debug, Serialize)]
pub struct CompileReport {
    pub schema_version: u32,
    pub ok: bool,
    pub diagnostics: Vec<JsonDiagnostic>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub lints: Vec<JsonDiagnostic>,
}

/// Complete output of an in-memory or host-backed compilation run.
pub struct CompileOutput {
    pub ok: bool,
    pub source_map: SourceMap,
    pub project: Option<ResolvedProject>,
    pub program: Option<Program>,
    pub core_ir: Option<CoreProgram>,
    pub diagnostics: Vec<Diagnostic>,
    pub lints: Vec<Diagnostic>,
}

/// Renders diagnostics into a versioned JSON [`CompileReport`].
pub fn build_compile_report(sm: &SourceMap, diagnostics: &[Diagnostic]) -> CompileReport {
    build_compile_report_with_lints(sm, diagnostics, &[])
}

/// Renders diagnostics and static lints into a versioned JSON [`CompileReport`].
pub fn build_compile_report_with_lints(
    sm: &SourceMap,
    diagnostics: &[Diagnostic],
    lints: &[Diagnostic],
) -> CompileReport {
    let ok = diagnostics.iter().all(|d| d.severity != Severity::Error);
    CompileReport {
        schema_version: JSON_SCHEMA_VERSION,
        ok,
        diagnostics: diagnostics.iter().map(|d| d.to_json(sm)).collect(),
        lints: lints.iter().map(|d| d.to_json(sm)).collect(),
    }
}

/// Serializes a [`CompileReport`] to pretty JSON.
pub fn compile_report_json(sm: &SourceMap, diagnostics: &[Diagnostic]) -> String {
    serde_json::to_string_pretty(&build_compile_report(sm, diagnostics))
        .expect("CompileReport serialization cannot fail")
}

/// Serializes a [`CompileReport`] including static lints to pretty JSON.
pub fn compile_report_json_with_lints(
    sm: &SourceMap,
    diagnostics: &[Diagnostic],
    lints: &[Diagnostic],
) -> String {
    serde_json::to_string_pretty(&build_compile_report_with_lints(sm, diagnostics, lints))
        .expect("CompileReport serialization cannot fail")
}

/// Runs the full pure P 4.0 compilation pipeline against any [`Host`].
pub fn compile(host: &dyn Host, opts: &CompileOptions) -> CompileOutput {
    let mut sm = SourceMap::new();
    let mut all_diags: Vec<Diagnostic> = Vec::new();

    // 1. Find the files of the project.
    let mut project = match project::load(host, opts) {
        Ok(p) => p,
        Err(failed) => {
            return CompileOutput {
                ok: false,
                source_map: failed.source_map,
                project: None,
                program: None,
                core_ir: None,
                diagnostics: failed.diagnostics,
                lints: Vec::new(),
            };
        }
    };
    all_diags.append(&mut project.warnings);

    // 2. Load and parse all `.p` source files.
    let mut parsed_files = Vec::with_capacity(project.p_files.len());
    let mut projects = Projects::default();
    let mut used_of_std = BTreeSet::new();
    for (path, package, is_test) in project.files() {
        let others = package.iter().flat_map(|p| p.dependencies());
        let others: Vec<&str> = others.chain([STD]).collect();
        let src = match host.read_to_string(path) {
            Ok(s) => s,
            Err(e) => {
                all_diags.push(
                    Diagnostic::bare_error(format!("failed to read '{path}': {e}"))
                        .with_code(codes::P_MISSING_PATH),
                );
                if opts.strict_errors {
                    return CompileOutput {
                        ok: false,
                        source_map: sm,
                        project: Some(project),
                        program: None,
                        core_ir: None,
                        diagnostics: all_diags,
                        lints: Vec::new(),
                    };
                }
                continue;
            }
        };
        let fid = sm.add_file(path, src.clone());
        let name = package.map_or("", |p| p.name.as_str());
        projects.add_file(name, &others, fid, is_test);
        used_of_std.extend(
            p_syntax::names_used(&src, STD)
                .into_iter()
                .map(String::from),
        );
        let parsed = p_syntax::parse_with_projects(fid, &src, &others);
        let had_parse_err = !parsed.errors.is_empty();
        if opts.strict_errors && had_parse_err {
            all_diags.push(parsed.errors.into_iter().next().unwrap());
            return CompileOutput {
                ok: false,
                source_map: sm,
                project: Some(project),
                program: None,
                core_ir: None,
                diagnostics: all_diags,
                lints: Vec::new(),
            };
        }
        all_diags.extend(parsed.errors);
        parsed_files.push(parsed.file);
    }

    let has_syntax_errors = all_diags.iter().any(|d| d.severity == Severity::Error);
    if has_syntax_errors {
        return CompileOutput {
            ok: false,
            source_map: sm,
            project: Some(project),
            program: None,
            core_ir: None,
            diagnostics: all_diags,
            lints: Vec::new(),
        };
    }

    library::add_used_files(&used_of_std, &mut sm, &mut projects, &mut parsed_files);

    // 3. Semantic analysis (`p-sema`).
    let continue_on_error = !opts.strict_errors;
    let (program, sema_diag) =
        p_sema::analyze_projects(&sm, parsed_files, projects, continue_on_error);
    all_diags.extend(sema_diag.diagnostics);

    if all_diags.iter().any(|d| d.severity == Severity::Error) {
        return CompileOutput {
            ok: false,
            source_map: sm,
            project: Some(project),
            program: Some(program),
            core_ir: None,
            diagnostics: all_diags,
            lints: Vec::new(),
        };
    }

    // 4. Lower to Core P IR (`p-ir`).
    let (core_ir, ir_diag) = p_ir::lower(
        &program,
        &LowerOptions {
            inline_machine_helpers: opts.inline_helpers,
            continue_on_error,
        },
    );
    all_diags.extend(ir_diag.diagnostics);

    let ok = all_diags.iter().all(|d| d.severity != Severity::Error);
    let lints = p_lint::lint_program(&core_ir);
    CompileOutput {
        ok,
        source_map: sm,
        project: Some(project),
        program: Some(program),
        core_ir: Some(core_ir),
        diagnostics: all_diags,
        lints,
    }
}

/// Runs `p compile` CLI command and writes text or JSON output through `host`.
pub fn run_compile_cmd(args: &[String], host: &mut dyn Host) -> i32 {
    let mut opts = CompileOptions::default();
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--strict-errors" | "-se" => {
                opts.strict_errors = true;
                i += 1;
            }
            "--json" => {
                opts.json = true;
                i += 1;
            }
            "--ignore-foreign-files" => {
                opts.ignore_foreign_files = true;
                i += 1;
            }
            "--inline-helpers" => {
                opts.inline_helpers = true;
                i += 1;
            }
            "-pn" | "--projname" => {
                if let Some(val) = args.get(i + 1).filter(|v| !v.starts_with('-')) {
                    opts.project_name = Some(val.clone());
                    i += 2;
                } else {
                    host.write_stderr("error: -pn requires a project name argument\n");
                    return 2;
                }
            }
            "-o" | "--outdir" => {
                if let Some(val) = args.get(i + 1).filter(|v| !v.starts_with('-')) {
                    opts.output_dir = Some(val.clone());
                    i += 2;
                } else {
                    host.write_stderr("error: -o requires an output directory argument\n");
                    return 2;
                }
            }
            "-h" | "--help" => {
                host.write_stdout(
                    "Usage: p compile [PROJECT | FILE.p... | -pf <files...>] [--strict-errors|-se] [--json] [--ignore-foreign-files] [-o <dir>]\n\nPROJECT is a folder with a p.toml, or a .pproj file. Without one, p looks for a p.toml in the current\nfolder and then in the folders above it.\n",
                );
                return 0;
            }
            other => match opts.take_project_arg(args, &mut i) {
                Ok(true) => {}
                Ok(false) => {
                    host.write_stderr(&format!("error: unrecognized option '{other}'\n"));
                    return 2;
                }
                Err(text) => {
                    host.write_stderr(&format!("error: {text}\n"));
                    return 2;
                }
            },
        }
    }

    let out = compile(host, &opts);
    if opts.json {
        let json = compile_report_json_with_lints(&out.source_map, &out.diagnostics, &out.lints);
        host.write_stdout(&format!("{json}\n"));
    } else if out.ok {
        for d in &out.diagnostics {
            if d.severity == Severity::Warning {
                host.write_stderr(&d.render_pretty(&out.source_map));
            }
        }
        host.write_stdout("Compilation succeeded\n");
    } else {
        for d in &out.diagnostics {
            host.write_stderr(&d.render_pretty(&out.source_map));
        }
    }

    if out.ok { 0 } else { 1 }
}
