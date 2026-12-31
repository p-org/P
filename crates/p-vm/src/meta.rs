//! Transition metadata emitted by every VM step for Receiver-FIFO Actor DPOR (Contract 4).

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
    /// Takes the message at `queue_index` out of the actor's buffer. Only
    /// [`TransportMode::UnorderedBag`](crate::TransportMode::UnorderedBag) has this action; a FIFO
    /// queue leaves no choice, so there [`StepAction::RunActor`] takes the oldest message.
    Deliver {
        actor: MachineInstanceId,
        queue_index: usize,
    },
}

impl StepAction {
    /// The machine that takes the step.
    #[inline]
    pub fn actor(self) -> MachineInstanceId {
        match self {
            Self::RunActor(actor) | Self::Choose { actor, .. } | Self::Deliver { actor, .. } => {
                actor
            }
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
}
