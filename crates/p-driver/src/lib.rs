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
pub use crate::report::{
    LegacyCheckArtifacts, render_check_json, render_check_text, render_legacy_outputs,
    render_mermaid_sequence, render_ndjson_final, render_ndjson_progress,
};

pub const JSON_SCHEMA_VERSION: u32 = 1;

/// Pure CLI dispatcher invoked by `p-cli` (and directly testable with [`MemHost`]).
pub fn run_cli<I: IntoIterator<Item = String>>(args: I, host: &mut dyn Host) -> i32 {
    let args: Vec<String> = args.into_iter().collect();
    if args.is_empty() || args[0] == "-h" || args[0] == "--help" {
        host.write_stdout(&format!(
            "p {} — P 4.0 Rust toolchain\n\nCommands:\n  compile    Type-check and lower a P project to Core P IR\n  check      Run BugFinding model checking, trace shrinking, and coverage\n  export     Export read-only Protocol.lean (--lean) without clobbering companion proofs\n  verify     Run PLean deductive verification (--auto or 3-layer companion Verify.lean)\n",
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
        other => {
            host.write_stderr(&format!(
                "error: unknown command '{other}' (run `p --help` for available commands)\n"
            ));
            2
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
