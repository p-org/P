//! Windowed out-of-order event sequencer and $O(N \log K)$ k-way merge stream combiner.
//!
//! Strictly pure and zero-I/O: orders [`EventRecord`] streams deterministically by
//! `(timestamp_ns, seq, arrival_order)`.

use std::cmp::{Ordering, Reverse};
use std::collections::BinaryHeap;

use crate::EventRecord;

#[derive(Debug, Clone)]
struct SequencedEntry {
    ts: u64,
    seq: u64,
    arrival: u64,
    event_index: usize,
    record: EventRecord,
}

impl PartialEq for SequencedEntry {
    fn eq(&self, other: &Self) -> bool {
        (self.ts, self.seq, self.arrival) == (other.ts, other.seq, other.arrival)
    }
}

impl Eq for SequencedEntry {}

impl PartialOrd for SequencedEntry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for SequencedEntry {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.ts, self.seq, self.arrival).cmp(&(other.ts, other.seq, other.arrival))
    }
}

/// Min-heap buffered sequencer for out-of-order event streams.
///
/// Supports two modes:
/// - **Sliding watermark (`window_ns`)**: holds events until `top.ts < max_seen_ts - window_ns`
///   (and optionally bounds heap memory via `max_buffer`), emitting ordered events online.
/// - **Offline total sort (`sort_all`)**: buffers the entire stream and emits every event in
///   strict `(timestamp_ns, seq, arrival_order)` order on [`WindowedSequencer::finish`].
#[derive(Debug)]
pub struct WindowedSequencer {
    heap: BinaryHeap<Reverse<SequencedEntry>>,
    window_ns: u64,
    max_buffer: Option<usize>,
    sort_all: bool,
    max_seen_ts: u64,
    next_arrival: u64,
    last_emitted: Option<(u64, u64)>,
    late_events: usize,
}

impl WindowedSequencer {
    /// Creates a streaming windowed sequencer with reorder window `window_ns`.
    pub fn new(window_ns: u64) -> Self {
        Self {
            heap: BinaryHeap::new(),
            window_ns,
            max_buffer: None,
            sort_all: false,
            max_seen_ts: 0,
            next_arrival: 0,
            last_emitted: None,
            late_events: 0,
        }
    }

    /// Creates a streaming windowed sequencer with both a time window and a hard buffer bound.
    pub fn with_max_buffer(window_ns: u64, max_buffer: usize) -> Self {
        Self {
            heap: BinaryHeap::new(),
            window_ns,
            max_buffer: Some(max_buffer.max(1)),
            sort_all: false,
            max_seen_ts: 0,
            next_arrival: 0,
            last_emitted: None,
            late_events: 0,
        }
    }

    /// Creates an offline total-sort sequencer (flushes all events strictly sorted on `finish()`).
    pub fn sort_all() -> Self {
        Self {
            heap: BinaryHeap::new(),
            window_ns: u64::MAX,
            max_buffer: None,
            sort_all: true,
            max_seen_ts: 0,
            next_arrival: 0,
            last_emitted: None,
            late_events: 0,
        }
    }

    /// Number of events currently buffered inside the sequencer.
    #[inline]
    pub fn len(&self) -> usize {
        self.heap.len()
    }

    /// Returns `true` if no events are currently buffered.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.heap.is_empty()
    }

    /// Number of out-of-window late events observed after a strictly greater `(timestamp_ns, seq)`
    /// had already been emitted.
    #[inline]
    pub fn late_events(&self) -> usize {
        self.late_events
    }

    #[inline]
    fn record_emitted(&mut self, ts: u64, seq: u64) {
        let key = (ts, seq);
        match self.last_emitted {
            Some(prev) if key < prev => {}
            _ => self.last_emitted = Some(key),
        }
    }

    /// Pushes a record into the sequencer and returns any records ready to emit in order.
    pub fn push(&mut self, record: EventRecord) -> Vec<EventRecord> {
        let mut out = Vec::new();
        self.push_indexed_into(0, record, &mut out);
        out.into_iter().map(|(_, r)| r).collect()
    }

    /// Pushes an `(event_index, record)` pair and appends ready ordered entries to `out`.
    pub fn push_indexed_into(
        &mut self,
        event_index: usize,
        record: EventRecord,
        out: &mut Vec<(usize, EventRecord)>,
    ) {
        let ts = record.timestamp_ns.unwrap_or(0);
        let seq = record.seq.unwrap_or(0);
        let arrival = self.next_arrival;
        self.next_arrival += 1;

        if let Some(last) = self.last_emitted
            && (ts, seq) < last
        {
            self.late_events += 1;
        }

        if ts > self.max_seen_ts {
            self.max_seen_ts = ts;
        }

        self.heap.push(Reverse(SequencedEntry {
            ts,
            seq,
            arrival,
            event_index,
            record,
        }));

        if self.sort_all {
            return;
        }

        if let Some(watermark) = self.max_seen_ts.checked_sub(self.window_ns) {
            while let Some(Reverse(top)) = self.heap.peek() {
                if top.ts < watermark {
                    let Reverse(entry) = self.heap.pop().unwrap();
                    self.record_emitted(entry.ts, entry.seq);
                    out.push((entry.event_index, entry.record));
                } else {
                    break;
                }
            }
        }

        if let Some(limit) = self.max_buffer {
            while self.heap.len() > limit {
                let Reverse(entry) = self.heap.pop().unwrap();
                self.record_emitted(entry.ts, entry.seq);
                out.push((entry.event_index, entry.record));
            }
        }
    }

    /// Drains all remaining buffered records in strict sorted order.
    pub fn finish(&mut self) -> Vec<EventRecord> {
        let mut out = Vec::with_capacity(self.heap.len());
        while let Some(Reverse(entry)) = self.heap.pop() {
            self.record_emitted(entry.ts, entry.seq);
            out.push(entry.record);
        }
        out
    }

    /// Drains all remaining buffered `(event_index, record)` pairs in strict sorted order.
    pub fn finish_indexed(&mut self) -> Vec<(usize, EventRecord)> {
        let mut out = Vec::with_capacity(self.heap.len());
        while let Some(Reverse(entry)) = self.heap.pop() {
            self.record_emitted(entry.ts, entry.seq);
            out.push((entry.event_index, entry.record));
        }
        out
    }
}

#[derive(Debug)]
struct MergeCursor {
    ts: u64,
    seq: u64,
    stream_idx: usize,
    item_idx: u64,
    record: EventRecord,
}

impl PartialEq for MergeCursor {
    fn eq(&self, other: &Self) -> bool {
        (self.ts, self.seq, self.stream_idx, self.item_idx)
            == (other.ts, other.seq, other.stream_idx, other.item_idx)
    }
}

impl Eq for MergeCursor {}

impl PartialOrd for MergeCursor {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for MergeCursor {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.ts, self.seq, self.stream_idx, self.item_idx).cmp(&(
            other.ts,
            other.seq,
            other.stream_idx,
            other.item_idx,
        ))
    }
}

/// Streaming $O(N \log K)$ k-way merger over `K` already-sorted [`EventRecord`] iterators.
pub struct KWayMerger<I: Iterator<Item = EventRecord>> {
    streams: Vec<I>,
    counts: Vec<u64>,
    heap: BinaryHeap<Reverse<MergeCursor>>,
}

impl<I: Iterator<Item = EventRecord>> KWayMerger<I> {
    /// Initializes a k-way merger from `streams`, priming each non-empty stream's head into a min-heap.
    pub fn new(streams: Vec<I>) -> Self {
        let k = streams.len();
        let mut merger = Self {
            streams,
            counts: vec![0; k],
            heap: BinaryHeap::with_capacity(k),
        };
        for stream_idx in 0..k {
            merger.refill(stream_idx);
        }
        merger
    }

    fn refill(&mut self, stream_idx: usize) {
        if let Some(record) = self.streams[stream_idx].next() {
            let item_idx = self.counts[stream_idx];
            self.counts[stream_idx] += 1;
            let ts = record.timestamp_ns.unwrap_or(0);
            let seq = record.seq.unwrap_or(0);
            self.heap.push(Reverse(MergeCursor {
                ts,
                seq,
                stream_idx,
                item_idx,
                record,
            }));
        }
    }
}

impl<I: Iterator<Item = EventRecord>> Iterator for KWayMerger<I> {
    type Item = EventRecord;

    fn next(&mut self) -> Option<Self::Item> {
        let Reverse(cursor) = self.heap.pop()?;
        self.refill(cursor.stream_idx);
        Some(cursor.record)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk(ts: u64, seq: Option<u64>, ev: &str) -> EventRecord {
        EventRecord {
            timestamp_ns: Some(ts),
            seq,
            key: None,
            event: ev.to_string(),
            payload: serde_json::Value::Null,
            source: None,
        }
    }

    #[test]
    fn windowed_sequencer_reorders_within_window_and_flushes() {
        let mut seq = WindowedSequencer::new(50);
        let mut out = Vec::new();
        for r in [
            mk(100, Some(2), "e2"),
            mk(80, Some(1), "e1"),
            mk(140, Some(3), "e3"),
            mk(160, Some(4), "e4"),
        ] {
            out.extend(seq.push(r));
        }
        out.extend(seq.finish());
        let names: Vec<&str> = out.iter().map(|r| r.event.as_str()).collect();
        assert_eq!(names, vec!["e1", "e2", "e3", "e4"]);
    }

    #[test]
    fn kway_merger_merges_three_sorted_streams() {
        let s1 = vec![mk(10, None, "a"), mk(40, None, "d")].into_iter();
        let s2 = vec![mk(20, None, "b"), mk(30, None, "c")].into_iter();
        let s3 = vec![mk(25, None, "x"), mk(50, None, "e")].into_iter();
        let merged: Vec<EventRecord> = KWayMerger::new(vec![s1, s2, s3]).collect();
        let names: Vec<&str> = merged.iter().map(|r| r.event.as_str()).collect();
        assert_eq!(names, vec!["a", "b", "x", "c", "d", "e"]);
    }

    #[test]
    fn windowed_sequencer_holds_boundary_equal_timestamps_and_orders_ts_zero() {
        // 1. Boundary equal-timestamp events stay buffered across the full window (strict `<`).
        let mut seq = WindowedSequencer::new(50);
        assert!(seq.push(mk(100, Some(2), "e_100_2")).is_empty());
        // At ts=150, watermark=100; ts=100 is NOT strictly < 100 so it stays buffered!
        assert!(seq.push(mk(150, Some(3), "e_150_3")).is_empty());
        // A second event at ts=100 with smaller seq=1 arrives and is properly ordered before seq=2!
        assert!(seq.push(mk(100, Some(1), "e_100_1")).is_empty());
        // Advancing to ts=151 moves watermark to 101, flushing both ts=100 events in seq order.
        let flushed = seq.push(mk(151, Some(4), "e_151_4"));
        let flushed_names: Vec<&str> = flushed.iter().map(|r| r.event.as_str()).collect();
        assert_eq!(flushed_names, vec!["e_100_1", "e_100_2"]);
        assert_eq!(seq.late_events(), 0);

        let rest = seq.finish();
        let rest_names: Vec<&str> = rest.iter().map(|r| r.event.as_str()).collect();
        assert_eq!(rest_names, vec!["e_150_3", "e_151_4"]);

        // 2. ts == 0 / timestamp_ns: None events are NOT prematurely flushed when max_seen_ts < window_ns.
        let mut seq_zero = WindowedSequencer::new(100);
        let none_2 = EventRecord {
            timestamp_ns: None,
            seq: Some(2),
            key: None,
            event: "none_2".to_string(),
            payload: serde_json::Value::Null,
            source: None,
        };
        let zero_1 = mk(0, Some(1), "zero_1");
        assert!(seq_zero.push(none_2).is_empty());
        assert!(seq_zero.push(zero_1).is_empty());
        let drained = seq_zero.finish();
        let zero_names: Vec<&str> = drained.iter().map(|r| r.event.as_str()).collect();
        assert_eq!(zero_names, vec!["zero_1", "none_2"]);
        assert_eq!(seq_zero.late_events(), 0);
    }

    #[test]
    fn windowed_sequencer_counts_late_events() {
        let mut seq = WindowedSequencer::new(10);
        assert!(seq.push(mk(100, Some(1), "e100")).is_empty());
        // ts=120 -> watermark=110 -> flushes ts=100 (last_emitted = (100, 1)).
        let emitted = seq.push(mk(120, Some(2), "e120"));
        assert_eq!(emitted.len(), 1);
        assert_eq!(emitted[0].event, "e100");
        assert_eq!(seq.late_events(), 0);

        // Out-of-window late event with ts=90 (< 100) increments late_events!
        let late_out = seq.push(mk(90, Some(0), "e90_late"));
        assert_eq!(late_out.len(), 1);
        assert_eq!(late_out[0].event, "e90_late");
        assert_eq!(seq.late_events(), 1);

        // Another late event at ts=95 (< high-water last_emitted=100) also increments late_events!
        let late_out2 = seq.push(mk(95, Some(5), "e95_late"));
        assert_eq!(late_out2.len(), 1);
        assert_eq!(seq.late_events(), 2);
    }
}
