//! Pure `MemHost` CLI integration tests for Wave 3 commands:
//! `p check --mode pex/auto --dpor`, `p check --sch-feedbackpct`, `p merge-scenario-coverage`,
//! and `p export --rust`.

use p_driver::{MemHost, run_cli};

#[test]
fn cli_pex_dpor_and_auto_modes_work_in_memory() {
    let mut host = MemHost::new();
    host.add_file(
        "/work/TwoWorkers.p",
        r#"
event ePing;
machine Worker {
    var done: bool;
    start state S {
        on ePing do { done = true; }
    }
}
machine Main {
    start state Init {
        entry {
            var w1: Worker;
            var w2: Worker;
            w1 = new Worker();
            w2 = new Worker();
            send w1, ePing;
            send w2, ePing;
        }
    }
}
"#,
    );

    // 1. PEx + Actor DPOR + ExactBytes
    let rc_pex = run_cli(
        [
            "check",
            "--mode",
            "pex",
            "--dpor",
            "--exact-state",
            "--json",
            "-pf",
            "/work/TwoWorkers.p",
        ]
        .into_iter()
        .map(String::from),
        &mut host,
    );
    assert_eq!(rc_pex, 0, "stderr: {}", host.stderr);
    let val: serde_json::Value = serde_json::from_str(&host.stdout).expect("valid JSON");
    assert_eq!(val["schema_version"], 3);
    assert_eq!(val["ok"], true);
    assert_eq!(val["reports"][0]["verdict"], "pass");

    // 2. Auto hybrid mode
    host.stdout.clear();
    let rc_auto = run_cli(
        [
            "check",
            "--mode",
            "auto",
            "--max-states",
            "500",
            "--json",
            "-pf",
            "/work/TwoWorkers.p",
        ]
        .into_iter()
        .map(String::from),
        &mut host,
    );
    assert_eq!(rc_auto, 0, "stderr: {}", host.stderr);
    let val_auto: serde_json::Value = serde_json::from_str(&host.stdout).expect("valid JSON");
    assert_eq!(val_auto["ok"], true);
}

#[test]
fn cli_feedbackpct_and_merge_scenario_coverage_work_in_memory() {
    let mut host = MemHost::new();
    host.add_file(
        "/work/Scen.p",
        r#"
event ePing: int;
machine Server {
    start state S {
        on ePing do (x: int) {}
    }
}
machine Main {
    start state Init {
        entry {
            var s: Server;
            s = new Server();
            send s, ePing, 1;
        }
    }
}
scenario SawPing observes ePing {
    start hot state Waiting {
        on ePing goto Done;
    }
    cold state Done {}
}
"#,
    );

    let rc = run_cli(
        [
            "check",
            "--sch-feedbackpct",
            "3",
            "--timeline",
            "hybrid",
            "-s",
            "10",
            "-o",
            "/out",
            "--json",
            "-pf",
            "/work/Scen.p",
        ]
        .into_iter()
        .map(String::from),
        &mut host,
    );
    assert_eq!(rc, 0, "stderr: {}", host.stderr);
    let val: serde_json::Value = serde_json::from_str(&host.stdout).expect("valid JSON");
    assert_eq!(val["ok"], true);
    let scenarios = &val["reports"][0]["scenarios"];
    assert_eq!(scenarios["version"], 1);
    assert_eq!(scenarios["scenarios"][0]["name"], "SawPing");
    assert_eq!(scenarios["scenarios"][0]["satisfied"], true);

    // Verify artifact written to MemHost and mergeable via `p merge-scenario-coverage`.
    assert!(
        host.files
            .contains_key("/out/Default_scenario_coverage.json"),
        "expected scenario artifact in MemHost: {:?}",
        host.files.keys().collect::<Vec<_>>()
    );

    host.stdout.clear();
    let rc_merge = run_cli(
        ["merge-scenario-coverage", "/out", "--json"]
            .into_iter()
            .map(String::from),
        &mut host,
    );
    assert_eq!(rc_merge, 0, "stderr: {}", host.stderr);
    let merged: serde_json::Value = serde_json::from_str(&host.stdout).expect("merged JSON");
    assert_eq!(merged["version"], 1);
    assert_eq!(merged["scenarios"][0]["name"], "SawPing");
    assert_eq!(merged["scenarios"][0]["satisfied"], true);
}

#[test]
fn cli_export_rust_generates_sans_io_crate_in_memory() {
    let mut host = MemHost::new();
    host.add_file(
        "/work/Counter.p",
        r#"
event eInc: int;
machine Counter {
    var total: int;
    start state Ready {
        on eInc do (delta: int) {
            total = total + delta;
        }
    }
}
spec NonNegative observes eInc {
    start cold state Ok {
        on eInc do (delta: int) {
            assert delta >= 0;
        }
    }
}
"#,
    );

    let rc = run_cli(
        [
            "export",
            "--rust",
            "--crate-name",
            "counter_proto",
            "-o",
            "/rust_out",
            "-pf",
            "/work/Counter.p",
        ]
        .into_iter()
        .map(String::from),
        &mut host,
    );
    assert_eq!(rc, 0, "stderr: {}", host.stderr);
    assert!(host.stdout.contains("counter_proto"));
    for rel in [
        "/rust_out/Cargo.toml",
        "/rust_out/src/lib.rs",
        "/rust_out/src/types.rs",
        "/rust_out/src/machines.rs",
        "/rust_out/src/monitors.rs",
    ] {
        assert!(host.files.contains_key(rel), "missing emitted file {rel}");
    }
    assert!(host.files["/rust_out/src/lib.rs"].contains("#![forbid(unsafe_code)]"));
    assert!(host.files["/rust_out/src/machines.rs"].contains("pub struct Counter"));
    assert!(host.files["/rust_out/src/monitors.rs"].contains("pub struct NonNegativeMonitor"));
}

#[test]
fn cli_export_rust_reports_what_it_cannot_export_and_selects_machines() {
    let mut host = MemHost::new();
    host.add_file(
        "/work/Dice.p",
        r#"
event eRoll: int;
machine Player {
    var last: int;
    start state Ready { on eRoll do (n: int) { last = n; } }
}
machine Dice {
    start state Roll { entry { send new Player(), eRoll, choose(5) + 1; } }
}
"#,
    );
    let mut export = |extra: &[&str]| {
        host.stdout.clear();
        host.stderr.clear();
        host.files.retain(|path, _| !path.starts_with("/out"));
        let args = ["export", "--rust", "-o", "/out", "-pf", "/work/Dice.p"];
        let args = args.iter().chain(extra).map(|a| a.to_string());
        let rc = run_cli(args, &mut host);
        let machines = host.files.get("/out/src/machines.rs").cloned();
        (rc, host.stdout.clone(), host.stderr.clone(), machines)
    };

    // The error is shown with and without `--json`, and nothing is written.
    let (rc, _, stderr, machines) = export(&[]);
    assert_eq!(rc, 1);
    assert!(stderr.contains("R0101"), "{stderr}");
    assert!(stderr.contains("--machine <name>"), "{stderr}");
    assert!(machines.is_none());
    let (rc, stdout, _, _) = export(&["--json"]);
    assert_eq!(rc, 1);
    assert!(stdout.contains("R0101"), "{stdout}");

    let (rc, _, stderr, machines) = export(&["--machine", "Player"]);
    assert_eq!(rc, 0, "{stderr}");
    let machines = machines.expect("machines.rs");
    assert!(machines.contains("pub struct Player") && !machines.contains("pub struct Dice"));

    let (rc, _, stderr, _) = export(&["--machine", "Nobody"]);
    assert_eq!(rc, 1);
    assert!(stderr.contains("R0102"), "{stderr}");
}

#[test]
fn cli_export_rust_warns_about_entry_code_that_loops() {
    let mut host = MemHost::new();
    host.add_file(
        "/work/Loop.p",
        r#"
machine Looper {
    var rounds: int;
    start state Init { entry { goto Round; } }
    state Round { entry { rounds = rounds + 1; goto Round; } }
}
machine Quiet { start state Init { entry { goto Done; } } state Done {} }
"#,
    );
    let mut export = |extra: &[&str]| {
        host.stdout.clear();
        host.stderr.clear();
        let args = ["export", "--rust", "-o", "/out", "-pf", "/work/Loop.p"];
        let args = args.iter().chain(extra).map(|a| a.to_string());
        assert_eq!(run_cli(args, &mut host), 0, "{}", host.stderr);
        (host.stdout.clone(), host.stderr.clone())
    };
    let (_, stderr) = export(&[]);
    assert_eq!(stderr.matches("W0102").count(), 1, "{stderr}");
    assert!(stderr.contains("'Round' in machine 'Looper'"), "{stderr}");
    let (stdout, _) = export(&["--json"]);
    assert!(stdout.contains("W0102"), "{stdout}");
    let (_, stderr) = export(&["--machine", "Quiet"]);
    assert!(!stderr.contains("W0102"), "{stderr}");
    let (_, stderr) = export(&["--monitors-only"]);
    assert!(!stderr.contains("W0102"), "{stderr}");
}
