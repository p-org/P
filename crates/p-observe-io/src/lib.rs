#![forbid(unsafe_code)]
//! Multi-threaded OS I/O adapters for parallel Rust `PObserve` (JSONL/OTel files, `--stdin`, TCP).
//!
//! All filesystem, stdin, and network socket operations live strictly in this crate while
//! `p-observe-core` and `p-driver` remain 100% pure and zero-I/O.

use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use p_driver::{CompileOptions, Host, compile};
use p_observe_core::{
    EventRecord, KWayMerger, Monitor, ObserveEngineConfig, ObserveReport, ParallelObserveEngine,
    VmMonitorFactory, WireFormat, parse_event_line,
};
use p_vm::ForeignRegistry;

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

/// Configuration for `p-observe-io` file, reader, and TCP observation adapters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObserveIoConfig {
    /// Number of key-partitioned worker threads (`<= 1` runs single-threaded).
    pub workers: usize,
    /// Optional per-partition sliding reorder window in nanoseconds.
    pub window_ns: Option<u64>,
    /// Optional hard buffer cap per partition when `window_ns` is set.
    pub max_buffer: Option<usize>,
    /// Offline total-sort mode for unsorted log files.
    pub sort_unsorted: bool,
    /// Stop immediately on the first violation across any partition.
    pub fail_fast: bool,
    /// Wire format of input lines (`Jsonl`, `Otel`, or `Auto`).
    pub format: InputFormat,
    /// Optional subset of monitor names to run (empty = all `spec`/`scenario` monitors).
    pub monitor_names: Vec<String>,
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
            fail_fast: false,
            format: InputFormat::Auto,
            monitor_names: Vec::new(),
            max_line_bytes: DEFAULT_MAX_LINE_BYTES,
        }
    }
}

impl ObserveIoConfig {
    pub fn to_engine_config(&self) -> ObserveEngineConfig {
        let mut cfg = ObserveEngineConfig::default()
            .with_workers(self.workers.max(1))
            .with_sort_all(self.sort_unsorted)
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

/// Returns an empty passing [`ObserveReport`].
pub fn empty_report() -> ObserveReport {
    ObserveReport::ok_empty(Vec::new())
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
    let code = p_vm::compile::compile_program(&core).map_err(|diags| {
        diags
            .into_iter()
            .map(|d| d.message)
            .collect::<Vec<_>>()
            .join("; ")
    })?;
    VmMonitorFactory::from_code(code, monitor_names, registry)
}

// ---------------------------------------------------------------------------
// Timeout-safe, DoS-bounded byte-level line reader (`BoundedLineReader`)
// ---------------------------------------------------------------------------

enum LineRead {
    Line(String),
    Eof,
    TimedOut,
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

    fn read_next_line(&mut self) -> Result<LineRead, String> {
        loop {
            match self.reader.fill_buf() {
                Ok([]) => {
                    if self.acc.is_empty() {
                        return Ok(LineRead::Eof);
                    }
                    let raw = std::mem::take(&mut self.acc);
                    let line = String::from_utf8(raw)
                        .map_err(|e| format!("invalid UTF-8 in input line: {e}"))?;
                    return Ok(LineRead::Line(line));
                }
                Ok(available) => {
                    if let Some(nl_pos) = available.iter().position(|&b| b == b'\n') {
                        let take_len = nl_pos + 1;
                        if self.acc.len().saturating_add(take_len) > self.max_line_bytes {
                            self.acc.clear();
                            self.reader.consume(take_len);
                            return Err(format!(
                                "line exceeds maximum allowed size of {} bytes",
                                self.max_line_bytes
                            ));
                        }
                        self.acc.extend_from_slice(&available[..take_len]);
                        self.reader.consume(take_len);
                        let raw = std::mem::take(&mut self.acc);
                        let line = String::from_utf8(raw)
                            .map_err(|e| format!("invalid UTF-8 in input line: {e}"))?;
                        return Ok(LineRead::Line(line));
                    } else {
                        let chunk_len = available.len();
                        if self.acc.len().saturating_add(chunk_len) > self.max_line_bytes {
                            self.acc.clear();
                            self.reader.consume(chunk_len);
                            return Err(format!(
                                "line exceeds maximum allowed size of {} bytes",
                                self.max_line_bytes
                            ));
                        }
                        self.acc.extend_from_slice(available);
                        self.reader.consume(chunk_len);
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
                Err(e) => {
                    return Err(format!("read error: {e}"));
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Streaming `BufRead` line-to-EventRecord iterator
// ---------------------------------------------------------------------------

struct ReaderEventIter<R: BufRead> {
    reader: BoundedLineReader<R>,
    format: WireFormat,
    line_num: usize,
    pending: std::vec::IntoIter<EventRecord>,
    error: Arc<Mutex<Option<String>>>,
    label: String,
}

impl<R: BufRead> ReaderEventIter<R> {
    fn new(
        reader: R,
        format: WireFormat,
        max_line_bytes: usize,
        label: String,
        error: Arc<Mutex<Option<String>>>,
    ) -> Self {
        Self {
            reader: BoundedLineReader::new(reader, max_line_bytes),
            format,
            line_num: 0,
            pending: Vec::new().into_iter(),
            error,
            label,
        }
    }

    fn set_error(&self, msg: String) {
        let mut guard = self.error.lock().unwrap();
        if guard.is_none() {
            *guard = Some(msg);
        }
    }
}

impl<R: BufRead> Iterator for ReaderEventIter<R> {
    type Item = EventRecord;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some(rec) = self.pending.next() {
                return Some(rec);
            }
            if self.error.lock().unwrap().is_some() {
                return None;
            }
            match self.reader.read_next_line() {
                Ok(LineRead::Eof) => return None,
                Ok(LineRead::TimedOut) => continue,
                Ok(LineRead::Line(line)) => {
                    self.line_num += 1;
                    match parse_event_line(&line, self.format) {
                        Ok(recs) => {
                            self.pending = recs.into_iter();
                        }
                        Err(e) => {
                            self.set_error(format!("{}:{}: {e}", self.label, self.line_num));
                            return None;
                        }
                    }
                }
                Err(e) => {
                    self.set_error(format!("{}: {e}", self.label));
                    return None;
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Public OS I/O observation entrypoints
// ---------------------------------------------------------------------------

/// Observes a streaming [`BufRead`] source (e.g., `--stdin` or a buffered file) using
/// [`ParallelObserveEngine`].
pub fn observe_reader<R, F>(
    reader: R,
    factory: F,
    config: &ObserveIoConfig,
) -> Result<ObserveReport, String>
where
    R: BufRead,
    F: Fn() -> Vec<Box<dyn Monitor>> + Send + Sync,
{
    let engine = ParallelObserveEngine::new(factory, config.to_engine_config());
    let err_slot = Arc::new(Mutex::new(None));
    let iter = ReaderEventIter::new(
        reader,
        config.format.into(),
        config.max_line_bytes,
        "<stream>".to_string(),
        Arc::clone(&err_slot),
    );
    let report = engine.observe_iter(iter);
    if let Some(err) = err_slot.lock().unwrap().take() {
        return Err(err);
    }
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
    if paths.is_empty() {
        let engine = ParallelObserveEngine::new(factory, config.to_engine_config());
        return Ok(engine.observe_iter(std::iter::empty()));
    }

    if paths.len() == 1 {
        let file = File::open(&paths[0])
            .map_err(|e| format!("failed to open '{}': {e}", paths[0].display()))?;
        let reader = BufReader::new(file);
        return observe_reader(reader, factory, config);
    }

    let wire_fmt: WireFormat = config.format.into();
    let max_line_bytes = config.max_line_bytes;

    // Multi-file sorted & windowed path: timestamp-paced O(K) memory k-way merge -> parallel
    // sharded workers. Pacing files through `KWayMerger` when `window_ns.is_some()` guarantees
    // no fast file can outrun `window_ns` ahead of slower files.
    if !config.sort_unsorted {
        let err_slot = Arc::new(Mutex::new(None));
        let mut streams = Vec::with_capacity(paths.len());
        for path in paths {
            let file = File::open(path)
                .map_err(|e| format!("failed to open '{}': {e}", path.display()))?;
            streams.push(ReaderEventIter::new(
                BufReader::new(file),
                wire_fmt,
                max_line_bytes,
                path.display().to_string(),
                Arc::clone(&err_slot),
            ));
        }
        let merger = KWayMerger::new(streams);
        let engine = ParallelObserveEngine::new(factory, config.to_engine_config());
        let report = engine.observe_iter(merger);
        if let Some(err) = err_slot.lock().unwrap().take() {
            return Err(err);
        }
        return Ok(report);
    }

    // Multi-file offline total-sort path: parse files in parallel into key-partitioned workers.
    let engine = ParallelObserveEngine::new(factory, config.to_engine_config());
    engine.observe_with_parallel_feeder(|dispatcher| {
        let err_slot: Mutex<Option<String>> = Mutex::new(None);
        let next_file = std::sync::atomic::AtomicUsize::new(0);
        let reader_threads = config.workers.max(2).min(paths.len());

        std::thread::scope(|scope| {
            let mut handles = Vec::with_capacity(reader_threads);
            for _ in 0..reader_threads {
                let disp = dispatcher.clone();
                let err_ref = &err_slot;
                let next_ref = &next_file;
                handles.push(scope.spawn(move || {
                    let mut buf = disp.local_buffer();
                    loop {
                        if buf.should_stop() || err_ref.lock().unwrap().is_some() {
                            break;
                        }
                        let idx = next_ref.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        if idx >= paths.len() {
                            break;
                        }
                        let path = &paths[idx];
                        let file = match File::open(path) {
                            Ok(f) => f,
                            Err(e) => {
                                let mut g = err_ref.lock().unwrap();
                                if g.is_none() {
                                    *g = Some(format!("failed to open '{}': {e}", path.display()));
                                }
                                break;
                            }
                        };
                        let mut reader =
                            BoundedLineReader::new(BufReader::new(file), max_line_bytes);
                        let mut line_num = 0usize;
                        loop {
                            if buf.should_stop() || err_ref.lock().unwrap().is_some() {
                                break;
                            }
                            match reader.read_next_line() {
                                Ok(LineRead::Eof) => break,
                                Ok(LineRead::TimedOut) => continue,
                                Ok(LineRead::Line(line)) => {
                                    line_num += 1;
                                    match parse_event_line(&line, wire_fmt) {
                                        Ok(recs) => {
                                            for rec in recs {
                                                buf.push(rec);
                                            }
                                        }
                                        Err(e) => {
                                            let mut g = err_ref.lock().unwrap();
                                            if g.is_none() {
                                                *g = Some(format!(
                                                    "{}:{line_num}: {e}",
                                                    path.display()
                                                ));
                                            }
                                            break;
                                        }
                                    }
                                }
                                Err(e) => {
                                    let mut g = err_ref.lock().unwrap();
                                    if g.is_none() {
                                        *g = Some(format!("{}: {e}", path.display()));
                                    }
                                    break;
                                }
                            }
                        }
                    }
                    buf.flush();
                }));
            }
            for h in handles {
                h.join().expect("p-observe file reader thread panicked");
            }
        });

        if let Some(err) = err_slot.into_inner().unwrap() {
            return Err(err);
        }
        Ok(())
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

/// Observes newline-delimited JSONL/OTel event streams from a pre-bound [`TcpListener`].
///
/// Accepts up to `max_connections` clients (each handled concurrently on a bounded pool of
/// scoped reader threads with finished threads reaped promptly) and shuts down cleanly once
/// all accepted connections reach EOF.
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

    let wire_fmt: WireFormat = config.format.into();
    let fail_fast = config.fail_fast;
    let max_line_bytes = config.max_line_bytes;
    let engine = ParallelObserveEngine::new(factory, config.to_engine_config());

    engine.observe_with_parallel_feeder(|dispatcher| {
        let err_slot: Mutex<Option<String>> = Mutex::new(None);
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

            loop {
                reap_finished(&mut handles);
                if let Some(max_c) = max_connections
                    && accepted >= max_c
                {
                    break;
                }
                if dispatcher.should_stop() || err_slot.lock().unwrap().is_some() {
                    break;
                }
                if handles.len() >= DEFAULT_MAX_CONCURRENT_TCP_CONNECTIONS {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                    continue;
                }
                match listener.accept() {
                    Ok((stream, peer)) => {
                        accepted += 1;
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(std::time::Duration::from_millis(50)));
                        let disp = dispatcher.clone();
                        let err_ref = &err_slot;
                        handles.push(scope.spawn(move || {
                            let mut buf = disp.local_buffer();
                            let mut reader =
                                BoundedLineReader::new(BufReader::new(stream), max_line_bytes);
                            let mut line_num = 0usize;
                            loop {
                                if buf.should_stop() || err_ref.lock().unwrap().is_some() {
                                    break;
                                }
                                match reader.read_next_line() {
                                    Ok(LineRead::Eof) => break,
                                    Ok(LineRead::TimedOut) => {
                                        if fail_fast {
                                            buf.flush();
                                        }
                                        continue;
                                    }
                                    Ok(LineRead::Line(line)) => {
                                        line_num += 1;
                                        match parse_event_line(&line, wire_fmt) {
                                            Ok(recs) => {
                                                for rec in recs {
                                                    buf.push(rec);
                                                }
                                                if fail_fast {
                                                    buf.flush();
                                                }
                                            }
                                            Err(e) => {
                                                let mut g = err_ref.lock().unwrap();
                                                if g.is_none() {
                                                    *g = Some(format!(
                                                        "tcp({peer}):{line_num}: {e}"
                                                    ));
                                                }
                                                break;
                                            }
                                        }
                                    }
                                    Err(e) => {
                                        let mut g = err_ref.lock().unwrap();
                                        if g.is_none() {
                                            *g = Some(format!("tcp({peer}): {e}"));
                                        }
                                        break;
                                    }
                                }
                            }
                            buf.flush();
                        }));
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {
                        continue;
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(std::time::Duration::from_millis(10));
                        continue;
                    }
                    Err(e) => {
                        let mut g = err_slot.lock().unwrap();
                        if g.is_none() {
                            *g = Some(format!("TCP accept error: {e}"));
                        }
                        break;
                    }
                }
            }

            for h in handles {
                h.join().expect("p-observe TCP reader thread panicked");
            }
        });

        if let Some(err) = err_slot.into_inner().unwrap() {
            return Err(err);
        }
        Ok(())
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
    let factory = compile_p_project_to_factory(
        pproj,
        pfiles,
        &config.monitor_names,
        Arc::new(ForeignRegistry::new()),
    )?;
    observe_jsonl_files(log_files, move || factory.instantiate(), config)
}

/// Compiles a P project (`.pproj` or `.p` files) and observes events streamed from `reader`.
pub fn observe_p_project_reader<R: BufRead>(
    pproj: Option<&Path>,
    pfiles: &[PathBuf],
    reader: R,
    config: &ObserveIoConfig,
) -> Result<ObserveReport, String> {
    let factory = compile_p_project_to_factory(
        pproj,
        pfiles,
        &config.monitor_names,
        Arc::new(ForeignRegistry::new()),
    )?;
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
    let factory = compile_p_project_to_factory(
        pproj,
        pfiles,
        &config.monitor_names,
        Arc::new(ForeignRegistry::new()),
    )?;
    observe_tcp_listener(
        bind_addr,
        max_connections,
        move || factory.instantiate(),
        config,
    )
}
