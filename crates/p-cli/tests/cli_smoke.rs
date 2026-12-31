#![forbid(unsafe_code)]
//! Integration tests for `p-cli` binary argument routing, help output, `--allow-foreign`
//! zero-`.rs` fallback, `p fmt --stdin --help`, and `p lsp` §3.1.2 exit status.

use std::io::Write;
use std::process::{Command, Stdio};

fn p_bin() -> &'static str {
    env!("CARGO_BIN_EXE_p")
}

#[test]
fn check_help_includes_foreign_and_no_liveness_flags() {
    let out = Command::new(p_bin())
        .args(["check", "--help"])
        .output()
        .expect("run p check --help");
    assert!(out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("--no-liveness"));
    assert!(stdout.contains("--allow-foreign"));
    assert!(stdout.contains("--foreign-rs"));
    assert!(stdout.contains("--foreign-cache-dir"));
}

#[test]
fn check_allow_foreign_without_rs_files_delegates_pure_flags_cleanly() {
    let tmp = std::env::temp_dir().join(format!("p-cli-foreign-fallback-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let pfile = tmp.join("Simple.p");
    std::fs::write(&pfile, "machine Main { start state S { entry {} } }\n").unwrap();
    let cache_dir = tmp.join("cache");

    // 1. `p check --allow-foreign -j 2 <file.p>`
    let out1 = Command::new(p_bin())
        .args([
            "check",
            "--allow-foreign",
            "-j",
            "2",
            "-s",
            "2",
            pfile.to_str().unwrap(),
        ])
        .output()
        .expect("run p check --allow-foreign -j 2");
    assert!(
        out1.status.success(),
        "expected rc=0, got {:?}\nstdout={}\nstderr={}",
        out1.status.code(),
        String::from_utf8_lossy(&out1.stdout),
        String::from_utf8_lossy(&out1.stderr)
    );

    // 2. `p check --allow-foreign --foreign-cache-dir <dir> <file.p>`
    let out2 = Command::new(p_bin())
        .args([
            "check",
            "--allow-foreign",
            "--foreign-cache-dir",
            cache_dir.to_str().unwrap(),
            "-s",
            "2",
            pfile.to_str().unwrap(),
        ])
        .output()
        .expect("run p check --allow-foreign --foreign-cache-dir");
    assert!(
        out2.status.success(),
        "expected rc=0, got {:?}\nstdout={}\nstderr={}",
        out2.status.code(),
        String::from_utf8_lossy(&out2.stdout),
        String::from_utf8_lossy(&out2.stderr)
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn fmt_stdin_help_exits_zero_without_blocking_on_stdin() {
    // Pass an open stdin pipe that never sends EOF to prove `--help` returns immediately!
    let mut child = Command::new(p_bin())
        .args(["fmt", "--stdin", "--help"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn p fmt --stdin --help");

    let status = child.wait().expect("wait on p fmt --stdin --help");
    assert!(status.success(), "expected rc=0, got {status:?}");
}

#[test]
fn lsp_exit_without_shutdown_returns_exit_code_1() {
    let mut child = Command::new(p_bin())
        .arg("lsp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn p lsp");

    {
        let stdin = child.stdin.as_mut().expect("stdin pipe");
        let msg = r#"{"jsonrpc":"2.0","method":"exit","params":null}"#;
        write!(stdin, "Content-Length: {}\r\n\r\n{}", msg.len(), msg).unwrap();
        stdin.flush().unwrap();
    }

    let out = child.wait_with_output().expect("wait on p lsp");
    assert_eq!(
        out.status.code(),
        Some(1),
        "LSP 3.17 §3.1.2 requires exit code 1 when exit arrives without shutdown"
    );
}

#[test]
fn fa6_12_and_14_cli_hardening_regressions() {
    let tmp = std::env::temp_dir().join(format!("p-cli-fa6-12-14-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let pfile = tmp.join("Simple.p");
    std::fs::write(&pfile, "machine Main { start state S { entry {} } }\n").unwrap();

    // 1. FA6-12: `-o out.rs` MUST NOT falsely trigger foreign Rust runner!
    let out_dir = tmp.join("out.rs");
    let out1 = Command::new(p_bin())
        .args([
            "check",
            "-pf",
            pfile.to_str().unwrap(),
            "-o",
            out_dir.to_str().unwrap(),
            "-s",
            "2",
        ])
        .output()
        .expect("run p check -o out.rs");
    assert!(
        out1.status.success(),
        "-o out.rs must not trigger foreign runner; stderr={}",
        String::from_utf8_lossy(&out1.stderr)
    );

    // 2. FA6-14: `p fmt --stdin --bogus` MUST reject immediately with exit 2 without blocking on stdin!
    let mut child = Command::new(p_bin())
        .args(["fmt", "--stdin", "--bogus"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn p fmt --stdin --bogus");
    let status = child.wait().expect("wait p fmt --stdin --bogus");
    assert_eq!(
        status.code(),
        Some(2),
        "p fmt --stdin --bogus must exit 2 immediately without reading stdin"
    );

    // 3. FA6-14: `p lsp --bogus` MUST reject with exit 2.
    let out_lsp = Command::new(p_bin())
        .args(["lsp", "--bogus"])
        .output()
        .expect("run p lsp --bogus");
    assert_eq!(out_lsp.status.code(), Some(2), "p lsp --bogus must exit 2");

    // 4. FA6-12: `p check` with `.rs` file and unsupported flag without `--allow-foreign`
    //    must reject `--allow-foreign` (exit 1) BEFORE unknown flag errors.
    let fake_rs = tmp.join("foreign.rs");
    std::fs::write(&fake_rs, "// stub\n").unwrap();
    let out_deny = Command::new(p_bin())
        .args([
            "check",
            "-pf",
            pfile.to_str().unwrap(),
            "--foreign-rs",
            fake_rs.to_str().unwrap(),
            "--dpor",
        ])
        .output()
        .expect("run p check without --allow-foreign");
    assert_eq!(out_deny.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&out_deny.stderr).contains("--allow-foreign"),
        "stderr={}",
        String::from_utf8_lossy(&out_deny.stderr)
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn observe_takes_the_arguments_of_specs_from_a_test() {
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("observe_test");
    std::fs::create_dir_all(&dir).unwrap();
    let model = dir.join("model.p");
    std::fs::write(
        &model,
        "event eNumber: int;
        spec AtMost(most: int) observes eNumber { on eNumber do (n: int) { assert n <= most; } }
        machine Driver { entry { announce eNumber, 1; } }
        test tcLow { system { Driver }; main Driver; check AtMost(5); }
        test tcHigh { system { Driver }; main Driver; check AtMost(9); }",
    )
    .unwrap();
    let log = dir.join("log.jsonl");
    std::fs::write(
        &log,
        "{\"timestamp_ns\":1,\"event\":\"eNumber\",\"payload\":7}\n",
    )
    .unwrap();
    let observe = |test: &[&str]| {
        let out = Command::new(p_bin())
            .args(["observe", "-pf"])
            .arg(&model)
            .args(test)
            .arg("--input")
            .arg(&log)
            .output()
            .unwrap();
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
        (out.status.code(), text(&out.stdout), text(&out.stderr))
    };
    let (code, stdout, stderr) = observe(&["-tc", "tcLow"]);
    assert_eq!(code, Some(1), "{stdout}{stderr}");
    assert!(stdout.contains("AtMost(most = 5)"), "{stdout}");
    let (code, stdout, stderr) = observe(&["--testcase", "tcHigh"]);
    assert_eq!(code, Some(0), "{stdout}{stderr}");

    let (code, _, stderr) = observe(&[]);
    assert_ne!(code, Some(0));
    assert!(stderr.contains("'-tc <test>'"), "{stderr}");
    let (code, _, stderr) = observe(&["-tc"]);
    assert_eq!(code, Some(2), "{stderr}");
}
