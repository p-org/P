//! Transition metadata emitted by every VM step for Receiver-FIFO Actor DPOR (Contract 4).

use crate::property::Violation;

/// Dense runtime machine instance identifier.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash, Ord, PartialOrd)]
pub struct MachineInstanceId(pub u32);

/// Target of a message emitted during a step.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)]
pub struct SendTarget {
    pub receiver: MachineInstanceId,
    pub event_id: u32,
}

/// Action kind scheduled on a single VM step.
#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub enum ActionKind {
    Deliver {
        sender: Option<MachineInstanceId>,
        receiver: MachineInstanceId,
        event_id: u32,
    },
    Control,
    Choose {
        bound: usize,
        chosen: usize,
    },
    Create {
        child: MachineInstanceId,
    },
}

/// Metadata returned by `VmStepper::step` so Wave 3 Actor DPOR needs zero VM rewrite.
#[derive(Clone, Debug)]
pub struct TransitionMeta {
    pub actor: MachineInstanceId,
    pub kind: ActionKind,
    pub sends: Vec<SendTarget>,
    pub created: Vec<MachineInstanceId>,
    pub reads_shared_spec: bool,
    /// Spec monitor instances that entered a `Temperature::Cold` state at any point during this
    /// step (including transient mid-step `Hot -> Cold -> Hot` visits).
    pub cold_visited_monitors: Vec<MachineInstanceId>,
    /// Every `(monitor_instance_id, new_state_id)` transition occurring during this step across
    /// both `spec` and `scenario` monitors (via `announce`, `send`, `Do`-handler `goto`, or `on e goto`).
    pub monitor_transitions: Vec<(MachineInstanceId, u32)>,
}

impl Default for TransitionMeta {
    fn default() -> Self {
        Self {
            actor: MachineInstanceId(0),
            kind: ActionKind::Control,
            sends: Vec::new(),
            created: Vec::new(),
            reads_shared_spec: false,
            cold_visited_monitors: Vec::new(),
            monitor_transitions: Vec::new(),
        }
    }
}

/// Schedulable action returned by `VmStepper::enabled_actions`.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)]
pub enum StepAction {
    RunActor(MachineInstanceId),
    Choose {
        actor: MachineInstanceId,
        choice: usize,
    },
    /// Takes the message at `queue_index` out of the actor's buffer. A `queue` leaves no choice,
    /// so there [`StepAction::RunActor`] takes the oldest message.
    Deliver {
        actor: MachineInstanceId,
        queue_index: usize,
    },
    /// Starts action `index` of the state that the ready actor is in.
    Act {
        actor: MachineInstanceId,
        index: usize,
    },
}

/// A step that fairness looks at on its own, and not only as one of the steps of its machine
/// (SEMANTICS 8.3). Steps that are equal here count as the same step.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum FairStep {
    /// Takes a message with this sender, event and payload.
    Message(Box<[u8]>),
    /// Starts `fair action` number `index` of `state`.
    Action { state: u32, index: u32 },
    /// Runs the `on null` handler of `state`.
    Null { state: u32 },
}

impl FairStep {
    /// Whether the step must be taken if it is available again and again, and not only if it stays
    /// available.
    pub fn is_strong(&self) -> bool {
        matches!(self, Self::Message(_))
    }
}

impl StepAction {
    /// The machine that takes the step.
    #[inline]
    pub fn actor(self) -> MachineInstanceId {
        match self {
            Self::RunActor(actor)
            | Self::Choose { actor, .. }
            | Self::Deliver { actor, .. }
            | Self::Act { actor, .. } => actor,
        }
    }
}

/// Temperature summary across all active spec/scenario monitors.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq)]
pub struct TemperatureSummary {
    pub any_hot: bool,
    pub all_cold: bool,
}

/// Runtime error surfaced by a VM step.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum VmError {
    AssertionFailed {
        machine: MachineInstanceId,
        message: String,
    },
    UnhandledEvent {
        machine: MachineInstanceId,
        state: String,
        event: String,
    },
    NullTarget {
        machine: MachineInstanceId,
    },
    Deadlock,
    QueueOverflow {
        machine: MachineInstanceId,
    },
    InvalidOperation(String),
    /// An `invariant`, `init-condition` or `axiom` is false or cannot be evaluated. Only with
    /// [`RuntimeConfig::properties`](crate::runtime::RuntimeConfig::properties).
    PropertyViolated(Box<Violation>),
}
