//! Puts the events of a log in the order in which they happened.
//!
//! Strictly pure and zero-I/O. Events are sorted by timestamp. Between equal timestamps the order
//! is only fixed so that every run gives the same report: events of one host stay together, by
//! `seq`. Whether the log really determines the order is checked when events are delivered
//! (`order_between` in `log.rs`), so an event that arrives too late is reported there as well.

use std::borrow::Borrow;
use std::cmp::{Ordering, Reverse};
use std::collections::{BTreeMap, BinaryHeap};
use std::sync::Arc;

use crate::log::{Host, Input, LogEvent, LogItem};

/// A buffered event, ordered by [`LogEvent::sort_key`] and then by arrival.
#[derive(Debug, Clone)]
struct Held<E> {
    event: E,
    arrival: u64,
}

impl<E: Borrow<LogEvent>> Held<E> {
    fn ts(&self) -> u64 {
        self.event.borrow().sort_key().0
    }
}

impl<E: Borrow<LogEvent>> PartialEq for Held<E> {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl<E: Borrow<LogEvent>> Eq for Held<E> {}

impl<E: Borrow<LogEvent>> PartialOrd for Held<E> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl<E: Borrow<LogEvent>> Ord for Held<E> {
    fn cmp(&self, other: &Self) -> Ordering {
        let (a, b): (&LogEvent, &LogEvent) = (self.event.borrow(), other.event.borrow());
        a.sort_key()
            .cmp(&b.sort_key())
            .then(self.arrival.cmp(&other.arrival))
    }
}

/// Min-heap buffered sequencer for out-of-order event streams.
///
/// Supports two modes:
/// - **Sliding watermark (`window_ns`)**: holds events until `top.ts < max_seen_ts - window_ns`
///   (and optionally bounds heap memory via `max_buffer`), emitting ordered events online.
/// - **Offline total sort (`sort_all`)**: buffers the entire stream and emits every event in
///   order on [`WindowedSequencer::finish`].
#[derive(Debug)]
pub struct WindowedSequencer<E> {
    heap: BinaryHeap<Reverse<Held<E>>>,
    /// `None` sorts the whole stream.
    window_ns: Option<u64>,
    max_buffer: usize,
    max_seen_ts: u64,
    next_arrival: u64,
}

impl<E: Borrow<LogEvent>> WindowedSequencer<E> {
    /// Creates a streaming windowed sequencer with reorder window `window_ns`.
    pub fn new(window_ns: u64) -> Self {
        Self {
            window_ns: Some(window_ns),
            ..Self::sort_all()
        }
    }

    /// Creates a streaming windowed sequencer with both a time window and a hard buffer bound.
    pub fn with_max_buffer(window_ns: u64, max_buffer: usize) -> Self {
        Self {
            max_buffer: max_buffer.max(1),
            ..Self::new(window_ns)
        }
    }

    /// Creates an offline total-sort sequencer (flushes all events strictly sorted on `finish()`).
    pub fn sort_all() -> Self {
        Self {
            heap: BinaryHeap::new(),
            window_ns: None,
            max_buffer: usize::MAX,
            max_seen_ts: 0,
            next_arrival: 0,
        }
    }

    /// Pushes an event and appends the events that are ready, in order, to `out`.
    pub fn push(&mut self, event: E, out: &mut Vec<E>) {
        let held = Held {
            event,
            arrival: self.next_arrival,
        };
        self.next_arrival += 1;
        self.max_seen_ts = self.max_seen_ts.max(held.ts());
        self.heap.push(Reverse(held));

        let Some(window_ns) = self.window_ns else {
            return;
        };
        let watermark = self.max_seen_ts.saturating_sub(window_ns);
        release(&mut self.heap, watermark, self.max_buffer, out);
    }

    /// Drains all remaining buffered events in order.
    pub fn finish(&mut self) -> Vec<E> {
        let mut out = Vec::with_capacity(self.heap.len());
        release(&mut self.heap, 0, 0, &mut out);
        out
    }
}

/// Moves events older than `watermark` to `out`, and more if over `max_buffer` are left.
fn release<E: Borrow<LogEvent>>(
    heap: &mut BinaryHeap<Reverse<Held<E>>>,
    watermark: u64,
    max_buffer: usize,
    out: &mut Vec<E>,
) {
    while heap
        .peek()
        .is_some_and(|Reverse(top)| top.ts() < watermark || heap.len() > max_buffer)
    {
        out.extend(heap.pop().map(|Reverse(held)| held.event));
    }
}

/// Merges live inputs that run at different speeds, with one watermark for each input.
///
/// An event is released once every open input has sent an event that is more than `window_ns`
/// newer. A fast connection can therefore not push the events of a slow one out of the window.
#[derive(Debug)]
pub struct InputMerger {
    window_ns: u64,
    max_buffer: usize,
    heap: BinaryHeap<Reverse<Held<LogEvent>>>,
    next_arrival: u64,
    /// Greatest timestamp of each input that is still waited for (`None` before its first event).
    open: BTreeMap<u32, Option<u64>>,
    /// Inputs that are waited for but have not appeared yet.
    expected: usize,
}

impl InputMerger {
    /// `expected` is the number of inputs that will be opened, or 0 if it is not known.
    pub fn new(window_ns: u64, max_buffer: Option<usize>, expected: usize) -> Self {
        Self {
            window_ns,
            max_buffer: max_buffer.unwrap_or(usize::MAX).max(1),
            heap: BinaryHeap::new(),
            next_arrival: 0,
            open: BTreeMap::new(),
            expected,
        }
    }

    /// Starts to wait for `input`.
    pub fn open(&mut self, input: u32) {
        self.expected = self.expected.saturating_sub(1);
        self.open.insert(input, None);
    }

    /// Takes an event of `input`, and waits for that input again if it had fallen silent.
    pub fn push(&mut self, input: u32, event: LogEvent, out: &mut Vec<LogEvent>) {
        let held = Held {
            event,
            arrival: self.next_arrival,
        };
        self.next_arrival += 1;
        let seen = self.open.entry(input).or_default();
        *seen = (*seen).max(Some(held.ts()));
        self.heap.push(Reverse(held));
        self.drain(out);
    }

    /// Stops waiting for `input`, because it is closed or has been silent for long.
    pub fn stop_waiting(&mut self, input: u32, out: &mut Vec<LogEvent>) {
        self.open.remove(&input);
        self.drain(out);
    }

    /// Stops waiting for inputs that never appeared.
    pub fn stop_expecting(&mut self, out: &mut Vec<LogEvent>) {
        self.expected = 0;
        self.drain(out);
    }

    fn drain(&mut self, out: &mut Vec<LogEvent>) {
        let mut max_buffer = self.max_buffer;
        let watermark = if self.expected > 0 {
            0
        } else if self.open.is_empty() {
            max_buffer = 0;
            0
        } else {
            let slowest = self.open.values().min().copied().flatten().unwrap_or(0);
            slowest.saturating_sub(self.window_ns)
        };
        release(&mut self.heap, watermark, max_buffer, out);
    }
}

/// The next item of one stream of a [`KWayMerger`].
#[derive(Debug)]
struct MergeCursor {
    /// Its timestamp, or that of the event before it if it has none of its own.
    ts: u64,
    stream_idx: usize,
    item: LogItem,
}

impl MergeCursor {
    fn key(&self) -> (u64, Option<(Host<'_>, u64)>, usize) {
        let host = match &self.item {
            LogItem::Event(event) => {
                let (_, host, seq) = event.sort_key();
                Some((host, seq))
            }
            LogItem::Unreadable(_) | LogItem::NotEvents(_) | LogItem::IgnoredField(_) => None,
        };
        (self.ts, host, self.stream_idx)
    }
}

impl PartialEq for MergeCursor {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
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
        self.key().cmp(&other.key())
    }
}

/// Streaming $O(N \log K)$ k-way merger over `K` already-sorted streams.
///
/// Each stream is one input: its position in `streams` becomes the input's id.
pub struct KWayMerger<I> {
    streams: Vec<MergeStream<I>>,
    heap: BinaryHeap<Reverse<MergeCursor>>,
}

struct MergeStream<I> {
    items: I,
    input: Arc<Input>,
    taken: usize,
    last_ts: Option<u64>,
}

impl<I> KWayMerger<I>
where
    I: Iterator<Item: Into<LogItem>>,
{
    /// Initializes a k-way merger from `streams`, priming each non-empty stream's head into a min-heap.
    pub fn new(streams: Vec<I>) -> Self {
        let streams: Vec<MergeStream<I>> = (0u32..)
            .zip(streams)
            .map(|(id, items)| MergeStream {
                items,
                input: Arc::new(Input {
                    id,
                    name: format!("input {}", id + 1),
                }),
                taken: 0,
                last_ts: None,
            })
            .collect();
        let mut merger = Self {
            heap: BinaryHeap::with_capacity(streams.len()),
            streams,
        };
        for stream_idx in 0..merger.streams.len() {
            merger.refill(stream_idx);
        }
        merger
    }

    fn refill(&mut self, stream_idx: usize) {
        let stream = &mut self.streams[stream_idx];
        let Some(item) = stream.items.next() else {
            return;
        };
        let mut item = item.into();
        stream.taken += 1;
        match &mut item {
            LogItem::Event(event) => {
                if event.input.is_none() {
                    event.input = Some(Arc::clone(&stream.input));
                    event.line = stream.taken;
                }
                stream.last_ts = event.record.timestamp_ns.or(stream.last_ts);
            }
            LogItem::Unreadable(line) => line.after_ts = stream.last_ts,
            LogItem::NotEvents(_) | LogItem::IgnoredField(_) => {}
        }
        self.heap.push(Reverse(MergeCursor {
            ts: stream.last_ts.unwrap_or(0),
            stream_idx,
            item,
        }));
    }
}

impl<I> Iterator for KWayMerger<I>
where
    I: Iterator<Item: Into<LogItem>>,
{
    type Item = LogItem;

    fn next(&mut self) -> Option<Self::Item> {
        let Reverse(cursor) = self.heap.pop()?;
        self.refill(cursor.stream_idx);
        Some(cursor.item)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::EventRecord;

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

    fn event(record: EventRecord) -> LogEvent {
        match LogItem::from(record) {
            LogItem::Event(event) => event,
            other => panic!("not an event: {other:?}"),
        }
    }

    fn push(seq: &mut WindowedSequencer<LogEvent>, record: EventRecord) -> Vec<String> {
        let mut out = Vec::new();
        seq.push(event(record), &mut out);
        names(out)
    }

    fn names(events: Vec<LogEvent>) -> Vec<String> {
        events.into_iter().map(|e| e.record.event).collect()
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
            out.extend(push(&mut seq, r));
        }
        out.extend(names(seq.finish()));
        assert_eq!(out, vec!["e1", "e2", "e3", "e4"]);
    }

    #[test]
    fn kway_merger_merges_three_sorted_streams() {
        let s1 = vec![mk(10, None, "a"), mk(40, None, "d")].into_iter();
        let s2 = vec![mk(20, None, "b"), mk(30, None, "c")].into_iter();
        let s3 = vec![mk(25, None, "x"), mk(50, None, "e")].into_iter();
        let merged: Vec<LogEvent> = KWayMerger::new(vec![s1, s2, s3])
            .filter_map(|item| match item {
                LogItem::Event(event) => Some(event),
                _ => None,
            })
            .collect();
        // Every event still knows which stream it came from.
        let from: Vec<u32> = merged
            .iter()
            .map(|e| e.input.as_ref().unwrap().id)
            .collect();
        assert_eq!(from, vec![0, 1, 2, 1, 0, 2]);
        assert_eq!(names(merged), vec!["a", "b", "x", "c", "d", "e"]);
    }

    #[test]
    fn windowed_sequencer_holds_boundary_equal_timestamps_and_orders_ts_zero() {
        // 1. Boundary equal-timestamp events stay buffered across the full window (strict `<`).
        let mut seq = WindowedSequencer::new(50);
        assert!(push(&mut seq, mk(100, Some(2), "e_100_2")).is_empty());
        // At ts=150, watermark=100; ts=100 is NOT strictly < 100 so it stays buffered!
        assert!(push(&mut seq, mk(150, Some(3), "e_150_3")).is_empty());
        // A second event at ts=100 with smaller seq=1 arrives and is properly ordered before seq=2!
        assert!(push(&mut seq, mk(100, Some(1), "e_100_1")).is_empty());
        // Advancing to ts=151 moves watermark to 101, flushing both ts=100 events in seq order.
        let flushed = push(&mut seq, mk(151, Some(4), "e_151_4"));
        assert_eq!(flushed, vec!["e_100_1", "e_100_2"]);
        assert_eq!(names(seq.finish()), vec!["e_150_3", "e_151_4"]);

        // 2. ts == 0 / timestamp_ns: None events are NOT prematurely flushed when max_seen_ts < window_ns.
        let mut seq_zero = WindowedSequencer::new(100);
        let none_2 = EventRecord {
            timestamp_ns: None,
            ..mk(0, Some(2), "none_2")
        };
        assert!(push(&mut seq_zero, none_2).is_empty());
        assert!(push(&mut seq_zero, mk(0, Some(1), "zero_1")).is_empty());
        assert_eq!(names(seq_zero.finish()), vec!["zero_1", "none_2"]);
    }

    #[test]
    fn windowed_sequencer_passes_late_events_on_at_once() {
        let mut seq = WindowedSequencer::new(10);
        assert!(push(&mut seq, mk(100, Some(1), "e100")).is_empty());
        // ts=120 -> watermark=110 -> flushes ts=100.
        assert_eq!(push(&mut seq, mk(120, Some(2), "e120")), vec!["e100"]);
        // An event from before the watermark is not lost; the engine reports it as out of order.
        assert_eq!(push(&mut seq, mk(90, Some(0), "e90")), vec!["e90"]);
        assert_eq!(names(seq.finish()), vec!["e120"]);
    }

    #[test]
    fn input_merger_waits_for_the_slowest_open_input() {
        let mut merger = InputMerger::new(10, None, 2);
        let mut out = Vec::new();
        merger.open(0);
        for ts in [100, 200, 300] {
            merger.push(0, event(mk(ts, None, &format!("a{ts}"))), &mut out);
        }
        assert!(out.is_empty(), "input 1 is expected and has not appeared");

        merger.open(1);
        merger.push(1, event(mk(150, None, "b150")), &mut out);
        assert_eq!(names(std::mem::take(&mut out)), vec!["a100"]);
        merger.push(1, event(mk(250, None, "b250")), &mut out);
        assert_eq!(names(std::mem::take(&mut out)), vec!["b150", "a200"]);

        // A closed input holds nothing back; the last one to close releases everything.
        merger.stop_waiting(1, &mut out);
        assert_eq!(names(std::mem::take(&mut out)), vec!["b250"]);
        merger.stop_waiting(0, &mut out);
        assert_eq!(names(out), vec!["a300"]);
    }
}
