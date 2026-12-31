//! Logs with problems, and a function that monitors them with any kind of monitors.
//!
//! `observe_vm_vs_compiled.rs` uses this file as a module and also copies it into the crate that it
//! builds with the compiled monitors, so both sides run the same code on the same logs.

use std::fmt::Write as _;
use std::sync::Arc;

use p_observe_core::{
    Input, LogEvent, LogItem, Monitor, ObserveEngineConfig, ObserveReport, ParallelObserveEngine,
    RecordError, UnreadableLine, WireFormat, parse_line,
};

/// Name, log, and what the VM must say about it with the default configuration.
pub const CASES: &[(&str, &str, &str)] = &[
    (
        "clean",
        r#"{"timestamp_ns":1,"event":"eGrant","payload":{"client":1,"lock":7}}
{"timestamp_ns":2,"event":"eRelease","payload":{"client":1,"lock":7}}
{"timestamp_ns":3,"event":"eGrant","payload":{"client":2,"lock":7}}"#,
        "pass",
    ),
    (
        "violation",
        r#"{"timestamp_ns":1,"event":"eGrant","payload":{"client":1,"lock":7}}
{"timestamp_ns":2,"event":"eGrant","payload":{"client":2,"lock":7}}"#,
        "violation",
    ),
    ("empty", "", "inconclusive"),
    (
        "nothing_observed",
        r#"{"timestamp_ns":1,"event":"eOther","payload":3}"#,
        "inconclusive",
    ),
    (
        "unknown_event_then_violation",
        r#"{"timestamp_ns":1,"event":"eGrant","payload":{"client":1,"lock":7}}
{"timestamp_ns":2,"event":"eReleese","payload":{"client":1,"lock":7}}
{"timestamp_ns":3,"event":"eGrant","payload":{"client":2,"lock":7}}"#,
        "inconclusive",
    ),
    (
        "missing_field",
        r#"{"timestamp_ns":1,"event":"eGrant","payload":{"client":1,"lokc":7}}"#,
        "inconclusive",
    ),
    (
        "missing_payload",
        r#"{"timestamp_ns":1,"event":"eGrant"}"#,
        "inconclusive",
    ),
    (
        "bad_type",
        r#"{"timestamp_ns":1,"event":"eGrant","payload":{"client":"one","lock":7}}"#,
        "inconclusive",
    ),
    (
        "bad_type_nobody_observes",
        r#"{"timestamp_ns":1,"event":"eGrant","payload":{"client":1,"lock":7}}
{"timestamp_ns":2,"event":"eOther","payload":"three"}"#,
        "inconclusive",
    ),
    (
        "payload_on_an_event_without_one",
        r#"{"timestamp_ns":1,"event":"eTick","payload":{"n":1}}"#,
        "inconclusive",
    ),
    (
        "null_string",
        r#"{"timestamp_ns":1,"event":"eValue","payload":{"name":null,"color":"RED","extra":null}}"#,
        "inconclusive",
    ),
    (
        "null_enum",
        r#"{"timestamp_ns":1,"event":"eValue","payload":{"name":"a","color":null,"extra":null}}"#,
        "inconclusive",
    ),
    (
        "unknown_enum_element",
        r#"{"timestamp_ns":1,"event":"eValue","payload":{"name":"a","color":"Red","extra":null}}"#,
        "inconclusive",
    ),
    (
        "missing_any",
        r#"{"timestamp_ns":1,"event":"eValue","payload":{"name":"a","color":"RED"}}"#,
        "inconclusive",
    ),
    (
        "null_any_and_enum_by_value",
        r#"{"timestamp_ns":1,"event":"eValue","payload":{"name":"a","color":1,"extra":null}}"#,
        "pass",
    ),
    (
        "event_as_value",
        r#"{"timestamp_ns":1,"event":"eAbout","payload":"eGrant"}
{"timestamp_ns":2,"event":"eAbout","payload":"eTick"}"#,
        "violation",
    ),
    (
        "event_as_number",
        r#"{"timestamp_ns":1,"event":"eAbout","payload":2}"#,
        "inconclusive",
    ),
    (
        "map_key_twice",
        r#"{"timestamp_ns":1,"event":"eScores","payload":[[1,10],[1,20]]}"#,
        "inconclusive",
    ),
    (
        "map_of_machines",
        r#"{"timestamp_ns":1,"event":"eScores","payload":{"1":10,"alice":20,"01":30}}"#,
        "pass",
    ),
    // 2147483649 and 5803779529149266183 are what the two engines once turned "alice" into.
    (
        "machine_name_and_large_number",
        r#"{"timestamp_ns":1,"event":"eSeen","payload":"alice"}
{"timestamp_ns":2,"event":"eSeen","payload":2147483649}
{"timestamp_ns":3,"event":"eSeen","payload":2147483657}
{"timestamp_ns":4,"event":"eSeen","payload":5803779529149266183}
{"timestamp_ns":5,"event":"eSeen","payload":15027151566004041991}
{"timestamp_ns":6,"event":"eSeen","payload":0}
{"timestamp_ns":7,"event":"eSeen","payload":null}
{"timestamp_ns":8,"event":"eSeen","payload":"02"}
{"timestamp_ns":9,"event":"eSeen","payload":2}"#,
        "pass",
    ),
    (
        "machine_number_as_string",
        r#"{"timestamp_ns":1,"event":"eSeen","payload":18446744073709551615}
{"timestamp_ns":2,"event":"eSeen","payload":"18446744073709551615"}"#,
        "violation",
    ),
    (
        "negative_machine",
        r#"{"timestamp_ns":1,"event":"eSeen","payload":-1}"#,
        "inconclusive",
    ),
    (
        "cut_off",
        r#"{"timestamp_ns":1,"event":"eGrant","payload":{"client":1,"lock":7}}
{"timestamp_ns":2,"event":"eRel"#,
        "inconclusive",
    ),
    (
        "violation_before_garbage",
        r#"{"timestamp_ns":1,"event":"eGrant","payload":{"client":1,"lock":7}}
{"timestamp_ns":2,"event":"eGrant","payload":{"client":2,"lock":7}}
garbage
"#,
        "violation",
    ),
    (
        "violation_after_garbage",
        r#"{"timestamp_ns":1,"event":"eGrant","payload":{"client":1,"lock":7}}
garbage
{"timestamp_ns":2,"event":"eGrant","payload":{"client":2,"lock":7}}"#,
        "inconclusive",
    ),
    (
        "delivered_twice",
        r#"{"timestamp_ns":1,"seq":0,"source":"a","event":"eGrant","payload":{"client":1,"lock":7}}
{"timestamp_ns":1,"seq":0,"source":"a","event":"eGrant","payload":{"client":1,"lock":7}}"#,
        "pass",
    ),
    (
        "perhaps_delivered_twice",
        r#"{"timestamp_ns":1,"event":"eGrant","payload":{"client":1,"lock":7}}
{"timestamp_ns":1,"event":"eGrant","payload":{"client":1,"lock":7}}"#,
        "inconclusive",
    ),
    (
        "same_time_on_two_hosts",
        r#"{"timestamp_ns":1,"seq":0,"source":"a","event":"eGrant","payload":{"client":1,"lock":7}}
{"timestamp_ns":2,"seq":0,"source":"b","event":"eGrant","payload":{"client":2,"lock":7}}
{"timestamp_ns":2,"seq":1,"source":"a","event":"eRelease","payload":{"client":1,"lock":7}}"#,
        "inconclusive",
    ),
    (
        "not_sorted",
        r#"{"timestamp_ns":5,"event":"eRelease","payload":{"client":1,"lock":7}}
{"timestamp_ns":1,"event":"eGrant","payload":{"client":1,"lock":7}}"#,
        "inconclusive",
    ),
    (
        "wrong_key",
        r#"{"timestamp_ns":1,"key":"client 1","event":"eGrant","payload":{"client":1,"lock":7}}
{"timestamp_ns":2,"key":"client 2","event":"eGrant","payload":{"client":2,"lock":7}}"#,
        "inconclusive",
    ),
    (
        "missing_key",
        r#"{"timestamp_ns":1,"key":"7","event":"eGrant","payload":{"client":1,"lock":7}}
{"timestamp_ns":2,"event":"eGrant","payload":{"client":2,"lock":7}}"#,
        "inconclusive",
    ),
    (
        "right_key",
        r#"{"timestamp_ns":1,"key":"7","event":"eGrant","payload":{"client":1,"lock":7}}
{"timestamp_ns":2,"key":"8","event":"eGrant","payload":{"client":1,"lock":8}}
{"timestamp_ns":3,"key":"8","event":"eGrant","payload":{"client":2,"lock":8}}"#,
        "violation",
    ),
    (
        "hot_at_end",
        r#"{"timestamp_ns":1,"event":"eAsk"}"#,
        "inconclusive",
    ),
];

/// Payloads that are tried on every one of [`TYPED_EVENTS`], separated by semicolons.
const PAYLOADS: &str = r#"
null; true; "true"; 0; -0; 1; -1; 7; 1.0; 1.5; 1e3; 1e400; 2147483648; 9223372036854775807;
9223372036854775808; 18446744073709551615; 18446744073709551616; ""; " "; "1"; " 1"; "01";
"+1"; "1.5"; "NaN"; "RED"; "red"; "BLUE"; "null"; "halt"; "eTick"; "nope"; []; [1]; [1,1];
[1,2]; [1,"a"]; [null]; [[1,2]]; [[1,2],[1,3]]; [[1,2,3]]; [{"key":1,"value":2}]; [{"key":1}];
[[[1,2],3]]; {}; {"1":2}; {"01":2}; {" 1":2}; {"1":null}; {"a":1}; {"true":1}; {"RED":1};
{"0":1,"RED":1}; {"eTick":1}; {"1.5":1}; {"0":1,"1":2}; {"a":1,"b":"x"}; {"a":1,"b":"x","c":2};
{"a":1,"b":null}; {"event":"eTick"}
"#;

/// Events that cover the payload types, the built-in `null` and `halt`, and an undeclared name.
const TYPED_EVENTS: &str = "
eTick eOther eAbout eScores eSeen tBool tFloat tString eColor tAny tSeq tSet tTuple tNamed
tStringMap tBoolMap tColorMap tFloatMap tEventMap tTupleMap tForeign tSeqOfAny null halt eNope
";

/// Says for every type which payloads the monitors understand.
pub fn understood(factory: impl Fn() -> Vec<Box<dyn Monitor>>) -> String {
    let mut out = String::new();
    let mut monitor = factory().remove(0);
    for event in TYPED_EVENTS.split_whitespace() {
        for payload in PAYLOADS.split(';').map(str::trim) {
            let line = format!(r#"{{"event":"{event}","payload":{payload}}}"#);
            let result = match parse_line(&line, WireFormat::Jsonl) {
                Ok(parsed) => match monitor.check_record(&parsed.events[0]) {
                    Ok(()) => "understood",
                    Err(RecordError::BadPayload(_)) => "bad payload",
                    Err(RecordError::UnknownEvent) => "unknown event",
                },
                Err(_) => "not JSON",
            };
            let _ = writeln!(out, "{event} {payload}: {result}");
        }
    }
    out
}

fn read(log: &str) -> Vec<LogItem> {
    let input = Arc::new(Input {
        id: 0,
        name: "log".to_string(),
    });
    let mut items = Vec::new();
    for (i, line) in log.split_inclusive('\n').enumerate() {
        let input = Arc::clone(&input);
        match parse_line(line, WireFormat::Auto) {
            Ok(parsed) => items.extend(
                parsed
                    .events
                    .into_iter()
                    .map(|r| LogItem::Event(LogEvent::new(r, Arc::clone(&input), i + 1))),
            ),
            Err(e) => {
                let truncated = !line.ends_with('\n');
                let line = UnreadableLine::new(input, i + 1, e, truncated);
                items.push(LogItem::Unreadable(line));
            }
        }
    }
    items
}

/// Everything about a report except the wording of messages, which differs between the two kinds.
fn summary(report: &ObserveReport) -> String {
    let mut out = format!(
        "{:?} events={} dropped={} partitions={}",
        report.verdict, report.events_processed, report.duplicates_dropped, report.partitions
    );
    for (kind, list) in [
        ("error", &report.errors),
        ("unconfirmed", &report.unconfirmed),
    ] {
        for e in list {
            let _ = write!(
                out,
                " {kind}=({} {} {} {} {:?})",
                e.monitor, e.state, e.event, e.event_index, e.partition
            );
        }
    }
    for p in &report.problems {
        let _ = write!(
            out,
            " problem=({:?} x{} {:?} {:?})",
            p.kind, p.count, p.monitor, p.event_index
        );
    }
    let _ = write!(out, " verdicts={:?}", report.verdicts);
    out
}

/// Monitors every case in every configuration, one line each: case, configuration, verdict, rest.
pub fn run<F>(factory: F) -> String
where
    F: Fn() -> Vec<Box<dyn Monitor>> + Send + Sync,
{
    let mut out = String::new();
    for (name, log, _) in CASES {
        for (config_name, config) in [
            ("default", ObserveEngineConfig::default()),
            ("per-key", ObserveEngineConfig::default().with_per_key(true)),
            ("sort", ObserveEngineConfig::default().with_sort_all(true)),
            (
                "4-workers",
                ObserveEngineConfig::default()
                    .with_workers(4)
                    .with_batch_size(1),
            ),
        ] {
            let engine = ParallelObserveEngine::new(&factory, config);
            let report = engine.observe_iter(read(log));
            let _ = writeln!(out, "{name} [{config_name}]: {}", summary(&report));
        }
    }
    out
}
