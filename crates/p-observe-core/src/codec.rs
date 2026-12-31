//! Pure JSONL and OpenTelemetry (OTLP JSON) event record decoders.
//!
//! Zero OS I/O: operates strictly on in-memory `&str` lines and produces canonical
//! [`EventRecord`] values.

use serde_json::{Map, Value};

use crate::EventRecord;

/// Wire encoding expected when parsing line-delimited runtime event streams.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WireFormat {
    /// Canonical `EventRecord` JSONL (`{"event": "...", "payload": ..., ...}`).
    Jsonl,
    /// OpenTelemetry OTLP JSON log/span line (`resourceLogs`, `resourceSpans`, or flat OTel).
    Otel,
    /// Automatically detects OTel vs canonical JSONL per line.
    #[default]
    Auto,
}

/// What one line of a log holds.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ParsedLine {
    pub events: Vec<EventRecord>,
    /// Number of OpenTelemetry records that do not carry a P event.
    pub not_events: usize,
}

impl ParsedLine {
    fn push(&mut self, record: Option<EventRecord>) {
        match record {
            Some(event) => self.events.push(event),
            None => self.not_events += 1,
        }
    }
}

/// Parses a single canonical `EventRecord` JSONL line.
pub fn parse_jsonl_line(line: &str) -> Result<EventRecord, String> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return Err("empty JSONL line".to_string());
    }
    serde_json::from_str::<EventRecord>(trimmed)
        .map_err(|e| format!("failed to parse JSONL EventRecord: {e}"))
}

/// Parses a single line according to [`WireFormat`], returning zero or more [`EventRecord`]s.
///
/// Blank lines return `Ok(Vec::new())`.
pub fn parse_event_line(line: &str, format: WireFormat) -> Result<Vec<EventRecord>, String> {
    parse_line(line, format).map(|parsed| parsed.events)
}

/// Parses a single line according to [`WireFormat`]. A blank line holds nothing.
pub fn parse_line(line: &str, format: WireFormat) -> Result<ParsedLine, String> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return Ok(ParsedLine::default());
    }
    let canonical = match format {
        WireFormat::Otel => None,
        WireFormat::Jsonl | WireFormat::Auto => Some(parse_jsonl_line(trimmed)),
    };
    match canonical {
        Some(Ok(event)) => Ok(ParsedLine {
            events: vec![event],
            not_events: 0,
        }),
        Some(Err(e)) if format == WireFormat::Jsonl => Err(e),
        not_canonical => {
            let val: Value = serde_json::from_str(trimmed)
                .map_err(|e| format!("failed to parse JSON line: {e}"))?;
            match not_canonical {
                Some(Err(e)) if !looks_like_otel(&val) => Err(e),
                _ => extract_otel_value(&val),
            }
        }
    }
}

/// Parses an OpenTelemetry (OTLP JSON) log or span line into one or more [`EventRecord`]s.
///
/// Supports:
/// - Standard OTLP Logs JSON (`resourceLogs[].scopeLogs[].logRecords[]`)
/// - Standard OTLP Traces/Spans JSON (`resourceSpans[].scopeSpans[].spans[]` and span `events[]`)
/// - Flat OTel log/span objects carrying `p.event`, `p.payload`, `p.key`, `p.seq`, `p.source`,
///   and `timeUnixNano` / `startTimeUnixNano` (directly or under `attributes`).
///
/// A record without any `p.` attribute is not a P event and is skipped.
pub fn parse_otel_log_line(line: &str) -> Result<Vec<EventRecord>, String> {
    parse_event_line(line, WireFormat::Otel)
}

fn looks_like_otel(val: &Value) -> bool {
    let Some(obj) = val.as_object() else {
        return false;
    };
    obj.contains_key("resourceLogs")
        || obj.contains_key("resourceSpans")
        || obj.contains_key("scopeLogs")
        || obj.contains_key("scopeSpans")
        || obj.contains_key("logRecords")
        || obj.contains_key("spans")
        || obj.contains_key("p.event")
        || obj.contains_key("timeUnixNano")
        || obj.contains_key("startTimeUnixNano")
        || (obj.contains_key("attributes") && !obj.contains_key("event"))
}

fn require_array<'a>(
    obj: &'a Map<String, Value>,
    field: &str,
) -> Result<Option<&'a Vec<Value>>, String> {
    match obj.get(field) {
        None => Ok(None),
        Some(Value::Array(arr)) => Ok(Some(arr)),
        Some(other) => Err(format!(
            "invalid OTel envelope: '{field}' must be an array, found {other}"
        )),
    }
}

fn extract_scope_logs(
    scope_logs: &[Value],
    default_source: Option<&str>,
    out: &mut ParsedLine,
) -> Result<(), String> {
    for sl in scope_logs {
        let Some(sl_obj) = sl.as_object() else {
            return Err(format!(
                "invalid OTel envelope: scopeLogs entry must be an object, found {sl}"
            ));
        };
        if let Some(records) = require_array(sl_obj, "logRecords")? {
            for lr in records {
                out.push(extract_otel_record_object(lr, default_source)?);
            }
        }
    }
    Ok(())
}

fn extract_spans(
    spans: &[Value],
    default_source: Option<&str>,
    out: &mut ParsedLine,
) -> Result<(), String> {
    for span in spans {
        let Some(span_obj) = span.as_object() else {
            return Err(format!(
                "invalid OTel envelope: spans entry must be an object, found {span}"
            ));
        };
        // A span that only wraps P events is not itself worth a remark.
        let mut found = Vec::new();
        found.extend(extract_otel_record_object(span, default_source)?);
        for ev in require_array(span_obj, "events")?.into_iter().flatten() {
            found.extend(extract_otel_record_object(ev, default_source)?);
        }
        if found.is_empty() {
            out.not_events += 1;
        }
        out.events.append(&mut found);
    }
    Ok(())
}

fn extract_scope_spans(
    scope_spans: &[Value],
    default_source: Option<&str>,
    out: &mut ParsedLine,
) -> Result<(), String> {
    for ss in scope_spans {
        let Some(ss_obj) = ss.as_object() else {
            return Err(format!(
                "invalid OTel envelope: scopeSpans entry must be an object, found {ss}"
            ));
        };
        if let Some(spans) = require_array(ss_obj, "spans")? {
            extract_spans(spans, default_source, out)?;
        }
    }
    Ok(())
}

fn extract_otel_value(val: &Value) -> Result<ParsedLine, String> {
    let Some(obj) = val.as_object() else {
        return Err("OTel line must be a JSON object".to_string());
    };
    let mut out = ParsedLine::default();
    let mut matched_envelope = false;

    if let Some(resource_logs) = require_array(obj, "resourceLogs")? {
        matched_envelope = true;
        for rl in resource_logs {
            let Some(rl_obj) = rl.as_object() else {
                return Err(format!(
                    "invalid OTel envelope: resourceLogs entry must be an object, found {rl}"
                ));
            };
            let resource_source = extract_resource_service_name(rl_obj.get("resource"));
            if let Some(scope_logs) = require_array(rl_obj, "scopeLogs")? {
                extract_scope_logs(scope_logs, resource_source.as_deref(), &mut out)?;
            }
        }
    }

    if let Some(scope_logs) = require_array(obj, "scopeLogs")? {
        matched_envelope = true;
        extract_scope_logs(scope_logs, None, &mut out)?;
    }

    if let Some(records) = require_array(obj, "logRecords")? {
        matched_envelope = true;
        for lr in records {
            out.push(extract_otel_record_object(lr, None)?);
        }
    }

    if let Some(resource_spans) = require_array(obj, "resourceSpans")? {
        matched_envelope = true;
        for rs in resource_spans {
            let Some(rs_obj) = rs.as_object() else {
                return Err(format!(
                    "invalid OTel envelope: resourceSpans entry must be an object, found {rs}"
                ));
            };
            let resource_source = extract_resource_service_name(rs_obj.get("resource"));
            if let Some(scope_spans) = require_array(rs_obj, "scopeSpans")? {
                extract_scope_spans(scope_spans, resource_source.as_deref(), &mut out)?;
            }
        }
    }

    if let Some(scope_spans) = require_array(obj, "scopeSpans")? {
        matched_envelope = true;
        extract_scope_spans(scope_spans, None, &mut out)?;
    }

    if let Some(spans) = require_array(obj, "spans")? {
        matched_envelope = true;
        extract_spans(spans, None, &mut out)?;
    }

    if matched_envelope {
        return Ok(out);
    }

    // Flat OTel log/span record object: require at least one OTel/event field so arbitrary
    // invalid JSON objects aren't silently swallowed as empty OTel envelopes.
    let has_otel_field = obj.contains_key("p.event")
        || obj.contains_key("event")
        || obj.contains_key("attributes")
        || obj.contains_key("body")
        || obj.contains_key("timeUnixNano")
        || obj.contains_key("observedTimeUnixNano")
        || obj.contains_key("startTimeUnixNano")
        || obj.contains_key("endTimeUnixNano");
    if !has_otel_field {
        return Err("invalid OTel envelope: unrecognized OTel JSON object".to_string());
    }

    out.push(extract_otel_record_object(val, None)?);
    Ok(out)
}

fn extract_resource_service_name(resource: Option<&Value>) -> Option<String> {
    let res = resource?.as_object()?;
    let attrs = collect_attributes(res.get("attributes"));
    attrs
        .get("service.name")
        .and_then(Value::as_str)
        .map(str::to_string)
}

fn parse_otel_string_payload(s: &str) -> Value {
    let trimmed = s.trim();
    if (trimmed.starts_with('{') && trimmed.ends_with('}'))
        || (trimmed.starts_with('[') && trimmed.ends_with(']'))
        || (trimmed.starts_with('"') && trimmed.ends_with('"') && trimmed.len() >= 2)
        || trimmed == "null"
        || trimmed == "true"
        || trimmed == "false"
        || trimmed.parse::<i64>().is_ok()
        || trimmed.parse::<f64>().is_ok_and(|f| f.is_finite())
    {
        serde_json::from_str::<Value>(trimmed).unwrap_or_else(|_| Value::String(s.to_string()))
    } else {
        Value::String(s.to_string())
    }
}

fn extract_otel_record_object(
    val: &Value,
    default_source: Option<&str>,
) -> Result<Option<EventRecord>, String> {
    let Some(obj) = val.as_object() else {
        return Err(format!("invalid OTel record: expected object, found {val}"));
    };

    let mut attrs = collect_attributes(obj.get("attributes"));
    // Track whether `p.payload` originated from an OTel attribute (which may serialize JSON
    // inside `stringValue`) vs. a native JSON `body` or flat `payload` field (which already has
    // exact JSON types and must NOT mutate `"null"` / `"123"` strings).
    let attr_p_payload = attrs.get("p.payload").cloned();
    let mut body_attrs: Map<String, Value> = Map::new();

    // Also inspect `body.kvlistValue` or JSON string body if present.
    if let Some(body) = obj.get("body") {
        let decoded_body = decode_otel_any_value(body);
        if let Value::Object(body_map) = decoded_body {
            for (k, v) in body_map {
                body_attrs.entry(k.clone()).or_insert_with(|| v.clone());
                attrs.entry(k).or_insert(v);
            }
        } else if let Value::String(s) = decoded_body {
            let trimmed = s.trim();
            if trimmed.starts_with('{')
                && let Ok(Value::Object(body_map)) = serde_json::from_str::<Value>(trimmed)
            {
                for (k, v) in body_map {
                    body_attrs.entry(k.clone()).or_insert_with(|| v.clone());
                    attrs.entry(k).or_insert(v);
                }
            }
        }
    }

    // Also allow flat top-level `p.*` fields directly on the object.
    let mut flat_p_payload = None;
    for (k, v) in obj {
        if k.starts_with("p.") {
            if k == "p.payload" {
                flat_p_payload = Some(v.clone());
            }
            attrs.entry(k.clone()).or_insert_with(|| v.clone());
        }
    }

    // A misspelled attribute must not make an event, its key or its timestamp disappear.
    const P_ATTRIBUTES: [&str; 6] = [
        "p.event",
        "p.payload",
        "p.key",
        "p.seq",
        "p.source",
        "p.timestamp_ns",
    ];
    let mut has_p_attribute = false;
    for name in attrs.keys().filter(|name| name.starts_with("p.")) {
        if !P_ATTRIBUTES.contains(&name.as_str()) {
            return Err(format!("unknown attribute '{name}' in OTel record"));
        }
        has_p_attribute = true;
    }

    // Resolve event name strictly: reject non-string `p.event` / `event` with `Err`.
    let raw_event = attrs
        .get("p.event")
        .or_else(|| attrs.get("event"))
        .or_else(|| obj.get("event"));
    let event = match raw_event {
        None if has_p_attribute => {
            return Err("OTel record has 'p.' attributes but no 'p.event'".to_string());
        }
        None => return Ok(None),
        Some(Value::String(s)) => s.clone(),
        Some(other) => {
            return Err(format!(
                "invalid OTel event name: expected string, found {other}"
            ));
        }
    };

    // Resolve payload:
    // - OTel `attributes["p.payload"]` or flat `"p.payload"` `stringValue` may carry serialized
    //   JSON (objects, arrays, numbers including floats, bools, null, or JSON-quoted strings).
    // - Native JSON `body` (`payload` / `p.payload`) and top-level `obj["payload"]` preserve
    //   JSON strings verbatim without mutating `"null"` or `"123"`.
    let payload = if let Some(v) = attr_p_payload.or(flat_p_payload) {
        match v {
            Value::String(s) => parse_otel_string_payload(&s),
            other => other,
        }
    } else if let Some(v) = body_attrs
        .get("p.payload")
        .or_else(|| body_attrs.get("payload"))
        .or_else(|| obj.get("payload"))
        .or_else(|| attrs.get("payload"))
    {
        v.clone()
    } else {
        Value::Null
    };

    let key = attrs
        .get("p.key")
        .or_else(|| attrs.get("key"))
        .or_else(|| obj.get("key"))
        .map_or(Ok(None), json_scalar_to_string)?;

    let seq = attrs
        .get("p.seq")
        .or_else(|| attrs.get("seq"))
        .or_else(|| obj.get("seq"))
        .map_or(Ok(None), |v| json_to_u64("seq", v))?;

    // OTLP writes an unknown time as 0.
    let mut timestamp_ns = None;
    for (name, value) in [
        ("timeUnixNano", obj.get("timeUnixNano")),
        ("observedTimeUnixNano", obj.get("observedTimeUnixNano")),
        ("startTimeUnixNano", obj.get("startTimeUnixNano")),
        ("endTimeUnixNano", obj.get("endTimeUnixNano")),
    ] {
        let Some(value) = value.filter(|_| timestamp_ns.is_none()) else {
            continue;
        };
        timestamp_ns = json_to_u64(name, value)?.filter(|&ts| ts != 0);
    }
    if timestamp_ns.is_none() {
        timestamp_ns = obj
            .get("timestamp_ns")
            .or_else(|| attrs.get("p.timestamp_ns"))
            .or_else(|| attrs.get("timestamp_ns"))
            .map_or(Ok(None), |v| json_to_u64("timestamp_ns", v))?;
    }

    let source = match attrs
        .get("p.source")
        .or_else(|| attrs.get("service.name"))
        .or_else(|| attrs.get("source"))
        .or_else(|| obj.get("source"))
    {
        None | Some(Value::Null) => default_source.map(str::to_string),
        Some(Value::String(s)) => Some(s.clone()),
        Some(other) => {
            return Err(format!(
                "invalid OTel event source: expected string, found {other}"
            ));
        }
    };

    Ok(Some(EventRecord {
        timestamp_ns,
        seq,
        key,
        event,
        payload,
        source,
    }))
}

fn collect_attributes(attrs_val: Option<&Value>) -> Map<String, Value> {
    let mut map = Map::new();
    let Some(val) = attrs_val else {
        return map;
    };
    match val {
        Value::Array(items) => {
            for item in items {
                if let Some(obj) = item.as_object()
                    && let Some(key) = obj.get("key").and_then(Value::as_str)
                    && let Some(raw_v) = obj.get("value")
                {
                    map.insert(key.to_string(), decode_otel_any_value(raw_v));
                }
            }
        }
        Value::Object(obj) => {
            for (k, v) in obj {
                map.insert(k.clone(), decode_otel_any_value(v));
            }
        }
        _ => {}
    }
    map
}

fn decode_otel_any_value(val: &Value) -> Value {
    let Some(obj) = val.as_object() else {
        return val.clone();
    };
    if let Some(s) = obj.get("stringValue") {
        return s.clone();
    }
    if let Some(b) = obj.get("boolValue") {
        return b.clone();
    }
    if let Some(i) = obj.get("intValue") {
        if let Some(n) = i.as_i64() {
            return Value::from(n);
        }
        if let Some(s) = i.as_str()
            && let Ok(n) = s.parse::<i64>()
        {
            return Value::from(n);
        }
        return i.clone();
    }
    if let Some(d) = obj.get("doubleValue") {
        if let Some(s) = d.as_str()
            && let Ok(f) = s.parse::<f64>()
            && f.is_finite()
        {
            return Value::from(f);
        }
        return d.clone();
    }
    if let Some(arr) = obj
        .get("arrayValue")
        .and_then(Value::as_object)
        .and_then(|a| a.get("values"))
        .and_then(Value::as_array)
    {
        return Value::Array(arr.iter().map(decode_otel_any_value).collect());
    }
    if let Some(kvs) = obj
        .get("kvlistValue")
        .and_then(Value::as_object)
        .and_then(|kv| kv.get("values"))
        .and_then(Value::as_array)
    {
        let mut out = Map::new();
        for item in kvs {
            if let Some(entry) = item.as_object()
                && let Some(k) = entry.get("key").and_then(Value::as_str)
                && let Some(v) = entry.get("value")
            {
                out.insert(k.to_string(), decode_otel_any_value(v));
            }
        }
        return Value::Object(out);
    }
    val.clone()
}

fn json_to_u64(name: &str, val: &Value) -> Result<Option<u64>, String> {
    let number = match val {
        Value::Null => return Ok(None),
        Value::String(s) => s.trim().parse::<u64>().ok(),
        other => other.as_u64(),
    };
    match number {
        Some(n) => Ok(Some(n)),
        None => Err(format!(
            "invalid '{name}' in OTel record: expected a non-negative integer, found {val}"
        )),
    }
}

fn json_scalar_to_string(val: &Value) -> Result<Option<String>, String> {
    match val {
        Value::Null => Ok(None),
        Value::String(s) => Ok(Some(s.clone())),
        Value::Number(n) => Ok(Some(n.to_string())),
        Value::Bool(b) => Ok(Some(b.to_string())),
        _ => Err(format!(
            "invalid key in OTel record: expected a string, found {val}"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_canonical_jsonl_and_otel_otlp_logs() {
        let jsonl = r#"{"timestamp_ns":1000,"seq":1,"key":"acct-1","event":"eWithdraw","payload":{"amount":50}}"#;
        let rec = parse_jsonl_line(jsonl).unwrap();
        assert_eq!(rec.event, "eWithdraw");
        assert_eq!(rec.key.as_deref(), Some("acct-1"));
        assert_eq!(rec.timestamp_ns, Some(1000));
        assert_eq!(rec.payload["amount"], 50);

        let otel = r#"{
            "resourceLogs": [{
                "resource": { "attributes": [{ "key": "service.name", "value": { "stringValue": "lock-svc" } }] },
                "scopeLogs": [{
                    "logRecords": [{
                        "timeUnixNano": "1706894775007000000",
                        "attributes": [
                            { "key": "p.event", "value": { "stringValue": "eLockReq" } },
                            { "key": "p.key", "value": { "stringValue": "lock-42" } },
                            { "key": "p.payload", "value": { "stringValue": "{\"clientId\":1,\"lockId\":42,\"rId\":7}" } }
                        ]
                    }]
                }]
            }]
        }"#;
        let recs = parse_otel_log_line(otel).unwrap();
        assert_eq!(recs.len(), 1);
        assert_eq!(recs[0].event, "eLockReq");
        assert_eq!(recs[0].key.as_deref(), Some("lock-42"));
        assert_eq!(recs[0].source.as_deref(), Some("lock-svc"));
        assert_eq!(recs[0].timestamp_ns, Some(1_706_894_775_007_000_000));
        assert_eq!(recs[0].payload["lockId"], 42);

        // Auto detection handles both seamlessly.
        assert_eq!(parse_event_line(jsonl, WireFormat::Auto).unwrap().len(), 1);
        assert_eq!(parse_event_line(otel, WireFormat::Auto).unwrap().len(), 1);
    }

    #[test]
    fn otel_supports_json_body_scope_spans_combined_envelopes_floats_and_strict_validation() {
        // 1. JSON body with `event` and native string payloads `"null"` and `"123"` preserved verbatim.
        let body_rec = r#"{
            "logRecords": [
                {
                    "timeUnixNano": "10",
                    "body": { "stringValue": "{\"event\":\"eMsg\",\"payload\":\"null\",\"key\":\"k1\"}" }
                },
                {
                    "timeUnixNano": "20",
                    "body": { "stringValue": "{\"event\":\"eMsg\",\"payload\":\"123\",\"key\":\"k1\"}" }
                }
            ]
        }"#;
        let recs = parse_otel_log_line(body_rec).unwrap();
        assert_eq!(recs.len(), 2);
        assert_eq!(recs[0].event, "eMsg");
        assert_eq!(recs[0].payload, Value::String("null".to_string()));
        assert_eq!(recs[0].key.as_deref(), Some("k1"));
        assert_eq!(recs[1].payload, Value::String("123".to_string()));

        // 2. Top-level `scopeSpans` and `spans` (via Auto and Otel).
        let scope_spans = r#"{
            "scopeSpans": [{
                "spans": [{
                    "startTimeUnixNano": "100",
                    "attributes": [
                        { "key": "p.event", "value": { "stringValue": "eFloat" } },
                        { "key": "p.payload", "value": { "stringValue": "2.75" } }
                    ],
                    "events": [{
                        "timeUnixNano": "105",
                        "attributes": [
                            { "key": "p.event", "value": { "stringValue": "eQuotedStr" } },
                            { "key": "p.payload", "value": { "stringValue": "\"null\"" } }
                        ]
                    }]
                }]
            }]
        }"#;
        let span_recs = parse_event_line(scope_spans, WireFormat::Auto).unwrap();
        assert_eq!(span_recs.len(), 2);
        assert_eq!(span_recs[0].event, "eFloat");
        assert_eq!(span_recs[0].payload.as_f64(), Some(2.75));
        assert_eq!(span_recs[1].event, "eQuotedStr");
        assert_eq!(span_recs[1].payload, Value::String("null".to_string()));

        let top_spans = r#"{
            "spans": [{
                "startTimeUnixNano": "200",
                "attributes": [{ "key": "p.event", "value": { "stringValue": "eSpanOnly" } }]
            }]
        }"#;
        let top_span_recs = parse_event_line(top_spans, WireFormat::Auto).unwrap();
        assert_eq!(top_span_recs.len(), 1);
        assert_eq!(top_span_recs[0].event, "eSpanOnly");

        // 3. Combined `resourceLogs` AND `resourceSpans` in the same JSON object.
        let combined = r#"{
            "resourceLogs": [{
                "scopeLogs": [{
                    "logRecords": [{
                        "attributes": [{ "key": "p.event", "value": { "stringValue": "eFromLog" } }]
                    }]
                }]
            }],
            "resourceSpans": [{
                "scopeSpans": [{
                    "spans": [{
                        "attributes": [{ "key": "p.event", "value": { "stringValue": "eFromSpan" } }]
                    }]
                }]
            }]
        }"#;
        let comb_recs = parse_otel_log_line(combined).unwrap();
        assert_eq!(comb_recs.len(), 2);
        assert_eq!(comb_recs[0].event, "eFromLog");
        assert_eq!(comb_recs[1].event, "eFromSpan");

        // 4. Invalid OTel envelopes and non-string `p.event` return `Err`.
        assert!(parse_otel_log_line(r#"{"resourceLogs": 123}"#).is_err());
        assert!(parse_otel_log_line(r#"{"scopeSpans": "bad"}"#).is_err());
        assert!(parse_otel_log_line(r#"{"unrecognized": true}"#).is_err());
        assert!(
            parse_otel_log_line(
                r#"{"logRecords":[{"attributes":[{"key":"p.event","value":{"intValue":42}}]}]}"#
            )
            .is_err()
        );
    }

    #[test]
    fn otel_records_that_are_not_understood_are_errors_and_others_are_counted() {
        let flat = |attrs: &str| {
            let line = format!(r#"{{"timeUnixNano":"5","attributes":{{{attrs}}}}}"#);
            parse_line(&line, WireFormat::Auto)
        };
        // A misspelled or badly typed attribute is not silently dropped.
        for attrs in [
            r#""p.evnt":"eA""#,
            r#""p.payload":"1""#,
            r#""p.event":"eA","p.kye":"k""#,
            r#""p.event":"eA","p.key":[1]"#,
            r#""p.event":"eA","p.seq":"first""#,
            r#""p.event":"eA","p.source":7"#,
        ] {
            assert!(flat(attrs).is_err(), "accepted {attrs}");
        }
        assert!(
            parse_line(
                r#"{"timeUnixNano":"soon","attributes":{"p.event":"eA"}}"#,
                WireFormat::Auto
            )
            .is_err()
        );

        // An ordinary log record says nothing about P, but is not hidden either.
        let other = flat(r#""http.status":200"#).unwrap();
        assert_eq!((other.events.len(), other.not_events), (0, 1));

        // Time 0 means "unknown" in OTLP, so it is not a timestamp.
        let unknown_time = parse_line(
            r#"{"timeUnixNano":"0","attributes":{"p.event":"eA"}}"#,
            WireFormat::Auto,
        )
        .unwrap();
        assert_eq!(unknown_time.events[0].timestamp_ns, None);
    }

    #[test]
    fn unknown_fields_of_a_jsonl_line_are_errors() {
        for format in [WireFormat::Jsonl, WireFormat::Auto] {
            let err = parse_line(r#"{"timestamp":5,"event":"eA"}"#, format).unwrap_err();
            assert!(err.contains("unknown field `timestamp`"), "{err}");
        }
    }
}
