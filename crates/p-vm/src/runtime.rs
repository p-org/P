//! Threadless receiver-FIFO cooperative VM runtime implementing `VmStepper` (Wave 2B `W2B-2`).

use std::cmp::Ordering;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering as AtomicOrdering};

use p_ir::p_sema::ty::PType;
use p_ir::p_sema::{MachineKind, Temperature};

use crate::VmStepper;
use crate::buffer::{self, BufferKind};
use crate::builtins::{self, compare_ordered};
use crate::code::{
    CODE_EVENT_HALT, CODE_EVENT_NULL, Code, CodeAction, CodePlanMonitor, CodeState, FuncId, Instr,
    Pc, RecvCaseCode, Reg, StateActionCode,
};
use crate::codec;
use crate::foreign::ForeignRegistry;
use crate::hash;
use crate::meta::{
    ActionKind, FairStep, MachineInstanceId, SendTarget, StepAction, TemperatureSummary,
    TransitionMeta, VmError,
};
use crate::property::{PropertyWatch, Record};
use crate::replay::{CoverageTracker, TraceEventKind, TraceRecorder};
use crate::value::{StringInterner, Value};

/// Default single-step bytecode instruction budget guarding against infinite loops inside a handler.
pub const DEFAULT_MAX_INSTRUCTIONS_PER_STEP: usize = 1_000_000;

/// Largest `n` in `choose(n)`, and largest collection in `choose(c)`.
pub const MAX_CHOICES: usize = 10_000;

/// Maximum nested function call depth within a single machine or monitor activation.
const MAX_CALL_DEPTH: usize = 1024;

/// Notes what happens to the specs and scenarios. Clones write to the same log, so that one log
/// covers all runs of a check.
#[derive(Clone, Debug)]
pub struct SpecLog(Arc<[SpecLogEntry]>);

#[derive(Debug, Default)]
struct SpecLogEntry {
    received_event: AtomicBool,
    became_hot: AtomicU64,
}

impl SpecLog {
    pub fn new(code: &Code) -> Self {
        Self(
            code.machines
                .iter()
                .map(|_| SpecLogEntry::default())
                .collect(),
        )
    }

    /// Whether the spec or scenario with this machine ID received an event in any run.
    pub fn received_event(&self, machine_id: u32) -> bool {
        (self.0[machine_id as usize].received_event).load(AtomicOrdering::Relaxed)
    }

    /// How often the spec with this machine ID went from a state that is not `hot` to one that is,
    /// or started in one.
    pub fn became_hot(&self, machine_id: u32) -> u64 {
        (self.0[machine_id as usize].became_hot).load(AtomicOrdering::Relaxed)
    }

    fn record_event(&self, machine_id: u32) {
        // Checking first keeps threads from writing to the same memory over and over.
        if !self.received_event(machine_id) {
            (self.0[machine_id as usize].received_event).store(true, AtomicOrdering::Relaxed);
        }
    }

    fn record_hot(&self, machine_id: u32) {
        (self.0[machine_id as usize].became_hot).fetch_add(1, AtomicOrdering::Relaxed);
    }
}

/// Configuration knobs for [`Runtime`].
#[derive(Clone, Debug)]
pub struct RuntimeConfig {
    /// Optional upper bound on each machine's inbox queue length.
    /// Exceeding this bound returns [`VmError::QueueOverflow`].
    pub max_queue_size: Option<usize>,
    /// Optional single-step instruction budget guarding against non-terminating loops.
    pub max_instructions_per_step: Option<usize>,
    /// The buffer of machines that do not declare one.
    pub default_buffer: BufferKind,
    /// If set, notes which specs received an event or became `hot`.
    pub spec_log: Option<SpecLog>,
    /// A `send all` over a set always goes in the order of the set, as in generated Rust.
    pub send_all_in_order: bool,
    /// The invariants to evaluate after each step, if any. The history that they need is then
    /// part of the state.
    pub properties: Option<Arc<PropertyWatch>>,
}

impl Default for RuntimeConfig {
    fn default() -> Self {
        Self {
            max_queue_size: None,
            max_instructions_per_step: Some(DEFAULT_MAX_INSTRUCTIONS_PER_STEP),
            default_buffer: BufferKind::Queue,
            spec_log: None,
            send_all_in_order: false,
            properties: None,
        }
    }
}

/// A message in the buffer of a machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueuedEvent {
    pub event_id: u32,
    pub payload: Value,
    pub sender: Option<MachineInstanceId>,
}

/// Bytecode activation frame inside a machine or monitor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallFrame {
    pub func_id: FuncId,
    pub pc: Pc,
    pub regs: Vec<Value>,
    /// Register in the caller frame that receives this frame's return value.
    pub return_dst: Option<Reg>,
}

/// Nondeterministic choice domain for `Instr::Nondet` and `Instr::Choose`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChooseDomain {
    /// Boolean domain (`0 => false`, `1 => true`).
    Bool,
    /// The integers `0..count` (`count > 0`). `choose(n)` includes `n`, so its count is `n + 1`.
    Int(usize),
    /// Non-empty sequence/set/map-key domain (`0..values.len()`).
    Values(Vec<Value>),
}

impl ChooseDomain {
    #[inline]
    pub fn len(&self) -> usize {
        match self {
            ChooseDomain::Bool => 2,
            ChooseDomain::Int(count) => *count,
            ChooseDomain::Values(vs) => vs.len(),
        }
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn resolve(&self, choice: usize) -> Result<Value, VmError> {
        let bound = self.len();
        if choice >= bound {
            return Err(VmError::InvalidOperation(format!(
                "choice index {choice} out of bounds for domain size {bound}"
            )));
        }
        Ok(match self {
            ChooseDomain::Bool => Value::Bool(choice != 0),
            ChooseDomain::Int(_) => Value::Int(choice as i64),
            ChooseDomain::Values(vs) => vs[choice].clone(),
        })
    }
}

/// Multi-phase state transition continuation (`exit` -> `transition_fn` -> `entry`, or `exit` -> `halt`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransitionCont {
    None,
    AfterExit {
        target: u32,
        transition_fn: Option<FuncId>,
        payload: Value,
    },
    /// Nothing is left to run before the entry code of `target`.
    AfterTransitionFn {
        target: u32,
        payload: Value,
    },
    /// The machine halts once the exit code of its current state (if any) has finished.
    HaltAfterExit,
}

/// Cooperative execution stage of a machine instance.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MachineStage {
    /// The entry code of the current state has not started, and the machine takes no message
    /// before it: the machine is new, or it did a `goto` to a state whose entry code is a step of
    /// its own ([`crate::code::CodeState::entry_is_own_step`]).
    PendingEntry { payload: Value },
    /// Ready to dequeue the next non-deferred event (or fire an `on null` handler).
    Idle,
    /// Blocked in `receive` scanning FIFO inbox for the first event matching `cases`.
    WaitingReceive {
        frames: Vec<CallFrame>,
        cont: TransitionCont,
        cases: Vec<RecvCaseCode>,
    },
    /// Blocked at `choose` / `$` awaiting scheduler choice `0..choices.len()`.
    WaitingChoose {
        frames: Vec<CallFrame>,
        cont: TransitionCont,
        dst: Reg,
        choices: ChooseDomain,
        fair: bool,
    },
    /// Paused in the middle of a handler, right before an instruction whose order relative to
    /// other machines matters (see [`Runtime`], "Where a handler pauses"). Resuming executes
    /// that instruction.
    Yielded {
        frames: Vec<CallFrame>,
        cont: TransitionCont,
    },
    /// Paused in the middle of a `send`: the specs have observed the event, and it has not yet
    /// entered the target's buffer. Resuming enqueues it and continues the handler.
    SendInFlight {
        target: MachineInstanceId,
        event_id: u32,
        payload: Value,
        frames: Vec<CallFrame>,
        cont: TransitionCont,
    },
}

/// Live actor (normal P machine) instance.
#[derive(Clone, Debug)]
pub struct MachineInstance {
    pub id: MachineInstanceId,
    pub machine_id: u32,
    pub interface_id: Option<u32>,
    pub fields: Vec<Value>,
    pub state: u32,
    pub queue: VecDeque<QueuedEvent>,
    pub stage: MachineStage,
    /// The actions of the state whose condition holds, worked out each time the machine becomes
    /// ready. Conditions read only the fields, so nothing else can change this, and it is not a
    /// part of the state that is hashed.
    pub ready_actions: Vec<u32>,
    pub halted: bool,
    pub(crate) hashed_contrib: Option<u128>,
    pub(crate) dirty: bool,
}

/// Synchronous `spec` or `scenario` monitor instance.
#[derive(Clone, Debug)]
pub struct MonitorInstance {
    pub id: MachineInstanceId,
    pub machine_id: u32,
    pub monitored_interfaces: Vec<u32>,
    pub fields: Vec<Value>,
    pub state: u32,
    pub(crate) hashed_contrib: Option<u128>,
    pub(crate) dirty: bool,
}

/// Helper distinguishing actor vs monitor execution inside the shared bytecode loop.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
enum ExecOwner {
    Actor(usize),
    Monitor(usize),
}

enum StepOutcome {
    Done,
    SuspendReceive {
        frames: Vec<CallFrame>,
        cont: TransitionCont,
        cases: Vec<RecvCaseCode>,
    },
    SuspendChoose {
        frames: Vec<CallFrame>,
        cont: TransitionCont,
        dst: Reg,
        choices: ChooseDomain,
        fair: bool,
    },
    SuspendYield {
        frames: Vec<CallFrame>,
        cont: TransitionCont,
    },
    SuspendSend {
        target: MachineInstanceId,
        event_id: u32,
        payload: Value,
        frames: Vec<CallFrame>,
        cont: TransitionCont,
    },
    /// The entry code of state `target` is a step of its own.
    SuspendEntry {
        target: u32,
        payload: Value,
    },
}

/// Effects and bookkeeping of the step being executed.
#[derive(Debug, Default)]
struct StepCtx {
    sends: Vec<SendTarget>,
    created: Vec<MachineInstanceId>,
    reads_shared_spec: bool,
    cold_visited_monitors: Vec<MachineInstanceId>,
    monitor_transitions: Vec<(MachineInstanceId, u32)>,
    /// Remaining instruction budget of this step.
    budget: Option<usize>,
    /// Something another machine could react to (a send, an observed `announce`, a `new`, or the
    /// decision that no message was available) has happened since the last point where other
    /// machines could run. Every step begins at such a point, except in the setup, where a `new`
    /// counts until the setup ends. So this is not part of the state.
    visible: bool,
    /// What the outermost function returned.
    returned: Option<Value>,
}

impl StepCtx {
    fn new(budget: Option<usize>) -> Self {
        Self {
            budget,
            ..Self::default()
        }
    }

    fn into_meta(self, actor: MachineInstanceId, kind: ActionKind) -> TransitionMeta {
        TransitionMeta {
            actor,
            kind,
            sends: self.sends,
            created: self.created,
            reads_shared_spec: self.reads_shared_spec,
            cold_visited_monitors: self.cold_visited_monitors,
            monitor_transitions: self.monitor_transitions,
        }
    }
}

/// Threadless receiver-FIFO cooperative P bytecode virtual machine.
///
/// # Where a handler pauses
///
/// Other machines may run before every `send` and `announce` of a handler. A step ends early,
/// in [`MachineStage::Yielded`], only where that can make a difference
/// (`Docs/p4-rust/SEMANTICS.md`, section 2):
///
/// - before a `send` or `announce` of an event that an attached spec or scenario observes;
/// - before a `send` whose arrival order matters: the target has a FIFO queue, or its kind has
///   `on null` or `case null`, or `max_queue_size` is set;
/// - before an `assume` that fails.
///
/// These pauses are skipped while the step has done nothing another machine could react to
/// (`StepCtx::visible`): pausing there equals not having started the step. If a spec
/// observes the event of a `send` whose arrival order matters, the step always ends once more
/// between running the specs and enqueueing, in [`MachineStage::SendInFlight`].
///
/// A step also ends, in [`MachineStage::PendingEntry`], after a `goto` to a state whose entry code
/// can lead back to that state (SEMANTICS 2.5b). Otherwise the step might never end.
///
/// # The setup
///
/// The first segment of the main machine up to its first `send` or `announce` is the setup
/// (SEMANTICS 2.1a). Until it ends, only the main machine has actions, so that a system is complete
/// before any part of it runs. Nothing is lost by that: what the other machines could have done
/// earlier commutes with the rest of the setup. An `assume` that fails is the exception, because it
/// drops what they did. So it ends the setup, too, if there are other machines.
///
/// The rule looks only at the event, the kind of the target and the configuration, never at the
/// state of another machine. Partial-order reduction relies on that. Spec code never pauses.
#[derive(Clone, Debug)]
pub struct Runtime {
    pub(crate) code: Arc<Code>,
    pub(crate) plan_idx: usize,
    pub(crate) registry: Arc<ForeignRegistry>,
    pub(crate) config: RuntimeConfig,
    pub(crate) strings: StringInterner,
    pub(crate) monitors: Vec<MonitorInstance>,
    pub(crate) machines: Vec<MachineInstance>,
    pub(crate) next_instance_id: u32,
    pub(crate) combined_hash: u128,
    pub(crate) hash_initialized: bool,
    pub(crate) dirty_monitors: Vec<usize>,
    pub(crate) dirty_machines: Vec<usize>,
    pub(crate) step_count: u64,
    /// The setup is not over (see [`Runtime`], "The setup").
    pub(crate) in_setup: bool,
    /// What the driver has defined, in the order of the open functions.
    pub(crate) definitions: Vec<Definition>,
    pub(crate) record: Record,
    /// For each property, see [`crate::property::PropertyWatch::sampling`]. No part of the state.
    pub(crate) credit: Vec<i64>,
    pub(crate) trace: Option<TraceRecorder>,
    pub(crate) coverage: Option<CoverageTracker>,
    /// What the last step did if it failed (see [`Runtime::take_failed_meta`]).
    failed_meta: Option<TransitionMeta>,
}

/// A run that failed before its first step.
#[derive(Debug)]
pub struct FailedStart {
    pub error: VmError,
    /// The run until then. `None` if the test could not begin at all.
    pub run: Option<Runtime>,
}

/// What the driver defined for an open function.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Definition {
    pub open: FuncId,
    pub fun: FuncId,
    /// The first arguments of `fun`.
    pub captured: Vec<Value>,
}

const INSTRUCTION_BUDGET_EXCEEDED: &str = "instruction budget exceeded";

impl Runtime {
    /// Creates a new [`Runtime`] for `plan_idx` with default [`RuntimeConfig`] and zero tracing overhead.
    pub fn new(
        code: Arc<Code>,
        plan_idx: usize,
        registry: Arc<ForeignRegistry>,
    ) -> Result<Self, VmError> {
        Self::new_with_config(code, plan_idx, registry, RuntimeConfig::default())
    }

    /// Creates a new [`Runtime`] for `plan_idx` with explicit [`RuntimeConfig`] and zero tracing overhead.
    pub fn new_with_config(
        code: Arc<Code>,
        plan_idx: usize,
        registry: Arc<ForeignRegistry>,
        config: RuntimeConfig,
    ) -> Result<Self, VmError> {
        Self::new_with_observers(code, plan_idx, registry, config, None, None)
    }

    /// Creates a new [`Runtime`] with optional [`TraceRecorder`] and [`CoverageTracker`] observers.
    pub fn new_with_observers(
        code: Arc<Code>,
        plan_idx: usize,
        registry: Arc<ForeignRegistry>,
        config: RuntimeConfig,
        trace: Option<TraceRecorder>,
        coverage: Option<CoverageTracker>,
    ) -> Result<Self, VmError> {
        Self::begin(code, plan_idx, registry, config, trace, coverage).map_err(|f| f.error)
    }

    /// Like [`Self::new_with_observers`], but keeps a run that fails while its specs start, so that
    /// a report can say where.
    pub fn begin(
        code: Arc<Code>,
        plan_idx: usize,
        registry: Arc<ForeignRegistry>,
        config: RuntimeConfig,
        trace: Option<TraceRecorder>,
        coverage: Option<CoverageTracker>,
    ) -> Result<Self, Box<FailedStart>> {
        let mut rt = Self::without_machines(code, plan_idx, registry, config, trace, coverage)
            .map_err(|error| FailedStart { error, run: None })?;
        match rt.create_specs_and_driver() {
            Ok(()) => Ok(rt),
            Err(error) => {
                rt.record_error_if_tracing(&error);
                let run = Some(rt);
                Err(Box::new(FailedStart { error, run }))
            }
        }
    }

    fn create_specs_and_driver(&mut self) -> Result<(), VmError> {
        let rt = self;
        let plan_idx = rt.plan_idx;

        // 1. Instantiate all spec/scenario monitors in the order of the plan.
        let main_args = rt.code.plans[plan_idx].main_args;
        for monitor in rt.code.plans[plan_idx].monitors.clone() {
            let args = rt.test_arguments(monitor.machine_id, monitor.args)?;
            let mon_idx = rt.instantiate_monitor(monitor, &args)?;
            rt.run_monitor_start_entry(mon_idx)?;
        }

        // 2. Instantiate main machine (staged in PendingEntry so any `choose`/`receive` in main's
        //    start entry is scheduled cleanly by the checker).
        if let Some(main_mid) = rt.code.plans[plan_idx].main {
            let main_iface = rt.code.plans[plan_idx]
                .main_interface
                .or_else(|| {
                    rt.code
                        .machines
                        .get(main_mid as usize)
                        .and_then(|m| m.implicit_interface)
                        .filter(|iid| {
                            rt.code.plans[plan_idx].interface_def.get(iid) == Some(&main_mid)
                        })
                })
                .or_else(|| {
                    rt.code.plans[plan_idx]
                        .interface_def
                        .iter()
                        .find_map(|(&iid, &mid)| (mid == main_mid).then_some(iid))
                })
                .or_else(|| {
                    rt.code
                        .machines
                        .get(main_mid as usize)
                        .and_then(|m| m.implicit_interface)
                });
            let args = rt.test_arguments(main_mid, main_args)?;
            let _ = rt.instantiate_machine(None, main_mid, main_iface, args)?;
            rt.in_setup = true;
        }

        Ok(())
    }

    /// The arguments that a test gives each of its specs, in the order of the plan, and the strings
    /// that they refer to.
    pub fn spec_arguments(
        code: Arc<Code>,
        plan_idx: usize,
        registry: Arc<ForeignRegistry>,
    ) -> Result<(Vec<Value>, StringInterner), VmError> {
        let config = RuntimeConfig::default();
        let mut rt = Self::without_machines(code, plan_idx, registry, config, None, None)?;
        let monitors = rt.code.plans[plan_idx].monitors.clone();
        let args = (monitors.iter())
            .map(|m| rt.test_arguments(m.machine_id, m.args))
            .collect::<Result<_, _>>()?;
        Ok((args, rt.strings))
    }

    fn without_machines(
        code: Arc<Code>,
        plan_idx: usize,
        registry: Arc<ForeignRegistry>,
        config: RuntimeConfig,
        trace: Option<TraceRecorder>,
        coverage: Option<CoverageTracker>,
    ) -> Result<Self, VmError> {
        if plan_idx >= code.plans.len() {
            return Err(VmError::InvalidOperation(format!(
                "plan index {plan_idx} out of range (code has {} plan(s))",
                code.plans.len()
            )));
        }
        let strings = code.make_interner();
        Ok(Self {
            code,
            plan_idx,
            registry,
            config,
            strings,
            monitors: Vec::new(),
            machines: Vec::new(),
            next_instance_id: 0,
            combined_hash: 0,
            hash_initialized: false,
            dirty_monitors: Vec::new(),
            dirty_machines: Vec::new(),
            step_count: 0,
            in_setup: false,
            definitions: Vec::new(),
            record: Record::default(),
            credit: Vec::new(),
            trace,
            coverage,
            failed_meta: None,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn from_decoded(
        code: Arc<Code>,
        plan_idx: usize,
        registry: Arc<ForeignRegistry>,
        config: RuntimeConfig,
        strings: StringInterner,
        monitors: Vec<MonitorInstance>,
        machines: Vec<MachineInstance>,
        next_instance_id: u32,
        step_count: u64,
        in_setup: bool,
        definitions: Vec<Definition>,
        record: Record,
    ) -> Self {
        let dirty_monitors = (0..monitors.len()).collect();
        let dirty_machines = (0..machines.len()).collect();
        Self {
            code,
            plan_idx,
            registry,
            config,
            strings,
            monitors,
            machines,
            next_instance_id,
            combined_hash: 0,
            hash_initialized: false,
            dirty_monitors,
            dirty_machines,
            step_count,
            in_setup,
            definitions,
            record,
            credit: Vec::new(),
            trace: None,
            coverage: None,
            failed_meta: None,
        }
    }

    // ---- Read-only inspection & classification helpers ----

    #[inline]
    pub fn code(&self) -> &Arc<Code> {
        &self.code
    }

    #[inline]
    pub fn plan_idx(&self) -> usize {
        self.plan_idx
    }

    #[inline]
    pub fn registry(&self) -> &Arc<ForeignRegistry> {
        &self.registry
    }

    #[inline]
    pub fn config(&self) -> &RuntimeConfig {
        &self.config
    }

    #[inline]
    pub fn strings(&self) -> &StringInterner {
        &self.strings
    }

    #[inline]
    pub fn machines(&self) -> &[MachineInstance] {
        &self.machines
    }

    #[inline]
    pub fn monitors(&self) -> &[MonitorInstance] {
        &self.monitors
    }

    #[inline]
    pub fn step_count(&self) -> u64 {
        self.step_count
    }

    /// The main machine is still creating the system (see [`Runtime`], "The setup").
    #[inline]
    pub fn in_setup(&self) -> bool {
        self.in_setup
    }

    /// The machines that only wait for the setup to end. They have no actions yet, but fairness
    /// must treat them as enabled, because each has to start: a setup that never ends would starve
    /// them.
    pub fn held_back_by_setup(&self) -> impl Iterator<Item = MachineInstanceId> + '_ {
        let held = if self.in_setup {
            self.machines.get(1..).unwrap_or_default()
        } else {
            &[]
        };
        held.iter().map(|m| m.id)
    }

    /// Resolves the declared P machine or monitor name for `id`.
    pub fn machine_name(&self, id: MachineInstanceId) -> Option<&str> {
        let raw = id.0 as usize;
        if raw < self.monitors.len() {
            let mid = self.monitors[raw].machine_id as usize;
            return self.code.machines.get(mid).map(|m| m.name.as_str());
        }
        let m_idx = raw - self.monitors.len();
        self.machines
            .get(m_idx)
            .and_then(|m| self.code.machines.get(m.machine_id as usize))
            .map(|m| m.name.as_str())
    }

    /// Number of non-halted live actor machines.
    pub fn live_machine_count(&self) -> usize {
        self.machines.iter().filter(|m| !m.halted).count()
    }

    /// Returns `true` if any live actor is currently blocked inside a `receive` statement.
    pub fn has_blocked_receives(&self) -> bool {
        self.machines
            .iter()
            .any(|m| !m.halted && matches!(m.stage, MachineStage::WaitingReceive { .. }))
    }

    /// Returns `true` if any live actor has deferred-only events stranded in its inbox.
    pub fn has_deferred_events(&self) -> bool {
        self.machines.iter().any(|m| {
            !m.halted
                && matches!(m.stage, MachineStage::Idle)
                && !m.queue.is_empty()
                && self.find_next_dequeue_index(m).is_none()
        })
    }

    /// Returns `true` if any `spec` monitor is currently in a `hot` state.
    /// (`scenario` coverage monitors are exempt from liveness failures.)
    pub fn has_hot_monitor(&self) -> bool {
        self.is_accepting_or_hot().any_hot
    }

    /// Returns `true` if `actor` is currently suspended on a fair `$$` choice.
    pub fn is_waiting_fair_choose(&self, actor: MachineInstanceId) -> bool {
        let Some(idx) = self.actor_index(actor) else {
            return false;
        };
        matches!(
            self.machines[idx].stage,
            MachineStage::WaitingChoose { fair: true, .. }
        )
    }

    /// Returns `true` if `actor` is suspended on an unfair boolean `$` / `choose()` choice
    /// (excluding fair `$$` and integer/collection `choose(x)`).
    pub fn is_waiting_unfair_bool_nondet(&self, actor: MachineInstanceId) -> bool {
        let Some(idx) = self.actor_index(actor) else {
            return false;
        };
        matches!(
            self.machines[idx].stage,
            MachineStage::WaitingChoose {
                choices: ChooseDomain::Bool,
                fair: false,
                ..
            }
        )
    }

    /// Returns the `(monitor_id, current_temperature)` pairs for all `spec` monitors
    /// (excluding `scenario` coverage monitors).
    pub fn spec_monitor_temperatures(&self) -> Vec<(MachineInstanceId, Temperature)> {
        self.monitors
            .iter()
            .filter_map(|mon| {
                let mdef = &self.code.machines[mon.machine_id as usize];
                if mdef.kind == MachineKind::Scenario {
                    return None;
                }
                let temp = mdef.states[mon.state as usize].temperature;
                Some((mon.id, temp))
            })
            .collect()
    }

    /// Returns `true` if the run may end here while at least one live actor is blocked in
    /// `receive`. (Deferred-only events in an `Idle` machine at quiescence are valid P
    /// termination, matching `Integration/Correct/SEM_OneMachine_18`.)
    pub fn is_deadlocked(&self) -> bool {
        self.has_blocked_receives() && self.may_end(&self.enabled_actions())
    }

    /// Returns what the last step did before it failed, if it failed after it had started.
    ///
    /// A step that ends in a false `assume` still reads its input. Partial-order reduction needs
    /// to know that to try the orders in which the input would have been different.
    pub fn take_failed_meta(&mut self) -> Option<TransitionMeta> {
        self.failed_meta.take()
    }

    /// Returns `true` if `actor` is paused in the middle of a handler and continues without
    /// taking a message (as opposed to waiting in `receive` or at a `choose`).
    pub fn is_mid_handler(&self, actor: MachineInstanceId) -> bool {
        self.actor_index(actor).is_some_and(|idx| {
            matches!(
                self.machines[idx].stage,
                MachineStage::Yielded { .. } | MachineStage::SendInFlight { .. }
            )
        })
    }

    pub fn attach_trace(&mut self, recorder: TraceRecorder) {
        self.trace = Some(recorder);
    }

    pub fn take_trace(&mut self) -> Option<TraceRecorder> {
        self.trace.take()
    }

    pub fn trace(&self) -> Option<&TraceRecorder> {
        self.trace.as_ref()
    }

    /// Sets [`RuntimeConfig::spec_log`], which a decoded runtime does not have.
    #[must_use]
    pub fn with_spec_log(mut self, log: Option<SpecLog>) -> Self {
        self.config.spec_log = log;
        self
    }

    pub fn attach_coverage(&mut self, tracker: CoverageTracker) {
        self.coverage = Some(tracker);
    }

    pub fn take_coverage(&mut self) -> Option<CoverageTracker> {
        self.coverage.take()
    }

    pub fn coverage(&self) -> Option<&CoverageTracker> {
        self.coverage.as_ref()
    }

    /// Returns `true` if `err` represents a pruned `assume false` path.
    pub fn is_assumption_failure(err: &VmError) -> bool {
        matches!(err, VmError::InvalidOperation(msg) if msg.starts_with("assumption failed"))
    }

    /// Returns `true` if `err` means that one step used up its instruction budget. That is a
    /// limit of the checker, not a property of the model.
    pub fn is_instruction_budget_failure(err: &VmError) -> bool {
        matches!(err, VmError::InvalidOperation(msg) if msg.starts_with(INSTRUCTION_BUDGET_EXCEEDED))
    }

    // ---- Internal instance & dirty management ----

    #[inline]
    pub(crate) fn actor_index(&self, id: MachineInstanceId) -> Option<usize> {
        let raw = id.0 as usize;
        if raw < self.monitors.len() {
            return None;
        }
        let idx = raw - self.monitors.len();
        (idx < self.machines.len()).then_some(idx)
    }

    #[inline]
    fn mark_machine_dirty(&mut self, idx: usize) {
        let m = &mut self.machines[idx];
        if !m.dirty {
            m.dirty = true;
            if self.hash_initialized {
                self.dirty_machines.push(idx);
            }
        }
    }

    #[inline]
    fn mark_monitor_dirty(&mut self, idx: usize) {
        let mon = &mut self.monitors[idx];
        if !mon.dirty {
            mon.dirty = true;
            if self.hash_initialized {
                self.dirty_monitors.push(idx);
            }
        }
    }

    pub(crate) fn default_value_for_type(&self, ty: &PType) -> Value {
        match ty {
            PType::Foreign(fid) => self
                .code
                .foreign_types
                .get(fid.0 as usize)
                .and_then(|name| self.registry.default_value(name.as_str()))
                .unwrap_or(Value::Null),
            PType::Tuple(elems) => Value::tuple(
                elems
                    .iter()
                    .map(|t| self.default_value_for_type(t))
                    .collect(),
            ),
            PType::NamedTuple(fields) => {
                let elems = fields
                    .iter()
                    .map(|(_, t)| self.default_value_for_type(t))
                    .collect();
                if let Some(schema) = self.code.named_tuple_schema_for_fields(fields) {
                    Value::named_tuple(schema, elems)
                } else {
                    Value::tuple(elems)
                }
            }
            _ => Value::default_for_type(ty, &self.code),
        }
    }

    fn normalize_foreign_value(&self, val: Value, ty: &PType) -> Value {
        match (val, ty) {
            (Value::Tuple(rc), PType::NamedTuple(fields)) if rc.len() == fields.len() => {
                let elems: Vec<Value> = rc
                    .iter()
                    .zip(fields.iter())
                    .map(|(v, (_, fty))| self.normalize_foreign_value(v.clone(), fty))
                    .collect();
                if let Some(schema) = self.code.named_tuple_schema_for_fields(fields) {
                    Value::named_tuple(schema, elems)
                } else {
                    Value::tuple(elems)
                }
            }
            (Value::NamedTuple(rc), PType::NamedTuple(fields)) if rc.1.len() == fields.len() => {
                let elems: Vec<Value> =
                    rc.1.iter()
                        .zip(fields.iter())
                        .map(|(v, (_, fty))| self.normalize_foreign_value(v.clone(), fty))
                        .collect();
                Value::named_tuple(rc.0, elems)
            }
            (Value::Tuple(rc), PType::Tuple(ts)) if rc.len() == ts.len() => Value::tuple(
                rc.iter()
                    .zip(ts.iter())
                    .map(|(v, t)| self.normalize_foreign_value(v.clone(), t))
                    .collect(),
            ),
            (Value::Seq(rc), PType::Seq(elem_ty)) => Value::seq(
                rc.iter()
                    .map(|v| self.normalize_foreign_value(v.clone(), elem_ty))
                    .collect(),
            ),
            (Value::Set(rc), PType::Set(elem_ty)) => Value::set_from_iter_with(
                rc.iter()
                    .map(|v| self.normalize_foreign_value(v.clone(), elem_ty)),
                &self.strings,
            ),
            (Value::Map(rc), PType::Map(k_ty, v_ty)) => Value::map_from_iter_with(
                rc.iter().map(|(k, v)| {
                    (
                        self.normalize_foreign_value(k.clone(), k_ty),
                        self.normalize_foreign_value(v.clone(), v_ty),
                    )
                }),
                &self.strings,
            ),
            (v, PType::Option(inner)) if !matches!(v, Value::Null) => {
                self.normalize_foreign_value(v, inner)
            }
            (mut v, _) => {
                v.normalize(&self.strings);
                v
            }
        }
    }

    fn init_fields(&self, machine_id: u32) -> Result<Vec<Value>, VmError> {
        let mdef =
            self.code.machines.get(machine_id as usize).ok_or_else(|| {
                VmError::InvalidOperation(format!("invalid machine_id {machine_id}"))
            })?;
        let mut fields = Vec::with_capacity(mdef.fields.len());
        for f in &mdef.fields {
            fields.push(match &f.init {
                Some(init) => init.to_value(&self.code, &self.strings),
                None => self.default_value_for_type(&self.code.types[f.ty as usize]),
            });
        }
        Ok(fields)
    }

    /// The arguments that the test gives its driver or a spec, as one named tuple. `func` reads
    /// nothing but the parameters of the test.
    fn test_arguments(&mut self, of: u32, func: Option<FuncId>) -> Result<Value, VmError> {
        let Some(func) = func else {
            return Ok(Value::Null);
        };
        let frame = self.make_frame_with_optional_payload(func, Value::Null, None)?;
        // Code always runs for some machine or spec, so there is one for a moment.
        self.monitors.push(MonitorInstance {
            id: MachineInstanceId(self.next_instance_id),
            machine_id: 0,
            monitored_interfaces: Vec::new(),
            fields: Vec::new(),
            state: 0,
            hashed_contrib: None,
            dirty: false,
        });
        let owner = ExecOwner::Monitor(self.monitors.len() - 1);
        let mut ctx = StepCtx::new(self.config.max_instructions_per_step);
        let outcome = self.run_frames(owner, vec![frame], TransitionCont::None, &mut ctx);
        self.monitors.pop();
        let failed = match (outcome, ctx.returned) {
            (Ok(_), Some(args)) => return Ok(args),
            (Ok(_), None) => "there is no value".to_string(),
            (Err(VmError::InvalidOperation(message)), _)
                if !message.starts_with(INSTRUCTION_BUDGET_EXCEEDED) =>
            {
                message
            }
            // The code has no effects and no `assert`, so nothing else can go wrong.
            (Err(err), _) => return Err(err),
        };
        Err(VmError::InvalidOperation(format!(
            "the test cannot compute the arguments of '{}': {failed}",
            self.code.machines[of as usize].name
        )))
    }

    /// The function that a call of `open` calls, and its first arguments.
    pub(crate) fn definition_of(&self, open: FuncId) -> Result<(FuncId, &[Value]), VmError> {
        let in_test = &self.code.plans[self.plan_idx].defines;
        if let Some(&(_, fun)) = in_test.iter().find(|(name, _)| *name == open) {
            return Ok((fun, &[]));
        }
        if let Ok(at) = self.definitions.binary_search_by_key(&open, |d| d.open) {
            let d = &self.definitions[at];
            return Ok((d.fun, &d.captured));
        }
        let name = &self.code.funs[open as usize].name;
        let defines = self.code.definitions_of_driver(self.plan_idx);
        Err(VmError::InvalidOperation(
            if !defines.iter().any(|&(name, _, _)| name == open) {
                format!("neither the test nor its driver defines '{name}'")
            } else if self.in_setup || self.machines.is_empty() {
                // The specs start before the driver exists.
                format!("'{name}' is used before the driver of the test defines it")
            } else {
                format!("the driver of the test did not define '{name}' in this run")
            },
        ))
    }

    fn define(
        &mut self,
        owner: ExecOwner,
        open: FuncId,
        fun: FuncId,
        captured: Vec<Value>,
    ) -> Result<(), VmError> {
        let name = &self.code.funs[open as usize].name;
        let error = |text: String| Err(VmError::InvalidOperation(text));
        if owner != ExecOwner::Actor(0) {
            return error(format!(
                "'{name}' can be defined only by a test and by the machine that it starts with"
            ));
        }
        if !self.in_setup {
            return error(format!(
                "'{name}' is defined too late; the driver defines it before its first `send`, \
                 `announce` or `receive`"
            ));
        }
        let is_defined = self.definition_of(open).is_ok();
        match self.definitions.binary_search_by_key(&open, |d| d.open) {
            Err(at) if !is_defined => {
                let new = Definition {
                    open,
                    fun,
                    captured,
                };
                self.definitions.insert(at, new);
                Ok(())
            }
            _ => error(format!("'{name}' is defined twice")),
        }
    }

    /// Sets the parameters, which are the first fields, from the arguments of `new` or of the test.
    fn set_params(
        &self,
        machine_id: u32,
        fields: &mut [Value],
        args: &Value,
    ) -> Result<(), VmError> {
        let mdef = &self.code.machines[machine_id as usize];
        match args {
            _ if mdef.param_count == 0 => Ok(()),
            Value::NamedTuple(args) if args.1.len() == mdef.param_count => {
                fields[..mdef.param_count].clone_from_slice(&args.1);
                Ok(())
            }
            _ => Err(VmError::InvalidOperation(format!(
                "'{}' needs {} argument(s)",
                mdef.name, mdef.param_count
            ))),
        }
    }

    fn instantiate_monitor(
        &mut self,
        monitor: CodePlanMonitor,
        args: &Value,
    ) -> Result<usize, VmError> {
        let machine_id = monitor.machine_id;
        let mut fields = self.init_fields(machine_id)?;
        self.set_params(machine_id, &mut fields, args)?;
        let start_state = self.code.machines[machine_id as usize].start_state;
        let id = MachineInstanceId(self.next_instance_id);
        self.next_instance_id += 1;
        let idx = self.monitors.len();
        self.monitors.push(MonitorInstance {
            id,
            machine_id,
            monitored_interfaces: monitor.interfaces,
            fields,
            state: start_state,
            hashed_contrib: None,
            dirty: true,
        });
        if self.hash_initialized {
            self.dirty_monitors.push(idx);
        }
        if let Some(ref mut trace) = self.trace {
            let mdef = &self.code.machines[machine_id as usize];
            let mut payload = args.format_display(&self.strings, &self.code);
            if let Some(module) = &monitor.within {
                payload = match args {
                    Value::Null => format!("in {module}"),
                    _ => format!("{payload} in {module}"),
                };
            }
            trace.record(
                self.step_count,
                TraceEventKind::CreateMonitor {
                    monitor_name: mdef.name.to_string(),
                    monitor_id: id,
                    payload,
                },
                Some(mdef.span),
            );
        }
        Ok(idx)
    }

    fn instantiate_machine(
        &mut self,
        creator: Option<MachineInstanceId>,
        machine_id: u32,
        interface_id: Option<u32>,
        payload: Value,
    ) -> Result<MachineInstanceId, VmError> {
        let mut fields = self.init_fields(machine_id)?;
        let start_state = self.code.machines[machine_id as usize].start_state;
        let id = MachineInstanceId(self.next_instance_id);
        self.next_instance_id += 1;
        let idx = self.machines.len();

        if let Some(ref mut trace) = self.trace {
            let mdef = &self.code.machines[machine_id as usize];
            let payload_str = payload.format_display(&self.strings, &self.code);
            trace.record(
                self.step_count,
                TraceEventKind::CreateMachine {
                    creator,
                    machine_name: mdef.name.to_string(),
                    machine_id: id,
                    payload: payload_str,
                },
                Some(mdef.span),
            );
        }

        // Parameters have their value from now on, not only once the entry code has run.
        self.set_params(machine_id, &mut fields, &payload)?;
        let payload = if self.code.machines[machine_id as usize].param_count == 0 {
            payload
        } else {
            Value::Null
        };

        self.machines.push(MachineInstance {
            id,
            machine_id,
            interface_id,
            fields,
            state: start_state,
            queue: VecDeque::new(),
            stage: MachineStage::PendingEntry { payload },
            ready_actions: Vec::new(),
            halted: false,
            hashed_contrib: None,
            dirty: true,
        });
        if self.hash_initialized {
            self.dirty_machines.push(idx);
        }
        Ok(id)
    }

    fn run_monitor_start_entry(&mut self, mon_idx: usize) -> Result<(), VmError> {
        let machine_id = self.monitors[mon_idx].machine_id;
        let start_state = self.monitors[mon_idx].state;
        self.note_if_hot(machine_id, start_state);
        let mut ctx = StepCtx::new(self.config.max_instructions_per_step);
        let mut frames = Vec::new();
        let mut cont = TransitionCont::None;

        self.enter_state(
            ExecOwner::Monitor(mon_idx),
            machine_id,
            start_state,
            Value::Null,
            &mut frames,
            &mut cont,
            &mut ctx,
        );

        if !frames.is_empty() {
            match self.run_frames(ExecOwner::Monitor(mon_idx), frames, cont, &mut ctx)? {
                StepOutcome::Done => {}
                StepOutcome::SuspendReceive { .. }
                | StepOutcome::SuspendChoose { .. }
                | StepOutcome::SuspendYield { .. }
                | StepOutcome::SuspendSend { .. }
                | StepOutcome::SuspendEntry { .. } => {
                    return Err(VmError::InvalidOperation(
                        "monitor cannot suspend on receive or choose".into(),
                    ));
                }
            }
        }
        Ok(())
    }

    // ---- Enabled-action queries ----

    fn buffer_kind(&self, machine_id: u32) -> BufferKind {
        self.code.buffer_of(machine_id, self.config.default_buffer)
    }

    /// Returns `true` if the order in which messages of different senders arrive at machines of
    /// kind `machine_id` can make a difference, so that a handler must pause before it sends to
    /// one. For a `perSender` buffer or a bag it makes none, unless the machine can see that its
    /// buffer is empty (`on null`) or full.
    fn arrival_order_matters(&self, machine_id: u32) -> bool {
        self.buffer_kind(machine_id) == BufferKind::Queue
            || self.config.max_queue_size.is_some()
            || self
                .code
                .machines
                .get(machine_id as usize)
                .is_some_and(|mdef| mdef.polls_null)
    }

    /// Returns `true` if `monitor` observes `event_id` when a machine behind `sender_iface`
    /// sends or announces it.
    fn monitor_observes(
        &self,
        monitor: &MonitorInstance,
        sender_iface: Option<u32>,
        event_id: u32,
    ) -> bool {
        self.code.machines[monitor.machine_id as usize]
            .observes
            .contains(&event_id)
            && sender_iface.is_none_or(|iid| monitor.monitored_interfaces.contains(&iid))
    }

    fn is_observed(&self, sender_iface: Option<u32>, event_id: u32) -> bool {
        self.monitors
            .iter()
            .any(|mon| self.monitor_observes(mon, sender_iface, event_id))
    }

    /// Whether a spec or an invariant can tell when a machine behind `sender_iface` sends
    /// `event_id`.
    fn is_send_seen(&self, sender_iface: Option<u32>, event_id: u32) -> bool {
        self.is_observed(sender_iface, event_id) || self.remembers_order(event_id)
    }

    /// The first of `targets` to which a handler sends `event` without a pause, that is, where it
    /// makes no difference when the message arrives. A `send all` sends to those first, which is
    /// no choice: for every run in which such a message comes later, there is one with the same
    /// result in which it comes now.
    fn target_without_pause(
        &self,
        sender_iface: Option<u32>,
        event: &Value,
        targets: &[Value],
    ) -> Option<usize> {
        if matches!(event, Value::Event(id) if self.is_send_seen(sender_iface, *id)) {
            return None;
        }
        targets.iter().position(|target| match target {
            Value::Machine(id) => (self.actor_index(*id))
                .is_none_or(|i| !self.arrival_order_matters(self.machines[i].machine_id)),
            _ => true,
        })
    }

    fn find_next_dequeue_index(&self, m: &MachineInstance) -> Option<usize> {
        let state_def = &self.code.machines[m.machine_id as usize].states[m.state as usize];
        for (i, qe) in m.queue.iter().enumerate() {
            if !matches!(
                state_def.handlers.get(&qe.event_id),
                Some(StateActionCode::Defer)
            ) {
                return Some(i);
            }
        }
        None
    }

    fn has_null_state_handler(&self, m: &MachineInstance) -> bool {
        let state_def = &self.code.machines[m.machine_id as usize].states[m.state as usize];
        matches!(
            state_def.handlers.get(&CODE_EVENT_NULL),
            Some(StateActionCode::Do { .. } | StateActionCode::Goto { .. })
        )
    }

    /// Scans `queue` FIFO for either a matching `receive` case or an incoming `halt` event
    /// (which terminates a machine waiting in `receive` unless explicitly handled).
    fn find_receive_match_or_halt(
        queue: &VecDeque<QueuedEvent>,
        cases: &[RecvCaseCode],
    ) -> Option<(usize, Option<usize>)> {
        for (q_idx, qe) in queue.iter().enumerate() {
            for (c_idx, case) in cases.iter().enumerate() {
                if case.events.contains(&qe.event_id) {
                    return Some((q_idx, Some(c_idx)));
                }
            }
            if qe.event_id == CODE_EVENT_HALT {
                return Some((q_idx, None));
            }
        }
        None
    }

    fn find_null_receive_case(cases: &[RecvCaseCode]) -> Option<usize> {
        cases
            .iter()
            .position(|c| c.events.contains(&CODE_EVENT_NULL))
    }

    /// The positions of the messages that the idle or waiting `m` can take next.
    fn takeable_messages(&self, m: &MachineInstance) -> Vec<usize> {
        let state_def = &self.code.machines[m.machine_id as usize].states[m.state as usize];
        let kind = self.buffer_kind(m.machine_id);
        let skipped = |qe: &QueuedEvent| match &m.stage {
            MachineStage::WaitingReceive { cases, .. } => {
                qe.event_id != CODE_EVENT_HALT
                    && !cases.iter().any(|c| c.events.contains(&qe.event_id))
            }
            _ => matches!(
                state_def.handlers.get(&qe.event_id),
                Some(StateActionCode::Defer)
            ),
        };
        buffer::takeable(kind, &m.queue, &self.strings, skipped, |event| {
            self.remembers_order(event)
        })
    }

    /// Adds one [`StepAction::Deliver`] for each message that `m` can take next. Returns `false`
    /// if there is none.
    fn push_deliveries(&self, m: &MachineInstance, actions: &mut Vec<StepAction>) -> bool {
        let takeable = self.takeable_messages(m);
        actions.extend(takeable.iter().map(|&queue_index| StepAction::Deliver {
            actor: m.id,
            queue_index,
        }));
        !takeable.is_empty()
    }

    /// Executes `action` and then keeps running the same machine until its handler ends, waits
    /// in `receive` or reaches a `choose`, without letting other machines run at the pauses in
    /// between. This is one of the possible interleavings, for callers that compare handlers
    /// rather than explore schedules. Returns the combined effects of all steps.
    pub fn run_handler(&mut self, action: StepAction) -> Result<TransitionMeta, VmError> {
        let mut meta = self.step(action)?;
        while self.is_mid_handler(meta.actor) {
            let next = self.step(StepAction::RunActor(meta.actor))?;
            meta.sends.extend(next.sends);
            meta.created.extend(next.created);
            meta.reads_shared_spec |= next.reads_shared_spec;
            for mon_id in next.cold_visited_monitors {
                if !meta.cold_visited_monitors.contains(&mon_id) {
                    meta.cold_visited_monitors.push(mon_id);
                }
            }
            meta.monitor_transitions.extend(next.monitor_transitions);
        }
        Ok(meta)
    }

    /// The action that `action` starts, with the state it belongs to.
    pub fn action_code(&self, action: StepAction) -> Option<(&CodeState, &CodeAction)> {
        let StepAction::Act { actor, index } = action else {
            return None;
        };
        let m = &self.machines[self.actor_index(actor)?];
        let state = &self.code.machines[m.machine_id as usize].states[m.state as usize];
        Some((state, state.actions.get(index)?))
    }

    /// Returns `true` if nothing ever forces `action` to happen: it starts a plain action.
    pub fn is_optional(&self, action: StepAction) -> bool {
        self.action_code(action).is_some_and(|(_, a)| !a.is_fair)
    }

    /// Returns `true` if a run may end here, although it can also go on with the `enabled` steps:
    /// only plain actions are possible (SEMANTICS 9.1).
    pub fn may_end(&self, enabled: &[StepAction]) -> bool {
        enabled.iter().all(|&action| self.is_optional(action))
    }

    /// The step that fairness counts when `action` is taken, if it counts it apart from the other
    /// steps of the machine.
    ///
    /// Without actions, a machine with a `queue` has only one step at a time, so that being fair to
    /// the machine is enough. This leaves out those steps.
    pub fn fair_step(&self, action: StepAction) -> Option<FairStep> {
        let actor = action.actor();
        let m = &self.machines[self.actor_index(actor)?];
        match action {
            StepAction::Deliver { queue_index, .. } => {
                Some(FairStep::Message(self.encode_message(actor, queue_index)?))
            }
            StepAction::Act { index, .. } => {
                let (_, code) = self.action_code(action)?;
                code.is_fair.then_some(FairStep::Action {
                    state: m.state,
                    index: index as u32,
                })
            }
            StepAction::RunActor(_) if self.code.machines[m.machine_id as usize].has_actions() => {
                let message = match &m.stage {
                    MachineStage::Idle => self.find_next_dequeue_index(m),
                    MachineStage::WaitingReceive { cases, .. } => {
                        Self::find_receive_match_or_halt(&m.queue, cases).map(|(i, _)| i)
                    }
                    _ => return None,
                };
                match message {
                    Some(index) => Some(FairStep::Message(self.encode_message(actor, index)?)),
                    // In `receive` a machine has no actions, so there is nothing that could run
                    // again and again in place of `case null`.
                    None if m.stage == MachineStage::Idle => {
                        Some(FairStep::Null { state: m.state })
                    }
                    None => None,
                }
            }
            StepAction::RunActor(_) | StepAction::Choose { .. } => None,
        }
    }

    // ---- Execution core ----

    /// Works out which actions are possible, if the machine is ready.
    fn update_ready_actions(&mut self, actor_idx: usize, ctx: &mut StepCtx) -> Result<(), VmError> {
        let m = &mut self.machines[actor_idx];
        m.ready_actions.clear();
        let declared = &self.code.machines[m.machine_id as usize].states[m.state as usize].actions;
        if declared.is_empty() || m.halted || m.stage != MachineStage::Idle {
            return Ok(());
        }
        let conditions: Vec<Option<FuncId>> = declared.iter().map(|a| a.when).collect();
        let mut ready = Vec::new();
        for (index, when) in conditions.into_iter().enumerate() {
            let holds = match when {
                None => true,
                Some(func_id) => {
                    let frame =
                        self.make_frame_with_optional_payload(func_id, Value::Null, None)?;
                    let owner = ExecOwner::Actor(actor_idx);
                    ctx.returned = None;
                    self.run_frames(owner, vec![frame], TransitionCont::None, ctx)?;
                    ctx.returned == Some(Value::Bool(true))
                }
            };
            if holds {
                ready.push(index as u32);
            }
        }
        self.machines[actor_idx].ready_actions = ready;
        Ok(())
    }

    fn make_frame_with_optional_payload(
        &self,
        func_id: FuncId,
        payload: Value,
        return_dst: Option<Reg>,
    ) -> Result<CallFrame, VmError> {
        let fun = self
            .code
            .funs
            .get(func_id as usize)
            .ok_or_else(|| VmError::InvalidOperation(format!("invalid func_id {func_id}")))?;
        let mut regs = vec![Value::Null; fun.num_regs as usize];
        if fun.num_params >= 1 && !regs.is_empty() {
            regs[0] = payload;
        }
        Ok(CallFrame {
            func_id,
            pc: 0,
            regs,
            return_dst,
        })
    }

    fn owner_id(&self, owner: ExecOwner) -> MachineInstanceId {
        match owner {
            ExecOwner::Actor(i) => self.machines[i].id,
            ExecOwner::Monitor(i) => self.monitors[i].id,
        }
    }

    fn owner_machine_id(&self, owner: ExecOwner) -> u32 {
        match owner {
            ExecOwner::Actor(i) => self.machines[i].machine_id,
            ExecOwner::Monitor(i) => self.monitors[i].machine_id,
        }
    }

    fn owner_state(&self, owner: ExecOwner) -> u32 {
        match owner {
            ExecOwner::Actor(i) => self.machines[i].state,
            ExecOwner::Monitor(i) => self.monitors[i].state,
        }
    }

    fn set_owner_state(&mut self, owner: ExecOwner, new_state: u32) {
        match owner {
            ExecOwner::Actor(i) => {
                self.machines[i].state = new_state;
                self.mark_machine_dirty(i);
            }
            ExecOwner::Monitor(i) => {
                self.monitors[i].state = new_state;
                self.mark_monitor_dirty(i);
            }
        }
    }

    fn is_hot(&self, spec: u32, state: u32) -> bool {
        let states = &self.code.machines[spec as usize].states;
        states[state as usize].temperature == Temperature::Hot
    }

    /// Notes that `spec` becomes hot, if `state` is.
    fn note_if_hot(&self, spec: u32, state: u32) {
        if let Some(log) = &self.config.spec_log
            && self.is_hot(spec, state)
        {
            log.record_hot(spec);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn enter_state(
        &mut self,
        owner: ExecOwner,
        machine_id: u32,
        target_state: u32,
        payload: Value,
        frames: &mut Vec<CallFrame>,
        cont: &mut TransitionCont,
        ctx: &mut StepCtx,
    ) {
        if let ExecOwner::Monitor(mon_idx) = owner {
            let from = self.monitors[mon_idx].state;
            if !self.is_hot(machine_id, from) {
                self.note_if_hot(machine_id, target_state);
            }
        }
        self.set_owner_state(owner, target_state);
        *cont = TransitionCont::None;

        if let Some(ref mut cov) = self.coverage {
            cov.record_state(machine_id, target_state);
        }

        if let ExecOwner::Monitor(mon_idx) = owner {
            let mon_id = self.monitors[mon_idx].id;
            ctx.monitor_transitions.push((mon_id, target_state));
            let mdef = &self.code.machines[machine_id as usize];
            if mdef.kind != MachineKind::Scenario
                && mdef.states[target_state as usize].temperature == Temperature::Cold
                && !ctx.cold_visited_monitors.contains(&mon_id)
            {
                ctx.cold_visited_monitors.push(mon_id);
            }
        }

        let state_def = &self.code.machines[machine_id as usize].states[target_state as usize];
        let entry_fn = state_def.entry;
        let state_span = state_def.span;

        if self.trace.is_some() {
            let mdef = &self.code.machines[machine_id as usize];
            let owner_id = self.owner_id(owner);
            let machine_name = mdef.name.to_string();
            let state_name = mdef.states[target_state as usize].name.to_string();
            let payload_str = if payload == Value::Null {
                None
            } else {
                Some(payload.format_display(&self.strings, &self.code))
            };
            if let Some(ref mut trace) = self.trace {
                trace.record(
                    self.step_count,
                    TraceEventKind::StateEntry {
                        machine_name,
                        machine_id: owner_id,
                        state_name,
                        payload: payload_str,
                    },
                    Some(state_span),
                );
            }
        }

        if let Some(efid) = entry_fn
            && let Ok(frame) = self.make_frame_with_optional_payload(efid, payload, None)
        {
            frames.push(frame);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn begin_goto_transition(
        &mut self,
        owner: ExecOwner,
        target_state: u32,
        transition_fn: Option<FuncId>,
        payload: Value,
        already_exiting: bool,
        frames: &mut Vec<CallFrame>,
        cont: &mut TransitionCont,
        ctx: &mut StepCtx,
    ) -> Result<(), VmError> {
        let machine_id = self.owner_machine_id(owner);
        let cur_state = self.owner_state(owner);
        if (target_state as usize) >= self.code.machines[machine_id as usize].states.len() {
            return Err(VmError::InvalidOperation(format!(
                "invalid target state {target_state} for machine '{}'",
                self.code.machines[machine_id as usize].name
            )));
        }

        let exit_fn = self.code.machines[machine_id as usize].states[cur_state as usize].exit;

        if !already_exiting {
            if let Some(xfid) = exit_fn {
                *cont = TransitionCont::AfterExit {
                    target: target_state,
                    transition_fn,
                    payload,
                };
                frames.push(self.make_frame_with_optional_payload(xfid, Value::Null, None)?);
                return Ok(());
            } else if self.trace.is_some() {
                let mdef = &self.code.machines[machine_id as usize];
                let sdef = &mdef.states[cur_state as usize];
                let owner_id = self.owner_id(owner);
                let machine_name = mdef.name.to_string();
                let state_name = sdef.name.to_string();
                let span = sdef.span;
                if let Some(ref mut trace) = self.trace {
                    trace.record(
                        self.step_count,
                        TraceEventKind::StateExit {
                            machine_name,
                            machine_id: owner_id,
                            state_name,
                        },
                        Some(span),
                    );
                }
            }
        }

        if let Some(tfid) = transition_fn {
            *cont = TransitionCont::AfterTransitionFn {
                target: target_state,
                payload: payload.clone(),
            };
            frames.push(self.make_frame_with_optional_payload(tfid, payload, None)?);
            return Ok(());
        }

        if self.entry_is_own_step(owner, target_state) {
            // `run_frames` ends the step there.
            *cont = TransitionCont::AfterTransitionFn {
                target: target_state,
                payload,
            };
            return Ok(());
        }
        self.enter_state(owner, machine_id, target_state, payload, frames, cont, ctx);
        Ok(())
    }

    fn entry_is_own_step(&self, owner: ExecOwner, state: u32) -> bool {
        self.code.machines[self.owner_machine_id(owner) as usize].states[state as usize]
            .entry_is_own_step
    }

    #[allow(clippy::too_many_arguments)]
    fn dispatch_event_in_state(
        &mut self,
        owner: ExecOwner,
        event_id: u32,
        payload: Value,
        from_raise: bool,
        already_exited: bool,
        frames: &mut Vec<CallFrame>,
        cont: &mut TransitionCont,
        ctx: &mut StepCtx,
    ) -> Result<(), VmError> {
        let machine_id = self.owner_machine_id(owner);
        let cur_state = self.owner_state(owner);
        let action = self.code.machines[machine_id as usize].states[cur_state as usize]
            .handlers
            .get(&event_id)
            .cloned();

        if action.is_some()
            && let Some(ref mut cov) = self.coverage
        {
            cov.record_handler(machine_id, cur_state, event_id);
        }

        match action {
            Some(StateActionCode::Ignore) => {
                *cont = TransitionCont::None;
                Ok(())
            }
            Some(StateActionCode::Defer) => {
                if from_raise {
                    return Err(VmError::InvalidOperation(format!(
                        "cannot raise deferred event '{}'",
                        self.code.event_name(event_id)
                    )));
                }
                Err(VmError::InvalidOperation(format!(
                    "attempted to dispatch deferred event '{}'",
                    self.code.event_name(event_id)
                )))
            }
            Some(StateActionCode::Do { handler }) => {
                *cont = TransitionCont::None;
                frames.push(self.make_frame_with_optional_payload(handler, payload, None)?);
                Ok(())
            }
            Some(StateActionCode::Goto {
                target,
                transition_fn,
            }) => self.begin_goto_transition(
                owner,
                target,
                transition_fn,
                payload,
                already_exited,
                frames,
                cont,
                ctx,
            ),
            None => {
                if event_id == CODE_EVENT_HALT && matches!(owner, ExecOwner::Actor(_)) {
                    // The exit code of the current state runs first, then the machine stops.
                    *cont = TransitionCont::HaltAfterExit;
                    let exit_fn =
                        self.code.machines[machine_id as usize].states[cur_state as usize].exit;
                    if let Some(xfid) = exit_fn
                        && !already_exited
                    {
                        frames.push(self.make_frame_with_optional_payload(
                            xfid,
                            Value::Null,
                            None,
                        )?);
                    }
                    return Ok(());
                }
                let mdef = &self.code.machines[machine_id as usize];
                let state_name = mdef.states[cur_state as usize].name.to_string();
                let event_name = self.code.event_name(event_id).to_string();
                Err(VmError::UnhandledEvent {
                    machine: self.owner_id(owner),
                    state: state_name,
                    event: event_name,
                })
            }
        }
    }

    fn halt_actor(&mut self, actor_idx: usize) {
        let actor_id = self.machines[actor_idx].id;
        let machine_id = self.machines[actor_idx].machine_id;
        self.machines[actor_idx].halted = true;
        self.discard_messages(actor_idx);
        self.machines[actor_idx].stage = MachineStage::Idle;
        self.machines[actor_idx].ready_actions.clear();
        self.mark_machine_dirty(actor_idx);

        if let Some(ref mut trace) = self.trace {
            let mdef = &self.code.machines[machine_id as usize];
            trace.record(
                self.step_count,
                TraceEventKind::Halt {
                    machine_name: mdef.name.to_string(),
                    machine_id: actor_id,
                },
                Some(mdef.span),
            );
        }
    }

    fn notify_monitors(
        &mut self,
        sender_iface: Option<u32>,
        event_id: u32,
        payload: &Value,
        ctx: &mut StepCtx,
    ) -> Result<(), VmError> {
        let mon_count = self.monitors.len();
        for mon_idx in 0..mon_count {
            let mon_mid = self.monitors[mon_idx].machine_id;
            if !self.monitor_observes(&self.monitors[mon_idx], sender_iface, event_id) {
                continue;
            }

            if let Some(log) = &self.config.spec_log {
                log.record_event(mon_mid);
            }
            ctx.reads_shared_spec = true;
            let prev_state = self.monitors[mon_idx].state;
            let mut frames = Vec::new();
            let mut cont = TransitionCont::None;
            let mut mon_ctx = StepCtx::new(ctx.budget);

            self.dispatch_event_in_state(
                ExecOwner::Monitor(mon_idx),
                event_id,
                payload.clone(),
                false,
                false,
                &mut frames,
                &mut cont,
                &mut mon_ctx,
            )?;

            if !frames.is_empty() {
                let outcome =
                    self.run_frames(ExecOwner::Monitor(mon_idx), frames, cont, &mut mon_ctx)?;
                ctx.budget = mon_ctx.budget;
                match outcome {
                    StepOutcome::Done => {}
                    StepOutcome::SuspendReceive { .. }
                    | StepOutcome::SuspendChoose { .. }
                    | StepOutcome::SuspendYield { .. }
                    | StepOutcome::SuspendSend { .. }
                    | StepOutcome::SuspendEntry { .. } => {
                        return Err(VmError::InvalidOperation(
                            "monitor cannot suspend on receive or choose".into(),
                        ));
                    }
                }
            }
            for mon_id in mon_ctx.cold_visited_monitors {
                if !ctx.cold_visited_monitors.contains(&mon_id) {
                    ctx.cold_visited_monitors.push(mon_id);
                }
            }
            ctx.monitor_transitions.extend(mon_ctx.monitor_transitions);

            let new_state = self.monitors[mon_idx].state;
            if let Some(ref mut trace) = self.trace {
                let mdef = &self.code.machines[mon_mid as usize];
                let from_s = mdef.states[prev_state as usize].name.to_string();
                let to_s = mdef.states[new_state as usize].name.to_string();
                let payload_str = payload.format_display(&self.strings, &self.code);
                trace.record(
                    self.step_count,
                    TraceEventKind::MonitorTransition {
                        monitor_name: mdef.name.to_string(),
                        monitor_id: self.monitors[mon_idx].id,
                        event_name: self.code.event_name(event_id).to_string(),
                        from_state: from_s,
                        to_state: to_s,
                        payload: payload_str,
                    },
                    Some(mdef.states[new_state as usize].span),
                );
            }
        }
        Ok(())
    }

    /// Puts an event into the buffer of `target` (a silent no-op if the target has halted).
    fn enqueue_event(
        &mut self,
        sender: MachineInstanceId,
        target: MachineInstanceId,
        event_id: u32,
        payload: Value,
        ctx: &mut StepCtx,
    ) -> Result<(), VmError> {
        ctx.visible = true;
        ctx.sends.push(SendTarget {
            receiver: target,
            event_id,
        });
        let target_idx = self.actor_index(target).ok_or_else(|| {
            VmError::InvalidOperation(format!("invalid target machine id {}", target.0))
        })?;
        if self.machines[target_idx].halted {
            let message = QueuedEvent {
                event_id,
                payload,
                sender: Some(sender),
            };
            self.note_dropped(target, &message);
            return Ok(());
        }
        if let Some(limit) = self.config.max_queue_size
            && self.machines[target_idx].queue.len() >= limit
        {
            return Err(VmError::QueueOverflow { machine: target });
        }
        let kind = self.buffer_kind(self.machines[target_idx].machine_id);
        buffer::insert(
            kind,
            &mut self.machines[target_idx].queue,
            QueuedEvent {
                event_id,
                payload,
                sender: Some(sender),
            },
            &self.strings,
        );
        self.mark_machine_dirty(target_idx);
        Ok(())
    }

    fn run_frames(
        &mut self,
        owner: ExecOwner,
        frames: Vec<CallFrame>,
        cont: TransitionCont,
        ctx: &mut StepCtx,
    ) -> Result<StepOutcome, VmError> {
        let mut at = None;
        let result = self.run_instructions(owner, frames, cont, ctx, &mut at);
        if result.is_err()
            && let Some(span) = at
        {
            let machine = self.owner_id(owner);
            if let Some(trace) = &mut self.trace {
                trace.note_fault(machine, span);
            }
        }
        result
    }

    /// `at` is where the last instruction stands in the source.
    fn run_instructions(
        &mut self,
        owner: ExecOwner,
        mut frames: Vec<CallFrame>,
        mut cont: TransitionCont,
        ctx: &mut StepCtx,
        at: &mut Option<p_span::Span>,
    ) -> Result<StepOutcome, VmError> {
        loop {
            while let Some(frame) = frames.last_mut() {
                if let Some(rem) = ctx.budget.as_mut() {
                    if *rem == 0 {
                        return Err(VmError::InvalidOperation(format!(
                            "{INSTRUCTION_BUDGET_EXCEEDED} in single step"
                        )));
                    }
                    *rem -= 1;
                }

                let func_id = frame.func_id;
                let pc = frame.pc;
                let fun = &self.code.funs[func_id as usize];
                if (pc as usize) >= fun.instructions.len() {
                    // Implicit return if pc ran off end.
                    let _ = frames.pop();
                    continue;
                }

                if let Some(ref mut cov) = self.coverage {
                    cov.record_instruction(func_id, pc);
                }

                let instr_span = fun.spans[pc as usize];
                *at = Some(instr_span);
                let instr = fun.instructions[pc as usize].clone();
                frame.pc = pc + 1;

                match instr {
                    Instr::LoadConst(dst, cidx) => {
                        let v = self.code.const_value(cidx);
                        frame.regs[dst as usize] = v;
                    }
                    Instr::LoadDefault(dst, ty_idx) => {
                        let ty = self.code.types[ty_idx as usize].clone();
                        let v = self.default_value_for_type(&ty);
                        frames.last_mut().unwrap().regs[dst as usize] = v;
                    }
                    Instr::Move(dst, src) => {
                        let v = frame.regs[src as usize].clone();
                        frame.regs[dst as usize] = v;
                    }
                    Instr::LoadField(dst, slot) => {
                        let v = match owner {
                            ExecOwner::Actor(i) => self.machines[i].fields[slot as usize].clone(),
                            ExecOwner::Monitor(i) => self.monitors[i].fields[slot as usize].clone(),
                        };
                        frame.regs[dst as usize] = v;
                    }
                    Instr::StoreField(slot, src) => {
                        let v = frame.regs[src as usize].clone();
                        match owner {
                            ExecOwner::Actor(i) => {
                                self.machines[i].fields[slot as usize] = v;
                                self.note_assigned(i, slot);
                                self.mark_machine_dirty(i);
                            }
                            ExecOwner::Monitor(i) => {
                                self.monitors[i].fields[slot as usize] = v;
                                self.mark_monitor_dirty(i);
                            }
                        }
                    }
                    Instr::LoadThis(dst) => {
                        let id = self.owner_id(owner);
                        frame.regs[dst as usize] = Value::Machine(id);
                    }
                    Instr::LoadParam(dst, slot) => {
                        let v = self.code.plans[self.plan_idx]
                            .param_values
                            .get(slot as usize)
                            .map(|c| c.to_value())
                            .unwrap_or(Value::Null);
                        frame.regs[dst as usize] = v;
                    }

                    // ---- Arithmetic & logic ----
                    Instr::Neg(dst, src) => {
                        let res = match &frame.regs[src as usize] {
                            Value::Int(i) => Value::Int(i.wrapping_neg()),
                            Value::Float(bits) => Value::float(-f64::from_bits(*bits)),
                            other => {
                                return Err(VmError::InvalidOperation(format!(
                                    "cannot negate value tag {}",
                                    other.tag()
                                )));
                            }
                        };
                        frame.regs[dst as usize] = res;
                    }
                    Instr::Not(dst, src) => {
                        let b = frame.regs[src as usize].as_bool()?;
                        frame.regs[dst as usize] = Value::Bool(!b);
                    }
                    Instr::Add(dst, l, r) => {
                        let res = match (&frame.regs[l as usize], &frame.regs[r as usize]) {
                            (Value::Int(a), Value::Int(b)) => Value::Int(a.wrapping_add(*b)),
                            (Value::Float(a), Value::Float(b)) => {
                                Value::float(f64::from_bits(*a) + f64::from_bits(*b))
                            }
                            (Value::Str(a), Value::Str(b)) => {
                                let mut s = String::with_capacity(
                                    self.strings.get(*a).len() + self.strings.get(*b).len(),
                                );
                                s.push_str(self.strings.get(*a));
                                s.push_str(self.strings.get(*b));
                                let sid = self.strings.intern(&s);
                                Value::Str(sid)
                            }
                            (a, b) => {
                                return Err(VmError::InvalidOperation(format!(
                                    "invalid operands for '+': tag {} and tag {}",
                                    a.tag(),
                                    b.tag()
                                )));
                            }
                        };
                        frames.last_mut().unwrap().regs[dst as usize] = res;
                    }
                    Instr::Sub(dst, l, r) => {
                        let res = match (&frame.regs[l as usize], &frame.regs[r as usize]) {
                            (Value::Int(a), Value::Int(b)) => Value::Int(a.wrapping_sub(*b)),
                            (Value::Float(a), Value::Float(b)) => {
                                Value::float(f64::from_bits(*a) - f64::from_bits(*b))
                            }
                            (a, b) => {
                                return Err(VmError::InvalidOperation(format!(
                                    "invalid operands for '-': tag {} and tag {}",
                                    a.tag(),
                                    b.tag()
                                )));
                            }
                        };
                        frame.regs[dst as usize] = res;
                    }
                    Instr::Mul(dst, l, r) => {
                        let res = match (&frame.regs[l as usize], &frame.regs[r as usize]) {
                            (Value::Int(a), Value::Int(b)) => Value::Int(a.wrapping_mul(*b)),
                            (Value::Float(a), Value::Float(b)) => {
                                Value::float(f64::from_bits(*a) * f64::from_bits(*b))
                            }
                            (a, b) => {
                                return Err(VmError::InvalidOperation(format!(
                                    "invalid operands for '*': tag {} and tag {}",
                                    a.tag(),
                                    b.tag()
                                )));
                            }
                        };
                        frame.regs[dst as usize] = res;
                    }
                    Instr::Div(dst, l, r) => {
                        let res = match (&frame.regs[l as usize], &frame.regs[r as usize]) {
                            (Value::Int(a), Value::Int(b)) => {
                                if *b == 0 {
                                    return Err(VmError::InvalidOperation(
                                        "integer division by zero".into(),
                                    ));
                                }
                                Value::Int(a.wrapping_div(*b))
                            }
                            (Value::Float(a), Value::Float(b)) => {
                                Value::float(f64::from_bits(*a) / f64::from_bits(*b))
                            }
                            (a, b) => {
                                return Err(VmError::InvalidOperation(format!(
                                    "invalid operands for '/': tag {} and tag {}",
                                    a.tag(),
                                    b.tag()
                                )));
                            }
                        };
                        frame.regs[dst as usize] = res;
                    }
                    Instr::Mod(dst, l, r) => {
                        let res = match (&frame.regs[l as usize], &frame.regs[r as usize]) {
                            (Value::Int(a), Value::Int(b)) => {
                                if *b == 0 {
                                    return Err(VmError::InvalidOperation(
                                        "integer modulo by zero".into(),
                                    ));
                                }
                                Value::Int(a.wrapping_rem(*b))
                            }
                            (Value::Float(a), Value::Float(b)) => {
                                Value::float(f64::from_bits(*a) % f64::from_bits(*b))
                            }
                            (a, b) => {
                                return Err(VmError::InvalidOperation(format!(
                                    "invalid operands for '%': tag {} and tag {}",
                                    a.tag(),
                                    b.tag()
                                )));
                            }
                        };
                        frame.regs[dst as usize] = res;
                    }
                    Instr::Lt(dst, l, r) => {
                        let ord = compare_ordered(
                            &frame.regs[l as usize],
                            &frame.regs[r as usize],
                            &self.strings,
                        )?;
                        frame.regs[dst as usize] = Value::Bool(ord == Some(Ordering::Less));
                    }
                    Instr::Le(dst, l, r) => {
                        let ord = compare_ordered(
                            &frame.regs[l as usize],
                            &frame.regs[r as usize],
                            &self.strings,
                        )?;
                        frame.regs[dst as usize] =
                            Value::Bool(matches!(ord, Some(Ordering::Less | Ordering::Equal)));
                    }
                    Instr::Gt(dst, l, r) => {
                        let ord = compare_ordered(
                            &frame.regs[l as usize],
                            &frame.regs[r as usize],
                            &self.strings,
                        )?;
                        frame.regs[dst as usize] = Value::Bool(ord == Some(Ordering::Greater));
                    }
                    Instr::Ge(dst, l, r) => {
                        let ord = compare_ordered(
                            &frame.regs[l as usize],
                            &frame.regs[r as usize],
                            &self.strings,
                        )?;
                        frame.regs[dst as usize] =
                            Value::Bool(matches!(ord, Some(Ordering::Greater | Ordering::Equal)));
                    }
                    Instr::Eq(dst, l, r) => {
                        let eq = frame.regs[l as usize] == frame.regs[r as usize];
                        frame.regs[dst as usize] = Value::Bool(eq);
                    }
                    Instr::Ne(dst, l, r) => {
                        let ne = frame.regs[l as usize] != frame.regs[r as usize];
                        frame.regs[dst as usize] = Value::Bool(ne);
                    }
                    Instr::In(dst, elem, coll) => {
                        let ok = frame.regs[coll as usize]
                            .container_contains(&frame.regs[elem as usize], &self.strings)?;
                        frame.regs[dst as usize] = Value::Bool(ok);
                    }

                    // ---- Casts & coercions ----
                    Instr::CastAs(dst, src, ty_idx) => {
                        let val = frame.regs[src as usize].clone();
                        let target_ty = &self.code.types[ty_idx as usize];
                        if !self.value_matches_type(&val, target_ty) {
                            return Err(VmError::InvalidOperation(format!(
                                "invalid 'as' cast to {target_ty:?}"
                            )));
                        }
                        frame.regs[dst as usize] = val;
                    }
                    Instr::CoerceTo(dst, src, ty_idx) => {
                        let val = frame.regs[src as usize].clone();
                        let target_ty = self.code.types[ty_idx as usize].clone();
                        let coerced = self.coerce_value(val, &target_ty)?;
                        frames.last_mut().unwrap().regs[dst as usize] = coerced;
                    }

                    // ---- Tuples & CoW containers ----
                    Instr::MakeTuple(dst, base, count) => {
                        let start = base as usize;
                        let end = start + count as usize;
                        let elems = frame.regs[start..end].to_vec();
                        frame.regs[dst as usize] = Value::tuple(elems);
                    }
                    Instr::MakeNamedTuple {
                        dst,
                        schema,
                        base,
                        count,
                    } => {
                        let start = base as usize;
                        let end = start + count as usize;
                        let elems = frame.regs[start..end].to_vec();
                        frame.regs[dst as usize] = Value::named_tuple(schema, elems);
                    }
                    Instr::TupleGet(dst, tup, idx) => {
                        let v = frame.regs[tup as usize].tuple_get(idx as usize)?.clone();
                        frame.regs[dst as usize] = v;
                    }
                    Instr::TupleSet(tup, idx, val) => {
                        let v = frame.regs[val as usize].clone();
                        frame.regs[tup as usize].tuple_set(idx as usize, v)?;
                    }
                    Instr::IndexGet(dst, coll, idx) => {
                        let v = frame.regs[coll as usize]
                            .index_get(&frame.regs[idx as usize], &self.strings)?;
                        frame.regs[dst as usize] = v;
                    }
                    Instr::OptionValue(dst, src) => {
                        let value = frame.regs[src as usize].clone();
                        if value == Value::Null {
                            return Err(VmError::InvalidOperation("the option is empty".into()));
                        }
                        frame.regs[dst as usize] = value;
                    }
                    Instr::IndexSet(coll, idx, val) => {
                        let k = frame.regs[idx as usize].clone();
                        let v = frame.regs[val as usize].clone();
                        frame.regs[coll as usize].index_set(k, v, &self.strings)?;
                    }
                    Instr::SeqInsert(seq, idx, val) => {
                        let i = frame.regs[idx as usize].as_i64()?;
                        let v = frame.regs[val as usize].clone();
                        frame.regs[seq as usize].seq_insert(i, v)?;
                    }
                    Instr::SetAdd(set, val) => {
                        let v = frame.regs[val as usize].clone();
                        frame.regs[set as usize].set_add(v, &self.strings)?;
                    }
                    Instr::MapInsert(map, key, val) => {
                        let k = frame.regs[key as usize].clone();
                        let v = frame.regs[val as usize].clone();
                        frame.regs[map as usize].map_insert_new(k, v, &self.strings)?;
                    }
                    Instr::Remove(coll, key) => {
                        let k = frame.regs[key as usize].clone();
                        frame.regs[coll as usize].container_remove(&k, &self.strings)?;
                    }
                    Instr::Keys(dst, map) => {
                        let ks = frame.regs[map as usize].map_keys()?;
                        frame.regs[dst as usize] = ks;
                    }
                    Instr::Elements(dst, coll, _) => {
                        let all = frame.regs[coll as usize].elements()?;
                        frame.regs[dst as usize] = all;
                    }
                    Instr::ElementAt(dst, seq, idx) => {
                        let i = frame.regs[idx as usize].as_i64()?;
                        frame.regs[dst as usize] = frame.regs[seq as usize].seq_get(i)?.clone();
                    }
                    Instr::Values(dst, map) => {
                        let vs = frame.regs[map as usize].map_values()?;
                        frame.regs[dst as usize] = vs;
                    }
                    Instr::Sizeof(dst, coll) => {
                        let len = frame.regs[coll as usize].container_len()?;
                        frame.regs[dst as usize] = Value::Int(len as i64);
                    }
                    Instr::BuiltIn(dst, op, base, count) => {
                        let args = &frame.regs[base as usize..(base + count) as usize];
                        let value = builtins::apply(op, args, &self.strings)?;
                        frame.regs[dst as usize] = value;
                    }
                    Instr::Format(dst, tmpl_id, base, count) => {
                        let start = base as usize;
                        let end = start + count as usize;
                        let args = &frame.regs[start..end];
                        let formatted = format_p_string(
                            self.strings.get(tmpl_id),
                            args,
                            &self.strings,
                            &self.code,
                        )?;
                        let sid = self.strings.intern(&formatted);
                        frames.last_mut().unwrap().regs[dst as usize] = Value::Str(sid);
                    }

                    // ---- Control flow ----
                    Instr::Jump(target_pc) => {
                        frame.pc = target_pc;
                    }
                    Instr::JumpIfFalse(cond, target_pc) => {
                        let b = frame.regs[cond as usize].as_bool()?;
                        let taken = !b;
                        if let Some(ref mut cov) = self.coverage {
                            cov.record_branch(func_id, pc, taken);
                        }
                        if taken {
                            frame.pc = target_pc;
                        }
                    }
                    Instr::JumpIfTrue(cond, target_pc) => {
                        let b = frame.regs[cond as usize].as_bool()?;
                        let taken = b;
                        if let Some(ref mut cov) = self.coverage {
                            cov.record_branch(func_id, pc, taken);
                        }
                        if taken {
                            frame.pc = target_pc;
                        }
                    }
                    Instr::Call(dst, callee_id, base, count) => {
                        let start = base as usize;
                        let end = start + count as usize;
                        let mut callee_id = callee_id;
                        let mut args = frame.regs[start..end].to_vec();
                        let mut callee =
                            self.code.funs.get(callee_id as usize).ok_or_else(|| {
                                VmError::InvalidOperation(format!(
                                    "invalid callee func_id {callee_id}"
                                ))
                            })?;
                        if callee.is_open {
                            let (fun, captured) = self.definition_of(callee_id)?;
                            args = captured.iter().cloned().chain(args).collect();
                            (callee_id, callee) = (fun, &self.code.funs[fun as usize]);
                        }
                        if callee.is_foreign {
                            let ret_ty = self.code.types[callee.ret_ty as usize].clone();
                            let raw_res = self.registry.call_fn(callee.name.as_str(), &args)?;
                            let res = self.normalize_foreign_value(raw_res, &ret_ty);
                            frames.last_mut().unwrap().regs[dst as usize] = res;
                        } else {
                            if frames.len() >= MAX_CALL_DEPTH {
                                return Err(VmError::InvalidOperation(
                                    "maximum call depth exceeded".into(),
                                ));
                            }
                            let mut regs = vec![Value::Null; callee.num_regs as usize];
                            for (i, arg) in args.into_iter().enumerate() {
                                if i < regs.len() {
                                    regs[i] = arg;
                                }
                            }
                            frames.push(CallFrame {
                                func_id: callee_id,
                                pc: 0,
                                regs,
                                return_dst: Some(dst),
                            });
                        }
                    }
                    Instr::Define(open, fun, base, count) => {
                        let start = base as usize;
                        let captured = frame.regs[start..start + count as usize].to_vec();
                        self.define(owner, open, fun, captured)?;
                    }
                    Instr::Return(opt_reg) => {
                        let ret_val = opt_reg
                            .map(|r| frame.regs[r as usize].clone())
                            .unwrap_or(Value::Null);
                        let popped = frames.pop().unwrap();
                        match frames.last_mut() {
                            Some(caller) => {
                                if let Some(dst) = popped.return_dst {
                                    caller.regs[dst as usize] = ret_val;
                                }
                            }
                            None => ctx.returned = Some(ret_val),
                        }
                    }

                    // ---- P actor, monitor & nondet operations ----
                    Instr::Create(dst, raw_iface_id, opt_payload) => {
                        let ExecOwner::Actor(actor_idx) = owner else {
                            return Err(VmError::InvalidOperation(
                                "monitor cannot create machines".into(),
                            ));
                        };
                        let payload = opt_payload
                            .map(|r| frame.regs[r as usize].clone())
                            .unwrap_or(Value::Null);
                        let creator_id = self.machines[actor_idx].id;
                        let creator_iface = self.machines[actor_idx].interface_id;
                        let plan = &self.code.plans[self.plan_idx];

                        let bound_iface = creator_iface
                            .and_then(|ci| plan.link_map.get(&ci))
                            .and_then(|links| links.get(&raw_iface_id))
                            .copied()
                            .unwrap_or(raw_iface_id);

                        let target_mid = plan
                            .interface_def
                            .get(&bound_iface)
                            .copied()
                            .or_else(|| {
                                self.code
                                    .interfaces
                                    .get(bound_iface as usize)
                                    .and_then(|i| i.implicit_machine)
                            })
                            .ok_or_else(|| {
                                VmError::InvalidOperation(format!(
                                    "unbound interface id {bound_iface} in plan '{}'",
                                    plan.name
                                ))
                            })?;

                        let child_id = self.instantiate_machine(
                            Some(creator_id),
                            target_mid,
                            Some(bound_iface),
                            payload,
                        )?;
                        ctx.created.push(child_id);
                        ctx.visible = true;
                        frames.last_mut().unwrap().regs[dst as usize] = Value::Machine(child_id);
                    }
                    Instr::Send(target_reg, ev_reg, opt_payload) => {
                        let ExecOwner::Actor(actor_idx) = owner else {
                            return Err(VmError::InvalidOperation(
                                "monitor cannot send events".into(),
                            ));
                        };
                        self.end_setup()?;
                        let sender_id = self.machines[actor_idx].id;
                        let sender_iface = self.machines[actor_idx].interface_id;
                        let target_val = frame.regs[target_reg as usize].clone();
                        let ev_val = frame.regs[ev_reg as usize].clone();
                        let payload = opt_payload
                            .map(|r| frame.regs[r as usize].clone())
                            .unwrap_or(Value::Null);

                        let target_id = match target_val {
                            Value::Null => {
                                return Err(VmError::NullTarget { machine: sender_id });
                            }
                            Value::Machine(id) => id,
                            other => {
                                return Err(VmError::InvalidOperation(format!(
                                    "send target must be a machine, found tag {}",
                                    other.tag()
                                )));
                            }
                        };

                        let ev_id = match ev_val {
                            Value::Null | Value::Event(CODE_EVENT_NULL) => {
                                return Err(VmError::InvalidOperation(
                                    "cannot send null event".into(),
                                ));
                            }
                            Value::Event(id) => id,
                            other => {
                                return Err(VmError::InvalidOperation(format!(
                                    "send event must be an event, found tag {}",
                                    other.tag()
                                )));
                            }
                        };

                        let target_idx = self.actor_index(target_id).ok_or_else(|| {
                            VmError::InvalidOperation(format!(
                                "invalid target machine id {}",
                                target_id.0
                            ))
                        })?;
                        self.check_send_allowed(actor_idx, target_idx, ev_id)?;

                        // Decided by the event and the kind of the target only: looking at
                        // whether the target has halted would make the pause itself depend on
                        // what other machines did.
                        let observed = self.is_send_seen(sender_iface, ev_id);
                        let ordered =
                            self.arrival_order_matters(self.machines[target_idx].machine_id);
                        if ctx.visible && (observed || ordered) {
                            frame.pc = pc;
                            return Ok(StepOutcome::SuspendYield { frames, cont });
                        }

                        if self.trace.is_some() {
                            let sender_name = self
                                .code
                                .machines
                                .get(self.machines[actor_idx].machine_id as usize)
                                .map(|m| m.name.to_string())
                                .unwrap_or_default();
                            let target_name = self
                                .machine_name(target_id)
                                .unwrap_or("<unknown>")
                                .to_string();
                            let event_name = self.code.event_name(ev_id).to_string();
                            let payload_str = payload.format_display(&self.strings, &self.code);
                            if let Some(ref mut trace) = self.trace {
                                trace.record(
                                    self.step_count,
                                    TraceEventKind::SendEvent {
                                        sender: sender_id,
                                        sender_name,
                                        target: target_id,
                                        target_name,
                                        event_name,
                                        payload: payload_str,
                                    },
                                    Some(instr_span),
                                );
                            }
                        }

                        // Synchronous monitor notification (matching P semantics: `send` notifies
                        // observing monitors attached to sender's interface before enqueuing).
                        self.notify_monitors(sender_iface, ev_id, &payload, ctx)?;
                        self.note_sent(sender_id, target_id, ev_id, &payload);
                        if observed && ordered {
                            return Ok(StepOutcome::SuspendSend {
                                target: target_id,
                                event_id: ev_id,
                                payload,
                                frames,
                                cont,
                            });
                        }
                        self.enqueue_event(sender_id, target_id, ev_id, payload, ctx)?;
                    }
                    Instr::Announce(ev_reg, opt_payload) => {
                        let ExecOwner::Actor(actor_idx) = owner else {
                            return Err(VmError::InvalidOperation(
                                "monitor cannot execute 'announce'".into(),
                            ));
                        };
                        self.end_setup()?;
                        let ev_val = frame.regs[ev_reg as usize].clone();
                        let payload = opt_payload
                            .map(|r| frame.regs[r as usize].clone())
                            .unwrap_or(Value::Null);
                        let ev_id = match ev_val {
                            Value::Null | Value::Event(CODE_EVENT_NULL) => {
                                return Err(VmError::InvalidOperation(
                                    "cannot announce null event".into(),
                                ));
                            }
                            Value::Event(CODE_EVENT_HALT) => {
                                return Err(VmError::InvalidOperation(
                                    "cannot announce halt event".into(),
                                ));
                            }
                            Value::Event(id) => id,
                            other => {
                                return Err(VmError::InvalidOperation(format!(
                                    "announce requires an event, found tag {}",
                                    other.tag()
                                )));
                            }
                        };

                        self.check_in_sends_list(actor_idx, ev_id)?;

                        let sender_iface = self.machines[actor_idx].interface_id;
                        let sender_id = self.machines[actor_idx].id;
                        let observed = self.is_observed(sender_iface, ev_id);
                        if ctx.visible && observed {
                            frame.pc = pc;
                            return Ok(StepOutcome::SuspendYield { frames, cont });
                        }
                        if self.trace.is_some() {
                            let sender_name = self.code.machines
                                [self.machines[actor_idx].machine_id as usize]
                                .name
                                .to_string();
                            let event_name = self.code.event_name(ev_id).to_string();
                            let payload_str = payload.format_display(&self.strings, &self.code);
                            if let Some(ref mut trace) = self.trace {
                                trace.record(
                                    self.step_count,
                                    TraceEventKind::Announce {
                                        sender: sender_id,
                                        sender_name,
                                        event_name,
                                        payload: payload_str,
                                    },
                                    Some(instr_span),
                                );
                            }
                        }

                        ctx.reads_shared_spec = true;
                        self.notify_monitors(sender_iface, ev_id, &payload, ctx)?;
                        ctx.visible |= observed;
                    }
                    Instr::CheckPayload(ev_reg, opt_payload) => {
                        // A `null` or non-event value is reported by the instruction that follows.
                        if let Value::Event(ev_id) = frame.regs[ev_reg as usize]
                            && ev_id != CODE_EVENT_NULL
                            && let Some(ev) = self.code.events.get(ev_id as usize)
                        {
                            let payload = opt_payload
                                .map(|r| frame.regs[r as usize].clone())
                                .unwrap_or(Value::Null);
                            let ty = &self.code.types[ev.payload_ty as usize];
                            if !self.value_matches_type(&payload, ty) {
                                return Err(VmError::InvalidOperation(format!(
                                    "payload {} does not match the payload type of event '{}'",
                                    payload.format_display(&self.strings, &self.code),
                                    ev.name
                                )));
                            }
                        }
                    }
                    Instr::Raise(ev_reg, opt_payload) => {
                        let ev_val = frame.regs[ev_reg as usize].clone();
                        let payload = opt_payload
                            .map(|r| frame.regs[r as usize].clone())
                            .unwrap_or(Value::Null);
                        let ev_id = match ev_val {
                            Value::Null | Value::Event(CODE_EVENT_NULL) => {
                                return Err(VmError::InvalidOperation(
                                    "cannot raise null event".into(),
                                ));
                            }
                            Value::Event(id) => id,
                            other => {
                                return Err(VmError::InvalidOperation(format!(
                                    "raise requires an event, found tag {}",
                                    other.tag()
                                )));
                            }
                        };

                        if !matches!(cont, TransitionCont::None) {
                            return Err(VmError::InvalidOperation(
                                "cannot execute 'raise' inside exit handler or transition function"
                                    .into(),
                            ));
                        }

                        if self.trace.is_some() {
                            let owner_id = self.owner_id(owner);
                            let machine_name = self.code.machines
                                [self.owner_machine_id(owner) as usize]
                                .name
                                .to_string();
                            let event_name = self.code.event_name(ev_id).to_string();
                            let payload_str = payload.format_display(&self.strings, &self.code);
                            if let Some(ref mut trace) = self.trace {
                                trace.record(
                                    self.step_count,
                                    TraceEventKind::RaiseEvent {
                                        machine_name,
                                        machine_id: owner_id,
                                        event_name,
                                        payload: payload_str,
                                    },
                                    Some(instr_span),
                                );
                            }
                        }

                        // Unwind active handler frames and dispatch `ev_id` synchronously in current state.
                        frames.clear();
                        cont = TransitionCont::None;
                        self.dispatch_event_in_state(
                            owner,
                            ev_id,
                            payload,
                            true,
                            false,
                            &mut frames,
                            &mut cont,
                            ctx,
                        )?;
                    }
                    Instr::Goto(target_state, opt_payload) => {
                        if !matches!(cont, TransitionCont::None) {
                            return Err(VmError::InvalidOperation(
                                "cannot execute 'goto' inside exit handler or transition function"
                                    .into(),
                            ));
                        }
                        let payload = opt_payload
                            .map(|r| frame.regs[r as usize].clone())
                            .unwrap_or(Value::Null);
                        if self.trace.is_some() {
                            let owner_id = self.owner_id(owner);
                            let mid = self.owner_machine_id(owner) as usize;
                            let cur_s = self.owner_state(owner);
                            let mdef = &self.code.machines[mid];
                            let machine_name = mdef.name.to_string();
                            let from_state = mdef.states[cur_s as usize].name.to_string();
                            let to_state = mdef
                                .states
                                .get(target_state as usize)
                                .map(|s| s.name.to_string())
                                .unwrap_or_else(|| format!("state_{target_state}"));
                            let payload_str = if payload == Value::Null {
                                None
                            } else {
                                Some(payload.format_display(&self.strings, &self.code))
                            };
                            if let Some(ref mut trace) = self.trace {
                                trace.record(
                                    self.step_count,
                                    TraceEventKind::GotoState {
                                        machine_name,
                                        machine_id: owner_id,
                                        from_state,
                                        to_state,
                                        payload: payload_str,
                                    },
                                    Some(instr_span),
                                );
                            }
                        }

                        frames.clear();
                        cont = TransitionCont::None;
                        self.begin_goto_transition(
                            owner,
                            target_state,
                            None,
                            payload,
                            false,
                            &mut frames,
                            &mut cont,
                            ctx,
                        )?;
                    }
                    Instr::Receive(cases) => {
                        if !matches!(owner, ExecOwner::Actor(_)) {
                            return Err(VmError::InvalidOperation(
                                "monitor cannot execute 'receive'".into(),
                            ));
                        }
                        return Ok(StepOutcome::SuspendReceive {
                            frames,
                            cont,
                            cases,
                        });
                    }
                    Instr::Nondet(dst, fair) => {
                        if !matches!(owner, ExecOwner::Actor(_)) {
                            return Err(VmError::InvalidOperation(
                                "monitor cannot execute nondeterministic '$'".into(),
                            ));
                        }
                        return Ok(StepOutcome::SuspendChoose {
                            frames,
                            cont,
                            dst,
                            choices: ChooseDomain::Bool,
                            fair,
                        });
                    }
                    Instr::Choose(dst, opt_arg) => {
                        if !matches!(owner, ExecOwner::Actor(_)) {
                            return Err(VmError::InvalidOperation(
                                "monitor cannot execute 'choose'".into(),
                            ));
                        }
                        let choices = match opt_arg {
                            None => ChooseDomain::Bool,
                            Some(arg_reg) => match &frame.regs[arg_reg as usize] {
                                Value::Int(0) => {
                                    // Only one possible value, so there is no choice to make.
                                    frame.regs[dst as usize] = Value::Int(0);
                                    continue;
                                }
                                Value::Int(n) => {
                                    let bound = usize::try_from(*n).map_err(|_| {
                                        VmError::InvalidOperation(format!(
                                            "choose({n}) requires a non-negative integer bound"
                                        ))
                                    })?;
                                    if bound > MAX_CHOICES {
                                        return Err(VmError::InvalidOperation(format!(
                                            "choose({n}) exceeds maximum allowed choices ({MAX_CHOICES})"
                                        )));
                                    }
                                    ChooseDomain::Int(bound + 1)
                                }
                                Value::Seq(rc) | Value::Set(rc) => {
                                    if rc.is_empty() {
                                        return Err(VmError::InvalidOperation(
                                            "choose on empty collection".into(),
                                        ));
                                    }
                                    if rc.len() > MAX_CHOICES {
                                        return Err(VmError::InvalidOperation(format!(
                                            "choose on collection of size {} exceeds maximum allowed choices ({MAX_CHOICES})",
                                            rc.len()
                                        )));
                                    }
                                    ChooseDomain::Values(rc.as_ref().clone())
                                }
                                Value::Map(rc) => {
                                    if rc.is_empty() {
                                        return Err(VmError::InvalidOperation(
                                            "choose on empty map".into(),
                                        ));
                                    }
                                    if rc.len() > MAX_CHOICES {
                                        return Err(VmError::InvalidOperation(format!(
                                            "choose on map of size {} exceeds maximum allowed choices ({MAX_CHOICES})",
                                            rc.len()
                                        )));
                                    }
                                    ChooseDomain::Values(
                                        rc.iter().map(|(k, _)| k.clone()).collect(),
                                    )
                                }
                                other => {
                                    return Err(VmError::InvalidOperation(format!(
                                        "invalid argument to choose: tag {}",
                                        other.tag()
                                    )));
                                }
                            },
                        };
                        return Ok(StepOutcome::SuspendChoose {
                            frames,
                            cont,
                            dst,
                            choices,
                            fair: false,
                        });
                    }
                    Instr::PickTarget(dst, set, ev_reg) => {
                        let ExecOwner::Actor(actor_idx) = owner else {
                            return Err(VmError::InvalidOperation(
                                "monitor cannot execute 'send'".into(),
                            ));
                        };
                        let sender_iface = self.machines[actor_idx].interface_id;
                        let targets = match &frame.regs[set as usize] {
                            Value::Set(targets) if !targets.is_empty() => targets.clone(),
                            other => {
                                return Err(VmError::InvalidOperation(format!(
                                    "'send all' needs a set with a machine, found tag {}",
                                    other.tag()
                                )));
                            }
                        };
                        let next = match self.config.send_all_in_order || targets.len() == 1 {
                            true => Some(0),
                            false => {
                                let event = &frame.regs[ev_reg as usize];
                                self.target_without_pause(sender_iface, event, &targets)
                            }
                        };
                        if let Some(next) = next {
                            frame.regs[dst as usize] = targets[next].clone();
                            continue;
                        }
                        if targets.len() > MAX_CHOICES {
                            return Err(VmError::InvalidOperation(format!(
                                "'send all' to a set of {} machines exceeds maximum allowed choices ({MAX_CHOICES})",
                                targets.len()
                            )));
                        }
                        return Ok(StepOutcome::SuspendChoose {
                            frames,
                            cont,
                            dst,
                            choices: ChooseDomain::Values(targets.as_ref().clone()),
                            fair: false,
                        });
                    }
                    Instr::Assert(cond_reg, opt_msg) => {
                        let ok = frame.regs[cond_reg as usize].as_bool()?;
                        if !ok {
                            let message = opt_msg
                                .map(|r| {
                                    frame.regs[r as usize].format_display(&self.strings, &self.code)
                                })
                                .unwrap_or_else(|| "assertion failed".to_string());
                            return Err(VmError::AssertionFailed {
                                machine: self.owner_id(owner),
                                message,
                            });
                        }
                    }
                    Instr::Assume(cond_reg, opt_msg) => {
                        let ok = frame.regs[cond_reg as usize].as_bool()?;
                        if !ok && ctx.visible && matches!(owner, ExecOwner::Actor(_)) {
                            // Dropping the run here would also drop what other machines do in
                            // reaction to this handler. Let them run first, even in the setup.
                            self.in_setup = false;
                            frame.pc = pc;
                            return Ok(StepOutcome::SuspendYield { frames, cont });
                        }
                        if !ok {
                            let msg = match opt_msg {
                                Some(r) => format!(
                                    "assumption failed: {}",
                                    frame.regs[r as usize]
                                        .format_display(&self.strings, &self.code)
                                ),
                                None => "assumption failed".to_string(),
                            };
                            return Err(VmError::InvalidOperation(msg));
                        }
                    }
                    Instr::Print(msg_reg) => {
                        // Zero hot-path overhead: skip formatting unless trace recording is enabled.
                        if self.trace.is_some() {
                            let message = frame.regs[msg_reg as usize]
                                .format_display(&self.strings, &self.code);
                            let mdef = &self.code.machines[self.owner_machine_id(owner) as usize];
                            let owner_id = self.owner_id(owner);
                            if let Some(ref mut trace) = self.trace {
                                trace.record(
                                    self.step_count,
                                    TraceEventKind::Print {
                                        machine_name: mdef.name.to_string(),
                                        machine_id: owner_id,
                                        message,
                                    },
                                    Some(instr_span),
                                );
                            }
                        }
                    }
                }
            }

            // Bottom frame finished; advance any pending transition continuation.
            match std::mem::replace(&mut cont, TransitionCont::None) {
                TransitionCont::None => return Ok(StepOutcome::Done),
                TransitionCont::AfterExit {
                    target,
                    transition_fn,
                    payload,
                } => {
                    let machine_id = self.owner_machine_id(owner);
                    let cur_s = self.owner_state(owner);
                    if self.trace.is_some() {
                        let owner_id = self.owner_id(owner);
                        let mdef = &self.code.machines[machine_id as usize];
                        let sdef = &mdef.states[cur_s as usize];
                        let machine_name = mdef.name.to_string();
                        let state_name = sdef.name.to_string();
                        let span = sdef.span;
                        if let Some(ref mut trace) = self.trace {
                            trace.record(
                                self.step_count,
                                TraceEventKind::StateExit {
                                    machine_name,
                                    machine_id: owner_id,
                                    state_name,
                                },
                                Some(span),
                            );
                        }
                    }
                    cont = TransitionCont::AfterTransitionFn {
                        target,
                        payload: payload.clone(),
                    };
                    if let Some(tfid) = transition_fn {
                        frames.push(self.make_frame_with_optional_payload(tfid, payload, None)?);
                    }
                }
                TransitionCont::AfterTransitionFn { target, payload } => {
                    if self.entry_is_own_step(owner, target) {
                        return Ok(StepOutcome::SuspendEntry { target, payload });
                    }
                    let machine_id = self.owner_machine_id(owner);
                    self.enter_state(
                        owner,
                        machine_id,
                        target,
                        payload,
                        &mut frames,
                        &mut cont,
                        ctx,
                    );
                }
                TransitionCont::HaltAfterExit => {
                    let ExecOwner::Actor(actor_idx) = owner else {
                        return Err(VmError::InvalidOperation("monitor cannot halt".into()));
                    };
                    if ctx.visible && self.config.max_queue_size.is_some() {
                        // Halting empties the queue, so others get a chance to overflow it.
                        return Ok(StepOutcome::SuspendYield {
                            frames,
                            cont: TransitionCont::HaltAfterExit,
                        });
                    }
                    if self.trace.is_some() {
                        let cur_s = self.owner_state(owner);
                        let machine_id = self.owner_machine_id(owner);
                        let owner_id = self.owner_id(owner);
                        let mdef = &self.code.machines[machine_id as usize];
                        let sdef = &mdef.states[cur_s as usize];
                        let machine_name = mdef.name.to_string();
                        let state_name = sdef.name.to_string();
                        let span = sdef.span;
                        if let Some(ref mut trace) = self.trace {
                            trace.record(
                                self.step_count,
                                TraceEventKind::StateExit {
                                    machine_name,
                                    machine_id: owner_id,
                                    state_name,
                                },
                                Some(span),
                            );
                        }
                    }
                    self.halt_actor(actor_idx);
                    return Ok(StepOutcome::Done);
                }
            }
        }
    }

    /// Checks at run time that the sender may send the event and that the target may receive
    /// it. The compiler checks only sends whose event is a constant. `halt` can always be sent.
    fn check_send_allowed(
        &self,
        sender_idx: usize,
        target_idx: usize,
        event_id: u32,
    ) -> Result<(), VmError> {
        if event_id == CODE_EVENT_HALT {
            return Ok(());
        }
        self.check_in_sends_list(sender_idx, event_id)?;
        // A reference obtained with `new I()` carries the events of `I`, one obtained with `this`
        // those of the machine. Values do not record which it is, so accept both.
        let target = &self.machines[target_idx];
        let target_def = &self.code.machines[target.machine_id as usize];
        if !self.instance_receives(target).contains(&event_id)
            && !target_def.receives.contains(&event_id)
        {
            return Err(VmError::InvalidOperation(format!(
                "event '{}' is not in the receives set of target machine '{}'",
                self.code.event_name(event_id),
                target_def.name
            )));
        }
        Ok(())
    }

    /// The part of the check that `announce` needs too.
    fn check_in_sends_list(&self, sender_idx: usize, event_id: u32) -> Result<(), VmError> {
        let sender_def = &self.code.machines[self.machines[sender_idx].machine_id as usize];
        if !sender_def.sends.contains(&event_id) {
            return Err(VmError::InvalidOperation(format!(
                "event '{}' is not in the sends set of machine '{}'",
                self.code.event_name(event_id),
                sender_def.name
            )));
        }
        Ok(())
    }

    /// Events that may be sent to `inst`: those of the interface it was created through.
    fn instance_receives(&self, inst: &MachineInstance) -> &std::collections::BTreeSet<u32> {
        match inst.interface_id {
            Some(iid) => &self.code.interfaces[iid as usize].receives,
            None => &self.code.machines[inst.machine_id as usize].receives,
        }
    }

    pub(crate) fn value_matches_type(&self, val: &Value, ty: &PType) -> bool {
        match ty {
            PType::Any | PType::Error => true,
            PType::Data => !value_contains_machine_or_foreign(val),
            PType::Null => matches!(val, Value::Null),
            PType::Bool => matches!(val, Value::Bool(_)),
            PType::Int => matches!(val, Value::Int(_)),
            PType::Float => matches!(val, Value::Float(_)),
            PType::String => matches!(val, Value::Str(_)),
            PType::Event => matches!(val, Value::Null | Value::Event(_)),
            PType::EventInstance(eid) => match val {
                Value::Null => true,
                Value::Event(ev_id) => self.code.map_hir_event(*eid) == Some(*ev_id),
                _ => false,
            },
            PType::Enum(eid) => matches!(val, Value::Enum(e, _) if *e == eid.0),
            PType::Machine => matches!(val, Value::Null | Value::Machine(_)),
            PType::NamedMachine(target_mid) => match val {
                Value::Null => true,
                Value::Machine(inst_id) => self.machine_supports_permissions(
                    *inst_id,
                    &self.code.machines[target_mid.0 as usize].receives,
                ),
                _ => false,
            },
            PType::Interface(target_iid) => match val {
                Value::Null => true,
                Value::Machine(inst_id) => self.machine_supports_permissions(
                    *inst_id,
                    &self.code.interfaces[target_iid.0 as usize].receives,
                ),
                _ => false,
            },
            PType::EventSet(es_id) => match val {
                Value::Null => true,
                Value::Machine(inst_id) => self
                    .code
                    .event_sets
                    .get(es_id.0 as usize)
                    .is_some_and(|req| self.machine_supports_permissions(*inst_id, req)),
                _ => false,
            },
            PType::Seq(elem_ty) => {
                matches!(val, Value::Seq(rc) if rc.iter().all(|v| self.value_matches_type(v, elem_ty)))
            }
            PType::Set(elem_ty) => {
                matches!(val, Value::Set(rc) if rc.iter().all(|v| self.value_matches_type(v, elem_ty)))
            }
            PType::Map(k_ty, v_ty) => {
                matches!(val, Value::Map(rc) if rc.iter().all(|(k, v)| self.value_matches_type(k, k_ty) && self.value_matches_type(v, v_ty)))
            }
            PType::Tuple(ts) => {
                matches!(val, Value::Tuple(rc) if rc.len() == ts.len() && rc.iter().zip(ts).all(|(v, t)| self.value_matches_type(v, t)))
            }
            PType::NamedTuple(fs) => {
                let Value::NamedTuple(rc) = val else {
                    return false;
                };
                let (schema_id, elems) = rc.as_ref();
                if elems.len() != fs.len() {
                    return false;
                }
                let Some(schema) = self.code.named_tuple_schemas.get(*schema_id as usize) else {
                    return false;
                };
                if schema.len() != fs.len() {
                    return false;
                }
                schema
                    .iter()
                    .zip(elems.iter())
                    .zip(fs.iter())
                    .all(|((&sid, v), (fname, t))| {
                        self.code.resolve_str(sid) == Some(fname.as_str())
                            && self.value_matches_type(v, t)
                    })
            }
            PType::Foreign(fid) => match val {
                Value::Null => true,
                Value::Foreign(fb) => self
                    .code
                    .foreign_types
                    .get(fid.0 as usize)
                    .is_some_and(|n| n.as_str() == fb.0.type_name()),
                _ => false,
            },
            PType::Option(inner) => {
                matches!(val, Value::Null) || self.value_matches_type(val, inner)
            }
        }
    }

    fn machine_supports_permissions(
        &self,
        inst_id: MachineInstanceId,
        required: &std::collections::BTreeSet<u32>,
    ) -> bool {
        let Some(idx) = self.actor_index(inst_id) else {
            return false;
        };
        // As in `check_send_allowed`: the reference may come from `new I()` or from `this`.
        let inst = &self.machines[idx];
        required.is_subset(self.instance_receives(inst))
            || required.is_subset(&self.code.machines[inst.machine_id as usize].receives)
    }

    pub(crate) fn coerce_value(&self, val: Value, target_ty: &PType) -> Result<Value, VmError> {
        match target_ty {
            PType::Int => match val {
                Value::Int(i) => Ok(Value::Int(i)),
                Value::Float(bits) => Ok(Value::Int(f64::from_bits(bits) as i64)),
                Value::Enum(_, v) => Ok(Value::Int(v as i64)),
                other => Err(VmError::InvalidOperation(format!(
                    "cannot coerce value tag {} to int",
                    other.tag()
                ))),
            },
            PType::Float => match val {
                Value::Float(bits) => Ok(Value::Float(bits)),
                Value::Int(i) => Ok(Value::float(i as f64)),
                other => Err(VmError::InvalidOperation(format!(
                    "cannot coerce value tag {} to float",
                    other.tag()
                ))),
            },
            PType::Enum(eid) => match val {
                Value::Enum(e, v) if e == eid.0 => Ok(Value::Enum(e, v)),
                Value::Int(i) => {
                    let v = i32::try_from(i).map_err(|_| {
                        VmError::InvalidOperation(format!("int {i} out of range for enum"))
                    })?;
                    let enum_def = self.code.enums.get(eid.0 as usize).ok_or_else(|| {
                        VmError::InvalidOperation(format!("invalid enum id {}", eid.0))
                    })?;
                    if !enum_def.contains_value(v) {
                        return Err(VmError::InvalidOperation(format!(
                            "integer {v} is not a valid element of enum '{}'",
                            enum_def.name
                        )));
                    }
                    Ok(Value::Enum(eid.0, v))
                }
                other => Err(VmError::InvalidOperation(format!(
                    "cannot coerce value tag {} to enum",
                    other.tag()
                ))),
            },
            PType::Machine | PType::NamedMachine(_) | PType::Interface(_) | PType::EventSet(_) => {
                if self.value_matches_type(&val, target_ty) {
                    Ok(val)
                } else {
                    Err(VmError::InvalidOperation(format!(
                        "illegal permission coercion to {target_ty:?}"
                    )))
                }
            }
            _ => Err(VmError::InvalidOperation(format!(
                "unsupported 'to' coercion target {target_ty:?}"
            ))),
        }
    }

    fn record_error_if_tracing(&mut self, err: &VmError) {
        if let Some(ref mut trace) = self.trace {
            let (machine, span) = match err {
                VmError::PropertyViolated(violation) => (None, Some(violation.span)),
                _ => trace.take_fault().unzip(),
            };
            let kind = TraceEventKind::Error {
                error: err.clone(),
                machine,
            };
            trace.record(self.step_count, kind, span);
        }
    }

    fn execute_step(&mut self, action: StepAction) -> Result<TransitionMeta, VmError> {
        self.failed_meta = None;
        let mut ctx = StepCtx::new(self.config.max_instructions_per_step);
        let mut started = None;
        let result =
            (self.run_step(action, &mut ctx, &mut started)).and_then(|()| self.check_invariants());
        let meta = started.map(|(actor, kind)| ctx.into_meta(actor, kind));
        match (result, meta) {
            (Ok(()), Some(meta)) => Ok(meta),
            (Ok(()), None) => Err(VmError::InvalidOperation(
                "a step finished without having started".into(),
            )),
            (Err(err), meta) => {
                self.failed_meta = meta;
                Err(err)
            }
        }
    }

    /// Executes one step. Sets `started` as soon as it is known what kind of step it is.
    fn run_step(
        &mut self,
        action: StepAction,
        ctx: &mut StepCtx,
        started: &mut Option<(MachineInstanceId, ActionKind)>,
    ) -> Result<(), VmError> {
        if self.in_setup && self.machines.len() > 1 {
            let main = self.machines[0].id;
            if action.actor() != main {
                return Err(VmError::InvalidOperation(format!(
                    "actor {} cannot run before the setup of the main machine {} has ended",
                    action.actor().0,
                    main.0
                )));
            }
            // The machines created before a `choose` in the setup have not run since.
            ctx.visible = true;
        }

        // The message to take, if the action names one.
        let mut explicit_inbox_index = None;
        let (actor, actor_idx, kind, frames, cont) = match action {
            StepAction::Act { actor, index } => {
                let ready = self.actor_index(actor).filter(|&idx| {
                    let m = &self.machines[idx];
                    !m.halted && m.ready_actions.contains(&(index as u32))
                });
                let Some(actor_idx) = ready else {
                    return Err(VmError::InvalidOperation(format!(
                        "actor {} cannot start action {index} now",
                        actor.0
                    )));
                };
                let m = &self.machines[actor_idx];
                let (machine_id, state_id) = (m.machine_id, m.state);
                let mdef = &self.code.machines[machine_id as usize];
                let state = &mdef.states[state_id as usize];
                let body = state.actions[index].body;
                if let Some(ref mut trace) = self.trace {
                    trace.record(
                        self.step_count,
                        TraceEventKind::Act {
                            machine_name: mdef.name.to_string(),
                            machine_id: actor,
                            state_name: state.name.to_string(),
                            action_name: state.actions[index].name.to_string(),
                        },
                        Some(state.actions[index].span),
                    );
                }
                if let Some(ref mut cov) = self.coverage {
                    cov.record_action(machine_id, state_id, index as u32);
                }
                self.mark_machine_dirty(actor_idx);
                let frame = self.make_frame_with_optional_payload(body, Value::Null, None)?;
                (
                    actor,
                    actor_idx,
                    ActionKind::Control,
                    vec![frame],
                    TransitionCont::None,
                )
            }
            StepAction::Choose { actor, choice } => {
                let Some(actor_idx) = self.actor_index(actor) else {
                    return Err(VmError::InvalidOperation(format!(
                        "invalid actor id {} for Choose",
                        actor.0
                    )));
                };
                if self.machines[actor_idx].halted {
                    return Err(VmError::InvalidOperation(format!(
                        "actor {} is halted",
                        actor.0
                    )));
                }
                let (bound, chosen_val) = match &self.machines[actor_idx].stage {
                    MachineStage::WaitingChoose { choices, .. } => {
                        (choices.len(), choices.resolve(choice)?)
                    }
                    _ => {
                        return Err(VmError::InvalidOperation(format!(
                            "actor {} is not waiting on choose",
                            actor.0
                        )));
                    }
                };
                let MachineStage::WaitingChoose {
                    mut frames,
                    cont,
                    dst,
                    ..
                } = std::mem::replace(&mut self.machines[actor_idx].stage, MachineStage::Idle)
                else {
                    unreachable!("validated WaitingChoose above");
                };

                if let Some(ref mut trace) = self.trace {
                    let mid = self.machines[actor_idx].machine_id;
                    let mdef = &self.code.machines[mid as usize];
                    let val_str = chosen_val.format_display(&self.strings, &self.code);
                    trace.record(
                        self.step_count,
                        TraceEventKind::Choose {
                            machine_name: mdef.name.to_string(),
                            machine_id: actor,
                            bound,
                            chosen: choice,
                            value: val_str,
                        },
                        None,
                    );
                }

                if let Some(top) = frames.last_mut() {
                    top.regs[dst as usize] = chosen_val;
                }
                self.mark_machine_dirty(actor_idx);
                (
                    actor,
                    actor_idx,
                    ActionKind::Choose {
                        bound,
                        chosen: choice,
                    },
                    frames,
                    cont,
                )
            }
            StepAction::RunActor(actor) | StepAction::Deliver { actor, .. } => {
                let Some(actor_idx) = self.actor_index(actor) else {
                    return Err(VmError::InvalidOperation(format!(
                        "invalid actor id {} for RunActor",
                        actor.0
                    )));
                };
                if self.machines[actor_idx].halted {
                    return Err(VmError::InvalidOperation(format!(
                        "actor {} is halted",
                        actor.0
                    )));
                }
                let m = &self.machines[actor_idx];
                let picks_message = self.buffer_kind(m.machine_id) != BufferKind::Queue
                    && matches!(
                        m.stage,
                        MachineStage::Idle | MachineStage::WaitingReceive { .. }
                    );
                let takeable = if picks_message {
                    self.takeable_messages(m)
                } else {
                    Vec::new()
                };
                match action {
                    StepAction::Deliver { queue_index, .. } => {
                        if !takeable.contains(&queue_index) {
                            return Err(VmError::InvalidOperation(format!(
                                "actor {} cannot take message {queue_index} of its buffer now",
                                actor.0
                            )));
                        }
                        explicit_inbox_index = Some(queue_index);
                    }
                    _ if !takeable.is_empty() => {
                        return Err(VmError::InvalidOperation(format!(
                            "actor {} has to choose which message it takes",
                            actor.0
                        )));
                    }
                    _ => {}
                }
                self.mark_machine_dirty(actor_idx);
                let stage =
                    std::mem::replace(&mut self.machines[actor_idx].stage, MachineStage::Idle);
                match stage {
                    MachineStage::PendingEntry { payload } => {
                        let machine_id = self.machines[actor_idx].machine_id;
                        let start_state = self.machines[actor_idx].state;
                        let mut frames = Vec::new();
                        let mut cont = TransitionCont::None;
                        self.enter_state(
                            ExecOwner::Actor(actor_idx),
                            machine_id,
                            start_state,
                            payload,
                            &mut frames,
                            &mut cont,
                            ctx,
                        );
                        (actor, actor_idx, ActionKind::Control, frames, cont)
                    }
                    MachineStage::Idle => {
                        let resolved_idx = explicit_inbox_index
                            .or_else(|| self.find_next_dequeue_index(&self.machines[actor_idx]));

                        if let Some(q_idx) = resolved_idx {
                            let qe = self.take_message(actor_idx, q_idx);
                            if let Some(ref mut trace) = self.trace {
                                let mid = self.machines[actor_idx].machine_id;
                                let mdef = &self.code.machines[mid as usize];
                                let payload_str =
                                    qe.payload.format_display(&self.strings, &self.code);
                                trace.record(
                                    self.step_count,
                                    TraceEventKind::DequeueEvent {
                                        machine_name: mdef.name.to_string(),
                                        machine_id: actor,
                                        sender: qe.sender,
                                        event_name: self.code.event_name(qe.event_id).to_string(),
                                        payload: payload_str,
                                    },
                                    None,
                                );
                            }
                            let mut frames = Vec::new();
                            let mut cont = TransitionCont::None;
                            *started = Some((
                                actor,
                                ActionKind::Deliver {
                                    sender: qe.sender,
                                    receiver: actor,
                                    event_id: qe.event_id,
                                },
                            ));
                            self.dispatch_event_in_state(
                                ExecOwner::Actor(actor_idx),
                                qe.event_id,
                                qe.payload,
                                false,
                                false,
                                &mut frames,
                                &mut cont,
                                ctx,
                            )?;
                            (
                                actor,
                                actor_idx,
                                ActionKind::Deliver {
                                    sender: qe.sender,
                                    receiver: actor,
                                    event_id: qe.event_id,
                                },
                                frames,
                                cont,
                            )
                        } else if self.has_null_state_handler(&self.machines[actor_idx]) {
                            let mut frames = Vec::new();
                            let mut cont = TransitionCont::None;
                            // Firing means "no message was available". One may arrive right
                            // after, so even the first visible operation needs a pause.
                            ctx.visible = true;
                            *started = Some((actor, ActionKind::Control));
                            self.dispatch_event_in_state(
                                ExecOwner::Actor(actor_idx),
                                CODE_EVENT_NULL,
                                Value::Null,
                                false,
                                false,
                                &mut frames,
                                &mut cont,
                                ctx,
                            )?;
                            (actor, actor_idx, ActionKind::Control, frames, cont)
                        } else {
                            return Err(VmError::InvalidOperation(format!(
                                "actor {} is not enabled",
                                actor.0
                            )));
                        }
                    }
                    MachineStage::WaitingReceive {
                        mut frames,
                        cont,
                        cases,
                    } => {
                        let inbox = &self.machines[actor_idx].queue;
                        let resolved_match = match explicit_inbox_index {
                            Some(q_idx) => {
                                let event = inbox[q_idx].event_id;
                                let case = cases.iter().position(|c| c.events.contains(&event));
                                Some((q_idx, case))
                            }
                            None => Self::find_receive_match_or_halt(inbox, &cases),
                        };

                        if let Some((q_idx, opt_c_idx)) = resolved_match {
                            let qe = self.take_message(actor_idx, q_idx);
                            match opt_c_idx {
                                None => {
                                    // A machine in `receive` also takes `halt`. The rest of the
                                    // waiting handler is abandoned, then the current state's rule
                                    // for `halt` applies, exactly as if the machine were idle.
                                    let kind = ActionKind::Deliver {
                                        sender: qe.sender,
                                        receiver: actor,
                                        event_id: qe.event_id,
                                    };
                                    *started = Some((actor, kind.clone()));
                                    if let Some(ref mut trace) = self.trace {
                                        let mid = self.machines[actor_idx].machine_id;
                                        let mdef = &self.code.machines[mid as usize];
                                        trace.record(
                                            self.step_count,
                                            TraceEventKind::DequeueEvent {
                                                machine_name: mdef.name.to_string(),
                                                machine_id: actor,
                                                sender: qe.sender,
                                                event_name: self
                                                    .code
                                                    .event_name(qe.event_id)
                                                    .to_string(),
                                                payload: qe
                                                    .payload
                                                    .format_display(&self.strings, &self.code),
                                            },
                                            None,
                                        );
                                    }
                                    let already_exited = !matches!(cont, TransitionCont::None);
                                    let mut frames = Vec::new();
                                    let mut cont = TransitionCont::None;
                                    self.dispatch_event_in_state(
                                        ExecOwner::Actor(actor_idx),
                                        qe.event_id,
                                        qe.payload,
                                        false,
                                        already_exited,
                                        &mut frames,
                                        &mut cont,
                                        ctx,
                                    )?;
                                    (actor, actor_idx, kind, frames, cont)
                                }
                                Some(c_idx) => {
                                    let matched = &cases[c_idx];
                                    if let Some(ref mut trace) = self.trace {
                                        let mid = self.machines[actor_idx].machine_id;
                                        let mdef = &self.code.machines[mid as usize];
                                        let payload_str =
                                            qe.payload.format_display(&self.strings, &self.code);
                                        trace.record(
                                            self.step_count,
                                            TraceEventKind::ReceiveEvent {
                                                machine_name: mdef.name.to_string(),
                                                machine_id: actor,
                                                sender: qe.sender,
                                                event_name: self
                                                    .code
                                                    .event_name(qe.event_id)
                                                    .to_string(),
                                                payload: payload_str,
                                            },
                                            None,
                                        );
                                    }
                                    if let Some(top) = frames.last_mut() {
                                        if let Some(p_reg) = matched.payload_reg {
                                            top.regs[p_reg as usize] = qe.payload;
                                        }
                                        top.pc = matched.target_pc;
                                    }
                                    (
                                        actor,
                                        actor_idx,
                                        ActionKind::Deliver {
                                            sender: qe.sender,
                                            receiver: actor,
                                            event_id: qe.event_id,
                                        },
                                        frames,
                                        cont,
                                    )
                                }
                            }
                        } else if explicit_inbox_index.is_none()
                            && let Some(c_idx) = Self::find_null_receive_case(&cases)
                        {
                            // As for `on null`: a message may arrive right after.
                            ctx.visible = true;
                            let matched = &cases[c_idx];
                            if let Some(top) = frames.last_mut() {
                                if let Some(p_reg) = matched.payload_reg {
                                    top.regs[p_reg as usize] = Value::Null;
                                }
                                top.pc = matched.target_pc;
                            }
                            (actor, actor_idx, ActionKind::Control, frames, cont)
                        } else {
                            self.machines[actor_idx].stage = MachineStage::WaitingReceive {
                                frames,
                                cont,
                                cases,
                            };
                            return Err(VmError::InvalidOperation(format!(
                                "actor {} is blocked in receive with no matching event",
                                actor.0
                            )));
                        }
                    }
                    MachineStage::WaitingChoose {
                        frames,
                        cont,
                        dst,
                        choices,
                        fair,
                    } => {
                        self.machines[actor_idx].stage = MachineStage::WaitingChoose {
                            frames,
                            cont,
                            dst,
                            choices,
                            fair,
                        };
                        return Err(VmError::InvalidOperation(format!(
                            "actor {} requires StepAction::Choose, not RunActor",
                            actor.0
                        )));
                    }
                    MachineStage::Yielded { frames, cont } => {
                        if explicit_inbox_index.is_some() {
                            self.machines[actor_idx].stage = MachineStage::Yielded { frames, cont };
                            return Err(VmError::InvalidOperation(format!(
                                "actor {} is Yielded and cannot deliver an inbox index",
                                actor.0
                            )));
                        }
                        (actor, actor_idx, ActionKind::Control, frames, cont)
                    }
                    MachineStage::SendInFlight {
                        target,
                        event_id,
                        payload,
                        frames,
                        cont,
                    } => {
                        if explicit_inbox_index.is_some() {
                            self.machines[actor_idx].stage = MachineStage::SendInFlight {
                                target,
                                event_id,
                                payload,
                                frames,
                                cont,
                            };
                            return Err(VmError::InvalidOperation(format!(
                                "actor {} is in the middle of a send and cannot take a message",
                                actor.0
                            )));
                        }
                        *started = Some((actor, ActionKind::Control));
                        self.enqueue_event(actor, target, event_id, payload, ctx)?;
                        (actor, actor_idx, ActionKind::Control, frames, cont)
                    }
                }
            }
        };
        *started = Some((actor, kind));

        let mut setup_goes_on = false;
        if !frames.is_empty() || !matches!(cont, TransitionCont::None) {
            match self.run_frames(ExecOwner::Actor(actor_idx), frames, cont, ctx)? {
                StepOutcome::Done => {
                    self.machines[actor_idx].stage = MachineStage::Idle;
                }
                StepOutcome::SuspendReceive {
                    frames,
                    cont,
                    cases,
                } => {
                    self.machines[actor_idx].stage = MachineStage::WaitingReceive {
                        frames,
                        cont,
                        cases,
                    };
                }
                StepOutcome::SuspendChoose {
                    frames,
                    cont,
                    dst,
                    choices,
                    fair,
                } => {
                    setup_goes_on = self.in_setup;
                    self.machines[actor_idx].stage = MachineStage::WaitingChoose {
                        frames,
                        cont,
                        dst,
                        choices,
                        fair,
                    };
                }
                StepOutcome::SuspendYield { frames, cont } => {
                    self.machines[actor_idx].stage = MachineStage::Yielded { frames, cont };
                }
                StepOutcome::SuspendSend {
                    target,
                    event_id,
                    payload,
                    frames,
                    cont,
                } => {
                    self.machines[actor_idx].stage = MachineStage::SendInFlight {
                        target,
                        event_id,
                        payload,
                        frames,
                        cont,
                    };
                }
                StepOutcome::SuspendEntry { target, payload } => {
                    self.set_owner_state(ExecOwner::Actor(actor_idx), target);
                    self.machines[actor_idx].stage = MachineStage::PendingEntry { payload };
                }
            }
            self.mark_machine_dirty(actor_idx);
        }
        if !setup_goes_on {
            self.end_setup()?;
        }

        self.update_ready_actions(actor_idx, ctx)
    }
}

impl VmStepper for Runtime {
    fn enabled_actions(&self) -> Vec<StepAction> {
        let mut actions = Vec::new();
        let able = if self.in_setup {
            &self.machines[..1]
        } else {
            &self.machines[..]
        };
        for m in able {
            if m.halted {
                continue;
            }
            match &m.stage {
                MachineStage::PendingEntry { .. }
                | MachineStage::Yielded { .. }
                | MachineStage::SendInFlight { .. } => {
                    actions.push(StepAction::RunActor(m.id));
                }
                MachineStage::Idle | MachineStage::WaitingReceive { .. }
                    if self.buffer_kind(m.machine_id) != BufferKind::Queue
                        && self.push_deliveries(m, &mut actions) => {}
                MachineStage::Idle => {
                    if self.find_next_dequeue_index(m).is_some() || self.has_null_state_handler(m) {
                        actions.push(StepAction::RunActor(m.id));
                    }
                }
                MachineStage::WaitingReceive { cases, .. } => {
                    if Self::find_receive_match_or_halt(&m.queue, cases).is_some()
                        || Self::find_null_receive_case(cases).is_some()
                    {
                        actions.push(StepAction::RunActor(m.id));
                    }
                }
                MachineStage::WaitingChoose { choices, .. } => {
                    for choice in 0..choices.len() {
                        actions.push(StepAction::Choose {
                            actor: m.id,
                            choice,
                        });
                    }
                }
            }
            actions.extend(m.ready_actions.iter().map(|&index| StepAction::Act {
                actor: m.id,
                index: index as usize,
            }));
        }
        actions
    }

    fn step(&mut self, action: StepAction) -> Result<TransitionMeta, VmError> {
        self.step_count += 1;
        match self.execute_step(action) {
            Ok(meta) => Ok(meta),
            Err(err) => {
                self.record_error_if_tracing(&err);
                Err(err)
            }
        }
    }

    fn state_hash_u128(&mut self) -> u128 {
        hash::incremental_state_hash(self)
    }

    fn encode_canonical(&self) -> Box<[u8]> {
        codec::encode_canonical(self)
    }

    fn is_accepting_or_hot(&self) -> TemperatureSummary {
        let mut any_hot = false;
        let mut all_cold = true;
        for mon in &self.monitors {
            let mdef = &self.code.machines[mon.machine_id as usize];
            // Coverage (`scenario`) monitors are exempt from liveness failures.
            if mdef.kind == MachineKind::Scenario {
                continue;
            }
            let temp = mdef.states[mon.state as usize].temperature;
            match temp {
                Temperature::Hot => {
                    any_hot = true;
                    all_cold = false;
                }
                Temperature::Warm => {
                    all_cold = false;
                }
                Temperature::Cold => {}
            }
        }
        TemperatureSummary { any_hot, all_cold }
    }
}

fn value_contains_machine_or_foreign(val: &Value) -> bool {
    match val {
        Value::Machine(_) | Value::Foreign(_) => true,
        Value::Seq(rc) | Value::Set(rc) | Value::Tuple(rc) => {
            rc.iter().any(value_contains_machine_or_foreign)
        }
        Value::NamedTuple(rc) => rc.1.iter().any(value_contains_machine_or_foreign),
        Value::Map(rc) => rc.iter().any(|(k, v)| {
            value_contains_machine_or_foreign(k) || value_contains_machine_or_foreign(v)
        }),
        _ => false,
    }
}

/// Evaluates P's `format(template, arg0, arg1, ...)` interpolation (`{0}`, `{{`, `}}`).
pub(crate) fn format_p_string(
    template: &str,
    args: &[Value],
    strings: &StringInterner,
    code: &Code,
) -> Result<String, VmError> {
    let mut out = String::with_capacity(template.len());
    let mut chars = template.chars().peekable();

    while let Some(ch) = chars.next() {
        match ch {
            '{' => {
                if chars.peek() == Some(&'{') {
                    chars.next();
                    out.push('{');
                    continue;
                }
                let mut placeholder = String::new();
                let mut closed = false;
                for c in chars.by_ref() {
                    if c == '}' {
                        closed = true;
                        break;
                    }
                    placeholder.push(c);
                }
                if !closed {
                    return Err(VmError::InvalidOperation(format!(
                        "unterminated '{{' in format string '{template}'"
                    )));
                }
                let idx_str = placeholder.split(':').next().unwrap_or("").trim();
                let idx: usize = idx_str.parse().map_err(|_| {
                    VmError::InvalidOperation(format!(
                        "invalid placeholder '{{{placeholder}}}' in format string"
                    ))
                })?;
                let val = args.get(idx).ok_or_else(|| {
                    VmError::InvalidOperation(format!(
                        "format placeholder index {idx} out of range for {} arg(s)",
                        args.len()
                    ))
                })?;
                out.push_str(&val.format_display(strings, code));
            }
            '}' => {
                if chars.peek() == Some(&'}') {
                    chars.next();
                    out.push('}');
                } else {
                    return Err(VmError::InvalidOperation(format!(
                        "unmatched '}}' in format string '{template}'"
                    )));
                }
            }
            other => out.push(other),
        }
    }
    Ok(out)
}
