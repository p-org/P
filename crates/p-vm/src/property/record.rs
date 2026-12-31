//! What properties need to know about the past. It is part of the state, and empty unless some
//! property asks for it.
//!
//! Messages that wait are in the buffers. For most events only those that left a buffer are kept
//! here, without their order, and equal ones only once unless a property can tell them apart. So
//! a model that sends the same messages forever still has finitely many states.

use std::collections::BTreeSet;

use super::History;
use crate::meta::MachineInstanceId;
use crate::runtime::QueuedEvent;
use crate::value::{StringInterner, Value};

/// Where a message is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Place {
    Waits,
    Taken,
    /// Its target had halted, or halted before it took the message.
    Gone,
}

impl Place {
    fn after(taken: bool) -> Self {
        if taken { Self::Taken } else { Self::Gone }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Kept {
    pub event: u32,
    pub payload: Value,
    pub target: MachineInstanceId,
    pub place: Place,
    /// Set if a property asks for it, and always in [`Record::in_order`], because two equal
    /// messages of different senders can enter a queue in either order.
    pub sender: Option<MachineInstanceId>,
    pub count: u32,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Record {
    /// Messages that are no longer in a buffer.
    pub left: Vec<Kept>,
    /// All messages of the events whose order matters, in the order of their `send`.
    pub in_order: Vec<Kept>,
    /// Fields that got a value.
    pub assigned: BTreeSet<(MachineInstanceId, u16)>,
}

impl Record {
    pub(super) fn sent(
        &mut self,
        sender: MachineInstanceId,
        target: MachineInstanceId,
        event: u32,
        payload: Value,
    ) {
        self.in_order.push(Kept {
            event,
            payload,
            target,
            place: Place::Waits,
            sender: Some(sender),
            count: 1,
        });
    }

    /// `equal_ones_before` counts the equal messages of the same sender ahead of this one.
    pub(super) fn left_in_order(
        &mut self,
        target: MachineInstanceId,
        message: &QueuedEvent,
        equal_ones_before: usize,
        taken: bool,
    ) {
        let kept = (self.in_order.iter_mut())
            .filter(|k| {
                k.place == Place::Waits
                    && k.event == message.event_id
                    && k.target == target
                    && k.sender == message.sender
                    && k.payload == message.payload
            })
            .nth(equal_ones_before);
        if let Some(kept) = kept {
            kept.place = Place::after(taken);
        }
    }

    pub(super) fn left(
        &mut self,
        target: MachineInstanceId,
        message: &QueuedEvent,
        taken: bool,
        history: History,
        strings: &StringInterner,
    ) {
        let place = Place::after(taken);
        let sender = message.sender.filter(|_| history.sender);
        let order = |k: &Kept| {
            (k.event.cmp(&message.event_id))
                .then(k.target.cmp(&target))
                .then((k.place as u8).cmp(&(place as u8)))
                .then(k.sender.cmp(&sender))
                .then_with(|| k.payload.cmp_by_content(&message.payload, strings))
        };
        match self.left.binary_search_by(order) {
            Ok(at) => self.left[at].count += u32::from(history.counted),
            Err(at) => self.left.insert(
                at,
                Kept {
                    event: message.event_id,
                    payload: message.payload.clone(),
                    target,
                    place,
                    sender,
                    count: 1,
                },
            ),
        }
    }

    pub(super) fn assigned(&mut self, machine: MachineInstanceId, field: u16) {
        self.assigned.insert((machine, field));
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.left.is_empty() && self.in_order.is_empty() && self.assigned.is_empty()
    }

    /// See [`crate::runtime::Runtime::history_bytes`].
    pub(super) fn bytes(
        &self,
        rename: &dyn Fn(MachineInstanceId) -> u32,
        value: &dyn Fn(&mut Vec<u8>, &Value),
    ) -> Vec<u8> {
        let mut out = Vec::new();
        if self.is_empty() {
            return out;
        }
        let number = |out: &mut Vec<u8>, n: u32| out.extend_from_slice(&n.to_le_bytes());
        let message = |k: &Kept| {
            let mut one = Vec::new();
            number(&mut one, k.event);
            number(&mut one, rename(k.target));
            number(&mut one, k.sender.map_or(u32::MAX, rename));
            number(&mut one, k.count);
            one.push(k.place as u8);
            value(&mut one, &k.payload);
            one
        };
        let mut section = |parts: Vec<Vec<u8>>| {
            number(&mut out, parts.len() as u32);
            for part in parts {
                number(&mut out, part.len() as u32);
                out.extend_from_slice(&part);
            }
        };
        section(self.in_order.iter().map(message).collect());
        // Renaming machines can change the order of the rest.
        let mut left: Vec<_> = self.left.iter().map(message).collect();
        left.sort();
        section(left);
        let mut assigned: Vec<_> = (self.assigned.iter())
            .map(|&(m, field)| {
                let mut one = rename(m).to_be_bytes().to_vec();
                one.extend_from_slice(&field.to_be_bytes());
                one
            })
            .collect();
        assigned.sort();
        section(assigned);
        out
    }
}
