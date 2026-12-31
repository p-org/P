//! A log that is incomplete, unclear or wrong must end neither in a pass nor, unless it shows one
//! beyond doubt, in a violation.
//!
//! `p-test-harness` runs more such logs, one file each, through compiled monitors as well.

use std::io::Write;
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use p_observe_core::ProblemKind::{self, *};
use p_observe_core::{ObserveReport, VmMonitorFactory};
use p_observe_io::ObserveVerdict::{self, *};
use p_observe_io::{
    ObserveIoConfig, compile_p_project_to_factory, observe_jsonl_files, observe_tcp_listener_bound,
};
use p_vm::ForeignRegistry;

const SPEC: &str = r#"
event eGrant: (client: int, lock: int);
event eRelease: (client: int, lock: int);
event eOther: int;

spec OneHolder observes eGrant, eRelease {
  var holder: map[int, int];
  start state S {
    on eGrant do (g: (client: int, lock: int)) {
      assert !(g.lock in holder), format("lock {0} granted twice", g.lock);
      holder[g.lock] = g.client;
    }
    on eRelease do (r: (client: int, lock: int)) {
      assert r.lock in holder && holder[r.lock] == r.client, "released by a stranger";
      holder -= (r.lock);
    }
  }
}
"#;

/// One test's files.
struct Dir(PathBuf);

impl Dir {
    fn new(test: &str) -> Self {
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("log_problems_{test}"));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn write(&self, name: &str, text: &str) -> PathBuf {
        let path = self.0.join(name);
        std::fs::write(&path, text).unwrap();
        path
    }

    fn factory(&self) -> VmMonitorFactory {
        let spec = self.write("spec.p", SPEC);
        compile_p_project_to_factory(None, &[spec], &[], Arc::new(ForeignRegistry::new()))
            .expect("compile the spec")
    }

    /// Monitors one file per element of `logs`.
    fn observe(&self, logs: &[&str], config: &ObserveIoConfig) -> ObserveReport {
        let factory = self.factory();
        let paths: Vec<PathBuf> = logs
            .iter()
            .enumerate()
            .map(|(i, log)| self.write(&format!("host{i}.jsonl"), log))
            .collect();
        observe_jsonl_files(&paths, || factory.instantiate(), config).expect("read the logs")
    }
}

fn windowed(window_ns: u64) -> ObserveIoConfig {
    ObserveIoConfig {
        window_ns: Some(window_ns),
        ..ObserveIoConfig::default()
    }
}

fn sorted() -> ObserveIoConfig {
    ObserveIoConfig {
        sort_unsorted: true,
        ..ObserveIoConfig::default()
    }
}

#[track_caller]
fn expect(report: &ObserveReport, verdict: ObserveVerdict, kinds: &[ProblemKind]) {
    let actual: Vec<ProblemKind> = report.problems.iter().map(|p| p.kind).collect();
    assert_eq!(
        (report.verdict, &actual[..]),
        (verdict, kinds),
        "{report:#?}"
    );
    assert_eq!(report.ok, verdict == Pass);
    assert_eq!(report.errors.is_empty(), verdict != Violation);
}

const GRANT_1: &str =
    r#"{"timestamp_ns":1,"seq":0,"event":"eGrant","payload":{"client":1,"lock":7}}"#;
const RELEASE_1: &str =
    r#"{"timestamp_ns":2,"seq":1,"event":"eRelease","payload":{"client":1,"lock":7}}"#;
const GRANT_2: &str =
    r#"{"timestamp_ns":2,"seq":0,"event":"eGrant","payload":{"client":2,"lock":7}}"#;
const GRANT_3: &str =
    r#"{"timestamp_ns":3,"seq":0,"event":"eGrant","payload":{"client":3,"lock":7}}"#;

#[test]
fn hosts_with_equal_timestamps_are_not_ordered_by_their_counters() {
    let dir = Dir::new("ties");
    // Client 1 releases the lock on one host and client 2 gets it on the other, at the same time
    // by their clocks. The counters 0 and 1 belong to different hosts and say nothing.
    let host_a = format!("{GRANT_1}\n{RELEASE_1}\n");
    for config in [
        ObserveIoConfig::default(),
        windowed(1),
        windowed(0),
        sorted(),
    ] {
        // One order of the files leads to a violation and the other does not. Neither is certain.
        let reports = [
            dir.observe(&[&host_a, GRANT_2], &config),
            dir.observe(&[GRANT_2, &host_a], &config),
        ];
        for report in &reports {
            expect(report, Inconclusive, &[OrderUnknown]);
        }
        let unconfirmed: usize = reports.iter().map(|r| r.unconfirmed.len()).sum();
        assert_eq!(unconfirmed, 1, "{reports:#?}");
    }

    // On one host, the counter does say which came first.
    let one_host = format!(
        "{GRANT_1}\n{RELEASE_1}\n{}\n",
        GRANT_2.replace(r#""seq":0"#, r#""seq":2"#)
    );
    for config in [ObserveIoConfig::default(), windowed(1), sorted()] {
        expect(&dir.observe(&[&one_host], &config), Pass, &[]);
    }

    // A tie with an event that the spec does not observe makes no difference to it.
    let other = r#"{"timestamp_ns":2,"seq":0,"event":"eOther","payload":1}"#;
    expect(
        &dir.observe(&[&host_a, other], &ObserveIoConfig::default()),
        Pass,
        &[],
    );
}

#[test]
fn fail_fast_waits_for_an_event_with_the_same_timestamp() {
    let dir = Dir::new("fail_fast");
    let config = ObserveIoConfig {
        fail_fast: true,
        ..ObserveIoConfig::default()
    };
    let grants = format!("{GRANT_1}\n{GRANT_2}\n");
    let release_elsewhere = RELEASE_1.replace(r#""seq":1"#, r#""seq":9"#);
    let report = dir.observe(&[&grants, &release_elsewhere], &config);
    expect(&report, Inconclusive, &[OrderUnknown]);

    // A later event cannot undo the violation, so the run stops there.
    let later = GRANT_2.replace(r#""timestamp_ns":2"#, r#""timestamp_ns":3"#);
    let report = dir.observe(&[&format!("{grants}{later}\n{later}\nnot read\n")], &config);
    expect(&report, Violation, &[]);
}

#[test]
fn events_that_come_too_late_are_reported() {
    let dir = Dir::new("late");
    let release = RELEASE_1.replace(r#""timestamp_ns":2"#, r#""timestamp_ns":50"#);
    let grant_2 = GRANT_2.replace(r#""timestamp_ns":2"#, r#""timestamp_ns":60"#);
    let log = format!("{release}\n{grant_2}\n{GRANT_1}\n");

    let report = dir.observe(&[&log], &ObserveIoConfig::default());
    expect(&report, Inconclusive, &[OutOfOrder]);
    assert_eq!(report.problems[0].line, Some(3));
    // A window that is too small does not help, one that is large enough does, and so does sorting.
    expect(
        &dir.observe(&[&log], &windowed(5)),
        Inconclusive,
        &[OutOfOrder],
    );
    expect(&dir.observe(&[&log], &windowed(100)), Pass, &[]);
    expect(&dir.observe(&[&log], &sorted()), Pass, &[]);

    // An event without a timestamp in between does not cover it up.
    let grant_8 = r#"{"timestamp_ns":50,"event":"eGrant","payload":{"client":1,"lock":8}}"#;
    let untimed = r#"{"event":"eRelease","payload":{"client":1,"lock":8}}"#;
    let log = format!("{grant_8}\n{untimed}\n{GRANT_1}\n");
    let report = dir.observe(&[&log], &ObserveIoConfig::default());
    expect(&report, Inconclusive, &[OutOfOrder]);
}

#[test]
fn lines_that_cannot_be_read_do_not_hide_the_rest_of_the_log() {
    let dir = Dir::new("unreadable");
    let config = ObserveIoConfig::default();

    let cut_off = format!("{GRANT_1}\n{}", &RELEASE_1[..40]);
    let report = dir.observe(&[&cut_off], &config);
    expect(&report, Inconclusive, &[TruncatedLog]);
    assert_eq!(report.problems[0].line, Some(2));
    assert_eq!(report.events_processed, 1);

    // A last line that is complete except for the newline is an event like any other.
    let no_newline = format!("{GRANT_1}\n{RELEASE_1}");
    expect(&dir.observe(&[&no_newline], &config), Pass, &[]);

    // The violation comes before the garbage in the first log and after it in the second, where
    // the lost line may have been the release.
    let before = format!("{GRANT_1}\n{GRANT_2}\nnoise\nmore noise\n");
    let report = dir.observe(&[&before], &config);
    expect(&report, Violation, &[UnreadableLine]);
    assert_eq!(report.problems[0].count, 2);
    let after = format!("{GRANT_1}\nnoise\n{GRANT_2}\n");
    let report = dir.observe(&[&after], &config);
    expect(&report, Inconclusive, &[UnreadableLine]);
    assert_eq!(report.unconfirmed.len(), 1);
}

#[test]
fn a_field_with_another_name_is_a_problem_only_if_it_may_hide_ours() {
    let dir = Dir::new("fields");
    let config = ObserveIoConfig::default();
    let log = format!("{GRANT_1}\n{RELEASE_1}\n");

    let misnamed = log.replace("timestamp_ns", "timestamp");
    let report = dir.observe(&[&misnamed], &config);
    expect(&report, Inconclusive, &[NothingChecked, UnreadableLine]);
    let problem = &report.problems[1];
    assert_eq!((problem.line, problem.count), (Some(1), 2));
    assert!(
        problem
            .message
            .ends_with("host0.jsonl:1: unknown field `timestamp`: did you mean `timestamp_ns`?"),
        "{}",
        problem.message
    );

    // What a logger adds to every line does not matter, and is mentioned once.
    let with_extras = |line: &str| {
        let extras = r#"{"level":"info","host_ip":"10.0.0.1","time":"12:00","#;
        line.replace(r#"{"timestamp_ns""#, &format!("{extras}\"timestamp_ns\""))
    };
    let report = dir.observe(&[&with_extras(&log), &with_extras(GRANT_3)], &config);
    expect(&report, Pass, &[]);
    assert_eq!(
        report.notes,
        ["fields that are not part of an event record were ignored: `host_ip`, `level`, `time`"]
    );
}

#[test]
fn a_key_that_changes_the_result_is_reported() {
    let dir = Dir::new("key");
    let keyed = |line: &str, key: &str| line.replacen('{', &format!(r#"{{"key":"{key}","#), 1);
    let by_client = format!(
        "{}\n{}\n",
        keyed(GRANT_1, "client 1"),
        keyed(GRANT_2, "client 2")
    );
    let per_key = ObserveIoConfig {
        per_key: true,
        ..ObserveIoConfig::default()
    };

    let report = dir.observe(&[&by_client], &ObserveIoConfig::default());
    expect(&report, Inconclusive, &[KeyChangesResult]);
    assert_eq!(report.unconfirmed.len(), 1);
    // Who asks for one instance per key gets it, and is reminded of what that leaves out.
    let report = dir.observe(&[&by_client], &per_key);
    expect(&report, Pass, &[]);
    assert!(report.notes.iter().any(|n| n.contains("--per-key")));

    let by_lock = format!("{}\n{}\n", keyed(GRANT_1, "7"), keyed(GRANT_2, "7"));
    for config in [ObserveIoConfig::default(), per_key.clone()] {
        let report = dir.observe(&[&by_lock], &config);
        expect(&report, Violation, &[]);
        assert_eq!(report.errors[0].partition.as_deref(), Some("7"));
    }

    // Without the key, the second grant belongs to no lock in particular.
    let half_keyed = format!("{}\n{GRANT_2}\n", keyed(GRANT_1, "7"));
    let report = dir.observe(&[&half_keyed], &per_key);
    expect(&report, Inconclusive, &[MissingKey]);
}

#[test]
fn only_an_identified_duplicate_is_dropped() {
    let dir = Dir::new("duplicates");
    let config = ObserveIoConfig::default();
    let from_a = |line: &str| line.replacen('{', r#"{"source":"a","#, 1);
    let log = format!("{}\n{}\n", from_a(GRANT_1), from_a(RELEASE_1));

    // At-least-once delivery: the log arrives twice, in one file or in two.
    for logs in [&[&log[..], &log[..]][..], &[&log.repeat(2)[..]]] {
        for config in [&config, &sorted()] {
            let report = dir.observe(logs, config);
            expect(&report, Pass, &[]);
            assert_eq!((report.events_processed, report.duplicates_dropped), (2, 2));
        }
    }

    // Without a source these may be two grants in the same nanosecond, or one that came twice.
    let report = dir.observe(&[&format!("{GRANT_1}\n{GRANT_1}\n")], &config);
    expect(&report, Inconclusive, &[PossibleDuplicate]);
    assert_eq!(report.duplicates_dropped, 0);
    assert_eq!(report.unconfirmed.len(), 1);
    // With different numbers they are two.
    let second = GRANT_1.replace(r#""seq":0"#, r#""seq":1"#);
    let report = dir.observe(&[&format!("{GRANT_1}\n{second}\n")], &config);
    expect(&report, Violation, &[]);
}

#[test]
fn a_window_waits_for_the_slowest_tcp_connection() {
    let dir = Dir::new("tcp");
    let factory = dir.factory();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let at = |line: &str, seconds: u64| {
        let ts = if line == GRANT_1 { 1 } else { 2 };
        let from = format!(r#""timestamp_ns":{ts}"#);
        line.replace(
            &from,
            &format!(r#""timestamp_ns":{}"#, seconds * 1_000_000_000),
        )
    };

    let granting = format!(
        "{}\n{}\n{}\n",
        at(GRANT_1, 10),
        at(GRANT_2, 30),
        r#"{"timestamp_ns":60000000000,"event":"eOther","payload":1}"#
    );
    let releasing = at(RELEASE_1, 20);
    let slow = TcpStream::connect(addr).unwrap();
    let client = thread::spawn(move || {
        let mut fast = TcpStream::connect(addr).unwrap();
        fast.write_all(granting.as_bytes()).unwrap();
        // Far more than the window of 5 s has gone by in the fast log, but not in the slow one.
        thread::sleep(Duration::from_millis(200));
        let mut slow = slow;
        writeln!(slow, "{releasing}").unwrap();
    });
    let report = observe_tcp_listener_bound(
        listener,
        Some(2),
        || factory.instantiate(),
        &windowed(5_000_000_000),
    )
    .unwrap();
    client.join().unwrap();
    expect(&report, Pass, &[]);
    assert_eq!(report.events_processed, 4);
}
