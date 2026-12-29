#![forbid(unsafe_code)]
//! Lightweight `serde`-only runtime event emitter for Rust services feeding `PObserve` JSONL.
//!
//! Zero P compiler or VM dependencies (`serde` + `serde_json` only), wire-compatible with
//! `p_observe_core::EventRecord`.

use std::fmt;
use std::io::Write;

use serde::{Deserialize, Serialize};

/// Error returned while serializing or writing runtime events via [`JsonlEmitter`].
#[derive(Debug)]
pub enum EmitError {
    Serialize(serde_json::Error),
    Io(std::io::Error),
}

impl fmt::Display for EmitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EmitError::Serialize(e) => write!(f, "event serialization error: {e}"),
            EmitError::Io(e) => write!(f, "event writer I/O error: {e}"),
        }
    }
}

impl std::error::Error for EmitError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            EmitError::Serialize(e) => Some(e),
            EmitError::Io(e) => Some(e),
        }
    }
}

impl From<serde_json::Error> for EmitError {
    fn from(err: serde_json::Error) -> Self {
        EmitError::Serialize(err)
    }
}

impl From<std::io::Error> for EmitError {
    fn from(err: std::io::Error) -> Self {
        EmitError::Io(err)
    }
}

/// Wire-compatible JSONL event record matching `p_observe_core::EventRecord`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EmitRecord<P = serde_json::Value> {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timestamp_ns: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seq: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    pub event: String,
    pub payload: P,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

impl<P> EmitRecord<P> {
    /// Creates a minimal [`EmitRecord`] with `event` and `payload`.
    pub fn new(event: impl Into<String>, payload: P) -> Self {
        Self {
            timestamp_ns: None,
            seq: None,
            key: None,
            event: event.into(),
            payload,
            source: None,
        }
    }

    /// Sets the event timestamp in nanoseconds.
    pub fn with_timestamp_ns(mut self, timestamp_ns: u64) -> Self {
        self.timestamp_ns = Some(timestamp_ns);
        self
    }

    /// Sets the monotonic sequence tie-breaker.
    pub fn with_seq(mut self, seq: u64) -> Self {
        self.seq = Some(seq);
        self
    }

    /// Sets the partition key for parallel key-partitioned `PObserve` sharding.
    pub fn with_key(mut self, key: impl Into<String>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Sets the emitting service or actor identifier.
    pub fn with_source(mut self, source: impl Into<String>) -> Self {
        self.source = Some(source.into());
        self
    }
}

/// Serializes an [`EmitRecord`] as a single compact JSONL line (without trailing newline).
pub fn to_jsonl_line<P: Serialize>(record: &EmitRecord<P>) -> Result<String, serde_json::Error> {
    serde_json::to_string(record)
}

/// Streaming JSONL event emitter writing wire-compatible `PObserve` records to any [`Write`] sink
/// (in-memory `Vec<u8>`, buffered file, stdout, or TCP socket).
#[derive(Debug)]
pub struct JsonlEmitter<W: Write> {
    writer: W,
    next_seq: u64,
    default_source: Option<String>,
}

/// Convenience alias for an in-memory buffer-backed [`JsonlEmitter`].
pub type BufferEmitter = JsonlEmitter<Vec<u8>>;

impl JsonlEmitter<Vec<u8>> {
    /// Creates an in-memory buffer-backed JSONL emitter.
    pub fn in_memory() -> Self {
        Self::new(Vec::new())
    }

    /// Returns the emitted UTF-8 JSONL buffer contents.
    pub fn as_jsonl_str(&self) -> Result<&str, std::str::Utf8Error> {
        std::str::from_utf8(&self.writer)
    }

    /// Consumes the emitter and returns the emitted JSONL string.
    pub fn into_jsonl_string(self) -> Result<String, std::string::FromUtf8Error> {
        String::from_utf8(self.writer)
    }
}

impl<W: Write> JsonlEmitter<W> {
    /// Creates a new [`JsonlEmitter`] wrapping `writer` with sequence counter starting at 0.
    pub fn new(writer: W) -> Self {
        Self {
            writer,
            next_seq: 0,
            default_source: None,
        }
    }

    /// Creates a new [`JsonlEmitter`] with a default `source` tag attached to emitted records.
    pub fn with_source(writer: W, source: impl Into<String>) -> Self {
        Self {
            writer,
            next_seq: 0,
            default_source: Some(source.into()),
        }
    }

    /// Number of records emitted so far (equal to the next auto-assigned `seq`).
    #[inline]
    pub fn emitted_count(&self) -> u64 {
        self.next_seq
    }

    /// Emits an unkeyed event with an automatically incremented monotonic `seq`.
    pub fn emit<P: Serialize>(
        &mut self,
        event: impl Into<String>,
        payload: P,
    ) -> Result<(), EmitError> {
        let seq = self.next_seq;
        self.next_seq += 1;
        let rec = EmitRecord {
            timestamp_ns: None,
            seq: Some(seq),
            key: None,
            event: event.into(),
            payload,
            source: self.default_source.clone(),
        };
        self.write_record(&rec)
    }

    /// Emits a key-partitioned event with optional `timestamp_ns` and monotonic `seq`.
    pub fn emit_keyed<P: Serialize>(
        &mut self,
        key: impl Into<String>,
        event: impl Into<String>,
        payload: P,
        timestamp_ns: Option<u64>,
    ) -> Result<(), EmitError> {
        let seq = self.next_seq;
        self.next_seq += 1;
        let rec = EmitRecord {
            timestamp_ns,
            seq: Some(seq),
            key: Some(key.into()),
            event: event.into(),
            payload,
            source: self.default_source.clone(),
        };
        self.write_record(&rec)
    }

    /// Emits a fully customized [`EmitRecord`], filling in `seq` if omitted.
    pub fn emit_record<P: Serialize>(&mut self, record: &EmitRecord<P>) -> Result<(), EmitError> {
        if record.seq.is_some() {
            self.next_seq += 1;
            self.write_record(record)
        } else {
            let seq = self.next_seq;
            self.next_seq += 1;
            let borrowed = BorrowedRecord {
                timestamp_ns: record.timestamp_ns,
                seq: Some(seq),
                key: record.key.as_deref(),
                event: &record.event,
                payload: &record.payload,
                source: record.source.as_deref().or(self.default_source.as_deref()),
            };
            serde_json::to_writer(&mut self.writer, &borrowed)?;
            self.writer.write_all(b"\n")?;
            Ok(())
        }
    }

    fn write_record<P: Serialize>(&mut self, record: &EmitRecord<P>) -> Result<(), EmitError> {
        serde_json::to_writer(&mut self.writer, record)?;
        self.writer.write_all(b"\n")?;
        Ok(())
    }

    /// Flushes the underlying writer.
    pub fn flush(&mut self) -> Result<(), EmitError> {
        self.writer.flush()?;
        Ok(())
    }

    /// Returns a shared reference to the underlying writer.
    pub fn get_ref(&self) -> &W {
        &self.writer
    }

    /// Returns a mutable reference to the underlying writer.
    pub fn get_mut(&mut self) -> &mut W {
        &mut self.writer
    }

    /// Consumes the emitter and returns the underlying writer.
    pub fn into_inner(self) -> W {
        self.writer
    }
}

#[derive(Serialize)]
struct BorrowedRecord<'a, P: Serialize> {
    #[serde(skip_serializing_if = "Option::is_none")]
    timestamp_ns: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    seq: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    key: Option<&'a str>,
    event: &'a str,
    payload: &'a P,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<&'a str>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emits_monotonic_wire_compatible_jsonl() {
        let mut emitter = JsonlEmitter::with_source(Vec::new(), "bank-svc");
        emitter.emit("ePing", serde_json::json!({"id": 1})).unwrap();
        emitter
            .emit_keyed(
                "acct-7",
                "eWithdraw",
                serde_json::json!({"amount": 42}),
                Some(999),
            )
            .unwrap();
        emitter.flush().unwrap();
        assert_eq!(emitter.emitted_count(), 2);

        let text = String::from_utf8(emitter.into_inner()).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2);

        let r0: EmitRecord = serde_json::from_str(lines[0]).unwrap();
        assert_eq!(r0.event, "ePing");
        assert_eq!(r0.seq, Some(0));
        assert_eq!(r0.source.as_deref(), Some("bank-svc"));

        let r1: EmitRecord = serde_json::from_str(lines[1]).unwrap();
        assert_eq!(r1.event, "eWithdraw");
        assert_eq!(r1.seq, Some(1));
        assert_eq!(r1.key.as_deref(), Some("acct-7"));
        assert_eq!(r1.timestamp_ns, Some(999));
    }
}
