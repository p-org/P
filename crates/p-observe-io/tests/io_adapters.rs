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
