//! How machines buffer messages (SEMANTICS 3).
//!
//! A buffer never stores more order than its kind can observe: `queue` keeps the order of arrival,
//! `perSender` groups the messages by sender, and `bag` sorts them by content. So two states that
//! differ only in an order nobody can observe are equal, and hashing, encoding, replay and every
//! search treat all kinds alike.

use std::cmp::Ordering;
use std::collections::VecDeque;

pub use p_ir::BufferKind;

use crate::code::{Code, CodeMachine};
use crate::runtime::QueuedEvent;
use crate::value::StringInterner;

/// Orders two messages by event, sender and payload.
fn cmp_content(a: &QueuedEvent, b: &QueuedEvent, strings: &StringInterner) -> Ordering {
    a.event_id
        .cmp(&b.event_id)
        .then_with(|| a.sender.cmp(&b.sender))
        .then_with(|| a.payload.cmp_by_content(&b.payload, strings))
}

/// Adds a message that has just arrived.
pub(crate) fn insert(
    kind: BufferKind,
    buffer: &mut VecDeque<QueuedEvent>,
    message: QueuedEvent,
    strings: &StringInterner,
) {
    let at = match kind {
        BufferKind::Queue => buffer.len(),
        BufferKind::PerSender => buffer.partition_point(|m| m.sender <= message.sender),
        BufferKind::Bag => {
            buffer.partition_point(|m| cmp_content(m, &message, strings) != Ordering::Greater)
        }
    };
    buffer.insert(at, message);
}

/// The positions of the messages that can be taken next. `skipped` tells which ones the machine
/// cannot take now. Of several equal messages in a bag only the first is offered, because taking
/// any of them leads to the same state, unless it is remembered in which order the messages of the
/// event were sent (`in_order`).
pub(crate) fn takeable(
    kind: BufferKind,
    buffer: &VecDeque<QueuedEvent>,
    strings: &StringInterner,
    mut skipped: impl FnMut(&QueuedEvent) -> bool,
    in_order: impl Fn(u32) -> bool,
) -> Vec<usize> {
    let mut found: Vec<usize> = Vec::new();
    for (i, message) in buffer.iter().enumerate() {
        let hidden = found.last().is_some_and(|&last| match kind {
            BufferKind::Queue => true,
            BufferKind::PerSender => buffer[last].sender == message.sender,
            BufferKind::Bag => {
                cmp_content(&buffer[last], message, strings).is_eq() && !in_order(message.event_id)
            }
        });
        if !hidden && !skipped(message) {
            found.push(i);
            if kind == BufferKind::Queue {
                break;
            }
        }
    }
    found
}

impl Code {
    /// The buffer kind of machines of kind `machine_id`, if undeclared ones have `default`.
    #[inline]
    pub fn buffer_of(&self, machine_id: u32, default: BufferKind) -> BufferKind {
        self.machines
            .get(machine_id as usize)
            .and_then(|m| m.buffer)
            .unwrap_or(default)
    }

    /// The machines of the plan whose buffer is not a `queue`, by name.
    pub fn unordered_machines(&self, plan_idx: usize, default: BufferKind) -> Vec<&str> {
        self.machines_of_plan(plan_idx)
            .filter(|m| self.buffer_of(m.id, default) != BufferKind::Queue)
            .map(|m| m.name.as_str())
            .collect()
    }

    /// The machines of the plan that have actions, by name.
    pub fn machines_with_actions(&self, plan_idx: usize) -> Vec<&str> {
        self.machines_of_plan(plan_idx)
            .filter(|m| m.has_actions())
            .map(|m| m.name.as_str())
            .collect()
    }

    /// The kinds of machines that a run of the plan can contain, each once.
    fn machines_of_plan(&self, plan_idx: usize) -> impl Iterator<Item = &CodeMachine> {
        let plan = self.plans.get(plan_idx);
        let mut ids: Vec<u32> = (plan.iter())
            .flat_map(|plan| plan.interface_def.values().copied().chain(plan.main))
            .collect();
        ids.sort_unstable();
        ids.dedup();
        (ids.into_iter()).filter_map(|id| self.machines.get(id as usize))
    }
}
