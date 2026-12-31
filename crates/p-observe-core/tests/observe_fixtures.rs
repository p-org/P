//! Full 279-fixture regression suite for `Tst/ObserveFixtures/` (test_case 2..7 + LockServerPObserve).
//!
//! Test-only parsers (`TestCase2Parser` .. `TestCase7Parser`) live strictly under `tests/`
//! so production `p-observe-core` stays 100% generic and protocol-agnostic.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use p_ir::LowerOptions;
use p_observe_core::{
    EventRecord, KWayMerger, ObserveEngineConfig, ParallelObserveEngine, VmMonitorFactory,
};
use p_project::{LoadOptions, ProjectFs, load_project};
use p_span::SourceMap;
use p_vm::ForeignRegistry;
use serde_json::json;

struct TestFs;

impl ProjectFs for TestFs {
    fn read_to_string(&self, path: &str) -> Result<String, String> {
        fs::read_to_string(path).map_err(|e| e.to_string())
    }
    fn exists(&self, path: &str) -> bool {
        Path::new(path).exists()
    }
    fn is_dir(&self, path: &str) -> bool {
        Path::new(path).is_dir()
    }
    fn read_dir(&self, dir: &str) -> Result<Vec<String>, String> {
        let mut out = Vec::new();
        for entry in fs::read_dir(dir).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            out.push(entry.path().to_string_lossy().into_owned());
        }
        out.sort();
        Ok(out)
    }
    fn canonicalize(&self, path: &str) -> Result<String, String> {
        fs::canonicalize(path)
            .map(|p| p.to_string_lossy().into_owned())
            .map_err(|e| e.to_string())
    }
}

fn fixtures_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("Tst")
        .join("ObserveFixtures")
}

fn compile_pproj_to_code(pproj_path: &Path) -> Arc<p_vm::code::Code> {
    let resolved = load_project(
        &TestFs,
        &pproj_path.to_string_lossy(),
        &LoadOptions {
            ignore_foreign_files: true,
        },
    )
    .unwrap_or_else(|e| panic!("failed to load {}: {e:?}", pproj_path.display()));

    let mut sm = SourceMap::new();
    let mut parsed_files = Vec::new();
    for pfile in &resolved.p_files {
        let src =
            fs::read_to_string(pfile).unwrap_or_else(|e| panic!("failed to read {pfile}: {e}"));
        let fid = sm.add_file(pfile.clone(), src.clone());
        let parsed = p_syntax::parse(fid, &src);
        assert!(
            parsed.errors.is_empty(),
            "syntax errors in {pfile}: {:?}",
            parsed.errors
        );
        parsed_files.push(parsed.file);
    }

    let (program, sema_diag) = p_sema::analyze(&sm, &parsed_files, false);
    assert!(
        !sema_diag.has_errors(),
        "sema errors in {}: {:?}",
        pproj_path.display(),
        sema_diag.diagnostics
    );

    let (core, ir_diag) = p_ir::lower(
        &program,
        &LowerOptions {
            inline_machine_helpers: false,
            continue_on_error: false,
        },
    );
    assert!(
        !ir_diag.has_errors(),
        "IR lowering errors in {}: {:?}",
        pproj_path.display(),
        ir_diag.diagnostics
    );

    p_vm::compile::compile_program(&core)
        .unwrap_or_else(|e| panic!("p-vm compile failed for {}: {e:?}", pproj_path.display()))
}

// ---------------------------------------------------------------------------
// Howard Hinnant civil-to-days UTC timestamp parser matching Java SimpleDateFormat
// ---------------------------------------------------------------------------

fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = year - if month <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = month as u64;
    let d = day as u64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i64 - 719_468
}

/// Parses `"2024-02-02 17:26:14.979.13734669912916"` into `(epoch_ms, optional_nanotime_seq)`.
fn parse_java_log_timestamp(date_part: &str, time_part: &str) -> Option<(u64, Option<u64>)> {
    let mut d_it = date_part.split('-');
    let year: i64 = d_it.next()?.parse().ok()?;
    let month: u32 = d_it.next()?.parse().ok()?;
    let day: u32 = d_it.next()?.parse().ok()?;

    let mut t_dots = time_part.split('.');
    let hms = t_dots.next()?;
    let ms_str = t_dots.next()?;
    let nano_seq = t_dots.next().and_then(|s| s.parse::<u64>().ok());

    let mut hms_it = hms.split(':');
    let hour: i64 = hms_it.next()?.parse().ok()?;
    let min: i64 = hms_it.next()?.parse().ok()?;
    let sec: i64 = hms_it.next()?.parse().ok()?;
    let ms: i64 = ms_str.parse().ok()?;

    let days = days_from_civil(year, month, day);
    let epoch_ms = ((days * 86_400 + hour * 3_600 + min * 60 + sec) * 1_000 + ms) as u64;
    Some((epoch_ms, nano_seq))
}

fn java_round(val: f64) -> i64 {
    (val + 0.5).floor() as i64
}

// ---------------------------------------------------------------------------
// Test-only Rust ports of legacy Java `TestCase2Parser` .. `TestCase7Parser`
// ---------------------------------------------------------------------------

fn parse_test_case_2_line(line: &str) -> Vec<EventRecord> {
    let Some((ts_and_thread, log_info)) = line.split_once(" - : ") else {
        return Vec::new();
    };
    let mut ts_parts = ts_and_thread.split_whitespace();
    let (Some(date_s), Some(time_s)) = (ts_parts.next(), ts_parts.next()) else {
        return Vec::new();
    };
    let Some((time_ms, nano_seq)) = parse_java_log_timestamp(date_s, time_s) else {
        return Vec::new();
    };

    let mut message_type = "";
    let mut transaction_type = "";
    let mut result = "";
    let mut msg = "";
    let mut account_id: i64 = 0;
    let mut amount: i64 = 0;
    let mut r_id: i64 = 0;

    for part in log_info.split("; ") {
        let Some((k, v)) = part.split_once('=') else {
            return Vec::new();
        };
        match k {
            "MessageType" => message_type = v,
            "AccountID" => {
                if v != "null" {
                    account_id = v.parse().unwrap_or(0);
                }
            }
            "TransactionType" => transaction_type = v,
            "Amount" => {
                if v != "null" {
                    amount = java_round(v.parse::<f64>().unwrap_or(0.0));
                }
            }
            "TransactionID" => {
                if v != "null" {
                    r_id = v.parse().unwrap_or(0);
                }
            }
            "Result" => result = v,
            "Message" => msg = v,
            _ => {}
        }
    }

    if transaction_type == "WITHDRAW" {
        let status = match result {
            "SUCCESS" => Some("WITHDRAW_SUCCESS"),
            "FAIL" => Some("WITHDRAW_ERROR"),
            _ => None,
        };
        if message_type == "REQUEST" {
            return vec![EventRecord {
                timestamp_ns: Some(time_ms),
                seq: nano_seq,
                key: Some(account_id.to_string()),
                event: "eWithDrawReq".to_string(),
                payload: json!({
                    "accountId": account_id,
                    "amount": amount,
                    "rId": r_id
                }),
                source: None,
            }];
        } else if message_type == "RESPONSE" {
            return vec![EventRecord {
                timestamp_ns: Some(time_ms),
                seq: nano_seq,
                key: Some(account_id.to_string()),
                event: "eWithDrawResp".to_string(),
                payload: json!({
                    "status": status,
                    "accountId": account_id,
                    "balance": amount,
                    "rId": r_id
                }),
                source: None,
            }];
        }
        return Vec::new();
    }

    if transaction_type == "CREATE_ACCOUNT" && message_type == "RESPONSE" && result == "SUCCESS" {
        let mut bank: BTreeMap<i64, i64> = BTreeMap::new();
        for account in msg.split("], ") {
            let trimmed = account.replace(['[', ']'], "");
            let Some((k_s, v_s)) = trimmed.split_once(", ") else {
                continue;
            };
            let k: i64 = k_s.trim().parse().unwrap();
            let v: i64 = java_round(v_s.trim().parse::<f64>().unwrap());
            bank.insert(k, v);
        }
        let pairs: Vec<serde_json::Value> = bank.iter().map(|(&k, &v)| json!([k, v])).collect();
        let payload = serde_json::Value::Array(pairs);
        return bank
            .keys()
            .map(|&acct_key| EventRecord {
                timestamp_ns: Some(time_ms),
                seq: nano_seq,
                key: Some(acct_key.to_string()),
                event: "eSpec_BankBalanceIsAlwaysCorrect_Init".to_string(),
                payload: payload.clone(),
                source: None,
            })
            .collect();
    }

    Vec::new()
}

fn parse_test_case_3_line(line: &str) -> Vec<EventRecord> {
    let Some((ts_and_thread, log_info)) = line.split_once(" - : ") else {
        return Vec::new();
    };
    let mut ts_parts = ts_and_thread.split_whitespace();
    let (Some(date_s), Some(time_s)) = (ts_parts.next(), ts_parts.next()) else {
        return Vec::new();
    };
    let Some((time_ms, nano_seq)) = parse_java_log_timestamp(date_s, time_s) else {
        return Vec::new();
    };

    let mut kv: BTreeMap<&str, &str> = BTreeMap::new();
    for part in log_info.split(", ") {
        let Some((k, v)) = part.split_once('=') else {
            return Vec::new();
        };
        kv.insert(k, v);
    }

    let parse_long = |key: &str| -> i64 {
        match kv.get(key).copied().unwrap_or("null") {
            "null" => 0,
            s => s.parse().unwrap_or(0),
        }
    };

    let transaction_type = kv.get("TransactionType").copied().unwrap_or("");
    let message_type = kv.get("MessageType").copied().unwrap_or("");
    let client_id = parse_long("ClientID");
    let lock_id = parse_long("LockID");
    let r_id = parse_long("TransactionID");

    let (event_name, payload) = match message_type {
        "REQUEST" => match transaction_type {
            "LOCK" => (
                "eLockReq",
                json!({ "clientId": client_id, "lockId": lock_id, "rId": r_id }),
            ),
            "RELEASE" => (
                "eReleaseReq",
                json!({ "clientId": client_id, "lockId": lock_id, "rId": r_id }),
            ),
            _ => return Vec::new(),
        },
        "RESPONSE" => {
            let result = kv.get("Result").copied().unwrap_or("");
            // Some failed releases have no lock status. `tLockStatus` has no element for that, so
            // the parser has to pick one; the spec does not look at it.
            let lock_status = match kv.get("LockStatus").copied().unwrap_or("null") {
                "null" => "LOCKED",
                s => s,
            };
            match transaction_type {
                "LOCK" => {
                    let status = match result {
                        "SUCCESS" => serde_json::Value::String("LOCK_SUCCESS".to_string()),
                        "FAIL" => serde_json::Value::String("LOCK_ERROR".to_string()),
                        _ => serde_json::Value::Null,
                    };
                    (
                        "eLockResp",
                        json!({
                            "status": status,
                            "clientId": client_id,
                            "lockId": lock_id,
                            "lockStatus": lock_status,
                            "rId": r_id
                        }),
                    )
                }
                "RELEASE" => {
                    let status = match result {
                        "SUCCESS" => serde_json::Value::String("RELEASE_SUCCESS".to_string()),
                        "FAIL" => serde_json::Value::String("RELEASE_ERROR".to_string()),
                        _ => serde_json::Value::Null,
                    };
                    (
                        "eReleaseResp",
                        json!({
                            "status": status,
                            "clientId": client_id,
                            "lockId": lock_id,
                            "lockStatus": lock_status,
                            "rId": r_id
                        }),
                    )
                }
                _ => return Vec::new(),
            }
        }
        _ => return Vec::new(),
    };

    vec![EventRecord {
        timestamp_ns: Some(time_ms),
        seq: nano_seq,
        key: Some(lock_id.to_string()),
        event: event_name.to_string(),
        payload,
        source: None,
    }]
}

fn parse_test_case_4_line(line: &str) -> Vec<EventRecord> {
    let parts: Vec<&str> = line.split(',').collect();
    if parts.len() < 3 {
        return Vec::new();
    }
    let ts: u64 = parts[0].trim().parse().unwrap();
    let key: i64 = parts[1].trim().parse().unwrap();
    let val: i64 = parts[2].trim().parse().unwrap();
    vec![EventRecord {
        timestamp_ns: Some(ts),
        seq: None,
        key: Some(key.to_string()),
        event: "eNewIncreasingInt".to_string(),
        payload: json!({ "timestamp": ts as i64, "key": key, "value": val }),
        source: None,
    }]
}

fn parse_test_case_5_line(line: &str) -> Vec<EventRecord> {
    let parts: Vec<&str> = line.split(',').collect();
    if parts.len() < 3 {
        return Vec::new();
    }
    let ts: u64 = parts[0].trim().parse().unwrap();
    let key: i64 = parts[1].trim().parse().unwrap();
    let val: i64 = parts[2].trim().parse().unwrap();
    vec![EventRecord {
        timestamp_ns: Some(ts),
        seq: None,
        key: Some(key.to_string()),
        event: "eNewAlternatingInt".to_string(),
        payload: json!({ "timestamp": ts as i64, "key": key, "value": val }),
        source: None,
    }]
}

fn parse_test_case_6_line(line: &str) -> Vec<EventRecord> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let parts: Vec<&str> = trimmed.split(',').collect();
    if trimmed.starts_with("params") {
        let ts: u64 = parts[1].trim().parse().unwrap();
        let key: i64 = parts[2].trim().parse().unwrap();
        let node1: i64 = parts[3].trim().parse().unwrap();
        let node2: i64 = parts[4].trim().parse().unwrap();
        let total: i64 = parts[5].trim().parse().unwrap();
        vec![EventRecord {
            timestamp_ns: Some(ts),
            seq: None,
            key: Some(key.to_string()),
            event: "eConfigReceivedDualNodesBinary".to_string(),
            payload: json!({
                "timestamp": ts as i64,
                "key": key,
                "node1Count": node1,
                "node2Count": node2,
                "totalValues": total
            }),
            source: None,
        }]
    } else if trimmed.starts_with("finished") {
        let ts: u64 = parts[1].trim().parse().unwrap();
        let key: i64 = parts[2].trim().parse().unwrap();
        vec![EventRecord {
            timestamp_ns: Some(ts),
            seq: None,
            key: Some(key.to_string()),
            event: "eEntriesFinishedDualNodesBinary".to_string(),
            payload: json!({ "timestamp": ts as i64, "key": key }),
            source: None,
        }]
    } else {
        let ts: u64 = parts[0].trim().parse().unwrap();
        let key: i64 = parts[1].trim().parse().unwrap();
        let node: i64 = parts[2].trim().parse().unwrap();
        let value: i64 = parts[3].trim().parse().unwrap();
        vec![EventRecord {
            timestamp_ns: Some(ts),
            seq: None,
            key: Some(key.to_string()),
            event: "eNewLogEntryDualNodesBinary".to_string(),
            payload: json!({
                "timestamp": ts as i64,
                "key": key,
                "node": node,
                "value": value
            }),
            source: None,
        }]
    }
}

fn parse_test_case_7_line(line: &str) -> Vec<EventRecord> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let parts: Vec<&str> = trimmed.split(',').collect();
    if trimmed.to_ascii_lowercase().contains("finished") {
        let ts: u64 = parts[0].trim().parse().unwrap();
        let key: i64 = parts[1].trim().parse().unwrap();
        vec![EventRecord {
            timestamp_ns: Some(ts),
            seq: None,
            key: Some(key.to_string()),
            event: "eEntriesFinishedEventPairs".to_string(),
            payload: json!({ "timestamp": ts as i64, "key": key }),
            source: None,
        }]
    } else {
        let ts: u64 = parts[0].trim().parse().unwrap();
        let key: i64 = parts[1].trim().parse().unwrap();
        let event_num: i64 = parts[2].trim().parse().unwrap();
        let status = parts[3].trim();
        let event = if status == "start" {
            "eEventStartEventPairs"
        } else {
            "eEventEndEventPairs"
        };
        vec![EventRecord {
            timestamp_ns: Some(ts),
            seq: None,
            key: Some(key.to_string()),
            event: event.to_string(),
            payload: json!({
                "timestamp": ts as i64,
                "key": key,
                "eventNumber": event_num,
                "status": status
            }),
            source: None,
        }]
    }
}

fn parse_line_for_case(tc: u8, line: &str) -> Vec<EventRecord> {
    match tc {
        2 => parse_test_case_2_line(line),
        3 => parse_test_case_3_line(line),
        4 => parse_test_case_4_line(line),
        5 => parse_test_case_5_line(line),
        6 => parse_test_case_6_line(line),
        7 => parse_test_case_7_line(line),
        _ => panic!("unexpected test case {tc}"),
    }
}

fn read_params(root: &Path, tc: u8) -> (String, String) {
    let params_path = root
        .join("logs")
        .join("params")
        .join(format!("test_case_{tc}_params.txt"));
    let text = fs::read_to_string(&params_path).unwrap();
    let mut spec_name = String::new();
    let mut parser_name = String::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("--specName:") {
            spec_name = rest.trim().to_string();
        } else if let Some(rest) = line.strip_prefix("--parser:") {
            parser_name = rest.trim().to_string();
        }
    }
    assert!(!spec_name.is_empty());
    assert!(!parser_name.is_empty());
    (spec_name, parser_name)
}

/// Parses legacy Java `error-messages` lines into `(expected_ts, expected_assertion_body)` pairs.
fn parse_expected_errors(path: &Path) -> Vec<(u64, String)> {
    let text = fs::read_to_string(path).unwrap();
    let mut out = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let (ts_str, rest) = trimmed.split_once(": ").expect("expected 'ts: message'");
        let ts: u64 = ts_str.trim().parse().expect("expected numeric timestamp");
        let after_assert = rest
            .split_once("Assertion failure: ")
            .map(|(_, r)| r)
            .unwrap_or(rest);
        // Strip leading `pSpecs/test_case_X.p:line:col ` location prefix and trailing comma.
        let body = after_assert
            .split_once(' ')
            .map(|(_, b)| b)
            .unwrap_or(after_assert)
            .trim_end_matches(',')
            .trim()
            .to_string();
        out.push((ts, body));
    }
    out
}

/// Removes locale thousand-separator commas inside numbers (`99,677` -> `99677`) so legacy Java
/// `MessageFormat` error texts compare cleanly against P's canonical unformatted integers.
fn strip_number_commas(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    for (i, &b) in bytes.iter().enumerate() {
        if b == b','
            && i > 0
            && i + 1 < bytes.len()
            && bytes[i - 1].is_ascii_digit()
            && bytes[i + 1].is_ascii_digit()
        {
            continue;
        }
        out.push(b as char);
    }
    out
}

fn collect_log_entries(dir: &Path) -> Vec<PathBuf> {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    entries.sort();
    entries
}

fn run_fixture_entry(
    tc: u8,
    entry: &Path,
    factory: &VmMonitorFactory,
    workers: usize,
) -> (p_observe_core::ObserveReport, usize) {
    let name = entry.file_name().unwrap().to_string_lossy();
    let is_unsorted = name.contains("_unsorted");

    let files: Vec<PathBuf> = if entry.is_dir() {
        collect_log_entries(entry)
    } else {
        vec![entry.to_path_buf()]
    };
    let file_count = files.len();

    // The expected results are those of one monitor per key, as each account, lock or number
    // sequence has its own.
    let cfg = ObserveEngineConfig::default()
        .with_workers(workers)
        .with_sort_all(is_unsorted)
        .with_per_key(true);
    let engine = ParallelObserveEngine::new(|| factory.instantiate(), cfg);

    let report = if !is_unsorted && files.len() > 1 {
        let streams: Vec<_> = files
            .iter()
            .map(|f| {
                let text = fs::read_to_string(f).unwrap();
                let mut recs = Vec::new();
                for line in text.lines() {
                    if !line.trim().is_empty() {
                        recs.extend(parse_line_for_case(tc, line));
                    }
                }
                recs.into_iter()
            })
            .collect();
        engine.observe_iter(KWayMerger::new(streams))
    } else {
        let mut all_events = Vec::new();
        for f in &files {
            let text = fs::read_to_string(f).unwrap();
            for line in text.lines() {
                if !line.trim().is_empty() {
                    all_events.extend(parse_line_for_case(tc, line));
                }
            }
        }
        engine.observe_iter(all_events)
    };

    (report, file_count)
}

#[test]
fn all_279_observe_fixtures_pass_100_percent() {
    let root = fixtures_root();
    let code = compile_pproj_to_code(&root.join("spec").join("p_specs.pproj"));

    let mut accounted_files: BTreeSet<PathBuf> = BTreeSet::new();

    // Account for spec files (`p_specs.pproj` + `test_case_{2..7}.p`).
    accounted_files.insert(root.join("spec").join("p_specs.pproj"));
    for tc in 2..=7u8 {
        accounted_files.insert(
            root.join("spec")
                .join("pSpecs")
                .join(format!("test_case_{tc}.p")),
        );
        accounted_files.insert(
            root.join("logs")
                .join("params")
                .join(format!("test_case_{tc}_params.txt")),
        );
    }

    let mut happy_runs = 0usize;
    let mut happy_files = 0usize;
    let mut error_runs = 0usize;
    let mut error_files = 0usize;
    let mut total_events_verified = 0usize;

    for tc in 2..=7u8 {
        let (spec_name, _parser_name) = read_params(&root, tc);
        let factory = VmMonitorFactory::from_code(
            Arc::clone(&code),
            std::slice::from_ref(&spec_name),
            Arc::new(ForeignRegistry::new()),
        )
        .unwrap_or_else(|e| panic!("failed to create factory for {spec_name}: {e}"));

        // 1. Happy logs: every single case MUST pass with zero errors and exact event count.
        let happy_dir = root
            .join("logs")
            .join("unit-test-logs")
            .join("happy-logs")
            .join(format!("test_case_{tc}_logs"));
        for entry in collect_log_entries(&happy_dir) {
            if entry.is_dir() {
                for f in collect_log_entries(&entry) {
                    accounted_files.insert(f);
                }
            } else {
                accounted_files.insert(entry.clone());
            }

            let (report, fcount) = run_fixture_entry(tc, &entry, &factory, 4);
            assert!(
                report.ok && report.errors.is_empty(),
                "happy fixture {} failed unexpectedly: {:?} {:?}",
                entry.display(),
                report.errors,
                report.problems
            );
            assert!(
                report.events_processed > 0,
                "happy fixture {} processed 0 events",
                entry.display()
            );
            happy_runs += 1;
            happy_files += fcount;
            total_events_verified += report.events_processed;
        }

        // 2. Error logs: every single case MUST detect the exact violations in `error-messages/`.
        let error_dir = root
            .join("logs")
            .join("unit-test-logs")
            .join("error-logs")
            .join(format!("test_case_{tc}_logs"));
        let err_msg_dir = root
            .join("logs")
            .join("unit-test-logs")
            .join("error-messages")
            .join(format!("test_case_{tc}_logs"));

        for entry in collect_log_entries(&error_dir) {
            if entry.is_dir() {
                for f in collect_log_entries(&entry) {
                    accounted_files.insert(f);
                }
            } else {
                accounted_files.insert(entry.clone());
            }

            let entry_name = entry.file_name().unwrap().to_string_lossy();
            let stem = entry_name
                .trim_end_matches(".txt")
                .trim_end_matches("_sorted")
                .trim_end_matches("_unsorted");
            let expected_msg_path = err_msg_dir.join(format!("{stem}.txt"));
            assert!(
                expected_msg_path.exists(),
                "missing expected error message file {}",
                expected_msg_path.display()
            );
            accounted_files.insert(expected_msg_path.clone());

            let expected = parse_expected_errors(&expected_msg_path);
            let (report, fcount) = run_fixture_entry(tc, &entry, &factory, 4);

            assert!(
                !report.ok && !report.errors.is_empty(),
                "error fixture {} unexpectedly passed!",
                entry.display()
            );
            assert_eq!(
                report.errors.len(),
                expected.len(),
                "error count mismatch on {}:\nactual: {:?}\nexpected: {:?}",
                entry.display(),
                report.errors,
                expected
            );

            let expected_ts: BTreeSet<u64> = expected.iter().map(|(ts, _)| *ts).collect();
            let expected_msgs: BTreeSet<String> = expected
                .iter()
                .map(|(_, msg)| strip_number_commas(msg))
                .collect();

            for err in &report.errors {
                let ts = err.timestamp_ns.expect("error timestamp missing");
                assert!(
                    expected_ts.contains(&ts),
                    "unexpected error timestamp {ts} in {} (expected one of {expected_ts:?})",
                    entry.display()
                );
                // Java's `MessageFormat` strips single quotes (`'end'` -> `end`) and inserts
                // locale commas in numbers; normalize both for legacy fixture comparison.
                let normalized = err.message.trim().replace('\'', "");
                assert!(
                    expected_msgs.contains(&normalized),
                    "error message mismatch in {}:\n  actual:   {normalized:?}\n  expected: {expected_msgs:?}",
                    entry.display()
                );
            }

            error_runs += 1;
            error_files += fcount;
            total_events_verified += report.events_processed;
        }
    }

    // 3. Example project: `LockServerPObserve` compiles cleanly and monitors happy + buggy traces.
    let lock_dir = root.join("examples").join("LockServerPObserve");
    let lock_pproj = lock_dir.join("LockServerPObserve.pproj");
    let lock_spec = lock_dir.join("PSpec").join("LockServerCorrect.p");
    accounted_files.insert(lock_pproj.clone());
    accounted_files.insert(lock_spec);

    let lock_code = compile_pproj_to_code(&lock_pproj);
    let lock_factory =
        VmMonitorFactory::from_code(lock_code, &[], Arc::new(ForeignRegistry::new())).unwrap();
    assert_eq!(
        lock_factory.monitor_names(),
        vec![
            "MutualExclusion".to_string(),
            "ResponseOnlyOnRequest".to_string()
        ]
    );

    let engine = ParallelObserveEngine::new(
        || lock_factory.instantiate(),
        ObserveEngineConfig::default().with_workers(2),
    );
    let happy_lock_trace = vec![
        EventRecord {
            timestamp_ns: Some(1),
            seq: Some(1),
            key: Some("lock-1".to_string()),
            event: "eLockReq".to_string(),
            payload: json!({ "clientId": 10, "lockId": 1, "rId": 100 }),
            source: None,
        },
        EventRecord {
            timestamp_ns: Some(2),
            seq: Some(2),
            key: Some("lock-1".to_string()),
            event: "eLockResp".to_string(),
            payload: json!({
                "status": "LOCK_SUCCESS",
                "clientId": 10,
                "lockId": 1,
                "lockStatus": "LOCKED",
                "rId": 100
            }),
            source: None,
        },
        EventRecord {
            timestamp_ns: Some(3),
            seq: Some(3),
            key: Some("lock-1".to_string()),
            event: "eReleaseReq".to_string(),
            payload: json!({ "clientId": 10, "lockId": 1, "rId": 101 }),
            source: None,
        },
        EventRecord {
            timestamp_ns: Some(4),
            seq: Some(4),
            key: Some("lock-1".to_string()),
            event: "eReleaseResp".to_string(),
            payload: json!({
                "status": "RELEASE_SUCCESS",
                "clientId": 10,
                "lockId": 1,
                "lockStatus": "FREE",
                "rId": 101
            }),
            source: None,
        },
    ];
    let ok_lock_report = engine.observe_slice(&happy_lock_trace);
    assert!(
        ok_lock_report.ok,
        "LockServerPObserve happy trace failed: {ok_lock_report:?}"
    );

    // Double-grant lock bug violates MutualExclusion!
    let buggy_lock_trace = vec![
        happy_lock_trace[0].clone(),
        happy_lock_trace[1].clone(),
        EventRecord {
            timestamp_ns: Some(5),
            seq: Some(5),
            key: Some("lock-1".to_string()),
            event: "eLockReq".to_string(),
            payload: json!({ "clientId": 20, "lockId": 1, "rId": 102 }),
            source: None,
        },
        EventRecord {
            timestamp_ns: Some(6),
            seq: Some(6),
            key: Some("lock-1".to_string()),
            event: "eLockResp".to_string(),
            payload: json!({
                "status": "LOCK_SUCCESS",
                "clientId": 20,
                "lockId": 1,
                "lockStatus": "LOCKED",
                "rId": 102
            }),
            source: None,
        },
    ];
    let err_lock_report = engine.observe_slice(&buggy_lock_trace);
    assert!(!err_lock_report.ok);
    assert_eq!(err_lock_report.errors.len(), 1);
    assert_eq!(err_lock_report.errors[0].monitor, "MutualExclusion");
    assert!(
        err_lock_report.errors[0]
            .message
            .contains("already acquired")
    );

    // 4. Verify 100% file inventory coverage: 279/279 files under `Tst/ObserveFixtures/`.
    let mut disk_files = BTreeSet::new();
    fn walk(dir: &Path, acc: &mut BTreeSet<PathBuf>) {
        for entry in fs::read_dir(dir).unwrap() {
            let p = entry.unwrap().path();
            if p.is_dir() {
                walk(&p, acc);
            } else {
                acc.insert(p);
            }
        }
    }
    walk(&root, &mut disk_files);

    assert_eq!(
        disk_files.len(),
        279,
        "expected 279 files in Tst/ObserveFixtures"
    );
    assert_eq!(
        accounted_files,
        disk_files,
        "unaccounted fixture files: {:?}",
        disk_files.difference(&accounted_files).collect::<Vec<_>>()
    );
    assert_eq!(happy_runs, 48);
    assert_eq!(error_runs, 48);
    assert_eq!(happy_files, 120);
    assert_eq!(error_files, 120);
    assert!(total_events_verified > 100_000);
}
