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
