//! Integration tests for `p-observe-io`: multi-file parallel & k-way ingestion, OTel JSON logs,
//! streaming `BufRead` (`--stdin`), live TCP listener (`127.0.0.1:0`), and `.pproj` compilation.

use std::io::{Cursor, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::thread;

use p_observe_io::{
    InputFormat, ObserveIoConfig, compile_p_project_to_factory, observe_jsonl_files,
    observe_p_project, observe_reader, observe_tcp_listener_bound,
};
use p_vm::ForeignRegistry;
use serde_json::json;

fn fixtures_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("Tst")
        .join("ObserveFixtures")
}

#[test]
fn otel_and_stdin_bufread_streaming_against_compiled_p_spec() {
    let p_spec = fixtures_root()
        .join("spec")
        .join("pSpecs")
        .join("test_case_4.p");
    let factory = compile_p_project_to_factory(
        None,
        &[p_spec],
        &["IncreasingInts".to_string()],
        Arc::new(ForeignRegistry::new()),
    )
    .expect("compile test_case_4.p");

    // Stream mixed OTLP JSON Logs + canonical JSONL via `BufRead` (simulating `--stdin`).
    let otel_stream = [
        json!({
            "resourceLogs": [{
                "resource": { "attributes": [{ "key": "service.name", "value": { "stringValue": "svc-a" } }] },
                "scopeLogs": [{
                    "logRecords": [
                        {
                            "timeUnixNano": "1000",
                            "attributes": [
                                { "key": "p.event", "value": { "stringValue": "eNewIncreasingInt" } },
                                { "key": "p.key", "value": { "stringValue": "1" } },
                                { "key": "p.payload", "value": { "stringValue": "{\"timestamp\":1000,\"key\":1,\"value\":10}" } }
                            ]
                        },
                        {
                            "timeUnixNano": "2000",
                            "attributes": [
                                { "key": "p.event", "value": { "stringValue": "eNewIncreasingInt" } },
                                { "key": "p.key", "value": { "stringValue": "1" } },
                                { "key": "p.payload", "value": { "stringValue": "{\"timestamp\":2000,\"key\":1,\"value\":25}" } }
                            ]
                        }
                    ]
                }]
            }]
        })
        .to_string(),
        json!({
            "timestamp_ns": 3000,
            "key": "1",
            "event": "eNewIncreasingInt",
            "payload": { "timestamp": 3000, "key": 1, "value": 20 }
        })
        .to_string(),
    ]
    .join("\n");

    let cfg = ObserveIoConfig {
        workers: 2,
        format: InputFormat::Auto,
        ..ObserveIoConfig::default()
    };

    let report = observe_reader(
        Cursor::new(otel_stream.as_bytes()),
        || factory.instantiate(),
        &cfg,
    )
    .expect("observe_reader failed");

    assert!(!report.ok);
    assert_eq!(report.events_processed, 3);
    assert_eq!(report.errors.len(), 1);
    assert_eq!(report.errors[0].partition.as_deref(), Some("1"));
    assert!(
        report.errors[0]
            .message
            .contains("Validation failed for key 1")
    );
    assert!(
        report.errors[0]
            .message
            .contains("newValue: 20, highestValue: 25")
    );
}

#[test]
fn live_tcp_listener_ingests_jsonl_from_multiple_clients() {
    let lock_pproj = fixtures_root()
        .join("examples")
        .join("LockServerPObserve")
        .join("LockServerPObserve.pproj");
    let factory = compile_p_project_to_factory(
        Some(&lock_pproj),
        &[],
        &["MutualExclusion".to_string()],
        Arc::new(ForeignRegistry::new()),
    )
    .expect("compile LockServerPObserve.pproj");

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
    let addr = listener.local_addr().unwrap();

    // Spawn 2 concurrent client connections: client 1 is clean on lock 1, client 2 triggers a
    // mutual-exclusion bug on lock 2.
    let c1 = thread::spawn(move || {
        let mut s = TcpStream::connect(addr).unwrap();
        writeln!(
            s,
            "{}",
            json!({
                "timestamp_ns": 10,
                "key": "1",
                "event": "eLockResp",
                "payload": { "status": "LOCK_SUCCESS", "clientId": 1, "lockId": 1, "lockStatus": "LOCKED", "rId": 1 }
            })
        )
        .unwrap();
        writeln!(
            s,
            "{}",
            json!({
                "timestamp_ns": 20,
                "key": "1",
                "event": "eReleaseResp",
                "payload": { "status": "RELEASE_SUCCESS", "clientId": 1, "lockId": 1, "lockStatus": "FREE", "rId": 2 }
            })
        )
        .unwrap();
    });

    let c2 = thread::spawn(move || {
        let mut s = TcpStream::connect(addr).unwrap();
        writeln!(
            s,
            "{}",
            json!({
                "timestamp_ns": 15,
                "key": "2",
                "event": "eLockResp",
                "payload": { "status": "LOCK_SUCCESS", "clientId": 2, "lockId": 2, "lockStatus": "LOCKED", "rId": 3 }
            })
        )
        .unwrap();
        writeln!(
            s,
            "{}",
            json!({
                "timestamp_ns": 25,
                "key": "2",
                "event": "eLockResp",
                "payload": { "status": "LOCK_SUCCESS", "clientId": 3, "lockId": 2, "lockStatus": "LOCKED", "rId": 4 }
            })
        )
        .unwrap();
    });

    let cfg = ObserveIoConfig {
        workers: 2,
        sort_unsorted: true,
        format: InputFormat::Jsonl,
        ..ObserveIoConfig::default()
    };

    let report = observe_tcp_listener_bound(listener, Some(2), || factory.instantiate(), &cfg)
        .expect("TCP observation failed");
    c1.join().unwrap();
    c2.join().unwrap();

    assert!(!report.ok);
    assert_eq!(report.events_processed, 4);
    assert_eq!(report.partitions, 2);
    assert_eq!(report.errors.len(), 1);
    assert_eq!(report.errors[0].partition.as_deref(), Some("2"));
    assert!(report.errors[0].message.contains("already acquired"));
}

#[test]
fn multi_file_kway_merge_and_parallel_unsorted_file_ingestion() {
    let tmp_dir = std::env::temp_dir().join(format!("p-observe-io-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).unwrap();

    let f1 = tmp_dir.join("part1.jsonl");
    let f2 = tmp_dir.join("part2.jsonl");

    // Sorted multi-file split across timestamps for alternating ints (0, 1, 0, 1).
    std::fs::write(
        &f1,
        format!(
            "{}\n{}\n",
            json!({"timestamp_ns": 10, "key": "7", "event": "eNewAlternatingInt", "payload": {"timestamp": 10, "key": 7, "value": 0}}),
            json!({"timestamp_ns": 30, "key": "7", "event": "eNewAlternatingInt", "payload": {"timestamp": 30, "key": 7, "value": 0}}),
        ),
    )
    .unwrap();
    std::fs::write(
        &f2,
        format!(
            "{}\n{}\n",
            json!({"timestamp_ns": 20, "key": "7", "event": "eNewAlternatingInt", "payload": {"timestamp": 20, "key": 7, "value": 1}}),
            json!({"timestamp_ns": 40, "key": "7", "event": "eNewAlternatingInt", "payload": {"timestamp": 40, "key": 7, "value": 1}}),
        ),
    )
    .unwrap();

    let p_spec = fixtures_root()
        .join("spec")
        .join("pSpecs")
        .join("test_case_5.p");

    // 1. Sorted k-way merge path via `observe_p_project`.
    let sorted_cfg = ObserveIoConfig {
        workers: 2,
        sort_unsorted: false,
        format: InputFormat::Jsonl,
        monitor_names: vec!["AlternatingInts".to_string()],
        ..ObserveIoConfig::default()
    };
    let report = observe_p_project(
        None,
        std::slice::from_ref(&p_spec),
        &[f1.clone(), f2.clone()],
        &sorted_cfg,
    )
    .expect("observe_p_project failed");
    assert!(report.ok, "sorted k-way merge should pass: {report:?}");
    assert_eq!(report.events_processed, 4);

    // 2. Unsorted parallel file-reader path.
    let factory = compile_p_project_to_factory(
        None,
        &[p_spec],
        &["AlternatingInts".to_string()],
        Arc::new(ForeignRegistry::new()),
    )
    .unwrap();
    let unsorted_cfg = ObserveIoConfig {
        workers: 2,
        sort_unsorted: true,
        format: InputFormat::Jsonl,
        ..ObserveIoConfig::default()
    };
    let unsorted_report = observe_jsonl_files(
        &[f2.clone(), f1.clone()],
        || factory.instantiate(),
        &unsorted_cfg,
    )
    .expect("parallel unsorted file ingestion failed");
    assert!(unsorted_report.ok);
    assert_eq!(unsorted_report.events_processed, 4);

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn tcp_fail_fast_terminates_promptly_with_unbounded_connections() {
    // Regression test for P1-6: `observe_tcp_listener_bound` with `max_connections: None`
    // and `fail_fast: true` MUST exit promptly once a violation occurs rather than hanging
    // forever in blocking `TcpListener::accept()`.
    use std::io::Write;
    use std::net::{TcpListener, TcpStream};
    use std::time::{Duration, Instant};

    let p_spec = fixtures_root()
        .join("spec")
        .join("pSpecs")
        .join("test_case_5.p");
    let factory = compile_p_project_to_factory(
        None,
        &[p_spec],
        &["AlternatingInts".to_string()],
        Arc::new(ForeignRegistry::new()),
    )
    .expect("compile test_case_5.p");

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
    let addr = listener.local_addr().expect("local_addr");

    let cfg = ObserveIoConfig {
        workers: 2,
        fail_fast: true,
        format: InputFormat::Jsonl,
        ..ObserveIoConfig::default()
    };

    let start = Instant::now();
    let client = std::thread::spawn(move || {
        let mut stream = TcpStream::connect(addr).expect("connect to observer");
        // Two consecutive `value: 0` events violate `AlternatingInts`!
        let e1 = json!({"timestamp_ns": 1, "key": "k1", "event": "eNewAlternatingInt", "payload": {"timestamp": 1, "key": 1, "value": 0}});
        let e2 = json!({"timestamp_ns": 2, "key": "k1", "event": "eNewAlternatingInt", "payload": {"timestamp": 2, "key": 1, "value": 0}});
        writeln!(stream, "{e1}").unwrap();
        writeln!(stream, "{e2}").unwrap();
        stream.flush().unwrap();
        // Deliberately keep connection open briefly to verify fail-fast exits without waiting for EOF!
        std::thread::sleep(Duration::from_millis(150));
    });

    let report = observe_tcp_listener_bound(listener, None, || factory.instantiate(), &cfg)
        .expect("observe_tcp_listener_bound failed");
    let elapsed = start.elapsed();
    client.join().expect("client thread panicked");

    assert!(
        !report.ok && !report.errors.is_empty(),
        "expected AlternatingInts violation, got {report:?}"
    );
    assert!(
        elapsed < Duration::from_secs(3),
        "TCP --fail-fast must exit promptly without blocking on accept(), took {elapsed:?}"
    );
}

#[test]
fn tcp_split_frame_across_read_timeout_reassembles_without_corruption() {
    // Regression test for CRIT-12: sending half a JSONL line, pausing 70ms (> 50ms socket read
    // timeout), then sending the rest MUST reassemble the exact line without losing bytes.
    use std::time::Duration;

    let p_spec = fixtures_root()
        .join("spec")
        .join("pSpecs")
        .join("test_case_5.p");
    let factory = compile_p_project_to_factory(
        None,
        &[p_spec],
        &["AlternatingInts".to_string()],
        Arc::new(ForeignRegistry::new()),
    )
    .expect("compile test_case_5.p");

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
    let addr = listener.local_addr().unwrap();

    let line1 = format!(
        "{}\n",
        json!({"timestamp_ns": 10, "key": "split-k", "event": "eNewAlternatingInt", "payload": {"timestamp": 10, "key": 1, "value": 0}})
    );
    let line2 = format!(
        "{}\n",
        json!({"timestamp_ns": 20, "key": "split-k", "event": "eNewAlternatingInt", "payload": {"timestamp": 20, "key": 1, "value": 1}})
    );

    let client = thread::spawn(move || {
        let mut s = TcpStream::connect(addr).unwrap();
        let mid = line1.len() / 2;
        s.write_all(&line1.as_bytes()[..mid]).unwrap();
        s.flush().unwrap();
        // Exceed the 50ms TCP read timeout!
        thread::sleep(Duration::from_millis(75));
        s.write_all(&line1.as_bytes()[mid..]).unwrap();
        s.write_all(line2.as_bytes()).unwrap();
        s.flush().unwrap();
    });

    let cfg = ObserveIoConfig {
        workers: 2,
        format: InputFormat::Jsonl,
        ..ObserveIoConfig::default()
    };

    let report = observe_tcp_listener_bound(listener, Some(1), || factory.instantiate(), &cfg)
        .expect("split-frame TCP stream must parse cleanly without corruption");
    client.join().unwrap();

    assert!(report.ok, "expected valid alternating stream: {report:?}");
    assert_eq!(report.events_processed, 2);
}

#[test]
fn oversized_line_is_rejected_on_reader_and_tcp() {
    // Regression test for CRIT-13: lines exceeding `max_line_bytes` (even without a newline)
    // must be rejected cleanly with an error rather than allocating unbounded memory.
    let p_spec = fixtures_root()
        .join("spec")
        .join("pSpecs")
        .join("test_case_5.p");
    let factory = compile_p_project_to_factory(
        None,
        &[p_spec],
        &["AlternatingInts".to_string()],
        Arc::new(ForeignRegistry::new()),
    )
    .expect("compile test_case_5.p");

    let cfg = ObserveIoConfig {
        workers: 1,
        format: InputFormat::Jsonl,
        max_line_bytes: 64,
        ..ObserveIoConfig::default()
    };

    // 1. Reader adapter rejects oversized line (no newline DoS payload).
    let oversized = "x".repeat(256);
    let err = observe_reader(
        Cursor::new(oversized.as_bytes()),
        || factory.instantiate(),
        &cfg,
    )
    .expect_err("oversized reader line must be rejected");
    assert!(
        err.contains("exceeds maximum allowed size"),
        "unexpected error: {err}"
    );

    // 2. TCP adapter rejects oversized line cleanly as well.
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
    let addr = listener.local_addr().unwrap();
    let client = thread::spawn(move || {
        let mut s = TcpStream::connect(addr).unwrap();
        let _ = s.write_all(oversized.as_bytes());
        let _ = s.flush();
    });
    let tcp_err = observe_tcp_listener_bound(listener, Some(1), || factory.instantiate(), &cfg)
        .expect_err("oversized TCP line must be rejected");
    client.join().unwrap();
    assert!(
        tcp_err.contains("exceeds maximum allowed size"),
        "unexpected TCP error: {tcp_err}"
    );
}

#[test]
fn multi_file_windowed_ingestion_paces_files_by_timestamp() {
    // Regression test for HIGH-9: two files with interleaved timestamps spanning 1..=400 and
    // local per-file jitter <= 10 (window_ns = 20) MUST be paced together so neither file
    // outruns the other's reorder window.
    let tmp_dir =
        std::env::temp_dir().join(format!("p-observe-io-windowed-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).unwrap();

    let f1 = tmp_dir.join("evens.jsonl");
    let f2 = tmp_dir.join("odds.jsonl");

    // Generate 100 alternating pairs (200 events):
    // f1 has value=0 at timestamps 2, 12, 22, ..., with adjacent pairs swapped by +/-4 (< window 20)
    // f2 has value=1 at timestamps 6, 16, 26, ...
    // Global sorted timestamp order alternates 0, 1, 0, 1, ... strictly!
    let mut s1 = String::new();
    let mut s2 = String::new();
    for pair in 0..100u64 {
        let base = pair * 10;
        let t0 = base + 2;
        let t1 = base + 6;
        s1.push_str(&format!(
            "{}\n",
            json!({"timestamp_ns": t0, "key": "7", "event": "eNewAlternatingInt", "payload": {"timestamp": t0, "key": 7, "value": 0}})
        ));
        s2.push_str(&format!(
            "{}\n",
            json!({"timestamp_ns": t1, "key": "7", "event": "eNewAlternatingInt", "payload": {"timestamp": t1, "key": 7, "value": 1}})
        ));
    }
    std::fs::write(&f1, s1).unwrap();
    std::fs::write(&f2, s2).unwrap();

    let p_spec = fixtures_root()
        .join("spec")
        .join("pSpecs")
        .join("test_case_5.p");
    let factory = compile_p_project_to_factory(
        None,
        &[p_spec],
        &["AlternatingInts".to_string()],
        Arc::new(ForeignRegistry::new()),
    )
    .unwrap();

    let cfg = ObserveIoConfig {
        workers: 2,
        window_ns: Some(20),
        sort_unsorted: false,
        format: InputFormat::Jsonl,
        ..ObserveIoConfig::default()
    };

    let report = observe_jsonl_files(&[f1, f2], || factory.instantiate(), &cfg)
        .expect("windowed multi-file observation failed");
    assert!(
        report.ok,
        "timestamp-paced multi-file windowed ingestion must preserve alternating order: {report:?}"
    );
    assert_eq!(report.events_processed, 200);

    let _ = std::fs::remove_dir_all(&tmp_dir);
}
