//! Limits that can cut a check short, and what a check says about its own reach.
//!
//! A search that stopped at a limit has not finished (SEMANTICS 9.4). Every engine records the
//! limits it ran into in a [`LimitLog`], and the report turns a non-empty log into the result
//! `incomplete` instead of PASS.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// A bound that stopped a search, or cut a run, before it was finished.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LimitKind {
    /// `--max-depth`: a run was not followed beyond this many steps.
    Depth,
    /// `--max-states`: no room for another distinct state.
    States,
    /// `--max-memory`: the visited set (and liveness graph) reached the memory cap.
    Memory,
    /// `--timeout`: the time budget ran out.
    Time,
    /// `--max-queue-size`: a machine's queue would have grown beyond the bound.
    Queue,
    /// One step ran more bytecode instructions than the fixed budget allows.
    Instructions,
    /// A saved state could not be restored by a parallel worker, so it was not explored.
    StateRestore,
}

impl LimitKind {
    /// Name used in text, JSON and `.p` test directives.
    pub fn name(self) -> &'static str {
        match self {
            Self::Depth => "depth",
            Self::States => "states",
            Self::Memory => "memory",
            Self::Time => "time",
            Self::Queue => "queue",
            Self::Instructions => "instructions",
            Self::StateRestore => "state_restore",
        }
    }

    /// Parses the name produced by [`Self::name`].
    pub fn parse(name: &str) -> Option<Self> {
        [
            Self::Depth,
            Self::States,
            Self::Memory,
            Self::Time,
            Self::Queue,
            Self::Instructions,
            Self::StateRestore,
        ]
        .into_iter()
        .find(|k| k.name() == name)
    }
}

/// One limit that was reached, as shown in reports.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LimitHit {
    pub limit: LimitKind,
    /// The configured value (steps, states, bytes, milliseconds, messages or instructions).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub bound: Option<u64>,
    /// Where it happened, when that helps to raise the limit or to fix the model.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub detail: Option<String>,
}

impl LimitHit {
    /// One sentence saying which limit was reached and how to raise it.
    pub fn describe(&self) -> String {
        let bound = self.bound.map(|b| b.to_string()).unwrap_or_default();
        let mut text = match self.limit {
            LimitKind::Depth => {
                format!("Limit reached: depth. Runs were not followed beyond {bound} steps (--max-depth)")
            }
            LimitKind::States => {
                format!("Limit reached: states. No more than {bound} states were stored (--max-states)")
            }
            LimitKind::Memory => {
                format!("Limit reached: memory. The stored states reached the cap of {bound} bytes")
            }
            LimitKind::Time => format!("Limit reached: time. The check stopped after {bound} ms (--timeout)"),
            LimitKind::Queue => {
                format!("Limit reached: queue. Runs were cut where a queue would hold more than {bound} messages (--max-queue-size)")
            }
            LimitKind::Instructions => {
                format!("Limit reached: instructions. A run was cut where one step needed more than {bound} instructions; this is often an endless loop")
            }
            LimitKind::StateRestore => {
                "Limit reached: state_restore. A stored state could not be restored, so it was not explored; try one worker (-j 1)".to_string()
            }
        };
        if let Some(detail) = self.detail.as_deref().filter(|d| !d.is_empty()) {
            text.push_str(": ");
            text.push_str(detail);
        }
        text.push('.');
        text
    }
}

/// The limits an engine ran into, each recorded once with the first detail seen.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LimitLog {
    hits: BTreeMap<LimitKind, Option<String>>,
}

impl LimitLog {
    pub fn hit(&mut self, kind: LimitKind) {
        self.hits.entry(kind).or_insert(None);
    }

    pub fn hit_at(&mut self, kind: LimitKind, detail: impl FnOnce() -> String) {
        let slot = self.hits.entry(kind).or_insert(None);
        if slot.is_none() {
            *slot = Some(detail());
        }
    }

    pub fn merge(&mut self, other: &Self) {
        for (&kind, detail) in &other.hits {
            let slot = self.hits.entry(kind).or_insert(None);
            if slot.is_none() {
                slot.clone_from(detail);
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.hits.is_empty()
    }

    pub fn contains(&self, kind: LimitKind) -> bool {
        self.hits.contains_key(&kind)
    }

    /// Renders the log for a report, looking up each configured value with `bound_of`.
    pub fn to_hits(&self, bound_of: impl Fn(LimitKind) -> Option<u64>) -> Vec<LimitHit> {
        self.hits
            .iter()
            .map(|(&limit, detail)| LimitHit {
                limit,
                bound: bound_of(limit),
                detail: detail.clone(),
            })
            .collect()
    }
}
