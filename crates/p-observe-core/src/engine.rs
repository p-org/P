//! Massively parallel key-partitioned `PObserve` runtime monitoring engine.
//!
//! Works identically with zero-compile [`crate::VmMonitor`] instances and compiled native Rust
//! `p-rust-emit` monitors behind the unified [`Monitor`] trait.
//!
//! - In a model, one instance of a spec sees every event. The `key` of a log says that events with
//!   different keys do not concern each other, so that each key can have its own instance. The
//!   engine does not take that on trust: unless [`ObserveEngineConfig::per_key`] is set, it also
//!   runs one instance over the whole log and only passes if both give the same result.
//! - Deterministic shard routing (`FxHasher(key) % workers`) guarantees every event for a
//!   partition key is processed in exact order on a single worker thread with zero lock
//!   contention between partitions.
//! - Uses `std::thread::scope` and bounded batched `mpsc::sync_channel` queues with
//!   `#![forbid(unsafe_code)]` and zero OS I/O.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Mutex};

use rustc_hash::{FxHashMap, FxHasher};

use crate::log::{
    LogEvent, LogItem, LogProblem, Order, ProblemKind, Problems, UnreadableLine, order_between,
};
use crate::sequencer::WindowedSequencer;
use crate::{Monitor, MonitorError, MonitorVerdict, ObserveReport, RecordError, summary};

/// Default batch size amortized per channel send in multi-worker mode.
pub const DEFAULT_BATCH_SIZE: usize = 256;

/// Default bounded channel queue depth (in batches) per worker thread.
const DEFAULT_CHANNEL_BOUND: usize = 64;

/// How many of the latest events a worker remembers to recognize one that is delivered again.
/// One that comes back later than that is out of order, and reported as such.
const REMEMBERED_EVENTS: usize = 8192;

/// Execution configuration for [`ParallelObserveEngine`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObserveEngineConfig {
    /// Number of key-partitioned worker threads (`<= 1` runs inline on the calling thread).
    pub workers: usize,
    /// Optional sliding reorder window in nanoseconds (per partition).
    pub window_ns: Option<u64>,
    /// Optional hard buffer cap per partition when `window_ns` is enabled.
    pub max_buffer: Option<usize>,
    /// Offline total-sort mode: buffers all events per partition and emits in strict order on finish.
    pub sort_all: bool,
    /// States that every selected spec is meant to have one instance per key, so that the result
    /// for the whole log does not matter. The engine then leaves that run out.
    pub per_key: bool,
    /// If `true`, halts observation on the first violation across any partition.
    pub fail_fast: bool,
    /// Number of events buffered per shard before flushing a batch to a worker thread.
    pub batch_size: usize,
}

impl Default for ObserveEngineConfig {
    fn default() -> Self {
        Self {
            workers: 1,
            window_ns: None,
            max_buffer: None,
            sort_all: false,
            per_key: false,
            fail_fast: false,
            batch_size: DEFAULT_BATCH_SIZE,
        }
    }
}

impl ObserveEngineConfig {
    pub fn with_workers(mut self, workers: usize) -> Self {
        self.workers = workers.max(1);
        self
    }

    pub fn with_window_ns(mut self, window_ns: u64) -> Self {
        self.window_ns = Some(window_ns);
        self
    }

    pub fn with_max_buffer(mut self, max_buffer: usize) -> Self {
        self.max_buffer = Some(max_buffer.max(1));
        self
    }

    pub fn with_sort_all(mut self, sort_all: bool) -> Self {
        self.sort_all = sort_all;
        self
    }

    pub fn with_per_key(mut self, per_key: bool) -> Self {
        self.per_key = per_key;
        self
    }

    pub fn with_fail_fast(mut self, fail_fast: bool) -> Self {
        self.fail_fast = fail_fast;
        self
    }

    pub fn with_batch_size(mut self, batch_size: usize) -> Self {
        self.batch_size = batch_size.max(1);
        self
    }

    /// Whether the lines of each input are taken to be in order already.
    fn lines_in_order(&self) -> bool {
        !self.sort_all && self.window_ns.is_none()
    }

    fn make_sequencer(&self) -> Option<WindowedSequencer<Arc<LogEvent>>> {
        if self.sort_all {
            Some(WindowedSequencer::sort_all())
        } else if let Some(w) = self.window_ns {
            match self.max_buffer {
                Some(cap) => Some(WindowedSequencer::with_max_buffer(w, cap)),
                None => Some(WindowedSequencer::new(w)),
            }
        } else {
            None
        }
    }
}

/// Deterministic shard assignment for a partition key.
#[inline]
pub fn shard_for_key(key: &str, workers: usize) -> usize {
    shard_for_opt_key(Some(key), workers)
}

/// Deterministic shard assignment for an optional partition key (`None` vs `Some("")` are distinct).
#[inline]
fn shard_for_opt_key(key: Option<&str>, workers: usize) -> usize {
    if workers <= 1 {
        return 0;
    }
    let mut hasher = FxHasher::default();
    key.hash(&mut hasher);
    (hasher.finish() as usize) % workers
}

/// Which events the monitors of a worker see.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scope {
    /// One instance of each spec sees every event, as in the model.
    WholeLog,
    /// One instance of each spec for each key.
    EachKey,
}

/// A violation that a monitor raised.
#[derive(Debug, Clone)]
pub(crate) struct Violation {
    pub(crate) error: MonitorError,
    /// The event it was raised on, or `None` for the entry of the start state.
    pub(crate) event: Option<Arc<LogEvent>>,
    /// Whether the log leaves no doubt about what the monitor saw up to here.
    pub(crate) certain: bool,
}

struct MonitorSlot {
    monitor: Box<dyn Monitor>,
    /// Number of events that the monitor observes.
    observed: usize,
    /// The last of these events, and their greatest timestamp.
    last: Option<Arc<LogEvent>>,
    max_ts: Option<u64>,
    /// The monitor may have missed an event or seen the events in the wrong order.
    in_doubt: bool,
    violation: Option<Violation>,
}

impl MonitorSlot {
    fn new(monitor: Box<dyn Monitor>) -> Self {
        Self {
            monitor,
            observed: 0,
            last: None,
            max_ts: None,
            in_doubt: false,
            violation: None,
        }
    }

    /// Checks that `event` came after everything that the monitor has seen, or, once it has raised
    /// a violation, after the event that raised it.
    fn check_order(
        &mut self,
        event: &Arc<LogEvent>,
        lines_in_order: bool,
    ) -> Option<(ProblemKind, String)> {
        let ts = event.record.timestamp_ns;
        let (before, max_ts) = match &self.violation {
            Some(v) => (v.event.clone(), None),
            None => (self.last.replace(Arc::clone(event)), self.max_ts),
        };
        self.max_ts = self.max_ts.max(ts);

        let before = before?;
        let problem = match max_ts {
            Some(max) if ts.is_some_and(|ts| ts < max) => (
                ProblemKind::OutOfOrder,
                format!(
                    "{event} comes after an event with timestamp {max}: sort the log, or allow a \
                     larger window"
                ),
            ),
            _ => match order_between(&before, event, lines_in_order) {
                Order::Known => return None,
                Order::Reversed => (
                    ProblemKind::OutOfOrder,
                    format!("{event} comes after {before}: sort the log, or allow a larger window"),
                ),
                Order::Unknown => (
                    ProblemKind::OrderUnknown,
                    format!("the log does not say which came first, {before} or {event}"),
                ),
            },
        };
        self.doubt();
        Some(problem)
    }

    /// From here on, and for the violation if there is one, the monitor may have missed an event
    /// or seen events in the wrong order.
    fn doubt(&mut self) {
        self.in_doubt = true;
        if let Some(v) = &mut self.violation {
            v.certain = v.event.is_none();
        }
    }

    /// The monitor did not get to see `event`, which it may observe.
    fn miss(&mut self, event: &LogEvent, lines_in_order: bool) {
        let after_violation = self.violation.as_ref().is_some_and(|v| {
            v.event
                .as_ref()
                .is_none_or(|e| order_between(e, event, lines_in_order) == Order::Known)
        });
        if !after_violation {
            self.doubt();
        }
    }
}

struct PartitionState {
    slots: Vec<MonitorSlot>,
    sequencer: Option<WindowedSequencer<Arc<LogEvent>>>,
}

/// State shared by the producers and workers of one run.
#[derive(Default)]
pub(crate) struct RunState {
    /// The engine takes the events in in the order in which they are in the log.
    index_is_order: bool,
    /// `fail_fast` has seen what it waits for.
    stop: AtomicBool,
    next_index: AtomicUsize,
    pub(crate) not_events: AtomicUsize,
    pub(crate) ignored_fields: Mutex<BTreeSet<String>>,
    pub(crate) unreadable: Mutex<Unreadable>,
    fail_fast: Mutex<FailFast>,
}

/// The violations that `fail_fast` knows of. It stops at the first one that the whole log and a key
/// agree on. That may take one more event: one with the same timestamp from another host leaves
/// open which came first, and with it whether there is a violation.
#[derive(Default)]
struct FailFast {
    raised: BTreeMap<usize, Agreement>,
    settled: BTreeMap<usize, Agreement>,
}

/// Whether a monitor has a violation in the whole log and in one of the keys.
#[derive(Default)]
struct Agreement {
    whole_log: bool,
    key: bool,
}

impl Agreement {
    fn add(&mut self, scope: Scope) {
        match scope {
            Scope::WholeLog => self.whole_log = true,
            Scope::EachKey => self.key = true,
        }
    }

    /// Only one scope can see a violation on an event without a key.
    fn add_both(&mut self) {
        self.whole_log = true;
        self.key = true;
    }

    fn complete(&self) -> bool {
        self.whole_log && self.key
    }
}

/// The unreadable lines of a run.
#[derive(Default)]
pub(crate) struct Unreadable {
    pub(crate) problems: Problems,
    /// The first one of each input: its index and the timestamp before it.
    first: BTreeMap<u32, (usize, Option<u64>)>,
}

impl RunState {
    pub(crate) fn stopped(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }

    /// Numbers an event, or notes what the item says about the log.
    fn take_in(&self, item: LogItem) -> Option<Arc<LogEvent>> {
        match item {
            LogItem::Event(mut event) => {
                event.index = self.next_index.fetch_add(1, Ordering::Relaxed);
                Some(Arc::new(event))
            }
            LogItem::Unreadable(line) => {
                let index = self.next_index.fetch_add(1, Ordering::Relaxed);
                self.unreadable.lock().unwrap().add(line, index);
                None
            }
            LogItem::NotEvents(n) => {
                self.not_events.fetch_add(n, Ordering::Relaxed);
                None
            }
            LogItem::IgnoredField(name) => {
                self.ignored_fields.lock().unwrap().insert(name);
                None
            }
        }
    }

    /// Whether every unreadable line stands after `event`, so that what it hides came later.
    fn readable_up_to(&self, event: &LogEvent) -> bool {
        let unreadable = self.unreadable.lock().unwrap();
        unreadable.first.iter().all(|(input, (index, after_ts))| {
            let same_input = event.input.as_ref().map_or(0, |i| i.id) == *input;
            let ts = event.record.timestamp_ns;
            self.index_is_order
                && event.index < *index
                && (same_input || (ts.is_some() && ts < *after_ts))
        })
    }
}

impl Unreadable {
    fn add(&mut self, line: UnreadableLine, index: usize) {
        self.first
            .entry(line.input.id)
            .or_insert((index, line.after_ts));
        let kind = if line.truncated {
            ProblemKind::TruncatedLog
        } else {
            ProblemKind::UnreadableLine
        };
        let message = format!("{}:{}: {}", line.input.name, line.line, line.message);
        let mut problem = LogProblem::new(kind, message);
        problem.event_index = Some(index);
        problem.input = Some(line.input.name.clone());
        problem.line = Some(line.line);
        self.problems.add(&line.input.name, problem);
    }
}

/// What became of one monitor instance.
pub(crate) struct Outcome {
    pub(crate) monitor: usize,
    pub(crate) partition: Option<String>,
    pub(crate) observed: usize,
    pub(crate) violation: Option<Violation>,
    /// Empty if there is a violation or if the run was stopped.
    pub(crate) verdicts: Vec<MonitorVerdict>,
}

pub(crate) struct WorkerResult {
    pub(crate) events_processed: usize,
    pub(crate) duplicates: usize,
    /// Distinct keys, where having no key counts as one.
    pub(crate) partitions: usize,
    pub(crate) has_unkeyed: bool,
    pub(crate) outcomes: Vec<Outcome>,
    pub(crate) problems: Problems,
}

/// The latest events of a worker, to recognize one that is delivered again.
#[derive(Default)]
struct Recent {
    events: FxHashMap<u64, Arc<LogEvent>>,
    order: VecDeque<u64>,
}

enum Repeat {
    No,
    /// Timestamp, `seq` and `source` identify it as an event that was already delivered.
    Same,
    /// It equals this earlier event, and may be the same one or another one like it.
    Unclear(Arc<LogEvent>),
}

impl Recent {
    fn check(&mut self, event: &Arc<LogEvent>) -> Repeat {
        let r = &event.record;
        if r.timestamp_ns.is_none() && r.seq.is_none() {
            // Lines without a timestamp and a number do not say which event they are, and
            // `{"event":"eTick"}` may well happen twice. Each line counts as one event.
            return Repeat::No;
        }
        let mut hasher = FxHasher::default();
        (r.timestamp_ns, r.seq, &r.key, &r.event, &r.source).hash(&mut hasher);
        r.payload.hash(&mut hasher);
        let hash = hasher.finish();
        if let Some(earlier) = self.events.get(&hash)
            && earlier.record == *r
        {
            return if r.timestamp_ns.is_some() && r.seq.is_some() && r.source.is_some() {
                Repeat::Same
            } else {
                Repeat::Unclear(Arc::clone(earlier))
            };
        }
        if self.events.insert(hash, Arc::clone(event)).is_none() {
            self.order.push_back(hash);
        }
        if self.order.len() > REMEMBERED_EVENTS
            && let Some(oldest) = self.order.pop_front()
        {
            self.events.remove(&oldest);
        }
        Repeat::No
    }
}

struct Worker<'a, F> {
    factory: &'a F,
    config: &'a ObserveEngineConfig,
    state: &'a RunState,
    scope: Scope,
    partitions: FxHashMap<Option<String>, PartitionState>,
    delivery: Delivery<'a>,
}

/// The part of a [`Worker`] that hands events to monitors.
struct Delivery<'a> {
    config: &'a ObserveEngineConfig,
    state: &'a RunState,
    scope: Scope,
    recent: Recent,
    /// Violations that wait to be settled: the monitor's number and the event.
    unsettled: Vec<(usize, Arc<LogEvent>)>,
    events_processed: usize,
    duplicates: usize,
    has_unkeyed: bool,
    problems: Problems,
}

impl<'a, F: Fn() -> Vec<Box<dyn Monitor>>> Worker<'a, F> {
    fn new(
        factory: &'a F,
        config: &'a ObserveEngineConfig,
        state: &'a RunState,
        scope: Scope,
    ) -> Self {
        Self {
            factory,
            config,
            state,
            scope,
            partitions: FxHashMap::default(),
            delivery: Delivery {
                config,
                state,
                scope,
                recent: Recent::default(),
                unsettled: Vec::new(),
                events_processed: 0,
                duplicates: 0,
                has_unkeyed: false,
                problems: Problems::default(),
            },
        }
    }

    fn new_partition(&self, key: Option<&String>) -> PartitionState {
        let mut slots: Vec<MonitorSlot> =
            (self.factory)().into_iter().map(MonitorSlot::new).collect();
        for slot in &mut slots {
            if let Some(mut error) = slot.monitor.take_init_error() {
                if error.partition.is_none() {
                    error.partition = key.cloned();
                }
                slot.violation = Some(Violation {
                    error: *error,
                    event: None,
                    certain: true,
                });
                if self.config.fail_fast {
                    self.state.stop.store(true, Ordering::Release);
                }
            }
        }
        PartitionState {
            slots,
            sequencer: self.config.make_sequencer(),
        }
    }

    fn halted(&self) -> bool {
        self.config.fail_fast && self.state.stopped()
    }

    fn ingest(&mut self, event: Arc<LogEvent>) {
        if self.halted() {
            return;
        }
        let key = match self.scope {
            Scope::WholeLog => None,
            Scope::EachKey => event.record.key.clone(),
        };
        if !self.partitions.contains_key(&key) {
            let partition = self.new_partition(key.as_ref());
            self.partitions.insert(key.clone(), partition);
            if self.halted() {
                return;
            }
        }
        let partition = self.partitions.get_mut(&key).unwrap();
        let Some(sequencer) = partition.sequencer.as_mut() else {
            self.delivery.deliver(&mut partition.slots, &event);
            return;
        };
        let mut ready = Vec::new();
        sequencer.push(event, &mut ready);
        for event in &ready {
            self.delivery.deliver(&mut partition.slots, event);
        }
    }

    fn finish(mut self) -> WorkerResult {
        if self.scope == Scope::WholeLog && self.partitions.is_empty() {
            let partition = self.new_partition(None);
            self.partitions.insert(None, partition);
        }
        let mut partitions: Vec<_> = std::mem::take(&mut self.partitions).into_iter().collect();
        partitions.sort_by(|(a, _), (b, _)| a.cmp(b));

        // Flush any remaining buffered sequenced events per partition in deterministic key order.
        for (_, partition) in &mut partitions {
            for event in partition.sequencer.iter_mut().flat_map(|s| s.finish()) {
                self.delivery.deliver(&mut partition.slots, &event);
            }
        }
        self.delivery.settle_all();

        // When `fail_fast` halted observation early, healthy partitions were truncated mid-stream,
        // so skip EOF liveness/scenario verdicts to prevent spurious false-positive `HotAtEnd`.
        let halted = self.halted();
        let partition_count = partitions.len();
        let mut outcomes = Vec::new();
        for (key, partition) in partitions {
            for (monitor, slot) in partition.slots.into_iter().enumerate() {
                let verdicts = if halted || slot.violation.is_some() {
                    Vec::new()
                } else {
                    slot.monitor.finish(key.as_deref())
                };
                outcomes.push(Outcome {
                    monitor,
                    partition: key.clone(),
                    observed: slot.observed,
                    violation: slot.violation,
                    verdicts,
                });
            }
        }
        WorkerResult {
            events_processed: self.delivery.events_processed,
            duplicates: self.delivery.duplicates,
            partitions: partition_count,
            has_unkeyed: self.delivery.has_unkeyed,
            outcomes,
            problems: self.delivery.problems,
        }
    }
}

impl Delivery<'_> {
    fn deliver(&mut self, slots: &mut [MonitorSlot], event: &Arc<LogEvent>) {
        self.settle_before(event);
        if self.config.fail_fast && self.state.stopped() {
            return;
        }
        let repeat = self.recent.check(event);
        if matches!(repeat, Repeat::Same) {
            self.duplicates += 1;
            return;
        }
        let lines_in_order = self.config.lines_in_order();
        let record = &event.record;
        self.events_processed += 1;
        self.has_unkeyed |= record.key.is_none();

        let mut observed = false;
        let mut bad_payload = None;
        for (number, slot) in slots.iter_mut().enumerate() {
            if !slot.monitor.observes(&record.event) {
                continue;
            }
            observed = true;
            slot.observed += 1;
            if let Some((kind, message)) = slot.check_order(event, lines_in_order) {
                let name = slot.monitor.name();
                let problem = LogProblem::new(kind, message).at(event).of_monitor(name);
                self.problems.add(name, problem);
            }
            if matches!(repeat, Repeat::Unclear(_)) {
                slot.miss(event, lines_in_order);
            }
            if slot.violation.is_some() {
                continue;
            }
            let Err(mut error) = slot.monitor.on_event(record, event.index) else {
                continue;
            };
            // A payload of the wrong type never reached the spec, so it did not violate it.
            if let Err(RecordError::BadPayload(message)) = slot.monitor.check_record(record) {
                bad_payload = Some(message);
                slot.miss(event, lines_in_order);
                continue;
            }
            if error.partition.is_none() {
                error.partition = record.key.clone();
            }
            let certain = !slot.in_doubt && self.state.readable_up_to(event);
            slot.violation = Some(Violation {
                error: *error,
                event: Some(Arc::clone(event)),
                certain,
            });
            if self.config.fail_fast && certain {
                self.unsettled.push((number, Arc::clone(event)));
                let mut fail_fast = self.state.fail_fast.lock().unwrap();
                self.agree(fail_fast.raised.entry(number).or_default(), event);
            }
        }

        if !observed {
            match check_record(slots, event) {
                Ok(()) => {}
                Err(RecordError::BadPayload(message)) => bad_payload = Some(message),
                Err(RecordError::UnknownEvent) => {
                    for slot in slots.iter_mut() {
                        slot.miss(event, lines_in_order);
                    }
                    let problem = LogProblem::new(
                        ProblemKind::UnknownEvent,
                        format!(
                            "the P program does not declare {event}: declare it, or filter it out \
                             of the log"
                        ),
                    );
                    self.problems.add(&record.event, problem.at(event));
                }
            }
        }
        if let Some(message) = bad_payload {
            let problem = LogProblem::new(
                ProblemKind::BadPayload,
                format!("the payload of {event} does not have the declared type: {message}"),
            );
            self.problems.add(&record.event, problem.at(event));
        }
        if let Repeat::Unclear(earlier) = repeat {
            let problem = LogProblem::new(
                ProblemKind::PossibleDuplicate,
                format!(
                    "{event} equals {earlier}: without timestamp_ns, seq and source the log does \
                     not say whether this is one event or two"
                ),
            );
            self.problems.add(&record.event, problem.at(event));
        }
        self.drop_undone(slots);
    }

    /// Settles the violations that `event` can no longer undo, because it came later.
    fn settle_before(&mut self, event: &LogEvent) {
        let lines_in_order = self.config.lines_in_order();
        for (number, violating) in std::mem::take(&mut self.unsettled) {
            if order_between(&violating, event, lines_in_order) == Order::Known {
                self.settle(number, &violating);
            } else {
                self.unsettled.push((number, violating));
            }
        }
    }

    /// Forgets the violations in `slots` that turned out to be uncertain.
    fn drop_undone(&mut self, slots: &[MonitorSlot]) {
        self.unsettled.retain(|(number, violating)| {
            let undone = slots[*number].violation.as_ref().is_some_and(|v| {
                !v.certain && v.event.as_ref().is_some_and(|e| Arc::ptr_eq(e, violating))
            });
            if undone {
                self.state.fail_fast.lock().unwrap().raised.remove(number);
            }
            !undone
        });
    }

    fn settle_all(&mut self) {
        for (number, violating) in std::mem::take(&mut self.unsettled) {
            self.settle(number, &violating);
        }
    }

    fn settle(&self, number: usize, violating: &LogEvent) {
        let mut fail_fast = self.state.fail_fast.lock().unwrap();
        let settled = fail_fast.settled.entry(number).or_default();
        self.agree(settled, violating);
        if settled.complete() {
            self.state.stop.store(true, Ordering::Release);
        }
    }

    fn agree(&self, agreement: &mut Agreement, violating: &LogEvent) {
        if self.config.per_key || violating.record.key.is_none() {
            agreement.add_both();
        } else {
            agreement.add(self.scope);
        }
    }
}

/// Whether some monitor's program declares the event, with a payload of this type.
fn check_record(slots: &mut [MonitorSlot], event: &LogEvent) -> Result<(), RecordError> {
    let mut result = Ok(());
    for slot in slots {
        match slot.monitor.check_record(&event.record) {
            Ok(()) => return Ok(()),
            Err(RecordError::UnknownEvent) if result.is_err() => {}
            Err(e) => result = Err(e),
        }
    }
    result
}

type Batch = Vec<Arc<LogEvent>>;

/// Thread-safe, clonable handle used by parallel producers (such as multi-file parsers in
/// `p-observe-io`) to push [`LogItem`]s directly into key-partitioned worker shards.
#[derive(Clone)]
pub struct ShardDispatcher {
    /// The worker that sees the whole log, unless the run is only per key.
    whole_log: Option<SyncSender<Batch>>,
    shards: Vec<SyncSender<Batch>>,
    state: Arc<RunState>,
    batch_size: usize,
}

impl ShardDispatcher {
    /// Creates a thread-local buffered sender wrapping this dispatcher.
    pub fn local_buffer(&self) -> LocalShardBuffer {
        LocalShardBuffer {
            dispatcher: self.clone(),
            whole_log: Batch::new(),
            shards: vec![Batch::new(); self.shards.len()],
        }
    }

    /// Returns `true` if `fail_fast` has seen a violation and all producers should halt early.
    #[inline]
    pub fn should_stop(&self) -> bool {
        self.state.stopped()
    }

    /// Tells a `fail_fast` run that no more events are arriving at the moment, so that it does not
    /// wait for one that might come before the violation it has seen.
    pub fn input_is_idle(&self) {
        let fail_fast = self.state.fail_fast.lock().unwrap();
        if fail_fast.raised.values().any(Agreement::complete) {
            self.state.stop.store(true, Ordering::Release);
        }
    }
}

/// Per-producer batching buffer that amortizes channel sends across `batch_size` events per shard.
pub struct LocalShardBuffer {
    dispatcher: ShardDispatcher,
    whole_log: Batch,
    shards: Vec<Batch>,
}

impl LocalShardBuffer {
    /// Returns `true` if `fail_fast` has signaled all producers to halt early.
    #[inline]
    pub fn should_stop(&self) -> bool {
        self.dispatcher.should_stop()
    }

    /// Buffers an event into its deterministic shard batch, flushing when the batch is full.
    pub fn push(&mut self, item: impl Into<LogItem>) {
        if self.should_stop() {
            return;
        }
        let Some(event) = self.dispatcher.state.take_in(item.into()) else {
            return;
        };
        let limit = self.dispatcher.batch_size;
        if let Some(sender) = &self.dispatcher.whole_log {
            self.whole_log.push(Arc::clone(&event));
            if self.whole_log.len() >= limit {
                let _ = sender.send(std::mem::take(&mut self.whole_log));
            }
            if event.record.key.is_none() {
                return;
            }
        }
        let shard = shard_for_opt_key(event.record.key.as_deref(), self.shards.len());
        let batch = &mut self.shards[shard];
        batch.push(event);
        if batch.len() >= limit {
            let _ = self.dispatcher.shards[shard].send(std::mem::take(batch));
        }
    }

    /// Flushes all partially filled shard batches to their worker threads.
    pub fn flush(&mut self) {
        let senders = self.dispatcher.whole_log.iter();
        let batches = std::iter::once(&mut self.whole_log);
        let whole_log = senders.zip(batches);
        let shards = self.dispatcher.shards.iter().zip(&mut self.shards);
        for (sender, batch) in whole_log.chain(shards) {
            if !batch.is_empty() {
                let _ = sender.send(std::mem::take(batch));
            }
        }
    }
}

impl Drop for LocalShardBuffer {
    fn drop(&mut self) {
        self.flush();
    }
}

/// Key-partitioned massively parallel `PObserve` runtime monitoring engine.
pub struct ParallelObserveEngine<F> {
    factory: F,
    config: ObserveEngineConfig,
}

impl<F> ParallelObserveEngine<F>
where
    F: Fn() -> Vec<Box<dyn Monitor>> + Send + Sync,
{
    /// Creates a new engine with monitor factory `factory` and configuration `config`.
    pub fn new(factory: F, config: ObserveEngineConfig) -> Self {
        Self { factory, config }
    }

    /// Returns the active [`ObserveEngineConfig`].
    pub fn config(&self) -> &ObserveEngineConfig {
        &self.config
    }

    /// Observes a slice of [`EventRecord`](crate::EventRecord)s and produces a deterministic
    /// [`ObserveReport`].
    pub fn observe_slice(&self, events: &[crate::EventRecord]) -> ObserveReport {
        self.observe_iter(events.iter().cloned())
    }

    /// Observes events, or whatever else a log holds, across `config.workers` key-partitioned
    /// shards.
    pub fn observe_iter<I>(&self, items: I) -> ObserveReport
    where
        I: IntoIterator<Item: Into<LogItem>>,
    {
        let state = Arc::new(RunState {
            index_is_order: self.config.lines_in_order(),
            ..RunState::default()
        });
        if self.config.workers > 1 {
            return self
                .run(state, |dispatcher| {
                    let mut buf = dispatcher.local_buffer();
                    for item in items {
                        if buf.should_stop() {
                            break;
                        }
                        buf.push(item);
                    }
                    Ok::<(), std::convert::Infallible>(())
                })
                .expect("infallible iterator feeder cannot return Err");
        }

        let mut whole_log = (!self.config.per_key).then(|| self.worker(&state, Scope::WholeLog));
        let mut each_key = self.worker(&state, Scope::EachKey);
        for item in items {
            if state.stopped() {
                break;
            }
            let Some(event) = state.take_in(item.into()) else {
                continue;
            };
            if let Some(whole_log) = &mut whole_log {
                whole_log.ingest(Arc::clone(&event));
                if event.record.key.is_none() {
                    continue;
                }
            }
            each_key.ingest(event);
        }
        self.finalize(
            &state,
            whole_log.map(Worker::finish),
            vec![each_key.finish()],
        )
    }

    /// Runs `feeder` against a live pool of `workers` key-partitioned monitor threads, enabling
    /// multi-threaded producers (e.g. parallel file or TCP readers) to stream directly into shards.
    pub fn observe_with_parallel_feeder<E, Feed>(&self, feeder: Feed) -> Result<ObserveReport, E>
    where
        Feed: FnOnce(ShardDispatcher) -> Result<(), E>,
    {
        self.run(Arc::default(), feeder)
    }

    fn run<E, Feed>(&self, state: Arc<RunState>, feeder: Feed) -> Result<ObserveReport, E>
    where
        Feed: FnOnce(ShardDispatcher) -> Result<(), E>,
    {
        std::thread::scope(|scope| {
            let spawn = |worker_scope: Scope| {
                let (tx, rx) = mpsc::sync_channel::<Batch>(DEFAULT_CHANNEL_BOUND);
                let state = Arc::clone(&state);
                let handle = scope.spawn(move || {
                    let mut worker = self.worker(&state, worker_scope);
                    while let Ok(batch) = rx.recv() {
                        for event in batch {
                            worker.ingest(event);
                        }
                    }
                    worker.finish()
                });
                (tx, handle)
            };
            let whole_log = (!self.config.per_key).then(|| spawn(Scope::WholeLog));
            let (senders, handles): (Vec<_>, Vec<_>) = (0..self.config.workers.max(1))
                .map(|_| spawn(Scope::EachKey))
                .unzip();
            let (whole_sender, whole_handle) = whole_log.unzip();

            // The dispatcher drops at the end of the feeder, which closes all channels.
            let fed = feeder(ShardDispatcher {
                whole_log: whole_sender,
                shards: senders,
                state: Arc::clone(&state),
                batch_size: self.config.batch_size.max(1),
            });

            let join = |handle: std::thread::ScopedJoinHandle<'_, WorkerResult>| {
                handle.join().expect("p-observe worker thread panicked")
            };
            let whole_log = whole_handle.map(join);
            let each_key = handles.into_iter().map(join).collect();
            fed?;
            Ok(self.finalize(&state, whole_log, each_key))
        })
    }

    fn worker<'a>(&'a self, state: &'a RunState, scope: Scope) -> Worker<'a, F> {
        Worker::new(&self.factory, &self.config, state, scope)
    }

    fn finalize(
        &self,
        state: &RunState,
        mut whole_log: Option<WorkerResult>,
        each_key: Vec<WorkerResult>,
    ) -> ObserveReport {
        // With `per_key` and no events there is no instance yet that could report a failing start
        // state or a hot one.
        if each_key.iter().all(|r| r.outcomes.is_empty()) && whole_log.is_none() {
            whole_log = Some(self.worker(state, Scope::WholeLog).finish());
        }
        let monitors = (self.factory)();
        summary::report(&monitors, &self.config, state, whole_log, each_key)
    }
}
