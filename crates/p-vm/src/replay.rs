//! Deterministic seed-replay trace recorder and structural coverage tracker
//! (zero hot-path logging, Wave 2B `W2B-2`).

use std::collections::BTreeSet;
use std::sync::Arc;

use p_ir::p_sema::hir::FunRole;
use p_span::Span;
use rustc_hash::FxHashSet;

use crate::VmStepper;
use crate::code::{Code, CodeFun, FuncId, Instr, Pc};
use crate::foreign::ForeignRegistry;
use crate::meta::{MachineInstanceId, StepAction, VmError};
use crate::runtime::{Runtime, RuntimeConfig};

/// Structured semantic event captured during traced execution or deterministic replay.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TraceEventKind {
    CreateMonitor {
        monitor_name: String,
        monitor_id: MachineInstanceId,
        /// Its arguments, as one named tuple.
        payload: String,
    },
    CreateMachine {
        creator: Option<MachineInstanceId>,
        machine_name: String,
        machine_id: MachineInstanceId,
        payload: String,
    },
    StateEntry {
        machine_name: String,
        machine_id: MachineInstanceId,
        state_name: String,
        payload: Option<String>,
    },
    StateExit {
        machine_name: String,
        machine_id: MachineInstanceId,
        state_name: String,
    },
    SendEvent {
        sender: MachineInstanceId,
        sender_name: String,
        target: MachineInstanceId,
        target_name: String,
        event_name: String,
        payload: String,
    },
    DequeueEvent {
        machine_name: String,
        machine_id: MachineInstanceId,
        sender: Option<MachineInstanceId>,
        event_name: String,
        payload: String,
    },
    ReceiveEvent {
        machine_name: String,
        machine_id: MachineInstanceId,
        sender: Option<MachineInstanceId>,
        event_name: String,
        payload: String,
    },
    RaiseEvent {
        machine_name: String,
        machine_id: MachineInstanceId,
        event_name: String,
        payload: String,
    },
    /// The machine starts one of the actions of its state.
    Act {
        machine_name: String,
        machine_id: MachineInstanceId,
        state_name: String,
        action_name: String,
    },
    GotoState {
        machine_name: String,
        machine_id: MachineInstanceId,
        from_state: String,
        to_state: String,
        payload: Option<String>,
    },
    Announce {
        sender: MachineInstanceId,
        sender_name: String,
        event_name: String,
        payload: String,
    },
    MonitorTransition {
        monitor_name: String,
        monitor_id: MachineInstanceId,
        event_name: String,
        from_state: String,
        to_state: String,
        payload: String,
    },
    Choose {
        machine_name: String,
        machine_id: MachineInstanceId,
        bound: usize,
        chosen: usize,
        value: String,
    },
    Print {
        machine_name: String,
        machine_id: MachineInstanceId,
        message: String,
    },
    Halt {
        machine_name: String,
        machine_id: MachineInstanceId,
    },
    Error {
        error: VmError,
        /// Whose code failed, if it was code.
        machine: Option<MachineInstanceId>,
    },
}

/// Single timestamped event in a [`RecordedTrace`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TraceEvent {
    pub step: u64,
    pub kind: TraceEventKind,
    pub span: Option<Span>,
}

/// Complete structured trace produced by [`TraceRecorder`] or [`ReplayDriver`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecordedTrace {
    pub plan_name: String,
    pub events: Vec<TraceEvent>,
}

/// Optional observer attached to [`Runtime`] only during trace replay / diagnostic runs.
#[derive(Clone, Debug, Default)]
pub struct TraceRecorder {
    plan_name: String,
    events: Vec<TraceEvent>,
    /// Whose code failed and where it stands, for the failure about to be recorded.
    fault: Option<(MachineInstanceId, Span)>,
}

impl TraceRecorder {
    pub fn new(plan_name: impl Into<String>) -> Self {
        Self {
            plan_name: plan_name.into(),
            events: Vec::new(),
            fault: None,
        }
    }

    /// The first call counts: when a spec fails, so does the `send` that it observes.
    pub(crate) fn note_fault(&mut self, machine: MachineInstanceId, span: Span) {
        self.fault.get_or_insert((machine, span));
    }

    pub(crate) fn take_fault(&mut self) -> Option<(MachineInstanceId, Span)> {
        self.fault.take()
    }

    #[inline]
    pub fn record(&mut self, step: u64, kind: TraceEventKind, span: Option<Span>) {
        self.events.push(TraceEvent { step, kind, span });
    }

    pub fn events(&self) -> &[TraceEvent] {
        &self.events
    }

    pub fn into_trace(self) -> RecordedTrace {
        RecordedTrace {
            plan_name: self.plan_name,
            events: self.events,
        }
    }

    pub fn snapshot(&self) -> RecordedTrace {
        RecordedTrace {
            plan_name: self.plan_name.clone(),
            events: self.events.clone(),
        }
    }
}

/// Structural coverage accumulator attached to [`Runtime`] when coverage collection is enabled.
///
/// Tracks:
/// - Covered `(machine_id, state_id)` pairs
/// - Covered `(machine_id, state_id, event_id)` event-handler pairs
/// - Covered `(machine_id, state_id, index)` actions
/// - Executed `(func_id, pc)` bytecode instructions
/// - Branch outcomes `(func_id, pc, taken)` for conditional jumps
#[derive(Clone, Debug, Default)]
pub struct CoverageTracker {
    pub states: FxHashSet<(u32, u32)>,
    pub handlers: FxHashSet<(u32, u32, u32)>,
    pub actions: FxHashSet<(u32, u32, u32)>,
    pub instructions: FxHashSet<(FuncId, Pc)>,
    pub branches: FxHashSet<(FuncId, Pc, bool)>,
}

impl CoverageTracker {
    pub fn new() -> Self {
        Self::default()
    }

    #[inline]
    pub fn record_state(&mut self, machine_id: u32, state_id: u32) {
        self.states.insert((machine_id, state_id));
    }

    #[inline]
    pub fn record_handler(&mut self, machine_id: u32, state_id: u32, event_id: u32) {
        self.handlers.insert((machine_id, state_id, event_id));
    }

    #[inline]
    pub fn record_action(&mut self, machine_id: u32, state_id: u32, index: u32) {
        self.actions.insert((machine_id, state_id, index));
    }

    #[inline]
    pub fn record_instruction(&mut self, func_id: FuncId, pc: Pc) {
        self.instructions.insert((func_id, pc));
    }

    #[inline]
    pub fn record_branch(&mut self, func_id: FuncId, pc: Pc, taken: bool) {
        self.branches.insert((func_id, pc, taken));
    }

    pub fn merge(&mut self, other: &Self) {
        self.states.extend(other.states.iter().copied());
        self.handlers.extend(other.handlers.iter().copied());
        self.actions.extend(other.actions.iter().copied());
        self.instructions.extend(other.instructions.iter().copied());
        self.branches.extend(other.branches.iter().copied());
    }

    pub fn snapshot(&self) -> CoverageSnapshot {
        CoverageSnapshot {
            states: self.states.iter().copied().collect(),
            handlers: self.handlers.iter().copied().collect(),
            actions: self.actions.iter().copied().collect(),
            instructions: self.instructions.iter().copied().collect(),
            branches: self.branches.iter().copied().collect(),
        }
    }
}

/// Deterministic, canonically ordered structural coverage snapshot.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CoverageSnapshot {
    pub states: BTreeSet<(u32, u32)>,
    pub handlers: BTreeSet<(u32, u32, u32)>,
    pub actions: BTreeSet<(u32, u32, u32)>,
    pub instructions: BTreeSet<(FuncId, Pc)>,
    pub branches: BTreeSet<(FuncId, Pc, bool)>,
}

/// The arguments in a test are not part of the model.
fn is_counted(f: &CodeFun) -> bool {
    !f.is_foreign && f.role != FunRole::TestArguments
}

fn counted_funs(code: &Code) -> impl Iterator<Item = &CodeFun> {
    code.funs.iter().filter(|f| is_counted(f))
}

impl CoverageSnapshot {
    pub fn merge(&mut self, other: &Self) {
        self.states.extend(other.states.iter().copied());
        self.handlers.extend(other.handlers.iter().copied());
        self.actions.extend(other.actions.iter().copied());
        self.instructions.extend(other.instructions.iter().copied());
        self.branches.extend(other.branches.iter().copied());
    }

    /// Lists uncovered states formatted as `"Machine.State"`.
    pub fn uncovered_states(&self, code: &Code) -> Vec<String> {
        let mut out = Vec::new();
        for m in &code.machines {
            for s in &m.states {
                if !self.states.contains(&(m.id, s.id)) {
                    out.push(format!("{}.{}", m.name, s.name));
                }
            }
        }
        out
    }

    /// Lists uncovered event handlers formatted as `"Machine.State.Event"`, and actions that never
    /// ran as `"Machine.State.action name"`.
    pub fn uncovered_handlers(&self, code: &Code) -> Vec<String> {
        let mut out = Vec::new();
        for m in &code.machines {
            for s in &m.states {
                for &ev_id in s.handlers.keys() {
                    if !self.handlers.contains(&(m.id, s.id, ev_id)) {
                        out.push(format!("{}.{}.{}", m.name, s.name, code.event_name(ev_id)));
                    }
                }
                for (index, action) in s.actions.iter().enumerate() {
                    if !self.actions.contains(&(m.id, s.id, index as u32)) {
                        out.push(format!("{}.{}.action {}", m.name, s.name, action.name));
                    }
                }
            }
        }
        out
    }

    /// Percentage of compiled bytecode instructions executed (`0.0..=100.0`).
    pub fn statements_pct(&self, code: &Code) -> f64 {
        let total: usize = counted_funs(code).map(|f| f.instructions.len()).sum();
        if total == 0 {
            return 100.0;
        }
        let run = (self.instructions.iter()).filter(|(f, _)| is_counted(&code.funs[*f as usize]));
        (run.count() as f64 * 100.0) / (total as f64)
    }

    /// Percentage of conditional branch edges (`true`/`false`) executed (`0.0..=100.0`).
    pub fn branches_pct(&self, code: &Code) -> f64 {
        let total_edges: usize = counted_funs(code)
            .flat_map(|f| f.instructions.iter())
            .filter(|i| matches!(i, Instr::JumpIfFalse(_, _) | Instr::JumpIfTrue(_, _)))
            .count()
            * 2;
        if total_edges == 0 {
            return 100.0;
        }
        let run = (self.branches.iter()).filter(|(f, ..)| is_counted(&code.funs[*f as usize]));
        (run.count() as f64 * 100.0) / (total_edges as f64)
    }
}

/// Deterministic action-sequence replayer that runs a recorded schedule with tracing
/// and structural coverage enabled.
pub struct ReplayDriver;

impl ReplayDriver {
    /// Replays `actions` from the initial state of `plan_idx` using default [`RuntimeConfig`].
    pub fn replay(
        code: Arc<Code>,
        plan_idx: usize,
        registry: Arc<ForeignRegistry>,
        actions: &[StepAction],
    ) -> (RecordedTrace, CoverageSnapshot, Result<(), VmError>) {
        Self::replay_with_config(code, plan_idx, registry, RuntimeConfig::default(), actions)
    }

    /// Replays `actions` from the initial state of `plan_idx` using explicit `config`.
    pub fn replay_with_config(
        code: Arc<Code>,
        plan_idx: usize,
        registry: Arc<ForeignRegistry>,
        config: RuntimeConfig,
        actions: &[StepAction],
    ) -> (RecordedTrace, CoverageSnapshot, Result<(), VmError>) {
        let plan_name = code
            .plans
            .get(plan_idx)
            .map(|p| p.name.to_string())
            .unwrap_or_else(|| format!("plan_{plan_idx}"));

        let mut rt = match Runtime::new_with_observers(
            code,
            plan_idx,
            registry,
            config,
            Some(TraceRecorder::new(plan_name.clone())),
            Some(CoverageTracker::new()),
        ) {
            Ok(rt) => rt,
            Err(err) => {
                let mut trace = RecordedTrace {
                    plan_name,
                    events: Vec::new(),
                };
                trace.events.push(TraceEvent {
                    step: 0,
                    kind: TraceEventKind::Error {
                        error: err.clone(),
                        machine: None,
                    },
                    span: None,
                });
                return (trace, CoverageSnapshot::default(), Err(err));
            }
        };

        let mut outcome = Ok(());
        for &action in actions {
            if let Err(err) = rt.step(action) {
                outcome = Err(err);
                break;
            }
        }

        let trace = rt
            .take_trace()
            .map(TraceRecorder::into_trace)
            .unwrap_or_else(|| RecordedTrace {
                plan_name,
                events: Vec::new(),
            });
        let cov = rt.take_coverage().map(|c| c.snapshot()).unwrap_or_default();
        (trace, cov, outcome)
    }
}
