#![forbid(unsafe_code)]
//! Host-abstracted command driver and versioned JSON output for P 4.0.
//!
//! Strictly pure & zero-I/O: all filesystem and console access flows through [`Host`].

pub mod check;
pub mod compile;
pub mod host;
pub mod library;
pub mod migrate;
mod migrate_project;
mod new;
pub mod observe;
mod project;
pub mod report;
pub mod verify;

pub use crate::check::{
    CheckCliOptions, parse_check_args, run_check_cmd, select_plans, with_project_settings,
};
pub use crate::compile::{
    CompileOptions, CompileOutput, CompileReport, build_compile_report,
    build_compile_report_with_lints, compile, compile_report_json, compile_report_json_with_lints,
    run_compile_cmd,
};
pub use crate::host::{Host, HostProjectFs, MemHost};
pub use crate::new::run_new_cmd;
pub use crate::observe::{render_observe_json, render_observe_text};
pub use crate::project::{foreign_rs_files, project_file, projects_used_by};
pub use crate::report::{
    LegacyCheckArtifacts, render_check_json, render_check_text, render_legacy_outputs,
    render_legacy_outputs_with_strategy, render_mermaid_sequence, render_ndjson_final,
    render_ndjson_progress, sanitize_mermaid_label,
};
pub use p_plean_emit::EmitOptions as PLeanEmitOptions;
pub use p_rust_emit::{EmittedRust, RustEmitOptions};

pub const JSON_SCHEMA_VERSION: u32 = 1;
/// Version of the `p verify --json` report.
///
/// 2: `verdict`, `claims`, `not_covered`, `assumptions.axioms` and `assumptions.existing_machines`;
/// `assumptions.transport` is `any_order`.
pub const VERIFY_SCHEMA_VERSION: u32 = 2;

/// Pure CLI dispatcher invoked by `p-cli` (and directly testable with [`MemHost`]).
pub fn run_cli<I: IntoIterator<Item = String>>(args: I, host: &mut dyn Host) -> i32 {
    let args: Vec<String> = args.into_iter().collect();
    if args.is_empty() || args[0] == "-h" || args[0] == "--help" {
        host.write_stdout(&format!(
            "p {} — P 4.0 Rust toolchain\n\nCommands:\n  new                      Create a small project to start from\n  compile                  Type-check and lower a P project to Core P IR\n  check                    Run BugFinding, PEx/DPOR, Auto, Fest scenario coverage, or mutation checking\n  export                   Export read-only Protocol.lean (--lean) or Sans-I/O Rust crate (--rust)\n  verify                   Run PLean deductive verification (--auto or 3-layer companion Verify.lean)\n  observe                  Run parallel Rust PObserve runtime monitoring (JSONL/OTel/stdin/TCP)\n  fmt                      Format .p source files losslessly (--check for CI, --stdin for pipes)\n  migrate                  Rewrite a P 3 model to the syntax of P 4\n  lsp                      Start the LSP 3.17 language server over stdio\n  merge-scenario-coverage  Aggregate *_scenario_coverage.json artifacts across test cases\n",
            env!("CARGO_PKG_VERSION")
        ));
        return 0;
    }
    if args[0] == "--version" || args[0] == "-V" {
        host.write_stdout(&format!(
            "p {} (Rust P 4.0 clean-room rewrite)\n",
            env!("CARGO_PKG_VERSION")
        ));
        return 0;
    }

    match args[0].as_str() {
        "new" => run_new_cmd(&args[1..], host),
        "compile" => run_compile_cmd(&args[1..], host),
        "check" => run_check_cmd(&args[1..], host),
        "fmt" => run_fmt_cmd(&args[1..], host),
        "migrate" => migrate::run_migrate_cmd(&args[1..], host),
        "merge-scenario-coverage" => run_merge_scenario_coverage_cmd(&args[1..], host),
        "export" if args[1..].iter().any(|a| a == "--rust") => {
            run_export_rust_cmd(&args[1..], host)
        }
        other => {
            host.write_stderr(&format!(
                "error: unknown command '{other}' (run `p --help` for available commands)\n"
            ));
            2
        }
    }
}

/// Pure zero-I/O `p export --rust` command writing the generated Sans-I/O crate via [`Host`].
pub fn run_export_rust_cmd(args: &[String], host: &mut dyn Host) -> i32 {
    if args.iter().any(|a| a == "-h" || a == "--help") {
        host.write_stdout(
            "Usage: p export --rust [PROJECT | FILE.p... | -pf <files...>] [-o <dir>] [--crate-name <name>] [--machine <Name>]... [--machines-only | --monitors-only] [--with-observe <path>] [--json]\n",
        );
        return 0;
    }

    let mut compile_opts = CompileOptions::default();
    let mut rust_opts = RustEmitOptions::default();
    let mut out_dir = "p_rust_out".to_string();
    let mut json = false;
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--rust" => i += 1,
            "--json" => {
                json = true;
                compile_opts.json = true;
                i += 1;
            }
            "--ignore-foreign-files" => {
                compile_opts.ignore_foreign_files = true;
                i += 1;
            }
            "--machines-only" => {
                rust_opts.emit_machines = true;
                rust_opts.emit_monitors = false;
                i += 1;
            }
            "--machine" => {
                let Some(v) = args.get(i + 1).filter(|s| !s.starts_with('-')) else {
                    host.write_stderr("error: --machine requires a machine name\n");
                    return 2;
                };
                rust_opts
                    .machines
                    .get_or_insert_with(Vec::new)
                    .push(v.clone());
                i += 2;
            }
            "--monitors-only" => {
                rust_opts.emit_machines = false;
                rust_opts.emit_monitors = true;
                i += 1;
            }
            "-o" | "--out-dir" | "--outdir" => {
                let Some(v) = args.get(i + 1).filter(|s| !s.starts_with('-')) else {
                    host.write_stderr("error: -o/--out-dir requires a directory path\n");
                    return 2;
                };
                out_dir = v.clone();
                i += 2;
            }
            "--crate-name" | "--module" | "-pn" => {
                let Some(v) = args.get(i + 1).filter(|s| !s.starts_with('-')) else {
                    host.write_stderr("error: --crate-name requires a name\n");
                    return 2;
                };
                rust_opts.crate_name = Some(v.clone());
                compile_opts.project_name = Some(v.clone());
                i += 2;
            }
            "--with-observe" => {
                let Some(v) = args.get(i + 1).filter(|s| !s.starts_with('-')) else {
                    host.write_stderr("error: --with-observe requires a p-observe-core path\n");
                    return 2;
                };
                rust_opts.p_observe_core_path = Some(v.clone());
                i += 2;
            }
            other => match compile_opts.take_project_arg(args, &mut i) {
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

    let compiled = compile(host, &compile_opts);
    if !compiled.ok || compiled.core_ir.is_none() {
        if json {
            host.write_stdout(&format!(
                "{}\n",
                compile_report_json(&compiled.source_map, &compiled.diagnostics)
            ));
        } else {
            for d in &compiled.diagnostics {
                host.write_stderr(&d.render_pretty(&compiled.source_map));
            }
        }
        return 1;
    }

    let core = compiled.core_ir.as_ref().unwrap();
    let emitted = match p_rust_emit::emit_rust(core, &rust_opts) {
        Ok(e) => e,
        Err(diags) => {
            if json {
                host.write_stdout(&format!(
                    "{}\n",
                    compile_report_json(&compiled.source_map, &diags)
                ));
            } else {
                for d in &diags {
                    host.write_stderr(&d.render_pretty(&compiled.source_map));
                }
            }
            return 1;
        }
    };

    let files = [
        (format!("{out_dir}/Cargo.toml"), emitted.cargo_toml.as_str()),
        (format!("{out_dir}/src/lib.rs"), emitted.lib_rs.as_str()),
        (format!("{out_dir}/src/types.rs"), emitted.types_rs.as_str()),
        (
            format!("{out_dir}/src/machines.rs"),
            emitted.machines_rs.as_str(),
        ),
        (
            format!("{out_dir}/src/monitors.rs"),
            emitted.monitors_rs.as_str(),
        ),
    ];
    for (path, content) in files {
        if let Err(e) = host.write_file(&path, content) {
            host.write_stderr(&format!("error: failed to write '{path}': {e}\n"));
            return 1;
        }
    }

    if json {
        host.write_stdout(&format!(
            "{}\n",
            compile_report_json(
                &compiled.source_map,
                &[compiled.diagnostics, emitted.warnings].concat()
            )
        ));
    } else {
        for d in &emitted.warnings {
            host.write_stderr(&d.render_pretty(&compiled.source_map));
        }
        host.write_stdout(&format!(
            "Exported Sans-I/O Rust crate '{}' to {}\n",
            emitted.crate_name, out_dir
        ));
    }
    0
}

/// Pure zero-I/O `p merge-scenario-coverage <dir> [--json]` command over [`Host`].
pub fn run_merge_scenario_coverage_cmd(args: &[String], host: &mut dyn Host) -> i32 {
    if args.is_empty() || args.iter().any(|a| a == "-h" || a == "--help") {
        host.write_stdout("Usage: p merge-scenario-coverage <dir-or-file...> [--json]\n");
        return 0;
    }

    let mut json = false;
    let mut inputs = Vec::new();
    let mut literal_only = false;
    for arg in args {
        if !literal_only {
            match arg.as_str() {
                "--" => {
                    literal_only = true;
                    continue;
                }
                "--json" => {
                    json = true;
                    continue;
                }
                other if other.starts_with('-') => {
                    host.write_stderr(&format!("error: unrecognized option '{other}'\n"));
                    return 2;
                }
                _ => {}
            }
        }
        inputs.push(arg.clone());
    }

    if inputs.is_empty() {
        host.write_stderr(
            "error: p merge-scenario-coverage requires at least one file or directory path\n",
        );
        return 2;
    }

    let mut json_paths = Vec::new();
    let mut visited_dirs = std::collections::BTreeSet::new();
    for input in &inputs {
        if !host.exists(input) && !host.is_dir(input) {
            host.write_stderr(&format!("error: path '{input}' does not exist\n"));
            return 1;
        }
        collect_scenario_json_files(host, input, false, &mut visited_dirs, &mut json_paths);
    }
    json_paths.sort();

    let mut reports = Vec::new();
    for path in &json_paths {
        let content = match host.read_to_string(path) {
            Ok(c) => c,
            Err(e) => {
                host.write_stderr(&format!("error: failed to read '{path}': {e}\n"));
                return 1;
            }
        };
        let rep: p_checker::ScenarioCoverageReport = match serde_json::from_str(&content) {
            Ok(r) => r,
            Err(e) => {
                host.write_stderr(&format!(
                    "error: invalid scenario coverage JSON in '{path}': {e}\n"
                ));
                return 1;
            }
        };
        reports.push(rep);
    }

    let merged = p_checker::fest::merge::merge_scenario_reports(&reports);
    if json {
        host.write_stdout(&format!(
            "{}\n",
            p_checker::fest::merge::render_merged_json(&merged)
        ));
    } else {
        host.write_stdout(&p_checker::fest::merge::render_merged_text(&merged));
    }
    0
}

fn collect_scenario_json_files(
    host: &dyn Host,
    path: &str,
    from_dir: bool,
    visited_dirs: &mut std::collections::BTreeSet<String>,
    out: &mut Vec<String>,
) {
    if host.is_dir(path) {
        let canon = host.canonicalize(path).unwrap_or_else(|_| path.to_string());
        if !visited_dirs.insert(canon) {
            return;
        }
        if let Ok(entries) = host.read_dir(path) {
            for entry in entries {
                collect_scenario_json_files(host, &entry, true, visited_dirs, out);
            }
        }
    } else if path.ends_with("_scenario_coverage.json") || (!from_dir && path.ends_with(".json")) {
        out.push(path.to_string());
    }
}

/// Pure zero-I/O `p fmt` command formatting `.p` files via [`p_syntax::format_p`] and [`Host`].
pub fn run_fmt_cmd(args: &[String], host: &mut dyn Host) -> i32 {
    if args.iter().any(|a| a == "-h" || a == "--help") {
        host.write_stdout(
            "Usage: p fmt [--check] [--stdin] [--indent <N>] [--max-width <N>] [FILE.p | DIR...]\n\nWithout files, it formats those of the project in the current folder or in one above it.\n",
        );
        return 0;
    }

    let mut check_only = false;
    let mut fmt_opts = p_syntax::FormatOptions::default();
    let mut raw_paths: Vec<String> = Vec::new();
    let mut literal_only = false;
    let mut i = 0usize;
    while i < args.len() {
        if !literal_only {
            match args[i].as_str() {
                "--" => {
                    literal_only = true;
                    i += 1;
                    continue;
                }
                "--check" => {
                    check_only = true;
                    i += 1;
                    continue;
                }
                "--indent" => {
                    let Some(v) = args.get(i + 1) else {
                        host.write_stderr("error: --indent requires a positive integer\n");
                        return 2;
                    };
                    let Ok(n) = v.parse::<usize>() else {
                        host.write_stderr(&format!("error: invalid --indent '{v}'\n"));
                        return 2;
                    };
                    if n == 0 {
                        host.write_stderr("error: --indent must be at least 1\n");
                        return 2;
                    }
                    fmt_opts.indent_width = n;
                    i += 2;
                    continue;
                }
                "--max-width" => {
                    let Some(v) = args.get(i + 1) else {
                        host.write_stderr("error: --max-width requires a positive integer\n");
                        return 2;
                    };
                    let Ok(n) = v.parse::<usize>() else {
                        host.write_stderr(&format!("error: invalid --max-width '{v}'\n"));
                        return 2;
                    };
                    if n == 0 {
                        host.write_stderr("error: --max-width must be at least 1\n");
                        return 2;
                    }
                    fmt_opts.max_width = n;
                    i += 2;
                    continue;
                }
                other if other.starts_with('-') => {
                    host.write_stderr(&format!("error: unrecognized option '{other}'\n"));
                    return 2;
                }
                _ => {}
            }
        }
        raw_paths.push(args[i].clone());
        i += 1;
    }

    if raw_paths.is_empty() {
        let project = CompileOptions {
            ignore_foreign_files: true,
            ..CompileOptions::default()
        };
        raw_paths = match project::load(host, &project) {
            // The files of a dependency belong to somebody else.
            Ok(mut project) => match project.packages.is_empty() {
                true => project.p_files,
                false => {
                    let own = project.packages.swap_remove(0);
                    [own.shared_files, own.test_files].concat()
                }
            },
            Err(failed) => {
                for error in &failed.diagnostics {
                    host.write_stderr(&error.render_pretty(&failed.source_map));
                }
                return 2;
            }
        };
    }

    let mut inputs: Vec<String> = Vec::new();
    let mut visited_dirs = std::collections::BTreeSet::new();
    for path in &raw_paths {
        if !host.exists(path) && !host.is_dir(path) {
            host.write_stderr(&format!("error: path '{path}' does not exist\n"));
            return 1;
        }
        collect_p_files(host, path, &mut visited_dirs, &mut inputs);
    }

    if inputs.is_empty() {
        host.write_stderr("error: p fmt requires at least one .p file or directory\n");
        return 2;
    }

    let mut had_error = false;
    let mut needs_formatting: Vec<String> = Vec::new();
    let mut formatted_count = 0usize;

    for path in &inputs {
        let src = match host.read_to_string(path) {
            Ok(s) => s,
            Err(e) => {
                host.write_stderr(&format!("error: failed to read '{path}': {e}\n"));
                had_error = true;
                continue;
            }
        };
        let projects = match projects_used_by(host, path) {
            Ok(projects) => projects,
            Err(failed) => {
                for error in &failed.diagnostics {
                    host.write_stderr(&error.render_pretty(&failed.source_map));
                }
                had_error = true;
                continue;
            }
        };
        let projects: Vec<&str> = projects.iter().map(String::as_str).collect();
        match p_syntax::format_p_with_projects(&src, &fmt_opts, &projects) {
            Ok(formatted) => {
                if formatted != src {
                    if check_only {
                        needs_formatting.push(path.clone());
                    } else if let Err(e) = host.write_file(path, &formatted) {
                        host.write_stderr(&format!("error: failed to write '{path}': {e}\n"));
                        had_error = true;
                    } else {
                        formatted_count += 1;
                    }
                }
            }
            Err(diags) => {
                let mut sm = p_span::SourceMap::new();
                sm.add_file(path, &src);
                for d in &diags {
                    host.write_stderr(&d.render_pretty(&sm));
                }
                had_error = true;
            }
        }
    }

    if had_error {
        return 1;
    }
    if check_only {
        if !needs_formatting.is_empty() {
            for p in &needs_formatting {
                host.write_stderr(&format!("Diff in {p}\n"));
            }
            return 1;
        }
        return 0;
    }
    if formatted_count > 0 {
        host.write_stdout(&format!("Formatted {formatted_count} file(s)\n"));
    }
    0
}

fn collect_p_files(
    host: &dyn Host,
    path: &str,
    visited_dirs: &mut std::collections::BTreeSet<String>,
    out: &mut Vec<String>,
) {
    if host.is_dir(path) {
        let canon = host.canonicalize(path).unwrap_or_else(|_| path.to_string());
        if !visited_dirs.insert(canon) {
            return;
        }
        if let Ok(entries) = host.read_dir(path) {
            for entry in entries {
                collect_p_files(host, &entry, visited_dirs, out);
            }
        }
    } else if path.ends_with(".p") {
        out.push(path.to_string());
    }
}

/// Parses and validates `p fmt --stdin` CLI arguments prior to reading stdin.
/// Returns `Ok(None)` if `-h`/`--help` was requested.
pub fn parse_fmt_stdin_args(
    args: &[String],
) -> Result<Option<(bool, p_syntax::FormatOptions)>, String> {
    if args.iter().any(|a| a == "-h" || a == "--help") {
        return Ok(None);
    }
    let mut check_only = false;
    let mut fmt_opts = p_syntax::FormatOptions::default();
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--stdin" => i += 1,
            "--check" => {
                check_only = true;
                i += 1;
            }
            "--indent" => {
                let v = args
                    .get(i + 1)
                    .ok_or_else(|| "--indent requires a positive integer".to_string())?;
                let n: usize = v.parse().map_err(|_| format!("invalid --indent '{v}'"))?;
                if n == 0 {
                    return Err("--indent must be at least 1".to_string());
                }
                fmt_opts.indent_width = n;
                i += 2;
            }
            "--max-width" => {
                let v = args
                    .get(i + 1)
                    .ok_or_else(|| "--max-width requires a positive integer".to_string())?;
                let n: usize = v
                    .parse()
                    .map_err(|_| format!("invalid --max-width '{v}'"))?;
                if n == 0 {
                    return Err("--max-width must be at least 1".to_string());
                }
                fmt_opts.max_width = n;
                i += 2;
            }
            other => {
                return Err(format!("unrecognized option '{other}'"));
            }
        }
    }
    Ok(Some((check_only, fmt_opts)))
}

/// Pure helper used by `p-cli` for `p fmt --stdin [--check] [--indent N] [--max-width N]`.
pub fn format_p_stdin(src: &str, args: &[String], host: &mut dyn Host) -> i32 {
    let (check_only, fmt_opts) = match parse_fmt_stdin_args(args) {
        Ok(Some(pair)) => pair,
        Ok(None) => {
            host.write_stdout(
                "Usage: p fmt [--check] [--stdin] [--indent <N>] [--max-width <N>] <FILE.p | DIR...>\n",
            );
            return 0;
        }
        Err(msg) => {
            host.write_stderr(&format!("error: {msg}\n"));
            return 2;
        }
    };
    let projects = match project::projects_used_here(host) {
        Ok(projects) => projects,
        Err(failed) => {
            for error in &failed.diagnostics {
                host.write_stderr(&error.render_pretty(&failed.source_map));
            }
            return 1;
        }
    };
    let projects: Vec<&str> = projects.iter().map(String::as_str).collect();
    match p_syntax::format_p_with_projects(src, &fmt_opts, &projects) {
        Ok(formatted) => {
            if check_only {
                if formatted != src {
                    host.write_stderr("Diff in <stdin>\n");
                    1
                } else {
                    0
                }
            } else {
                host.write_stdout(&formatted);
                0
            }
        }
        Err(diags) => {
            let mut sm = p_span::SourceMap::new();
            sm.add_file("<stdin>", src);
            for d in &diags {
                host.write_stderr(&d.render_pretty(&sm));
            }
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use p_diag::Diagnostic;
    use p_span::SourceMap;

    #[test]
    fn renders_versioned_json_compile_report() {
        let mut sm = SourceMap::new();
        let fid = sm.add_file("a.p", "event eA;");
        let diag = Diagnostic::error(p_span::Span::new(fid, 6, 8), "duplicate event 'eA'")
            .with_code("E0101")
            .with_help("rename one of the declarations");
        let json = compile_report_json(&sm, &[diag]);
        let val: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(val["schema_version"], 1);
        assert_eq!(val["ok"], false);
        assert_eq!(val["diagnostics"][0]["code"], "E0101");
        assert_eq!(val["diagnostics"][0]["span"]["line"], 1);
        assert_eq!(val["diagnostics"][0]["span"]["col"], 7);
    }

    #[test]
    fn cli_compile_in_memory_text_and_json() {
        let mut host = MemHost::new();
        host.add_file(
            "/work/Main.p",
            "machine Main { start state S { entry {} } }",
        );

        let rc = run_cli(
            vec![
                "compile".to_string(),
                "-pf".to_string(),
                "/work/Main.p".to_string(),
            ],
            &mut host,
        );
        assert_eq!(rc, 0, "stderr: {}", host.stderr);
        assert!(host.stdout.contains("Compilation succeeded"));

        host.stdout.clear();
        let rc_json = run_cli(
            vec![
                "compile".to_string(),
                "--json".to_string(),
                "-pf".to_string(),
                "/work/Main.p".to_string(),
            ],
            &mut host,
        );
        assert_eq!(rc_json, 0);
        let val: serde_json::Value = serde_json::from_str(&host.stdout).unwrap();
        assert_eq!(val["schema_version"], 1);
        assert_eq!(val["ok"], true);
    }
}
