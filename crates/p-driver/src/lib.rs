#![forbid(unsafe_code)]
//! Host-abstracted command driver and versioned JSON output for P 4.0.
//!
//! Strictly pure & zero-I/O: all filesystem and console access flows through [`Host`].

pub mod check;
pub mod compile;
pub mod host;
pub mod observe;
pub mod report;
pub mod verify;

pub use crate::check::{CheckCliOptions, parse_check_args, run_check_cmd};
pub use crate::compile::{
    CompileOptions, CompileOutput, CompileReport, build_compile_report, compile,
    compile_report_json, run_compile_cmd,
};
pub use crate::host::{Host, HostProjectFs, MemHost};
pub use crate::observe::{render_observe_json, render_observe_text};
pub use crate::report::{
    LegacyCheckArtifacts, render_check_json, render_check_text, render_legacy_outputs,
    render_mermaid_sequence, render_ndjson_final, render_ndjson_progress,
};
pub use p_plean_emit::EmitOptions as PLeanEmitOptions;
pub use p_rust_emit::{EmittedRust, RustEmitOptions};

pub const JSON_SCHEMA_VERSION: u32 = 1;

/// Pure CLI dispatcher invoked by `p-cli` (and directly testable with [`MemHost`]).
pub fn run_cli<I: IntoIterator<Item = String>>(args: I, host: &mut dyn Host) -> i32 {
    let args: Vec<String> = args.into_iter().collect();
    if args.is_empty() || args[0] == "-h" || args[0] == "--help" {
        host.write_stdout(&format!(
            "p {} — P 4.0 Rust toolchain\n\nCommands:\n  compile                  Type-check and lower a P project to Core P IR\n  check                    Run BugFinding, PEx/DPOR, Auto, Fest scenario coverage, or mutation checking\n  export                   Export read-only Protocol.lean (--lean) or Sans-I/O Rust crate (--rust)\n  verify                   Run PLean deductive verification (--auto or 3-layer companion Verify.lean)\n  observe                  Run parallel Rust PObserve runtime monitoring (JSONL/OTel/stdin/TCP)\n  merge-scenario-coverage  Aggregate *_scenario_coverage.json artifacts across test cases\n",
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
        "compile" => run_compile_cmd(&args[1..], host),
        "check" => run_check_cmd(&args[1..], host),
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
            "Usage: p export --rust [--pproj <path>] [-pf <files...>] [-o <dir>] [--crate-name <name>] [--machines-only | --monitors-only] [--with-observe <path>] [--json]\n",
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
            "--monitors-only" => {
                rust_opts.emit_machines = false;
                rust_opts.emit_monitors = true;
                i += 1;
            }
            "--pproj" | "-pp" => {
                let Some(v) = args.get(i + 1) else {
                    host.write_stderr("error: --pproj requires a path argument\n");
                    return 2;
                };
                compile_opts.pproj = Some(v.clone());
                i += 2;
            }
            "--pfiles" | "-pf" => {
                i += 1;
                while i < args.len() && !args[i].starts_with('-') {
                    compile_opts.pfiles.push(args[i].clone());
                    i += 1;
                }
            }
            "-o" | "--out-dir" | "--outdir" => {
                let Some(v) = args.get(i + 1) else {
                    host.write_stderr("error: -o/--out-dir requires a directory path\n");
                    return 2;
                };
                out_dir = v.clone();
                i += 2;
            }
            "--crate-name" | "--module" | "-pn" => {
                let Some(v) = args.get(i + 1) else {
                    host.write_stderr("error: --crate-name requires a name\n");
                    return 2;
                };
                rust_opts.crate_name = Some(v.clone());
                compile_opts.project_name = Some(v.clone());
                i += 2;
            }
            "--with-observe" => {
                let Some(v) = args.get(i + 1) else {
                    host.write_stderr("error: --with-observe requires a p-observe-core path\n");
                    return 2;
                };
                rust_opts.p_observe_core_path = Some(v.clone());
                i += 2;
            }
            other if other.ends_with(".pproj") => {
                compile_opts.pproj = Some(other.to_string());
                i += 1;
            }
            other if other.ends_with(".p") => {
                compile_opts.pfiles.push(other.to_string());
                i += 1;
            }
            other => {
                host.write_stderr(&format!("error: unrecognized option '{other}'\n"));
                return 2;
            }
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
        let mut all_diags = compiled.diagnostics;
        all_diags.extend(emitted.warnings);
        host.write_stdout(&format!(
            "{}\n",
            compile_report_json(&compiled.source_map, &all_diags)
        ));
    } else {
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
    for arg in args {
        match arg.as_str() {
            "--json" => json = true,
            other if other.starts_with('-') => {
                host.write_stderr(&format!("error: unrecognized option '{other}'\n"));
                return 2;
            }
            other => inputs.push(other.to_string()),
        }
    }

    let mut json_paths = Vec::new();
    for input in &inputs {
        collect_scenario_json_files(host, input, &mut json_paths);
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

fn collect_scenario_json_files(host: &dyn Host, path: &str, out: &mut Vec<String>) {
    if host.is_dir(path) {
        if let Ok(entries) = host.read_dir(path) {
            for entry in entries {
                collect_scenario_json_files(host, &entry, out);
            }
        }
    } else if path.ends_with("_scenario_coverage.json") || path.ends_with(".json") {
        out.push(path.to_string());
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
