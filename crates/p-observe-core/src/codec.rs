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
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    match format {
        WireFormat::Jsonl => Ok(vec![parse_jsonl_line(trimmed)?]),
        WireFormat::Otel => parse_otel_log_line(trimmed),
        WireFormat::Auto => {
            let val: Value = serde_json::from_str(trimmed)
                .map_err(|e| format!("failed to parse JSON line: {e}"))?;
            if looks_like_otel(&val) {
                extract_otel_value(&val)
            } else {
                let rec: EventRecord = serde_json::from_value(val)
                    .map_err(|e| format!("failed to decode canonical EventRecord: {e}"))?;
                Ok(vec![rec])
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
pub fn parse_otel_log_line(line: &str) -> Result<Vec<EventRecord>, String> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let val: Value = serde_json::from_str(trimmed)
        .map_err(|e| format!("failed to parse OTel JSON line: {e}"))?;
    extract_otel_value(&val)
}

fn looks_like_otel(val: &Value) -> bool {
    let Some(obj) = val.as_object() else {
        return false;
    };
    obj.contains_key("resourceLogs")
        || obj.contains_key("resourceSpans")
        || obj.contains_key("scopeLogs")
        || obj.contains_key("logRecords")
        || obj.contains_key("p.event")
        || obj.contains_key("timeUnixNano")
        || obj.contains_key("startTimeUnixNano")
        || (obj.contains_key("attributes") && !obj.contains_key("event"))
}

fn extract_otel_value(val: &Value) -> Result<Vec<EventRecord>, String> {
    let Some(obj) = val.as_object() else {
        return Err("OTel line must be a JSON object".to_string());
    };
    let mut out = Vec::new();

    if let Some(resource_logs) = obj.get("resourceLogs").and_then(Value::as_array) {
        for rl in resource_logs {
            let resource_source = extract_resource_service_name(rl.get("resource"));
            if let Some(scope_logs) = rl.get("scopeLogs").and_then(Value::as_array) {
                for sl in scope_logs {
                    if let Some(records) = sl.get("logRecords").and_then(Value::as_array) {
                        for lr in records {
                            if let Some(rec) =
                                extract_otel_record_object(lr, resource_source.as_deref())?
                            {
                                out.push(rec);
                            }
                        }
                    }
                }
            }
        }
        return Ok(out);
    }

    if let Some(scope_logs) = obj.get("scopeLogs").and_then(Value::as_array) {
        for sl in scope_logs {
            if let Some(records) = sl.get("logRecords").and_then(Value::as_array) {
                for lr in records {
                    if let Some(rec) = extract_otel_record_object(lr, None)? {
                        out.push(rec);
                    }
                }
            }
        }
        return Ok(out);
    }

    if let Some(records) = obj.get("logRecords").and_then(Value::as_array) {
        for lr in records {
            if let Some(rec) = extract_otel_record_object(lr, None)? {
                out.push(rec);
            }
        }
        return Ok(out);
    }

    if let Some(resource_spans) = obj.get("resourceSpans").and_then(Value::as_array) {
        for rs in resource_spans {
            let resource_source = extract_resource_service_name(rs.get("resource"));
            if let Some(scope_spans) = rs.get("scopeSpans").and_then(Value::as_array) {
                for ss in scope_spans {
                    if let Some(spans) = ss.get("spans").and_then(Value::as_array) {
                        for span in spans {
                            if let Some(rec) =
                                extract_otel_record_object(span, resource_source.as_deref())?
                            {
                                out.push(rec);
                            }
                            if let Some(events) = span.get("events").and_then(Value::as_array) {
                                for ev in events {
                                    if let Some(rec) =
                                        extract_otel_record_object(ev, resource_source.as_deref())?
                                    {
                                        out.push(rec);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        return Ok(out);
    }

    // Flat OTel log/span record object.
    if let Some(rec) = extract_otel_record_object(val, None)? {
        out.push(rec);
    }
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

fn extract_otel_record_object(
    val: &Value,
    default_source: Option<&str>,
) -> Result<Option<EventRecord>, String> {
    let Some(obj) = val.as_object() else {
        return Ok(None);
    };

    let mut attrs = collect_attributes(obj.get("attributes"));

    // Also inspect `body.kvlistValue` or JSON string body if present.
    if let Some(body) = obj.get("body") {
        let decoded_body = decode_otel_any_value(body);
        if let Value::Object(body_map) = decoded_body {
            for (k, v) in body_map {
                attrs.entry(k).or_insert(v);
            }
        } else if let Value::String(s) = decoded_body {
            let trimmed = s.trim();
            if trimmed.starts_with('{')
                && let Ok(Value::Object(body_map)) = serde_json::from_str::<Value>(trimmed)
            {
                for (k, v) in body_map {
                    attrs.entry(k).or_insert(v);
                }
            }
        }
    }

    // Also allow flat top-level `p.*` fields directly on the object.
    for (k, v) in obj {
        if k.starts_with("p.") {
            attrs.entry(k.clone()).or_insert_with(|| v.clone());
        }
    }

    let event_name = attrs
        .get("p.event")
        .and_then(Value::as_str)
        .or_else(|| obj.get("event").and_then(Value::as_str))
        .map(str::to_string);

    let Some(event) = event_name else {
        return Ok(None);
    };

    let payload = match attrs.get("p.payload").or_else(|| obj.get("payload")) {
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if (trimmed.starts_with('{') && trimmed.ends_with('}'))
                || (trimmed.starts_with('[') && trimmed.ends_with(']'))
                || trimmed == "null"
                || trimmed == "true"
                || trimmed == "false"
                || trimmed.parse::<i64>().is_ok()
            {
                serde_json::from_str::<Value>(trimmed).unwrap_or_else(|_| Value::String(s.clone()))
            } else {
                Value::String(s.clone())
            }
        }
        Some(v) => v.clone(),
        None => Value::Null,
    };

    let key = attrs
        .get("p.key")
        .or_else(|| obj.get("key"))
        .and_then(json_scalar_to_string);

    let seq = attrs
        .get("p.seq")
        .or_else(|| obj.get("seq"))
        .and_then(json_to_u64);

    let timestamp_ns = obj
        .get("timeUnixNano")
        .or_else(|| obj.get("observedTimeUnixNano"))
        .or_else(|| obj.get("startTimeUnixNano"))
        .or_else(|| obj.get("endTimeUnixNano"))
        .or_else(|| obj.get("timestamp_ns"))
        .or_else(|| attrs.get("p.timestamp_ns"))
        .and_then(json_to_u64);

    let source = attrs
        .get("p.source")
        .or_else(|| attrs.get("service.name"))
        .or_else(|| obj.get("source"))
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| default_source.map(str::to_string));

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

fn json_to_u64(val: &Value) -> Option<u64> {
    if let Some(u) = val.as_u64() {
        return Some(u);
    }
    if let Some(i) = val.as_i64()
        && i >= 0
    {
        return Some(i as u64);
    }
    if let Some(s) = val.as_str() {
        return s.trim().parse::<u64>().ok();
    }
    None
}

fn json_scalar_to_string(val: &Value) -> Option<String> {
    match val {
        Value::Null => None,
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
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
}
