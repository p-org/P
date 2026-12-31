#![forbid(unsafe_code)]
//! Multi-threaded OS I/O adapters for parallel Rust `PObserve` (JSONL/OTel files, `--stdin`, TCP).
//!
//! All filesystem, stdin, and network socket operations live strictly in this crate while
//! `p-observe-core` and `p-driver` remain 100% pure and zero-I/O.

use std::collections::HashSet;
use std::fmt;
use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use p_driver::{CompileOptions, Host, compile};
use p_observe_core::{
    Input, InputMerger, KWayMerger, LocalShardBuffer, LogEvent, LogItem, Monitor,
    ObserveEngineConfig, ObserveReport, ParallelObserveEngine, ShardDispatcher, UnreadableLine,
    VmMonitorFactory, WireFormat, parse_line,
};
use p_vm::ForeignRegistry;
use p_vm::code::Code;

pub use p_observe_core::ObserveVerdict;

/// Wire input format for `p-observe-io` adapters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InputFormat {
    Jsonl,
    Otel,
    #[default]
    Auto,
}

impl From<InputFormat> for WireFormat {
    fn from(fmt: InputFormat) -> Self {
        match fmt {
            InputFormat::Jsonl => WireFormat::Jsonl,
            InputFormat::Otel => WireFormat::Otel,
            InputFormat::Auto => WireFormat::Auto,
        }
    }
}

/// Default maximum byte length of a single JSONL / OTel input line (16 MiB) guarding against
/// unbounded memory growth on hostile or malformed streams lacking newline delimiters.
pub const DEFAULT_MAX_LINE_BYTES: usize = 16 * 1024 * 1024;

/// Maximum number of concurrent live TCP client reader threads accepted simultaneously.
const DEFAULT_MAX_CONCURRENT_TCP_CONNECTIONS: usize = 256;

/// How long a TCP connection may send nothing before others stop waiting for its events (or
/// `window_ns`, if that is longer). An older event that it sends later is reported as out of order.
const SILENT_CONNECTION: Duration = Duration::from_secs(1);

/// Read timeout of a TCP connection. When no connection has sent anything for this long,
/// `fail_fast` no longer waits for an event that may belong before the violation it has seen.
const TCP_READ_TIMEOUT: Duration = Duration::from_millis(50);

/// Configuration for `p-observe-io` file, reader, and TCP observation adapters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObserveIoConfig {
    /// Number of key-partitioned worker threads (`<= 1` runs single-threaded).
    pub workers: usize,
    /// Optional sliding reorder window in nanoseconds, for each input and partition.
    pub window_ns: Option<u64>,
    /// Optional hard buffer cap per partition when `window_ns` is set.
    pub max_buffer: Option<usize>,
    /// Offline total-sort mode for unsorted log files.
    pub sort_unsorted: bool,
    /// Check each key on its own only ([`ObserveEngineConfig::per_key`]).
    pub per_key: bool,
    /// Stop on the first violation across any partition.
    pub fail_fast: bool,
    /// Wire format of input lines (`Jsonl`, `Otel`, or `Auto`).
    pub format: InputFormat,
    /// Optional subset of monitor names to run (empty = all `spec`/`scenario` monitors).
    pub monitor_names: Vec<String>,
    /// Runs the specs of this test, with the arguments that they have there.
    pub test: Option<String>,
    /// Maximum allowed byte length per input line across file, stdin, and TCP readers.
    pub max_line_bytes: usize,
}

impl Default for ObserveIoConfig {
    fn default() -> Self {
        Self {
            workers: 1,
            window_ns: None,
            max_buffer: None,
            sort_unsorted: false,
            per_key: false,
            fail_fast: false,
            format: InputFormat::Auto,
            monitor_names: Vec::new(),
            test: None,
            max_line_bytes: DEFAULT_MAX_LINE_BYTES,
        }
    }
}

impl ObserveIoConfig {
    pub fn to_engine_config(&self) -> ObserveEngineConfig {
        let mut cfg = ObserveEngineConfig::default()
            .with_workers(self.workers.max(1))
            .with_sort_all(self.sort_unsorted)
            .with_per_key(self.per_key)
            .with_fail_fast(self.fail_fast);
        if let Some(w) = self.window_ns {
            cfg = cfg.with_window_ns(w);
        }
        if let Some(cap) = self.max_buffer {
            cfg = cfg.with_max_buffer(cap);
        }
        cfg
    }
}

// ---------------------------------------------------------------------------
// OS filesystem `Host` bridge for compiling `.pproj` / `.p` projects
// ---------------------------------------------------------------------------

struct OsHost;

impl Host for OsHost {
    fn read_to_string(&self, path: &str) -> Result<String, String> {
        fs::read_to_string(path).map_err(|e| format!("failed to read '{path}': {e}"))
    }

    fn exists(&self, path: &str) -> bool {
        Path::new(path).exists()
    }

    fn is_dir(&self, path: &str) -> bool {
        Path::new(path).is_dir()
    }

    fn read_dir(&self, dir: &str) -> Result<Vec<String>, String> {
        let entries = fs::read_dir(dir).map_err(|e| format!("failed to read dir '{dir}': {e}"))?;
        let mut out = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|e| format!("dir entry error in '{dir}': {e}"))?;
            out.push(entry.path().to_string_lossy().into_owned());
        }
        out.sort();
        Ok(out)
    }

    fn canonicalize(&self, path: &str) -> Result<String, String> {
        fs::canonicalize(path)
            .map(|p| p.to_string_lossy().into_owned())
            .map_err(|e| format!("failed to canonicalize '{path}': {e}"))
    }

    fn write_file(&mut self, path: &str, contents: &str) -> Result<(), String> {
        fs::write(path, contents).map_err(|e| format!("failed to write '{path}': {e}"))
    }

    fn write_stdout(&mut self, _text: &str) {}

    fn write_stderr(&mut self, _text: &str) {}
}

/// Compiles a `.pproj` file or explicit list of `.p` files via `p-driver` and returns a
/// reusable, `Send + Sync` [`VmMonitorFactory`].
pub fn compile_p_project_to_factory(
    pproj: Option<&Path>,
    pfiles: &[PathBuf],
    monitor_names: &[String],
    registry: Arc<ForeignRegistry>,
) -> Result<VmMonitorFactory, String> {
    VmMonitorFactory::from_code(compile_p_project(pproj, pfiles)?, monitor_names, registry)
}

/// Compiles as [`compile_p_project_to_factory`] does, for the specs that `config` names.
fn factory_for(
    pproj: Option<&Path>,
    pfiles: &[PathBuf],
    config: &ObserveIoConfig,
) -> Result<VmMonitorFactory, String> {
    let code = compile_p_project(pproj, pfiles)?;
    let (names, registry) = (&config.monitor_names, Arc::new(ForeignRegistry::new()));
    match &config.test {
        Some(test) => VmMonitorFactory::from_test(code, test, names, registry),
        None => VmMonitorFactory::from_code(code, names, registry),
    }
}

fn compile_p_project(pproj: Option<&Path>, pfiles: &[PathBuf]) -> Result<Arc<Code>, String> {
    let opts = CompileOptions {
        pproj: pproj.map(|p| p.to_string_lossy().into_owned()),
        pfiles: pfiles
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect(),
        ignore_foreign_files: true,
        ..CompileOptions::default()
    };

    let host = OsHost;
    let out = compile(&host, &opts);
    if !out.ok {
        let msgs: Vec<String> = out.diagnostics.iter().map(|d| d.message.clone()).collect();
        return Err(format!("P compilation failed: {}", msgs.join("; ")));
    }
    let core = out
        .core_ir
        .ok_or_else(|| "P compilation produced no CoreProgram IR".to_string())?;
    p_vm::compile::compile_program(&core).map_err(|diags| {
        diags
            .into_iter()
            .map(|d| d.message)
            .collect::<Vec<_>>()
            .join("; ")
    })
}

// ---------------------------------------------------------------------------
// Timeout-safe, DoS-bounded byte-level line reader (`BoundedLineReader`)
// ---------------------------------------------------------------------------

enum LineRead {
    /// A line, and whether it ended with a newline rather than with the input.
    Line(Vec<u8>, bool),
    Eof,
    TimedOut,
}

#[derive(Debug)]
enum ReadError {
    LineTooLong(String),
    Io(std::io::Error),
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ReadError::LineTooLong(msg) => f.write_str(msg),
            ReadError::Io(e) => write!(f, "read error: {e}"),
        }
    }
}

/// Byte-level line reader with a persistent accumulator buffer that:
/// - NEVER discards partial bytes on `WouldBlock` / `TimedOut` (split TCP frames survive timeouts),
/// - retries cleanly on `ErrorKind::Interrupted` (`EINTR`), and
/// - enforces a strict `max_line_bytes` cap before allocating beyond the limit.
struct BoundedLineReader<R: BufRead> {
    reader: R,
    acc: Vec<u8>,
    max_line_bytes: usize,
}

impl<R: BufRead> BoundedLineReader<R> {
    fn new(reader: R, max_line_bytes: usize) -> Self {
        Self {
            reader,
            acc: Vec::new(),
            max_line_bytes: max_line_bytes.max(1),
        }
    }

    fn read_next_line(&mut self) -> Result<LineRead, ReadError> {
        loop {
            match self.reader.fill_buf() {
                Ok([]) => {
                    if self.acc.is_empty() {
                        return Ok(LineRead::Eof);
                    }
                    return Ok(LineRead::Line(std::mem::take(&mut self.acc), false));
                }
                Ok(available) => {
                    let newline = available.iter().position(|&b| b == b'\n');
                    let take_len = newline.map_or(available.len(), |pos| pos + 1);
                    if self.acc.len().saturating_add(take_len) > self.max_line_bytes {
                        self.acc.clear();
                        self.reader.consume(take_len);
                        return Err(ReadError::LineTooLong(format!(
                            "line exceeds maximum allowed size of {} bytes",
                            self.max_line_bytes
                        )));
                    }
                    self.acc.extend_from_slice(&available[..take_len]);
                    self.reader.consume(take_len);
                    if newline.is_some() {
                        return Ok(LineRead::Line(std::mem::take(&mut self.acc), true));
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {
                    continue;
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    // Preserve `self.acc` across socket read timeouts so split lines reassemble.
                    return Ok(LineRead::TimedOut);
                }
                Err(e) => return Err(ReadError::Io(e)),
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Streaming `BufRead` line-to-LogItem reader
// ---------------------------------------------------------------------------

enum ItemRead {
    Items(Vec<LogItem>),
    Eof,
    TimedOut,
}

/// Reads the lines of one input as [`LogItem`]s. A line that is not an event is an item too, so
/// that it shows in the report instead of ending the run.
struct ItemReader<R: BufRead> {
    lines: BoundedLineReader<R>,
    format: WireFormat,
    input: Arc<Input>,
    line_num: usize,
    /// The ignored fields that have been reported, as most lines have the same ones.
    ignored_fields: HashSet<String>,
}

impl<R: BufRead> ItemReader<R> {
    fn new(reader: R, input: Arc<Input>, config: &ObserveIoConfig) -> Self {
        Self {
            lines: BoundedLineReader::new(reader, config.max_line_bytes),
            format: config.format.into(),
            input,
            line_num: 0,
            ignored_fields: HashSet::new(),
        }
    }

    fn read_items(&mut self) -> Result<ItemRead, ReadError> {
        let (line, complete) = match self.lines.read_next_line()? {
            LineRead::Line(line, complete) => (line, complete),
            LineRead::Eof => return Ok(ItemRead::Eof),
            LineRead::TimedOut => return Ok(ItemRead::TimedOut),
        };
        self.line_num += 1;
        let parsed = std::str::from_utf8(&line)
            .map_err(|e| format!("invalid UTF-8 in input line: {e}"))
            .and_then(|line| parse_line(line, self.format));
        let parsed = match parsed {
            Ok(parsed) => parsed,
            Err(e) if !complete && is_cut_off(&line) => {
                let message = format!("the log ends in the middle of this line: {e}");
                return Ok(ItemRead::Items(vec![self.unreadable(message, true)]));
            }
            Err(e) => return Ok(ItemRead::Items(vec![self.unreadable(e, false)])),
        };
        let events = parsed.events.into_iter().map(|record| {
            LogItem::Event(LogEvent::new(
                record,
                Arc::clone(&self.input),
                self.line_num,
            ))
        });
        let mut items: Vec<LogItem> = events.collect();
        if parsed.not_events > 0 {
            items.push(LogItem::NotEvents(parsed.not_events));
        }
        for name in parsed.ignored_fields {
            if self.ignored_fields.insert(name.clone()) {
                items.push(LogItem::IgnoredField(name));
            }
        }
        Ok(ItemRead::Items(items))
    }

    fn unreadable(&self, message: String, truncated: bool) -> LogItem {
        let input = Arc::clone(&self.input);
        LogItem::Unreadable(UnreadableLine::new(
            input,
            self.line_num,
            message,
            truncated,
        ))
    }

    fn describe(&self, error: &ReadError) -> String {
        format!("{}:{}: {error}", self.input.name, self.line_num + 1)
    }
}

/// Whether the line would need more characters to be JSON.
fn is_cut_off(line: &[u8]) -> bool {
    serde_json::from_slice::<serde::de::IgnoredAny>(line).is_err_and(|e| e.is_eof())
}

fn open_file(
    id: usize,
    path: &Path,
    config: &ObserveIoConfig,
) -> Result<ItemReader<BufReader<File>>, String> {
    let file = File::open(path).map_err(|e| format!("failed to open '{}': {e}", path.display()))?;
    let input = Arc::new(Input {
        id: id as u32,
        name: path.display().to_string(),
    });
    Ok(ItemReader::new(BufReader::new(file), input, config))
}

/// The first error that keeps a run from reading its input.
#[derive(Clone, Default)]
struct ErrorSlot(Arc<Mutex<Option<String>>>);

impl ErrorSlot {
    fn set(&self, msg: String) {
        self.0.lock().unwrap().get_or_insert(msg);
    }

    fn is_set(&self) -> bool {
        self.0.lock().unwrap().is_some()
    }

    fn check(&self) -> Result<(), String> {
        self.0.lock().unwrap().take().map_or(Ok(()), Err)
    }
}

/// The items of an [`ItemReader`] that never times out, up to the first read error.
struct ReaderItemIter<R: BufRead> {
    reader: ItemReader<R>,
    pending: std::vec::IntoIter<LogItem>,
    error: ErrorSlot,
}

impl<R: BufRead> ReaderItemIter<R> {
    fn new(reader: ItemReader<R>, error: ErrorSlot) -> Self {
        Self {
            reader,
            pending: Vec::new().into_iter(),
            error,
        }
    }
}

impl<R: BufRead> Iterator for ReaderItemIter<R> {
    type Item = LogItem;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some(item) = self.pending.next() {
                return Some(item);
            }
            if self.error.is_set() {
                return None;
            }
            match self.reader.read_items() {
                Ok(ItemRead::Eof) => return None,
                Ok(ItemRead::TimedOut) => continue,
                Ok(ItemRead::Items(items)) => self.pending = items.into_iter(),
                Err(e) => {
                    self.error.set(self.reader.describe(&e));
                    return None;
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Public OS I/O observation entrypoints
// ---------------------------------------------------------------------------

/// Observes a streaming [`BufRead`] source (e.g., `--stdin`) using [`ParallelObserveEngine`].
pub fn observe_reader<R, F>(
    reader: R,
    factory: F,
    config: &ObserveIoConfig,
) -> Result<ObserveReport, String>
where
    R: BufRead,
    F: Fn() -> Vec<Box<dyn Monitor>> + Send + Sync,
{
    let input = Arc::new(Input {
        id: 0,
        name: "<stream>".to_string(),
    });
    observe_items(ItemReader::new(reader, input, config), factory, config)
}

fn observe_items<R, F>(
    reader: ItemReader<R>,
    factory: F,
    config: &ObserveIoConfig,
) -> Result<ObserveReport, String>
where
    R: BufRead,
    F: Fn() -> Vec<Box<dyn Monitor>> + Send + Sync,
{
    let engine = ParallelObserveEngine::new(factory, config.to_engine_config());
    let error = ErrorSlot::default();
    let report = engine.observe_iter(ReaderItemIter::new(reader, error.clone()));
    error.check()?;
    Ok(report)
}

/// Observes one or more JSONL / OTel log files in parallel.
///
/// - When `paths.len() > 1` and offline total-sort is disabled (`!sort_unsorted`), streams all
///   files in timestamp-paced $O(N \log K)$ order via [`KWayMerger`] into the parallel engine
///   (so when `window_ns` is enabled, no fast file can race ahead of the reorder window and
///   drop another file's earlier events).
/// - When `paths.len() > 1` and `sort_unsorted` is enabled, parses multiple files concurrently
///   on scoped reader threads and dispatches batches directly to key-partitioned worker shards.
pub fn observe_jsonl_files<F>(
    paths: &[PathBuf],
    factory: F,
    config: &ObserveIoConfig,
) -> Result<ObserveReport, String>
where
    F: Fn() -> Vec<Box<dyn Monitor>> + Send + Sync,
{
    if let [path] = paths {
        return observe_items(open_file(0, path, config)?, factory, config);
    }

    // Multi-file sorted & windowed path: timestamp-paced O(K) memory k-way merge -> parallel
    // sharded workers. Pacing files through `KWayMerger` when `window_ns.is_some()` guarantees
    // no fast file can outrun `window_ns` ahead of slower files.
    let engine = ParallelObserveEngine::new(factory, config.to_engine_config());
    let error = ErrorSlot::default();
    if !config.sort_unsorted {
        let mut streams = Vec::with_capacity(paths.len());
        for (id, path) in paths.iter().enumerate() {
            let reader = open_file(id, path, config)?;
            streams.push(ReaderItemIter::new(reader, error.clone()));
        }
        let report = engine.observe_iter(KWayMerger::new(streams));
        error.check()?;
        return Ok(report);
    }

    // Multi-file offline total-sort path: parse files in parallel into key-partitioned workers.
    engine.observe_with_parallel_feeder(|dispatcher| {
        let next_file = std::sync::atomic::AtomicUsize::new(0);
        let reader_threads = config.workers.max(2).min(paths.len());

        std::thread::scope(|scope| {
            for _ in 0..reader_threads {
                let mut buf = dispatcher.local_buffer();
                let error = error.clone();
                let next_file = &next_file;
                scope.spawn(move || {
                    loop {
                        let id = next_file.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(path) = paths.get(id) else {
                            break;
                        };
                        match open_file(id, path, config) {
                            Ok(reader) => {
                                for item in ReaderItemIter::new(reader, error.clone()) {
                                    if buf.should_stop() {
                                        return;
                                    }
                                    buf.push(item);
                                }
                            }
                            Err(e) => error.set(e),
                        }
                        if error.is_set() {
                            break;
                        }
                    }
                });
            }
        });
        error.check()
    })
}

/// Binds a TCP listener on `bind_addr` and observes newline-delimited JSONL/OTel event streams
/// from incoming connections until `max_connections` have completed (graceful EOF per connection).
pub fn observe_tcp_listener<F>(
    bind_addr: &str,
    max_connections: Option<usize>,
    factory: F,
    config: &ObserveIoConfig,
) -> Result<ObserveReport, String>
where
    F: Fn() -> Vec<Box<dyn Monitor>> + Send + Sync,
{
    let listener = TcpListener::bind(bind_addr)
        .map_err(|e| format!("failed to bind TCP listener on '{bind_addr}': {e}"))?;
    observe_tcp_listener_bound(listener, max_connections, factory, config)
}

/// Where the reader threads of TCP connections put what they read.
struct TcpFeed<'a> {
    dispatcher: ShardDispatcher,
    config: &'a ObserveIoConfig,
    /// With a reorder window, the connections are merged before the engine sees their events.
    merged: Option<Mutex<MergedConnections>>,
    /// When any connection last sent something.
    last_read: Mutex<Instant>,
    error: ErrorSlot,
}

struct MergedConnections {
    merger: InputMerger,
    buf: LocalShardBuffer,
}

impl MergedConnections {
    fn release(&mut self, step: impl FnOnce(&mut InputMerger, &mut Vec<LogEvent>)) {
        let mut ready = Vec::new();
        step(&mut self.merger, &mut ready);
        for event in ready {
            self.buf.push(LogItem::Event(event));
        }
    }
}

impl TcpFeed<'_> {
    fn should_stop(&self) -> bool {
        self.dispatcher.should_stop() || self.error.is_set()
    }

    /// Runs `step` on the merger, if the connections are merged.
    fn merge(&self, step: impl FnOnce(&mut InputMerger, &mut Vec<LogEvent>)) {
        if let Some(merged) = &self.merged {
            let mut merged = merged.lock().unwrap();
            merged.release(step);
            if self.config.fail_fast {
                merged.buf.flush();
            }
        }
    }

    fn silence_limit(&self) -> Duration {
        SILENT_CONNECTION.max(Duration::from_nanos(self.config.window_ns.unwrap_or(0)))
    }

    /// Lets `fail_fast` stop if there is a violation and no connection is sending anything.
    fn stop_if_idle(&self) {
        if self.config.fail_fast && self.last_read.lock().unwrap().elapsed() >= TCP_READ_TIMEOUT {
            self.dispatcher.input_is_idle();
        }
    }

    fn read_connection(&self, stream: TcpStream, input: Arc<Input>) {
        let id = input.id;
        let mut reader = ItemReader::new(BufReader::new(stream), input, self.config);
        let mut buf = self.dispatcher.local_buffer();
        let mut last_read = Instant::now();
        while !self.should_stop() {
            let items = match reader.read_items() {
                Ok(ItemRead::Eof) => break,
                Ok(ItemRead::TimedOut) => {
                    if last_read.elapsed() >= self.silence_limit() {
                        self.merge(|merger, ready| merger.stop_waiting(id, ready));
                    }
                    self.stop_if_idle();
                    continue;
                }
                Ok(ItemRead::Items(items)) => items,
                Err(ReadError::Io(e)) => {
                    // The client is gone, and with it perhaps a part of its log.
                    reader.line_num += 1;
                    buf.push(reader.unreadable(format!("the connection broke here: {e}"), true));
                    break;
                }
                Err(e) => {
                    self.error.set(reader.describe(&e));
                    break;
                }
            };
            last_read = Instant::now();
            *self.last_read.lock().unwrap() = last_read;
            for item in items {
                match item {
                    LogItem::Event(event) if self.merged.is_some() => {
                        self.merge(|merger, ready| merger.push(id, event, ready));
                    }
                    item => buf.push(item),
                }
            }
            if self.config.fail_fast {
                buf.flush();
            }
        }
        self.merge(|merger, ready| merger.stop_waiting(id, ready));
    }
}

/// Observes newline-delimited JSONL/OTel event streams from a pre-bound [`TcpListener`].
///
/// Accepts up to `max_connections` clients (each handled concurrently on a bounded pool of
/// scoped reader threads with finished threads reaped promptly) and shuts down cleanly once
/// all accepted connections reach EOF.
///
/// Without `sort_unsorted` or `window_ns`, events count in the order in which they arrive. If the
/// timestamps of two connections contradict that order, the report says so.
pub fn observe_tcp_listener_bound<F>(
    listener: TcpListener,
    max_connections: Option<usize>,
    factory: F,
    config: &ObserveIoConfig,
) -> Result<ObserveReport, String>
where
    F: Fn() -> Vec<Box<dyn Monitor>> + Send + Sync,
{
    listener
        .set_nonblocking(true)
        .map_err(|e| format!("failed to configure non-blocking TCP listener: {e}"))?;

    let engine = ParallelObserveEngine::new(factory, config.to_engine_config());

    engine.observe_with_parallel_feeder(|dispatcher| {
        let window = config.window_ns.filter(|_| !config.sort_unsorted);
        let merged = window.map(|window_ns| {
            Mutex::new(MergedConnections {
                merger: InputMerger::new(
                    window_ns,
                    config.max_buffer,
                    max_connections.unwrap_or(0),
                ),
                buf: dispatcher.local_buffer(),
            })
        });
        let feed = TcpFeed {
            dispatcher,
            config,
            merged,
            last_read: Mutex::new(Instant::now()),
            error: ErrorSlot::default(),
        };
        let started = Instant::now();
        let mut accepted = 0usize;

        std::thread::scope(|scope| {
            let mut handles: Vec<std::thread::ScopedJoinHandle<'_, ()>> = Vec::new();
            let reap_finished = |handles: &mut Vec<std::thread::ScopedJoinHandle<'_, ()>>| {
                let mut i = 0;
                while i < handles.len() {
                    if handles[i].is_finished() {
                        let h = handles.swap_remove(i);
                        h.join().expect("p-observe TCP reader thread panicked");
                    } else {
                        i += 1;
                    }
                }
            };

            while max_connections.is_none_or(|max| accepted < max) && !feed.should_stop() {
                reap_finished(&mut handles);
                if handles.len() >= DEFAULT_MAX_CONCURRENT_TCP_CONNECTIONS {
                    std::thread::sleep(Duration::from_millis(5));
                    continue;
                }
                match listener.accept() {
                    Ok((stream, peer)) => {
                        let input = Arc::new(Input {
                            id: accepted as u32,
                            name: format!("tcp({peer})"),
                        });
                        accepted += 1;
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(TCP_READ_TIMEOUT));
                        feed.merge(|merger, _| merger.open(input.id));
                        let feed = &feed;
                        handles.push(scope.spawn(move || feed.read_connection(stream, input)));
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {
                        continue;
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        if started.elapsed() >= feed.silence_limit() {
                            feed.merge(InputMerger::stop_expecting);
                        }
                        feed.stop_if_idle();
                        std::thread::sleep(Duration::from_millis(10));
                        continue;
                    }
                    Err(e) => {
                        feed.error.set(format!("TCP accept error: {e}"));
                        break;
                    }
                }
            }

            for h in handles {
                h.join().expect("p-observe TCP reader thread panicked");
            }
        });

        feed.merge(InputMerger::stop_expecting);
        feed.error.check()
    })
}

/// Compiles a P project (`.pproj` or `.p` files) via `p-driver` into a [`VmMonitorFactory`] and
/// observes the provided JSONL/OTel files.
pub fn observe_p_project(
    pproj: Option<&Path>,
    pfiles: &[PathBuf],
    log_files: &[PathBuf],
    config: &ObserveIoConfig,
) -> Result<ObserveReport, String> {
    let factory = factory_for(pproj, pfiles, config)?;
    observe_jsonl_files(log_files, move || factory.instantiate(), config)
}

/// Compiles a P project (`.pproj` or `.p` files) and observes events streamed from `reader`.
pub fn observe_p_project_reader<R: BufRead>(
    pproj: Option<&Path>,
    pfiles: &[PathBuf],
    reader: R,
    config: &ObserveIoConfig,
) -> Result<ObserveReport, String> {
    let factory = factory_for(pproj, pfiles, config)?;
    observe_reader(reader, move || factory.instantiate(), config)
}

/// Compiles a P project (`.pproj` or `.p` files) and observes events streamed over TCP.
pub fn observe_p_project_tcp(
    pproj: Option<&Path>,
    pfiles: &[PathBuf],
    bind_addr: &str,
    max_connections: Option<usize>,
    config: &ObserveIoConfig,
) -> Result<ObserveReport, String> {
    let factory = factory_for(pproj, pfiles, config)?;
    observe_tcp_listener(
        bind_addr,
        max_connections,
        move || factory.instantiate(),
        config,
    )
}
