//! What the observer reads from a log, what the log says about the order of its events, and the
//! problems that keep a run from ending in a clean pass.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::EventRecord;

/// A file, stream or connection that events are read from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Input {
    pub id: u32,
    pub name: String,
}

/// An event together with the place in the log where it was read.
#[derive(Debug, Clone)]
pub struct LogEvent {
    pub record: EventRecord,
    /// `None` when the events come from memory, which counts as one input.
    pub input: Option<Arc<Input>>,
    /// 1-based line in `input`, or 0 if there is none.
    pub line: usize,
    /// Position in the order in which the engine took the events in.
    pub(crate) index: usize,
}

/// A line of the log that could not be read as an event.
#[derive(Debug, Clone)]
pub struct UnreadableLine {
    pub input: Arc<Input>,
    pub line: usize,
    pub message: String,
    /// The input ended in the middle of this line.
    pub truncated: bool,
    /// Timestamp of the event before it, set where several inputs are merged.
    pub(crate) after_ts: Option<u64>,
}

/// One thing that an input delivers to the engine.
#[derive(Debug, Clone)]
pub enum LogItem {
    Event(LogEvent),
    Unreadable(UnreadableLine),
    /// This many OpenTelemetry records that do not carry a P event.
    NotEvents(usize),
    /// The name of a field that lines of the log have and that was ignored.
    IgnoredField(String),
}

impl LogEvent {
    pub fn new(record: EventRecord, input: Arc<Input>, line: usize) -> Self {
        Self {
            record,
            input: Some(input),
            line,
            index: 0,
        }
    }

    fn input_id(&self) -> u32 {
        self.input.as_ref().map_or(0, |i| i.id)
    }

    /// The host that wrote the event: its `source`, or its input if it names none.
    fn host(&self) -> Host<'_> {
        match &self.record.source {
            Some(source) => Host::Source(source),
            None => Host::Input(self.input_id()),
        }
    }

    /// Sort key: `seq` counts the events of one host, so it is only compared inside a host.
    pub(crate) fn sort_key(&self) -> (u64, Host<'_>, u64) {
        let r = &self.record;
        (r.timestamp_ns.unwrap_or(0), self.host(), r.seq.unwrap_or(0))
    }
}

impl From<EventRecord> for LogItem {
    fn from(record: EventRecord) -> Self {
        LogItem::Event(LogEvent {
            record,
            input: None,
            line: 0,
            index: 0,
        })
    }
}

impl UnreadableLine {
    pub fn new(input: Arc<Input>, line: usize, message: String, truncated: bool) -> Self {
        Self {
            input,
            line,
            message,
            truncated,
            after_ts: None,
        }
    }
}

/// Names an event and where it is: `'eGrant' (node1.jsonl:12, timestamp 30)`.
impl fmt::Display for LogEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "'{}' (", self.record.event)?;
        match &self.input {
            Some(input) => write!(f, "{}:{}", input.name, self.line)?,
            None => write!(f, "event {}", self.index)?,
        }
        if let Some(source) = &self.record.source {
            write!(f, ", source {source}")?;
        }
        match self.record.timestamp_ns {
            Some(ts) => write!(f, ", timestamp {ts})"),
            None => write!(f, ", no timestamp)"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Host<'a> {
    Source(&'a str),
    Input(u32),
}

/// What the log says about two events that the engine is about to deliver one after the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Order {
    /// The first one happened first.
    Known,
    /// Nothing in the log says which one happened first.
    Unknown,
    /// The log says that the second one happened first.
    Reversed,
}

/// Compares `first` with `second`, in delivery order.
///
/// Timestamps are compared across hosts. Where they do not decide, only the host's own order can:
/// its `seq` numbers, or its lines if `lines_in_order` says that every input is already sorted.
pub(crate) fn order_between(first: &LogEvent, second: &LogEvent, lines_in_order: bool) -> Order {
    let (a, b) = (&first.record, &second.record);
    if let (Some(x), Some(y)) = (a.timestamp_ns, b.timestamp_ns) {
        if x < y {
            return Order::Known;
        }
        if x > y {
            return Order::Reversed;
        }
    }
    if first.host() != second.host() {
        return Order::Unknown;
    }
    match (a.seq, b.seq) {
        (Some(x), Some(y)) if x < y => Order::Known,
        (Some(x), Some(y)) if x > y => Order::Reversed,
        _ if lines_in_order && first.input_id() == second.input_id() => Order::Known,
        _ => Order::Unknown,
    }
}

/// The kinds of [`LogProblem`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProblemKind {
    /// The log has no events, or none that a selected spec observes.
    NothingChecked,
    /// A line is not a well-formed event.
    UnreadableLine,
    /// The input ends in the middle of a line.
    TruncatedLog,
    /// The P program declares no event of this name.
    UnknownEvent,
    /// The payload does not have the event's declared type.
    BadPayload,
    /// Two events of one spec contradict the order in which the log lists them.
    OutOfOrder,
    /// The log does not say which of two events of one spec came first.
    OrderUnknown,
    /// Two equal events, and nothing that says whether they are one event delivered twice.
    PossibleDuplicate,
    /// Some events of a spec have a key and others have none.
    MissingKey,
    /// A spec gives one result for the whole log and another when it is checked key by key.
    KeyChangesResult,
    /// A spec was in a hot state when the log ended.
    HotAtEnd,
}

/// Something in the log that the observer could not understand, or that the log leaves open.
///
/// A run with a problem never passes. Equal problems are counted, and described by the first one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogProblem {
    pub kind: ProblemKind,
    pub message: String,
    pub count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monitor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_index: Option<usize>,
}

impl LogProblem {
    pub(crate) fn new(kind: ProblemKind, message: String) -> Self {
        Self {
            kind,
            message,
            count: 1,
            monitor: None,
            input: None,
            line: None,
            event_index: None,
        }
    }

    pub(crate) fn at(mut self, event: &LogEvent) -> Self {
        self.event_index = Some(event.index);
        if let Some(input) = &event.input {
            self.input = Some(input.name.clone());
            self.line = Some(event.line);
        }
        self
    }

    pub(crate) fn of_monitor(mut self, monitor: &str) -> Self {
        self.monitor = Some(monitor.to_string());
        self
    }
}

/// Collects problems; those with the same kind and subject become one entry.
#[derive(Debug, Default)]
pub(crate) struct Problems(BTreeMap<(ProblemKind, String), LogProblem>);

impl Problems {
    pub(crate) fn add(&mut self, subject: &str, problem: LogProblem) {
        self.merge_one((problem.kind, subject.to_string()), problem);
    }

    pub(crate) fn merge(&mut self, other: Problems) {
        for (key, problem) in other.0 {
            self.merge_one(key, problem);
        }
    }

    fn merge_one(&mut self, key: (ProblemKind, String), mut problem: LogProblem) {
        if let Some(old) = self.0.get_mut(&key) {
            let count = old.count + problem.count;
            if problem.event_index < old.event_index {
                std::mem::swap(old, &mut problem);
            }
            old.count = count;
        } else {
            self.0.insert(key, problem);
        }
    }

    pub(crate) fn into_vec(self) -> Vec<LogProblem> {
        self.0.into_values().collect()
    }
}
