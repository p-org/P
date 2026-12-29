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
}

/// Schedulable action returned by `VmStepper::enabled_actions`.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)]
pub enum StepAction {
    RunActor(MachineInstanceId),
    Choose {
        actor: MachineInstanceId,
        choice: usize,
    },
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
