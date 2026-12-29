#![forbid(unsafe_code)]
//! Thin CLI entrypoint and OS [`Host`] adapter for P 4.0 (`p`).
//!
//! `p-cli` is the sole composition root connecting pure `p-driver` with OS adapters
//! (`p-backend-plean`, and later `p-observe-io` / `p-lsp`).

use std::io::Write;
use std::path::{Path, PathBuf};

use p_backend_plean::{PLeanBackendOptions, export_project_to_lean, verify_p_project};
use p_driver::{CompileOptions, Host, compile_report_json};

struct NativeHost;

impl Host for NativeHost {
    fn read_to_string(&self, path: &str) -> Result<String, String> {
        std::fs::read_to_string(path).map_err(|e| e.to_string())
    }

    fn exists(&self, path: &str) -> bool {
        Path::new(path).exists()
    }

    fn is_dir(&self, path: &str) -> bool {
        Path::new(path).is_dir()
    }

    fn read_dir(&self, dir: &str) -> Result<Vec<String>, String> {
        let mut entries = Vec::new();
        for entry in std::fs::read_dir(dir).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            entries.push(entry.path().to_string_lossy().into_owned());
        }
        entries.sort();
        Ok(entries)
    }

    fn canonicalize(&self, path: &str) -> Result<String, String> {
        std::fs::canonicalize(path)
            .map(|p| p.to_string_lossy().into_owned())
            .map_err(|e| e.to_string())
    }

    fn write_file(&mut self, path: &str, contents: &str) -> Result<(), String> {
        let p = Path::new(path);
        if let Some(parent) = p.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(p, contents).map_err(|e| e.to_string())
    }

    fn write_stdout(&mut self, text: &str) {
        let mut out = std::io::stdout();
        let _ = out.write_all(text.as_bytes());
        let _ = out.flush();
    }

    fn write_stderr(&mut self, text: &str) {
        let mut err = std::io::stderr();
        let _ = err.write_all(text.as_bytes());
        let _ = err.flush();
    }
}

fn parse_plean_args(
    args: &[String],
    require_lean_flag: bool,
) -> Result<(CompileOptions, PLeanBackendOptions), String> {
    let mut compile_opts = CompileOptions::default();
    let mut backend_opts = PLeanBackendOptions::default();
    if let Ok(env_root) = std::env::var("PLEAN_ROOT")
        && !env_root.trim().is_empty()
    {
        backend_opts.plean_root = PathBuf::from(env_root);
    }

    let mut saw_lean = !require_lean_flag;
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--lean" => {
                saw_lean = true;
                i += 1;
            }
            "--auto" => {
                backend_opts.auto_verify = true;
                i += 1;
            }
            "--json" => {
                compile_opts.json = true;
                backend_opts.json = true;
                i += 1;
            }
            "--strict-errors" | "-se" => {
                compile_opts.strict_errors = true;
                i += 1;
            }
            "--ignore-foreign-files" => {
                compile_opts.ignore_foreign_files = true;
                i += 1;
            }
            "--pproj" | "-pp" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| "--pproj requires a path argument".to_string())?;
                compile_opts.pproj = Some(val.clone());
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
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| "-o/--out-dir requires a directory path".to_string())?;
                backend_opts.out_dir = PathBuf::from(val);
                i += 2;
            }
            "--module" | "-pn" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| "--module requires a module name".to_string())?;
                backend_opts.module_name = Some(val.clone());
                compile_opts.project_name = Some(val.clone());
                i += 2;
            }
            "--plean-root" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| "--plean-root requires a directory path".to_string())?;
                backend_opts.plean_root = PathBuf::from(val);
                i += 2;
            }
            "-j" | "--jobs" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| "--jobs requires a positive integer".to_string())?;
                let n: usize = val
                    .parse()
                    .map_err(|_| format!("invalid --jobs value '{val}'"))?;
                backend_opts.jobs = n.max(1);
                i += 2;
            }
            "--tstack" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| "--tstack requires a KiB integer".to_string())?;
                let kb: usize = val
                    .parse()
                    .map_err(|_| format!("invalid --tstack value '{val}'"))?;
                backend_opts.tstack_kb = Some(kb);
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
            other => return Err(format!("unrecognized option '{other}'")),
        }
    }

    if !saw_lean {
        return Err("missing target flag (use `p export --lean ...`)".to_string());
    }
    Ok((compile_opts, backend_opts))
}

fn run_export(args: &[String], host: &mut NativeHost) -> i32 {
    if args.iter().any(|a| a == "--rust") {
        return p_driver::run_export_rust_cmd(args, host);
    }
    if args.iter().any(|a| a == "-h" || a == "--help") {
        host.write_stdout(
            "Usage:\n  p export --lean [--pproj <path>] [-pf <files...>] [-o <dir>] [--module <Name>] [--json]\n  p export --rust [--pproj <path>] [-pf <files...>] [-o <dir>] [--crate-name <name>] [--machines-only | --monitors-only] [--with-observe <path>] [--json]\n",
        );
        return 0;
    }
    let (compile_opts, backend_opts) = match parse_plean_args(args, true) {
        Ok(pair) => pair,
        Err(msg) => {
            host.write_stderr(&format!("error: {msg}\n"));
            return 2;
        }
    };
    let out = export_project_to_lean(host, &compile_opts, &backend_opts);
    if backend_opts.json {
        let json = compile_report_json(&out.source_map, &out.diagnostics);
        host.write_stdout(&format!("{json}\n"));
    } else if out.ok {
        if let Some(path) = &out.protocol_lean_path {
            host.write_stdout(&format!(
                "Exported {} to {}\n",
                out.module_name,
                path.display()
            ));
        }
    } else {
        for d in &out.diagnostics {
            host.write_stderr(&d.render_pretty(&out.source_map));
        }
    }
    if out.ok { 0 } else { 1 }
}

fn run_verify(args: &[String], host: &mut NativeHost) -> i32 {
    if args.iter().any(|a| a == "-h" || a == "--help") {
        host.write_stdout(
            "Usage: p verify [--auto] [--pproj <path>] [-pf <files...>] [-o <dir>] [--plean-root <dir>] [-j <jobs>] [--json]\n",
        );
        return 0;
    }
    let (compile_opts, backend_opts) = match parse_plean_args(args, false) {
        Ok(pair) => pair,
        Err(msg) => {
            host.write_stderr(&format!("error: {msg}\n"));
            return 2;
        }
    };
    let report = verify_p_project(host, &compile_opts, &backend_opts);
    if backend_opts.json {
        host.write_stdout(&format!("{}\n", report.to_json_pretty()));
    } else {
        host.write_stdout(&report.render_text());
    }
    if report.ok { 0 } else { 1 }
}

fn run_observe(args: &[String], host: &mut NativeHost) -> i32 {
    if args.is_empty() || args.iter().any(|a| a == "-h" || a == "--help") {
        host.write_stdout(
            "Usage: p observe [--pproj <path>] [-pf <files...>] [--monitor <name>]... [--input <file>...] [--stdin] [--tcp <addr>] [--max-connections <N>] [--format jsonl|otel|auto] [--sort] [--window-ms <ms>] [-j <workers>] [--fail-fast] [--json]\n",
        );
        return 0;
    }

    let mut pproj: Option<PathBuf> = None;
    let mut pfiles: Vec<PathBuf> = Vec::new();
    let mut log_files: Vec<PathBuf> = Vec::new();
    let mut use_stdin = false;
    let mut tcp_addr: Option<String> = None;
    let mut max_connections: Option<usize> = None;
    let mut json = false;
    let mut cfg = p_observe_io::ObserveIoConfig::default();

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--pproj" | "-pp" => {
                let Some(v) = args.get(i + 1) else {
                    host.write_stderr("error: --pproj requires a path\n");
                    return 2;
                };
                pproj = Some(PathBuf::from(v));
                i += 2;
            }
            "--pfiles" | "-pf" => {
                i += 1;
                while i < args.len() && !args[i].starts_with('-') {
                    pfiles.push(PathBuf::from(&args[i]));
                    i += 1;
                }
            }
            "--monitor" | "-m" => {
                let Some(v) = args.get(i + 1) else {
                    host.write_stderr("error: --monitor requires a monitor name\n");
                    return 2;
                };
                cfg.monitor_names.push(v.clone());
                i += 2;
            }
            "--input" | "-i" => {
                i += 1;
                while i < args.len() && !args[i].starts_with('-') {
                    log_files.push(PathBuf::from(&args[i]));
                    i += 1;
                }
            }
            "--stdin" => {
                use_stdin = true;
                i += 1;
            }
            "--tcp" => {
                let Some(v) = args.get(i + 1) else {
                    host.write_stderr(
                        "error: --tcp requires a bind address (e.g. 127.0.0.1:9000)\n",
                    );
                    return 2;
                };
                tcp_addr = Some(v.clone());
                i += 2;
            }
            "--max-connections" => {
                let Some(v) = args.get(i + 1) else {
                    host.write_stderr("error: --max-connections requires an integer\n");
                    return 2;
                };
                let Ok(n) = v.parse::<usize>() else {
                    host.write_stderr(&format!("error: invalid --max-connections '{v}'\n"));
                    return 2;
                };
                max_connections = Some(n);
                i += 2;
            }
            "--format" => {
                let Some(v) = args.get(i + 1) else {
                    host.write_stderr("error: --format requires jsonl|otel|auto\n");
                    return 2;
                };
                cfg.format = match v.to_ascii_lowercase().as_str() {
                    "jsonl" => p_observe_io::InputFormat::Jsonl,
                    "otel" => p_observe_io::InputFormat::Otel,
                    "auto" => p_observe_io::InputFormat::Auto,
                    other => {
                        host.write_stderr(&format!("error: unsupported --format '{other}'\n"));
                        return 2;
                    }
                };
                i += 2;
            }
            "--sort" | "--sort-unsorted" => {
                cfg.sort_unsorted = true;
                i += 1;
            }
            "--window-ms" => {
                let Some(v) = args.get(i + 1) else {
                    host.write_stderr("error: --window-ms requires milliseconds\n");
                    return 2;
                };
                let Ok(ms) = v.parse::<u64>() else {
                    host.write_stderr(&format!("error: invalid --window-ms '{v}'\n"));
                    return 2;
                };
                cfg.window_ns = Some(ms.saturating_mul(1_000_000));
                i += 2;
            }
            "-j" | "--jobs" | "--workers" => {
                let Some(v) = args.get(i + 1) else {
                    host.write_stderr("error: -j/--workers requires a positive integer\n");
                    return 2;
                };
                let Ok(n) = v.parse::<usize>() else {
                    host.write_stderr(&format!("error: invalid -j/--workers '{v}'\n"));
                    return 2;
                };
                cfg.workers = n.max(1);
                i += 2;
            }
            "--fail-fast" => {
                cfg.fail_fast = true;
                i += 1;
            }
            "--json" => {
                json = true;
                i += 1;
            }
            other if other.ends_with(".pproj") => {
                pproj = Some(PathBuf::from(other));
                i += 1;
            }
            other if other.ends_with(".p") => {
                pfiles.push(PathBuf::from(other));
                i += 1;
            }
            other
                if other.ends_with(".jsonl")
                    || other.ends_with(".json")
                    || other.ends_with(".log") =>
            {
                log_files.push(PathBuf::from(other));
                i += 1;
            }
            other => {
                host.write_stderr(&format!("error: unrecognized option '{other}'\n"));
                return 2;
            }
        }
    }

    let result = if let Some(addr) = tcp_addr {
        p_observe_io::observe_p_project_tcp(pproj.as_deref(), &pfiles, &addr, max_connections, &cfg)
    } else if use_stdin {
        let stdin = std::io::stdin();
        p_observe_io::observe_p_project_reader(pproj.as_deref(), &pfiles, stdin.lock(), &cfg)
    } else {
        if log_files.is_empty() {
            host.write_stderr(
                "error: p observe requires --input <file>, --stdin, or --tcp <addr>\n",
            );
            return 2;
        }
        p_observe_io::observe_p_project(pproj.as_deref(), &pfiles, &log_files, &cfg)
    };

    match result {
        Ok(report) => {
            if json {
                host.write_stdout(&format!("{}\n", p_driver::render_observe_json(&report)));
            } else {
                host.write_stdout(&p_driver::render_observe_text(&report));
            }
            if report.ok { 0 } else { 1 }
        }
        Err(err) => {
            host.write_stderr(&format!("error: {err}\n"));
            1
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut host = NativeHost;
    let code = match args.first().map(String::as_str) {
        Some("export") => run_export(&args[1..], &mut host),
        Some("verify") => run_verify(&args[1..], &mut host),
        Some("observe") => run_observe(&args[1..], &mut host),
        _ => p_driver::run_cli(args, &mut host),
    };
    std::process::exit(code);
}
