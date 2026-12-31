#![forbid(unsafe_code)]
//! Lightweight `serde`-only runtime event emitter for Rust services feeding `PObserve` JSONL.
//!
//! Zero P compiler or VM dependencies (`serde` + `serde_json` only), wire-compatible with
//! `p_observe_core::EventRecord`.
//!
//! What a service writes decides what `p observe` can conclude:
//!
//! - `timestamp_ns` orders the events of different hosts. Without it, or if two hosts write the
//!   same one, their order is unknown, and a spec that observes both events is not decided.
//! - `source` names the host or process, and `seq` counts its events. Together they order the events
//!   of one host, and with the timestamp they identify an event that is delivered twice.
//! - `key` says that the event does not concern events with other keys.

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

    /// Sets the number that orders this event among those of the same source.
    pub fn with_seq(mut self, seq: u64) -> Self {
        self.seq = Some(seq);
        self
    }

    /// Sets the key, such as the account or lock that the event is about. Each spec is also run on
    /// the events of each key alone, so a key that separates related events changes the result.
    pub fn with_key(mut self, key: impl Into<String>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Sets the host or process that emits the event, whose events `seq` counts.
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
    emitted_count: u64,
    default_source: Option<String>,
    scratch: Vec<u8>,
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
            emitted_count: 0,
            default_source: None,
            scratch: Vec::with_capacity(256),
        }
    }

    /// Creates a new [`JsonlEmitter`] with a default `source` tag attached to emitted records.
    pub fn with_source(writer: W, source: impl Into<String>) -> Self {
        Self {
            writer,
            next_seq: 0,
            emitted_count: 0,
            default_source: Some(source.into()),
            scratch: Vec::with_capacity(256),
        }
    }

    /// Number of records successfully emitted so far.
    #[inline]
    pub fn emitted_count(&self) -> u64 {
        self.emitted_count
    }

    /// Next sequence number that will be auto-assigned when a record omits `seq`.
    #[inline]
    pub fn next_seq(&self) -> u64 {
        self.next_seq
    }

    /// Emits an unkeyed event with an automatically incremented monotonic `seq`.
    pub fn emit<P: Serialize>(
        &mut self,
        event: impl Into<String>,
        payload: P,
    ) -> Result<(), EmitError> {
        let event_str = event.into();
        let seq = self.next_seq;
        let borrowed = BorrowedRecord {
            timestamp_ns: None,
            seq: Some(seq),
            key: None,
            event: &event_str,
            payload: &payload,
            source: self.default_source.as_deref(),
        };
        write_borrowed_line(&mut self.scratch, &mut self.writer, &borrowed)?;
        self.next_seq = self.next_seq.max(seq.saturating_add(1));
        self.emitted_count += 1;
        Ok(())
    }

    /// Emits a key-partitioned event with optional `timestamp_ns` and monotonic `seq`.
    pub fn emit_keyed<P: Serialize>(
        &mut self,
        key: impl Into<String>,
        event: impl Into<String>,
        payload: P,
        timestamp_ns: Option<u64>,
    ) -> Result<(), EmitError> {
        let key_str = key.into();
        let event_str = event.into();
        let seq = self.next_seq;
        let borrowed = BorrowedRecord {
            timestamp_ns,
            seq: Some(seq),
            key: Some(&key_str),
            event: &event_str,
            payload: &payload,
            source: self.default_source.as_deref(),
        };
        write_borrowed_line(&mut self.scratch, &mut self.writer, &borrowed)?;
        self.next_seq = self.next_seq.max(seq.saturating_add(1));
        self.emitted_count += 1;
        Ok(())
    }

    /// Emits a fully customized [`EmitRecord`], filling in `seq` and `default_source` if omitted.
    pub fn emit_record<P: Serialize>(&mut self, record: &EmitRecord<P>) -> Result<(), EmitError> {
        let seq = record.seq.unwrap_or(self.next_seq);
        let borrowed = BorrowedRecord {
            timestamp_ns: record.timestamp_ns,
            seq: Some(seq),
            key: record.key.as_deref(),
            event: &record.event,
            payload: &record.payload,
            source: record.source.as_deref().or(self.default_source.as_deref()),
        };
        write_borrowed_line(&mut self.scratch, &mut self.writer, &borrowed)?;
        self.next_seq = self.next_seq.max(seq.saturating_add(1));
        self.emitted_count += 1;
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

fn write_borrowed_line<W: Write, P: Serialize>(
    scratch: &mut Vec<u8>,
    writer: &mut W,
    borrowed: &BorrowedRecord<'_, P>,
) -> Result<(), EmitError> {
    scratch.clear();
    serde_json::to_writer(&mut *scratch, borrowed)?;
    scratch.push(b'\n');
    writer.write_all(scratch)?;
    Ok(())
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

    #[test]
    fn emit_record_preserves_default_source_and_monotonic_seq() {
        let mut emitter = JsonlEmitter::with_source(Vec::new(), "svc-default");
        let explicit = EmitRecord::new("eA", serde_json::json!(1)).with_seq(10);
        emitter.emit_record(&explicit).unwrap();
        // Next auto-assigned seq must be > 10 (strictly monotonic: 11).
        emitter.emit("eB", serde_json::json!(2)).unwrap();
        // Explicit lower seq must not regress next_seq below 12.
        let lower = EmitRecord::new("eC", serde_json::json!(3))
            .with_seq(5)
            .with_source("svc-override");
        emitter.emit_record(&lower).unwrap();
        emitter.emit("eD", serde_json::json!(4)).unwrap();

        assert_eq!(emitter.emitted_count(), 4);
        assert_eq!(emitter.next_seq(), 13);

        let text = String::from_utf8(emitter.into_inner()).unwrap();
        let recs: Vec<EmitRecord> = text
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(recs[0].seq, Some(10));
        assert_eq!(recs[0].source.as_deref(), Some("svc-default"));
        assert_eq!(recs[1].seq, Some(11));
        assert_eq!(recs[1].source.as_deref(), Some("svc-default"));
        assert_eq!(recs[2].seq, Some(5));
        assert_eq!(recs[2].source.as_deref(), Some("svc-override"));
        assert_eq!(recs[3].seq, Some(12));
        assert_eq!(recs[3].source.as_deref(), Some("svc-default"));
    }

    #[test]
    fn atomic_line_write_does_not_advance_seq_on_io_error() {
        struct CountingWriter {
            writes: Vec<Vec<u8>>,
            fail_next: bool,
        }
        impl Write for CountingWriter {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                if self.fail_next {
                    self.fail_next = false;
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::BrokenPipe,
                        "simulated failure",
                    ));
                }
                self.writes.push(buf.to_vec());
                Ok(buf.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }

        let mut emitter = JsonlEmitter::new(CountingWriter {
            writes: Vec::new(),
            fail_next: true,
        });
        assert!(emitter.emit("eFail", serde_json::json!(1)).is_err());
        assert_eq!(emitter.emitted_count(), 0);
        assert_eq!(emitter.next_seq(), 0);

        emitter.emit("eOk", serde_json::json!(2)).unwrap();
        assert_eq!(emitter.emitted_count(), 1);
        assert_eq!(emitter.next_seq(), 1);
        // Single atomic write containing complete JSON + trailing newline.
        assert_eq!(emitter.get_ref().writes.len(), 1);
        assert!(emitter.get_ref().writes[0].ends_with(b"\n"));
        let r: EmitRecord = serde_json::from_slice(&emitter.get_ref().writes[0]).unwrap();
        assert_eq!(r.seq, Some(0));
        assert_eq!(r.event, "eOk");
    }
}
