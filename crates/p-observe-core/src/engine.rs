//! Massively parallel key-partitioned `PObserve` runtime monitoring engine.
//!
//! Works identically with zero-compile [`crate::VmMonitor`] instances and compiled native Rust
//! `p-rust-emit` monitors behind the unified [`Monitor`] trait.
//!
//! - Deterministic shard routing (`FxHasher(key) % workers`) guarantees every event for a
//!   partition key is processed in exact order on a single worker thread with zero lock
//!   contention between partitions.
//! - Uses `std::thread::scope` and bounded batched `mpsc::sync_channel` queues with
//!   `#![forbid(unsafe_code)]` and zero OS I/O.

use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, SyncSender};

use rustc_hash::{FxHashMap, FxHasher};

use crate::sequencer::WindowedSequencer;
use crate::{
    EventRecord, Monitor, MonitorError, MonitorVerdict, OBSERVE_SCHEMA_VERSION, ObserveReport,
};

/// Default batch size amortized per channel send in multi-worker mode.
pub const DEFAULT_BATCH_SIZE: usize = 256;

/// Default bounded channel queue depth (in batches) per worker thread.
const DEFAULT_CHANNEL_BOUND: usize = 64;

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
    /// If `true`, halts observation immediately on the first violation across any partition.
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

    pub fn with_fail_fast(mut self, fail_fast: bool) -> Self {
        self.fail_fast = fail_fast;
        self
    }

    pub fn with_batch_size(mut self, batch_size: usize) -> Self {
        self.batch_size = batch_size.max(1);
        self
    }

    fn make_sequencer(&self) -> Option<WindowedSequencer> {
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
    if workers <= 1 {
        return 0;
    }
    let mut hasher = FxHasher::default();
    key.hash(&mut hasher);
    (hasher.finish() as usize) % workers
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

struct MonitorSlot {
    monitor: Box<dyn Monitor>,
    faulted: bool,
}

struct PartitionState {
    monitors: Vec<MonitorSlot>,
    sequencer: Option<WindowedSequencer>,
}

struct WorkerResult {
    events_processed: usize,
    partitions: usize,
    monitor_names: Vec<String>,
    errors: Vec<MonitorError>,
    verdicts: Vec<MonitorVerdict>,
}

struct ShardWorker<'a, F: Fn() -> Vec<Box<dyn Monitor>> + Send + Sync> {
    factory: &'a F,
    config: &'a ObserveEngineConfig,
    stop: &'a AtomicBool,
    partitions: FxHashMap<Option<String>, PartitionState>,
    events_processed: usize,
    monitor_names: Vec<String>,
    errors: Vec<MonitorError>,
    ready_buf: Vec<(usize, EventRecord)>,
}

impl<'a, F: Fn() -> Vec<Box<dyn Monitor>> + Send + Sync> ShardWorker<'a, F> {
    fn new(factory: &'a F, config: &'a ObserveEngineConfig, stop: &'a AtomicBool) -> Self {
        Self {
            factory,
            config,
            stop,
            partitions: FxHashMap::default(),
            events_processed: 0,
            monitor_names: Vec::new(),
            errors: Vec::new(),
            ready_buf: Vec::new(),
        }
    }

    fn ingest(&mut self, event_index: usize, record: EventRecord) {
        if self.config.fail_fast && self.stop.load(Ordering::Acquire) {
            return;
        }

        let key = record.key.clone();
        if !self.partitions.contains_key(&key) {
            let mons = (self.factory)();
            if self.monitor_names.is_empty() {
                self.monitor_names = mons.iter().map(|m| m.name().to_string()).collect();
            }
            let mut slots = Vec::with_capacity(mons.len());
            for mut monitor in mons {
                if let Some(mut err) = monitor.take_init_error() {
                    if err.partition.is_none() {
                        err.partition = key.clone();
                    }
                    self.errors.push(*err);
                    if self.config.fail_fast {
                        self.stop.store(true, Ordering::Release);
                    }
                    slots.push(MonitorSlot {
                        monitor,
                        faulted: true,
                    });
                } else {
                    slots.push(MonitorSlot {
                        monitor,
                        faulted: false,
                    });
                }
            }
            self.partitions.insert(
                key.clone(),
                PartitionState {
                    monitors: slots,
                    sequencer: self.config.make_sequencer(),
                },
            );
            if self.config.fail_fast && self.stop.load(Ordering::Acquire) {
                return;
            }
        }

        let pstate = self.partitions.get_mut(&key).unwrap();
        if let Some(seq) = pstate.sequencer.as_mut() {
            self.ready_buf.clear();
            seq.push_indexed_into(event_index, record, &mut self.ready_buf);
            for idx in 0..self.ready_buf.len() {
                let (ev_idx, rec) = &self.ready_buf[idx];
                Self::dispatch_to_partition(
                    rec.key.as_deref(),
                    &mut pstate.monitors,
                    rec,
                    *ev_idx,
                    self.config.fail_fast,
                    self.stop,
                    &mut self.events_processed,
                    &mut self.errors,
                );
                if self.config.fail_fast && self.stop.load(Ordering::Acquire) {
                    return;
                }
            }
        } else {
            Self::dispatch_to_partition(
                key.as_deref(),
                &mut pstate.monitors,
                &record,
                event_index,
                self.config.fail_fast,
                self.stop,
                &mut self.events_processed,
                &mut self.errors,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn dispatch_to_partition(
        key: Option<&str>,
        monitors: &mut [MonitorSlot],
        record: &EventRecord,
        event_index: usize,
        fail_fast: bool,
        stop: &AtomicBool,
        events_processed: &mut usize,
        errors: &mut Vec<MonitorError>,
    ) {
        *events_processed += 1;
        for slot in monitors.iter_mut() {
            if slot.faulted {
                continue;
            }
            if !slot.monitor.observes(&record.event) {
                continue;
            }
            if let Err(mut err) = slot.monitor.on_event(record, event_index) {
                if err.partition.is_none() {
                    err.partition = key.map(str::to_string);
                }
                slot.faulted = true;
                errors.push(*err);
                if fail_fast {
                    stop.store(true, Ordering::Release);
                    return;
                }
            }
        }
    }

    fn finish(mut self) -> WorkerResult {
        let mut keys: Vec<Option<String>> = self.partitions.keys().cloned().collect();
        keys.sort();

        // Flush any remaining buffered sequenced events per partition in deterministic key order.
        if !(self.config.fail_fast && self.stop.load(Ordering::Acquire)) {
            for key in &keys {
                let pstate = self.partitions.get_mut(key).unwrap();
                if let Some(seq) = pstate.sequencer.as_mut() {
                    let drained = seq.finish_indexed();
                    for (ev_idx, rec) in &drained {
                        Self::dispatch_to_partition(
                            key.as_deref(),
                            &mut pstate.monitors,
                            rec,
                            *ev_idx,
                            self.config.fail_fast,
                            self.stop,
                            &mut self.events_processed,
                            &mut self.errors,
                        );
                        if self.config.fail_fast && self.stop.load(Ordering::Acquire) {
                            break;
                        }
                    }
                }
                if self.config.fail_fast && self.stop.load(Ordering::Acquire) {
                    break;
                }
            }
        }

        // Collect end-of-stream liveness/scenario verdicts from non-faulted monitors.
        // When `fail_fast` halted observation early, healthy partitions were truncated mid-stream,
        // so skip EOF liveness/scenario verdicts to prevent spurious false-positive `HotAtEnd`.
        let mut verdicts = Vec::new();
        if !(self.config.fail_fast && self.stop.load(Ordering::Acquire)) {
            for key in &keys {
                let pstate = &self.partitions[key];
                let part_opt = key.as_deref();
                for slot in &pstate.monitors {
                    if slot.faulted {
                        continue;
                    }
                    verdicts.extend(slot.monitor.finish(part_opt));
                }
            }
        }

        WorkerResult {
            events_processed: self.events_processed,
            partitions: self.partitions.len(),
            monitor_names: self.monitor_names,
            errors: self.errors,
            verdicts,
        }
    }
}

/// Thread-safe, clonable handle used by parallel producers (such as multi-file parsers in
/// `p-observe-io`) to push [`EventRecord`]s directly into key-partitioned worker shards.
#[derive(Clone)]
pub struct ShardDispatcher {
    senders: Vec<SyncSender<Vec<(usize, EventRecord)>>>,
    next_index: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    batch_size: usize,
    fail_fast: bool,
}

impl ShardDispatcher {
    /// Creates a thread-local buffered sender wrapping this dispatcher.
    pub fn local_buffer(&self) -> LocalShardBuffer {
        let n = self.senders.len();
        LocalShardBuffer {
            dispatcher: self.clone(),
            batches: (0..n)
                .map(|_| Vec::with_capacity(self.batch_size))
                .collect(),
        }
    }

    /// Returns `true` if `fail_fast` was triggered by any worker.
    #[inline]
    pub fn should_stop(&self) -> bool {
        self.fail_fast && self.stop.load(Ordering::Acquire)
    }

    /// Pushes a single event immediately (prefer [`Self::local_buffer`] for high throughput).
    pub fn send_one(&self, record: EventRecord) {
        if self.should_stop() {
            return;
        }
        let idx = self.next_index.fetch_add(1, Ordering::Relaxed);
        let shard = shard_for_opt_key(record.key.as_deref(), self.senders.len());
        let _ = self.senders[shard].send(vec![(idx, record)]);
    }
}

/// Per-producer batching buffer that amortizes channel sends across `batch_size` events per shard.
pub struct LocalShardBuffer {
    dispatcher: ShardDispatcher,
    batches: Vec<Vec<(usize, EventRecord)>>,
}

impl LocalShardBuffer {
    /// Returns `true` if `fail_fast` has signaled all producers to halt early.
    #[inline]
    pub fn should_stop(&self) -> bool {
        self.dispatcher.should_stop()
    }

    /// Buffers `record` into its deterministic shard batch, flushing when the batch is full.
    pub fn push(&mut self, record: EventRecord) {
        if self.should_stop() {
            return;
        }
        let idx = self.dispatcher.next_index.fetch_add(1, Ordering::Relaxed);
        let shard = shard_for_opt_key(record.key.as_deref(), self.batches.len());
        let batch = &mut self.batches[shard];
        batch.push((idx, record));
        if batch.len() >= self.dispatcher.batch_size {
            let full = std::mem::replace(batch, Vec::with_capacity(self.dispatcher.batch_size));
            let _ = self.dispatcher.senders[shard].send(full);
        }
    }

    /// Flushes all partially filled shard batches to their worker threads.
    pub fn flush(&mut self) {
        for (shard, batch) in self.batches.iter_mut().enumerate() {
            if !batch.is_empty() {
                let pending = std::mem::take(batch);
                let _ = self.dispatcher.senders[shard].send(pending);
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

    /// Observes a slice of [`EventRecord`]s and produces a deterministic [`ObserveReport`].
    pub fn observe_slice(&self, events: &[EventRecord]) -> ObserveReport {
        self.observe_iter(events.iter().cloned())
    }

    /// Observes any iterator of [`EventRecord`]s across `config.workers` key-partitioned shards.
    pub fn observe_iter<I>(&self, events: I) -> ObserveReport
    where
        I: IntoIterator<Item = EventRecord>,
    {
        if self.config.workers <= 1 {
            let stop = AtomicBool::new(false);
            let mut worker = ShardWorker::new(&self.factory, &self.config, &stop);
            for (idx, record) in events.into_iter().enumerate() {
                if self.config.fail_fast && stop.load(Ordering::Acquire) {
                    break;
                }
                worker.ingest(idx, record);
            }
            return self.finalize_results(vec![worker.finish()]);
        }

        self.observe_with_parallel_feeder(|dispatcher| {
            let mut buf = dispatcher.local_buffer();
            for record in events {
                if buf.should_stop() {
                    break;
                }
                buf.push(record);
            }
            buf.flush();
            Ok::<(), std::convert::Infallible>(())
        })
        .expect("infallible iterator feeder cannot return Err")
    }

    /// Runs `feeder` against a live pool of `workers` key-partitioned monitor threads, enabling
    /// multi-threaded producers (e.g. parallel file or TCP readers) to stream directly into shards.
    pub fn observe_with_parallel_feeder<E, Feed>(&self, feeder: Feed) -> Result<ObserveReport, E>
    where
        Feed: FnOnce(ShardDispatcher) -> Result<(), E>,
    {
        let workers = self.config.workers.max(1);
        let stop = Arc::new(AtomicBool::new(false));
        let next_index = Arc::new(AtomicUsize::new(0));

        let mut senders = Vec::with_capacity(workers);
        let mut receivers = Vec::with_capacity(workers);
        for _ in 0..workers {
            let (tx, rx) = mpsc::sync_channel::<Vec<(usize, EventRecord)>>(DEFAULT_CHANNEL_BOUND);
            senders.push(tx);
            receivers.push(rx);
        }

        let dispatcher = ShardDispatcher {
            senders,
            next_index,
            stop: Arc::clone(&stop),
            batch_size: self.config.batch_size.max(1),
            fail_fast: self.config.fail_fast,
        };

        let factory = &self.factory;
        let config = &self.config;

        let (feed_res, worker_results) = std::thread::scope(|scope| {
            let mut handles = Vec::with_capacity(workers);
            for rx in receivers {
                let stop_ref = Arc::clone(&stop);
                handles.push(scope.spawn(move || {
                    let mut worker = ShardWorker::new(factory, config, &stop_ref);
                    while let Ok(batch) = rx.recv() {
                        for (idx, rec) in batch {
                            worker.ingest(idx, rec);
                        }
                    }
                    worker.finish()
                }));
            }

            // Execute producer; `dispatcher` drops at end of closure, closing all channels.
            let res = feeder(dispatcher);

            let mut results = Vec::with_capacity(handles.len());
            for h in handles {
                results.push(h.join().expect("p-observe worker thread panicked"));
            }
            (res, results)
        });

        feed_res?;
        Ok(self.finalize_results(worker_results))
    }

    fn finalize_results(&self, results: Vec<WorkerResult>) -> ObserveReport {
        let mut events_processed = 0usize;
        let mut partitions = 0usize;
        let mut monitors = Vec::new();
        let mut errors = Vec::new();
        let mut verdicts = Vec::new();

        for r in results {
            events_processed += r.events_processed;
            partitions += r.partitions;
            if monitors.is_empty() && !r.monitor_names.is_empty() {
                monitors = r.monitor_names;
            }
            errors.extend(r.errors);
            verdicts.extend(r.verdicts);
        }

        // On 0-event streams, still instantiate each monitor to check start-state `entry` errors
        // AND evaluate end-of-stream `HotAtEnd` / `ScenarioUnsatisfied` verdicts.
        if monitors.is_empty() {
            for mut m in (self.factory)() {
                monitors.push(m.name().to_string());
                if let Some(err) = m.take_init_error() {
                    errors.push(*err);
                } else {
                    verdicts.extend(m.finish(None));
                }
            }
        }

        errors.sort_by(|a, b| {
            a.partition
                .cmp(&b.partition)
                .then_with(|| a.event_index.cmp(&b.event_index))
                .then_with(|| a.monitor.cmp(&b.monitor))
        });

        verdicts.sort_by(|a, b| verdict_sort_key(a).cmp(&verdict_sort_key(b)));

        let has_hot_at_end = verdicts
            .iter()
            .any(|v| matches!(v, MonitorVerdict::HotAtEnd { .. }));
        let ok = errors.is_empty() && !has_hot_at_end;

        ObserveReport {
            schema_version: OBSERVE_SCHEMA_VERSION,
            ok,
            events_processed,
            partitions,
            monitors,
            errors,
            verdicts,
        }
    }
}

fn verdict_sort_key(v: &MonitorVerdict) -> (Option<&str>, &str, &str) {
    match v {
        MonitorVerdict::Ok { monitor, state } => (None, monitor.as_str(), state.as_str()),
        MonitorVerdict::HotAtEnd {
            monitor,
            state,
            partition,
        }
        | MonitorVerdict::ScenarioSatisfied {
            monitor,
            state,
            partition,
        }
        | MonitorVerdict::ScenarioUnsatisfied {
            monitor,
            state,
            partition,
        } => (partition.as_deref(), monitor.as_str(), state.as_str()),
    }
}
