#![forbid(unsafe_code)]

use p_driver::{Host, MemHost, format_p_stdin, run_cli};

fn args(xs: &[&str]) -> Vec<String> {
    xs.iter().map(|s| s.to_string()).collect()
}

#[test]
fn cli_fmt_check_and_in_place_formatting_preserve_comments() {
    let mut host = MemHost::new();
    let messy = "// header comment\nmachine   Main{start state   S{entry{var x:int;x=1+2;}}}\n";
    host.add_file("/work/Main.p", messy);

    // `--check` detects diff on unformatted file.
    let rc_check1 = run_cli(args(&["fmt", "--check", "/work/Main.p"]), &mut host);
    assert_eq!(rc_check1, 1, "expected diff exit 1, stderr={}", host.stderr);
    assert!(host.stderr.contains("Diff in /work/Main.p"));

    // Format in place.
    host.stdout.clear();
    host.stderr.clear();
    let rc_fmt = run_cli(args(&["fmt", "/work/Main.p"]), &mut host);
    assert_eq!(rc_fmt, 0, "stderr={}", host.stderr);
    assert!(host.stdout.contains("Formatted 1 file(s)"));

    let formatted = host.read_to_string("/work/Main.p").unwrap();
    assert!(formatted.contains("// header comment"));
    assert!(formatted.contains("x = 1 + 2;"));

    // Second `--check` succeeds cleanly (idempotent).
    host.stdout.clear();
    host.stderr.clear();
    let rc_check2 = run_cli(args(&["fmt", "--check", "/work/Main.p"]), &mut host);
    assert_eq!(rc_check2, 0, "stderr={}", host.stderr);
}

#[test]
fn cli_fmt_stdin_formats_and_checks() {
    let mut host = MemHost::new();
    let messy = "event ePing;machine M{start state S{}}\n";
    let rc = format_p_stdin(messy, &args(&["--stdin"]), &mut host);
    assert_eq!(rc, 0, "stderr={}", host.stderr);
    let formatted = host.stdout.clone();
    assert_ne!(formatted, messy);

    host.stdout.clear();
    host.stderr.clear();
    let rc_check = format_p_stdin(&formatted, &args(&["--stdin", "--check"]), &mut host);
    assert_eq!(rc_check, 0, "stderr={}", host.stderr);
}

#[test]
fn cli_check_transport_bag_vs_fifo_and_scalarset() {
    let mut host = MemHost::new();
    host.add_file(
        "/work/Reorder.p",
        r#"
event eFirst;
event eSecond;

machine Receiver {
    var sawFirst: bool;
    start state S {
        entry {
            sawFirst = false;
        }
        on eFirst do {
            sawFirst = true;
        }
        on eSecond do {
            assert sawFirst, "eSecond arrived before eFirst";
        }
    }
}

machine Main {
    start state S {
        entry {
            var r: Receiver;
            r = new Receiver();
            send r, eFirst;
            send r, eSecond;
        }
    }
}
"#,
    );

    // FIFO passes.
    let rc_fifo = run_cli(
        args(&[
            "check",
            "--mode",
            "pex",
            "--transport",
            "fifo",
            "-pf",
            "/work/Reorder.p",
        ]),
        &mut host,
    );
    assert_eq!(rc_fifo, 0, "FIFO should pass; stdout={}", host.stdout);

    // UnorderedBag catches the reordering bug.
    host.stdout.clear();
    host.stderr.clear();
    let rc_bag = run_cli(
        args(&["check", "--transport", "bag", "-pf", "/work/Reorder.p"]),
        &mut host,
    );
    assert_eq!(
        rc_bag, 1,
        "UnorderedBag should catch reordering bug; stdout={}",
        host.stdout
    );

    // Scalarset symmetry check on symmetric workers passes cleanly.
    host.add_file(
        "/work/Workers.p",
        r#"
event eDone;
machine Worker {
    start state S {
        entry (boss: Coordinator) {
            send boss, eDone;
        }
    }
}
machine Coordinator {
    var count: int;
    start state S {
        entry {
            count = 0;
            new Worker(this);
            new Worker(this);
            new Worker(this);
        }
        on eDone do {
            count = count + 1;
            assert count <= 3;
        }
    }
}
test tcWorkers [main = Coordinator]: { Coordinator, Worker };
"#,
    );
    host.stdout.clear();
    host.stderr.clear();
    let rc_scalar = run_cli(
        args(&["check", "--scalarset", "-pf", "/work/Workers.p"]),
        &mut host,
    );
    assert_eq!(
        rc_scalar, 0,
        "scalarset check should pass; stdout={} stderr={}",
        host.stdout, host.stderr
    );
}

#[test]
fn cli_help_lists_fmt_and_lsp() {
    let mut host = MemHost::new();
    let rc = run_cli(args(&["--help"]), &mut host);
    assert_eq!(rc, 0);
    assert!(host.stdout.contains("fmt"));
    assert!(host.stdout.contains("lsp"));
}
