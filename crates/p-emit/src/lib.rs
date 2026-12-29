#![forbid(unsafe_code)]
//! Lightweight `serde`-only runtime event emitter for Rust services feeding `PObserve` JSONL.

use serde::{Deserialize, Serialize};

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

/// Serializes an [`EmitRecord`] as a single compact JSONL line (without trailing newline).
pub fn to_jsonl_line<P: Serialize>(record: &EmitRecord<P>) -> Result<String, serde_json::Error> {
    serde_json::to_string(record)
}
