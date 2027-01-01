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

/// The exit code, stdout and stderr of a command in `cwd`.
fn run_in(cwd: &std::path::Path, args: &[&str]) -> (i32, String, String) {
    let out = Command::new(p_bin())
        .args(args)
        .current_dir(cwd)
        // No proof tool: this is about finding the project.
        .env("PLEAN_ROOT", cwd.join("no-plean"))
        .output()
        .unwrap();
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    (
        out.status.code().unwrap(),
        text(&out.stdout),
        text(&out.stderr),
    )
}

/// A new project `lock` in an empty folder of its own.
fn new_project(test: &str) -> std::path::PathBuf {
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(test);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    assert_eq!(run_in(&dir, &["new", "lock"]).0, 0);
    dir.join("lock")
}

#[test]
fn every_command_finds_the_project_from_inside_of_it() {
    let lock = new_project("finds_project");
    // A proof cannot follow machines that a loop creates.
    let tests = lock.join("test/Tests.p");
    let text = std::fs::read_to_string(&tests).unwrap();
    let (start, rest) = text.split_once("for (i in 0 ..< clients) {").unwrap();
    let (_, end) = rest.split_once('}').unwrap();
    let one = "new Client(server, clients);";
    std::fs::write(&tests, format!("{start}{one}{end}")).unwrap();
    let log = lock.join("log.jsonl");
    let line = |time: u32, event: &str| {
        let payload = "{\"from\":\"Client(1)\",\"number\":1}";
        format!("{{\"timestamp_ns\":{time},\"event\":\"{event}\",\"payload\":{payload}}}\n")
    };
    std::fs::write(&log, line(1, "eRequest") + &line(2, "eAnswer")).unwrap();
    let log = log.to_str().unwrap();
    for args in [
        &["compile"][..],
        &["fmt", "--check"],
        &["check", "-s", "2"],
        &["check", "--allow-foreign", "-s", "2"],
        &["export", "--rust", "-o", "../out/rust"],
        &["export", "--lean", "-o", "../out/lean"],
        &["observe", "--input", log],
    ] {
        for cwd in ["", "src"] {
            let (code, stdout, stderr) = run_in(&lock.join(cwd), args);
            assert_eq!(code, 0, "{args:?} in '{cwd}': {stdout}{stderr}");
        }
        let above = lock.parent().unwrap();
        let named = [args, &["lock"]].concat();
        // The files of a log end where an option starts.
        let named = match args[0] {
            "observe" => vec!["observe", "lock", "--input", log],
            _ => named,
        };
        let (code, stdout, stderr) = run_in(above, &named);
        assert_eq!(code, 0, "{named:?}: {stdout}{stderr}");
        let (code, _, stderr) = run_in(above, args);
        assert_ne!(code, 0, "{args:?}");
        let expected = "no p.toml here or in a folder above";
        assert!(stderr.contains(expected), "{args:?}: {stderr}");
    }
    for args in [
        &["verify", "lock", "-pf", "a.p"][..],
        &["export", "--lean", "lock", "-pf", "a.p"],
        &["observe", "lock", "-pf", "a.p"],
        &["check", "lock", "-pf", "a.p"],
    ] {
        let (code, _, stderr) = run_in(&lock, args);
        let expected = "error: name a project or .p files, not both\n";
        assert_eq!((code, &*stderr), (2, expected), "{args:?}");
    }
}

/// Writes the files into an empty folder.
fn folder_with(test: &str, files: &[(&str, &str)]) -> std::path::PathBuf {
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(test);
    let _ = std::fs::remove_dir_all(&dir);
    for (file, text) in files {
        let path = dir.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    dir
}

#[test]
fn a_log_has_the_full_names_of_other_projects() {
    let common = "event eTimeout: int;
        spec Rising observes eTimeout {
            var last: int;
            on eTimeout do (n: int) { assert n > last; last = n; }
        }
        spec Small observes eTimeout { on eTimeout do (n: int) { assert n < 9; } }";
    let own = "spec Positive observes common.eTimeout, eOwn {
            on common.eTimeout do (n: int) { assert n > 0; }
            on eOwn do { }
        }";
    let app = "event eOwn;
        machine Main { start state S { entry { announce common.eTimeout, 1; announce eOwn; } } }
        test tcRising { system { Main }; main Main; check common.Rising; }";
    let toml = "[project]\nname = \"app\"\n[dependencies]\ncommon = { path = \"../common\" }\n";
    let line = |time: u32, event: &str, payload: &str| {
        format!("{{\"timestamp_ns\":{time},\"event\":\"{event}\",\"payload\":{payload}}}\n")
    };
    let log = line(1, "common.eTimeout", "5") + &line(2, "eOwn", "null");
    let log = log + &line(3, "common.eTimeout", "4");
    let dir = folder_with(
        "observe_projects",
        &[
            ("common/p.toml", "[project]\nname = \"common\"\n"),
            ("common/src/Common.p", common),
            ("app/p.toml", toml),
            ("app/src/App.p", app),
            ("app/spec/Own.p", own),
            ("log.jsonl", &log),
        ],
    );
    let app = dir.join("app");
    let observe = |more: &[&str]| {
        let args = [&["observe", "--input", "../log.jsonl"], more].concat();
        let (code, stdout, stderr) = run_in(&app, &args);
        (code, stdout + &stderr)
    };
    // Only the own spec runs by itself.
    let (code, said) = observe(&[]);
    assert_eq!(code, 0, "{said}");
    assert!(
        said.contains("Positive") && !said.contains("Rising"),
        "{said}"
    );
    for more in [&["--monitor", "common.Rising"][..], &["-tc", "tcRising"]] {
        let (code, said) = observe(more);
        assert_eq!(code, 1, "{said}");
        assert!(
            said.contains("common.Rising") && !said.contains("Small"),
            "{said}"
        );
    }
    let (code, said) = observe(&["--monitor", "common.Small"]);
    assert_eq!(code, 0, "{said}");

    std::fs::remove_file(app.join("spec/Own.p")).unwrap();
    let (code, said) = observe(&[]);
    assert_ne!(code, 0, "{said}");
    let expected = "the project has no spec of its own: name one of another project with \
                    `--monitor common.Rising`";
    assert!(said.contains(expected), "{said}");
}

/// Two paths to one folder lead to one project, also with a link.
#[cfg(unix)]
#[test]
fn a_log_can_have_events_of_the_library() {
    let model = "event eDown: machine;
        spec OneFailure observes std.eNodeFailed {
            var failed: int;
            start state S {
                on std.eNodeFailed do { failed += 1; assert failed < 2, \"two failures\"; }
            }
        }";
    let line = |time: u32| {
        format!("{{\"timestamp_ns\":{time},\"event\":\"std.eNodeFailed\",\"payload\":{time}}}\n")
    };
    let (one, two) = (line(1), line(1) + &line(2));
    let files = [
        ("Spec.p", model),
        ("one.jsonl", one.as_str()),
        ("two.jsonl", two.as_str()),
    ];
    let dir = folder_with("observe_library", &files);
    for (log, expected) in [("one.jsonl", 0), ("two.jsonl", 1)] {
        let (code, stdout, stderr) = run_in(&dir, &["observe", "Spec.p", "--input", log]);
        let said = stdout + &stderr;
        assert_eq!(code, expected, "{said}");
        assert_eq!(said.contains("two failures"), expected == 1, "{said}");
    }
}

/// An editor opens the file that has the definition, so it has to be on the disk.
#[test]
fn the_language_server_writes_the_library_into_the_cache() {
    let dir = folder_with("lsp_library", &[("home/x", ""), ("cache/x", "")]);
    let text = "machine M { var t: std.Timer; start state S { } }";
    let uri = "file:///nowhere/M.p";
    let document = format!(r#""uri":"{uri}","languageId":"p","version":1,"text":"{text}""#);
    let request = |id: u32, method: &str, params: &str| {
        format!(r#"{{"jsonrpc":"2.0","id":{id},"method":"{method}","params":{params}}}"#)
    };
    let notice = |method: &str, params: &str| {
        format!(r#"{{"jsonrpc":"2.0","method":"{method}","params":{params}}}"#)
    };
    let place =
        format!(r#"{{"textDocument":{{"uri":"{uri}"}},"position":{{"line":0,"character":24}}}}"#);
    let messages = [
        request(1, "initialize", "{}"),
        notice(
            "textDocument/didOpen",
            &format!(r#"{{"textDocument":{{{document}}}}}"#),
        ),
        request(2, "textDocument/definition", &place),
        request(3, "shutdown", "null"),
        notice("exit", "null"),
    ];
    let definition = |cache: &str| {
        let child = Command::new(p_bin())
            .arg("lsp")
            .env("HOME", dir.join("home"))
            .env("XDG_CACHE_HOME", cache)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        for message in &messages {
            let mut stdin = child.stdin.as_ref().unwrap();
            write!(stdin, "Content-Length: {}\r\n\r\n{message}", message.len()).unwrap();
        }
        let out = child.wait_with_output().unwrap();
        assert_eq!(out.status.code(), Some(0));
        String::from_utf8(out.stdout).unwrap()
    };
    let version = concat!("std-", env!("CARGO_PKG_VERSION"));
    let cache = dir.join("cache");
    for (set, folder) in [
        (cache.to_str().unwrap(), cache.clone()),
        ("", dir.join("home/.cache")),
    ] {
        let said = definition(set);
        let file = folder.join("p4").join(version).join("Timer.p");
        assert!(said.contains(file.to_str().unwrap()), "{said}");
        let written = std::fs::read_to_string(&file).unwrap();
        assert!(written.contains("machine Timer("), "{written}");
    }
}

#[test]
fn a_project_behind_a_link_is_there_once() {
    let uses = |name: &str, others: &str| format!("[project]\nname = \"{name}\"\n{others}");
    let lib = uses("lib", "[dependencies]\nbase = { path = \"../link\" }\n");
    let both = "[dependencies]\nbase = { path = \"../base\" }\nlib = { path = \"../lib\" }\n";
    let app = "machine Main { start state S { on lib.eTick do (n: base.Count) { } } }";
    let dir = folder_with(
        "linked_project",
        &[
            ("base/p.toml", &uses("base", "")),
            ("base/src/Base.p", "type Count = int;"),
            ("lib/p.toml", &lib),
            ("lib/src/Lib.p", "event eTick: base.Count;"),
            ("app/p.toml", &uses("app", both)),
            ("app/src/App.p", app),
        ],
    );
    std::os::unix::fs::symlink(dir.join("base"), dir.join("link")).unwrap();
    let (code, stdout, stderr) = run_in(&dir.join("app"), &["compile"]);
    assert_eq!(code, 0, "{stdout}{stderr}");
}

/// The settings of the project also hold for the runner of Rust code, and what it cannot do is an
/// error. Nothing is built here: each case ends before that.
#[test]
fn a_project_with_rust_code_needs_permission_and_fitting_settings() {
    let lock = new_project("foreign_project");
    std::fs::create_dir(lock.join("foreign")).unwrap();
    std::fs::write(lock.join("foreign/F.rs"), "// stub\n").unwrap();
    let toml = std::fs::read_to_string(lock.join("p.toml")).unwrap();
    for (settings, args, code, expected) in [
        ("", &["check"][..], 1, "--allow-foreign"),
        (
            "invariants = true",
            &["check", "--allow-foreign"],
            2,
            "error: unsupported option '--invariants' from p.toml for foreign Rust check\n",
        ),
        (
            "",
            &["check", "--allow-foreign", "--dpor"],
            2,
            "error: unsupported option '--dpor' for foreign Rust check\n",
        ),
        (
            "seed = -1",
            &["check", "--allow-foreign"],
            1,
            "error[P0005]: 'seed' has to be",
        ),
        (
            "",
            &["check", "--allow-foreign", "--profile", "nope"],
            2,
            "error: project 'lock' has no profile 'nope'; it has ci\n",
        ),
        (
            "",
            &["check", "--allow-foreign", "--all"],
            2,
            "error: --all does not run Rust code; check such a project on its own\n",
        ),
        (
            "",
            &["check", "--all", "foreign/F.rs"],
            2,
            "error: --all does not run Rust code; check such a project on its own\n",
        ),
    ] {
        let changed = toml.replace("[check]\n", &format!("[check]\n{settings}\n"));
        std::fs::write(lock.join("p.toml"), changed).unwrap();
        let (found, stdout, stderr) = run_in(&lock, args);
        assert_eq!(found, code, "{settings} {args:?}: {stdout}{stderr}");
        assert!(stderr.contains(expected), "{settings} {args:?}: {stderr}");
    }
    let args = ["check", "--ignore-foreign-files", "-s", "2"];
    std::fs::write(lock.join("p.toml"), &toml).unwrap();
    let (code, _, stderr) = run_in(&lock, &args);
    assert_eq!(code, 0, "{stderr}");
}

#[test]
fn migrate_writes_the_files_of_a_project() {
    let old = "event e: (int);\nmachine Main { start state S { on null do { } ignore e; } }\n\
               test tc [main=Main]: { Main };\n";
    let new = "event e: int;\nmachine Main [buffer = queue] { start state S { on idle do { } ignore \
               e; } }\ntest tc {\n  system { Main };\n  main Main;\n}\n";
    let toml = "[project]\nname = \"app\"\n";
    let files = [("p.toml", toml), ("src/M.p", old), ("test/.keep", "")];
    let dir = folder_with("migrate", &files);
    let text = || std::fs::read_to_string(dir.join("src/M.p")).unwrap();

    let (rc, out, err) = run_in(&dir, &["migrate", "--check"]);
    assert_eq!((rc, &*err), (1, ""), "{out}");
    assert_eq!(text(), old);
    let (rc, out, err) = run_in(&dir.join("src"), &["migrate"]);
    assert_eq!((rc, &*err), (0, ""), "{out}");
    assert!(out.ends_with("Rewrote 1 file\n"), "{out}");
    assert_eq!(text(), new);
    let (rc, out, _) = run_in(&dir, &["migrate", "--check"]);
    assert_eq!((rc, &*out), (0, "Nothing to rewrite\n"));
    let (rc, ..) = run_in(&dir, &["check", "-s", "5"]);
    assert_eq!(rc, 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn migrate_moves_the_files_of_an_old_project() {
    let project = "<Project><ProjectName>Lock</ProjectName><InputFiles><PFile>./PSrc/</PFile><PFile>\
                   ./PTst/</PFile><PFile>./Spec/</PFile></InputFiles></Project>";
    let files = [
        ("lock/Lock.pproj", project),
        // `Spec/S.p` and `spec/S.p` are the same file on some computers.
        ("lock/Spec/S.p", "type tLock = int;\n"),
        ("lock/PSrc/deep/M.p", "machine Main { start state S { } }\n"),
        ("lock/PSrc/README.md", "about"),
        ("lock/PTst/T.p", "test tc { system { Main }; main Main; }\n"),
    ];
    let dir = folder_with("migrate_moves", &files);
    let (rc, out, err) = run_in(&dir, &["migrate", "lock"]);
    assert_eq!((rc, &*err), (0, ""), "{out}");
    assert!(out.ends_with("Rewrote 4 files\n"), "{out}");
    let there = |path: &str| dir.join("lock").join(path).exists();
    let paths = [
        "p.toml",
        "src/deep/M.p",
        "test/T.p",
        "spec/S.p",
        "PSrc/README.md",
    ];
    for path in paths {
        assert!(there(path), "{path}");
    }
    // Only folders that are empty go.
    for path in ["Lock.pproj", "PSrc/deep", "PTst"] {
        assert!(!there(path), "{path}");
    }
    let (rc, out, _) = run_in(&dir, &["check", "lock", "-s", "5"]);
    assert_eq!(rc, 0, "{out}");
    let _ = std::fs::remove_dir_all(&dir);
}
