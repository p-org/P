//! Threadless receiver-FIFO cooperative VM runtime implementing `VmStepper` (Wave 2B `W2B-2`).

use std::cmp::Ordering;
use std::collections::VecDeque;
use std::sync::Arc;

use p_ir::p_sema::ty::PType;
use p_ir::p_sema::{MachineKind, Temperature};

use crate::VmStepper;
use crate::code::{
    CODE_EVENT_HALT, CODE_EVENT_NULL, Code, FuncId, Instr, Pc, RecvCaseCode, Reg, StateActionCode,
};
use crate::codec;
use crate::foreign::ForeignRegistry;
use crate::hash;
use crate::meta::{
    ActionKind, MachineInstanceId, SendTarget, StepAction, TemperatureSummary, TransitionMeta,
    VmError,
};
use crate::replay::{CoverageTracker, TraceEventKind, TraceRecorder};
use crate::value::{StringInterner, Value, cmp_values_canonical};

/// Default single-step bytecode instruction budget guarding against infinite loops inside a handler.
pub const DEFAULT_MAX_INSTRUCTIONS_PER_STEP: usize = 1_000_000;

/// Maximum P `choose(...)` domain size matching PChecker semantics.
pub const MAX_CHOICES: usize = 10_000;

/// Maximum nested function call depth within a single machine or monitor activation.
const MAX_CALL_DEPTH: usize = 1024;

/// Configuration knobs for [`Runtime`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeConfig {
    /// Optional upper bound on each machine's inbox queue length.
    /// Exceeding this bound returns [`VmError::QueueOverflow`].
    pub max_queue_size: Option<usize>,
    /// Optional single-step instruction budget guarding against non-terminating loops.
    pub max_instructions_per_step: Option<usize>,
    /// When `true` (default), actors cooperatively yield after `Create`, `Send`, or `Announce`
    /// whenever subsequent observable communication can still execute before returning or
    /// suspending (exposing all reachable asynchronous actor/monitor interleavings).
    /// Set to `false` only for macro-step lockstep conformance against `PLean.step`.
    pub yield_on_comm: bool,
}

impl Default for RuntimeConfig {
    fn default() -> Self {
        Self {
            max_queue_size: None,
            max_instructions_per_step: Some(DEFAULT_MAX_INSTRUCTIONS_PER_STEP),
            yield_on_comm: true,
        }
    }
}

/// Message enqueued in a machine's FIFO inbox.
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
    /// Strictly `[0, n-1]` integer range (`n > 0`).
    Int(usize),
    /// Non-empty sequence/set/map-key domain (`0..values.len()`).
    Values(Vec<Value>),
}

impl ChooseDomain {
    #[inline]
    pub fn len(&self) -> usize {
        match self {
            ChooseDomain::Bool => 2,
            ChooseDomain::Int(n) => *n,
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
    AfterTransitionFn {
        target: u32,
        payload: Value,
    },
    /// Runs `self.halt_actor(actor_idx)` once the current state's `exit` handler completes.
    AfterExitToHalt,
}

/// Cooperative execution stage of a machine instance.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MachineStage {
    /// Newly created machine awaiting its start-state entry execution.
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
    /// Yielded mid-handler (e.g. after `Create`/`Send`/`Announce` when further comm follows).
    Yielded {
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

/// Per-step telemetry accumulated during bytecode execution and returned in [`TransitionMeta`].
#[derive(Default)]
struct StepTelemetry {
    sends: Vec<SendTarget>,
    created: Vec<MachineInstanceId>,
    reads_shared_spec: bool,
    cold_visited_monitors: Vec<MachineInstanceId>,
    monitor_transitions: Vec<(MachineInstanceId, u32)>,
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
}

/// Threadless receiver-FIFO cooperative P bytecode virtual machine.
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
    pub(crate) trace: Option<TraceRecorder>,
    pub(crate) coverage: Option<CoverageTracker>,
}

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
        if plan_idx >= code.plans.len() {
            return Err(VmError::InvalidOperation(format!(
                "plan index {plan_idx} out of range (code has {} plan(s))",
                code.plans.len()
            )));
        }

        let strings = code.make_interner();
        let mut rt = Self {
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
            trace,
            coverage,
        };

        // 1. Instantiate all spec/scenario monitors in deterministic BTreeMap key order.
        let monitor_specs: Vec<(u32, Vec<u32>)> = rt.code.plans[plan_idx]
            .monitor_map
            .iter()
            .map(|(&mid, ifaces)| (mid, ifaces.clone()))
            .collect();

        for (mon_mid, monitored_ifaces) in monitor_specs {
            let mon_idx = rt.instantiate_monitor(mon_mid, monitored_ifaces)?;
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
            let _ = rt.instantiate_machine(None, main_mid, main_iface, Value::Null)?;
        }

        Ok(rt)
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
            trace: None,
            coverage: None,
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

    /// Returns `true` when no action is enabled yet at least one live actor is blocked
    /// in `receive`. (Deferred-only events in an `Idle` machine at quiescence are valid P
    /// termination, matching `Integration/Correct/SEM_OneMachine_18`.)
    pub fn is_deadlocked(&self) -> bool {
        self.enabled_actions().is_empty() && self.has_blocked_receives()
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

    // ---- Internal instance & dirty management ----

    #[inline]
    fn actor_index(&self, id: MachineInstanceId) -> Option<usize> {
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

    fn default_value_for_type(&self, ty: &PType) -> Value {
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
                v.canonicalize_containers(&self.strings);
                v
            }
        }
    }

    fn resolve_event_payload(
        &self,
        ev_id: u32,
        opt_payload: Option<Value>,
    ) -> Result<Value, VmError> {
        let ev_def = self
            .code
            .events
            .get(ev_id as usize)
            .ok_or_else(|| VmError::InvalidOperation(format!("invalid event id {ev_id}")))?;
        let ev_ty = &self.code.types[ev_def.payload_ty as usize];
        match opt_payload {
            None => Ok(self.default_value_for_type(ev_ty)),
            Some(payload) => {
                if !self.value_matches_type(&payload, ev_ty) {
                    return Err(VmError::InvalidOperation(format!(
                        "payload for event '{}' does not match declared payload type {:?}",
                        ev_def.name, ev_ty
                    )));
                }
                Ok(payload)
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
            let ty = &self.code.types[f.ty as usize];
            fields.push(self.default_value_for_type(ty));
        }
        Ok(fields)
    }

    fn instantiate_monitor(
        &mut self,
        machine_id: u32,
        monitored_interfaces: Vec<u32>,
    ) -> Result<usize, VmError> {
        let fields = self.init_fields(machine_id)?;
        let start_state = self.code.machines[machine_id as usize].start_state;
        let id = MachineInstanceId(self.next_instance_id);
        self.next_instance_id += 1;
        let idx = self.monitors.len();
        self.monitors.push(MonitorInstance {
            id,
            machine_id,
            monitored_interfaces,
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
            trace.record(
                self.step_count,
                TraceEventKind::CreateMonitor {
                    monitor_name: mdef.name.to_string(),
                    monitor_id: id,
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
        let fields = self.init_fields(machine_id)?;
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

        self.machines.push(MachineInstance {
            id,
            machine_id,
            interface_id,
            fields,
            state: start_state,
            queue: VecDeque::new(),
            stage: MachineStage::PendingEntry { payload },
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
        let mut telemetry = StepTelemetry::default();
        let mut budget = self.config.max_instructions_per_step;
        let mut frames = Vec::new();
        let mut cont = TransitionCont::None;

        self.enter_state(
            ExecOwner::Monitor(mon_idx),
            machine_id,
            start_state,
            Value::Null,
            &mut frames,
            &mut cont,
            &mut telemetry,
        );

        if !frames.is_empty() {
            match self.run_frames(
                ExecOwner::Monitor(mon_idx),
                frames,
                cont,
                &mut telemetry,
                &mut budget,
            )? {
                StepOutcome::Done => {}
                StepOutcome::SuspendReceive { .. }
                | StepOutcome::SuspendChoose { .. }
                | StepOutcome::SuspendYield { .. } => {
                    return Err(VmError::InvalidOperation(
                        "monitor cannot suspend on receive or choose".into(),
                    ));
                }
            }
        }
        Ok(())
    }

    // ---- Enabled-action queries ----

    fn machine_has_null_handler(&self, machine_id: u32) -> bool {
        let has_state_null = self
            .code
            .machines
            .get(machine_id as usize)
            .is_some_and(|mdef| {
                mdef.states.iter().any(|st| {
                    matches!(
                        st.handlers.get(&CODE_EVENT_NULL),
                        Some(StateActionCode::Do { .. } | StateActionCode::Goto { .. })
                    )
                })
            });
        if has_state_null {
            return true;
        }
        // Also detect `receive { case null: ... }` inside any function belonging to `machine_id`.
        self.code.funs.iter().any(|f| {
            f.owner == Some(machine_id)
                && f.instructions.iter().any(|instr| {
                    matches!(
                        instr,
                        Instr::Receive(cases)
                            if cases.iter().any(|c| c.events.contains(&CODE_EVENT_NULL))
                    )
                })
        })
    }

    fn should_yield_after_comm(
        &self,
        actor_idx: usize,
        frames: &[CallFrame],
        cont: &TransitionCont,
    ) -> bool {
        if !self.config.yield_on_comm {
            return false;
        }
        for f in frames {
            if self
                .code
                .funs
                .get(f.func_id as usize)
                .and_then(|cf| cf.can_comm_before_suspend.get(f.pc as usize))
                .copied()
                .unwrap_or(false)
            {
                return true;
            }
        }
        let fun_starts_comm = |fid: FuncId| -> bool {
            self.code.funs.get(fid as usize).is_some_and(|cf| {
                cf.is_foreign || cf.can_comm_before_suspend.first().copied().unwrap_or(false)
            })
        };
        let machine_id = self.machines[actor_idx].machine_id;
        let state_entry_comm = |target: u32| -> bool {
            self.code
                .machines
                .get(machine_id as usize)
                .and_then(|m| m.states.get(target as usize))
                .and_then(|st| st.entry)
                .is_some_and(fun_starts_comm)
        };
        match cont {
            TransitionCont::None | TransitionCont::AfterExitToHalt => false,
            TransitionCont::AfterExit {
                target,
                transition_fn,
                ..
            } => transition_fn.is_some_and(fun_starts_comm) || state_entry_comm(*target),
            TransitionCont::AfterTransitionFn { target, .. } => state_entry_comm(*target),
        }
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

    /// Returns all inbox queue indices eligible for delivery on `actor` under unordered bag
    /// transport semantics (ignoring FIFO arrival order while strictly respecting `defer`
    /// declarations and `receive` case filters).
    ///
    /// - In `MachineStage::Idle`: returns every index whose event is NOT marked `defer` in the
    ///   actor's current state.
    /// - In `MachineStage::WaitingReceive { cases, .. }`: returns every index whose event matches
    ///   one of `cases` or is `halt`.
    /// - In all other stages (or when halted): returns an empty `Vec`.
    pub fn non_deferred_inbox_indices(&self, actor: MachineInstanceId) -> Vec<usize> {
        let Some(actor_idx) = self.actor_index(actor) else {
            return Vec::new();
        };
        let m = &self.machines[actor_idx];
        if m.halted {
            return Vec::new();
        }
        match &m.stage {
            MachineStage::Idle => {
                let state_def = &self.code.machines[m.machine_id as usize].states[m.state as usize];
                m.queue
                    .iter()
                    .enumerate()
                    .filter_map(|(i, qe)| {
                        (!matches!(
                            state_def.handlers.get(&qe.event_id),
                            Some(StateActionCode::Defer)
                        ))
                        .then_some(i)
                    })
                    .collect()
            }
            MachineStage::WaitingReceive { cases, .. } => m
                .queue
                .iter()
                .enumerate()
                .filter_map(|(i, qe)| {
                    let matches_case = cases.iter().any(|c| c.events.contains(&qe.event_id));
                    (matches_case || qe.event_id == CODE_EVENT_HALT).then_some(i)
                })
                .collect(),
            _ => Vec::new(),
        }
    }

    /// Returns `true` if `actor` is live and has an `on null` state handler (when `Idle`) or
    /// `case null` handler (when `WaitingReceive`) that may fire when no inbox message is enabled.
    pub fn has_null_fallback(&self, actor: MachineInstanceId) -> bool {
        let Some(actor_idx) = self.actor_index(actor) else {
            return false;
        };
        let m = &self.machines[actor_idx];
        if m.halted {
            return false;
        }
        match &m.stage {
            MachineStage::Idle => self.has_null_state_handler(m),
            MachineStage::WaitingReceive { cases, .. } => {
                Self::find_null_receive_case(cases).is_some()
            }
            _ => false,
        }
    }

    /// Steps `actor` by delivering the specific non-deferred message at `queue_index` in its
    /// inbox (opt-in `TransportMode::UnorderedBag` delivery hook).
    ///
    /// Strictly respects `defer` rules in `Idle` and case matching / `halt` rules in
    /// `WaitingReceive`. Does not alter default `ReceiverFifo` [`VmStepper::step`] behavior.
    pub fn step_inbox_index(
        &mut self,
        actor: MachineInstanceId,
        queue_index: usize,
    ) -> Result<TransitionMeta, VmError> {
        self.step_count += 1;
        match self.execute_step_with_index(StepAction::RunActor(actor), Some(queue_index)) {
            Ok(meta) => Ok(meta),
            Err(err) => {
                self.record_error_if_tracing(&err);
                Err(err)
            }
        }
    }

    // ---- Execution core ----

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

    #[allow(clippy::too_many_arguments)]
    fn enter_state(
        &mut self,
        owner: ExecOwner,
        machine_id: u32,
        target_state: u32,
        payload: Value,
        frames: &mut Vec<CallFrame>,
        cont: &mut TransitionCont,
        telemetry: &mut StepTelemetry,
    ) {
        self.set_owner_state(owner, target_state);
        *cont = TransitionCont::None;

        if let Some(ref mut cov) = self.coverage {
            cov.record_state(machine_id, target_state);
        }

        if let ExecOwner::Monitor(mon_idx) = owner {
            let mon_id = self.monitors[mon_idx].id;
            telemetry.monitor_transitions.push((mon_id, target_state));
            let mdef = &self.code.machines[machine_id as usize];
            if mdef.kind != MachineKind::Scenario
                && mdef.states[target_state as usize].temperature == Temperature::Cold
                && !telemetry.cold_visited_monitors.contains(&mon_id)
            {
                telemetry.cold_visited_monitors.push(mon_id);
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
        telemetry: &mut StepTelemetry,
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

        self.enter_state(
            owner,
            machine_id,
            target_state,
            payload,
            frames,
            cont,
            telemetry,
        );
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn dispatch_event_in_state(
        &mut self,
        owner: ExecOwner,
        event_id: u32,
        payload: Value,
        from_raise: bool,
        already_exiting: bool,
        frames: &mut Vec<CallFrame>,
        cont: &mut TransitionCont,
        telemetry: &mut StepTelemetry,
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
                already_exiting,
                frames,
                cont,
                telemetry,
            ),
            None => {
                if event_id == CODE_EVENT_HALT
                    && let ExecOwner::Actor(a_idx) = owner
                {
                    let exit_fn =
                        self.code.machines[machine_id as usize].states[cur_state as usize].exit;
                    if !already_exiting {
                        if let Some(xfid) = exit_fn {
                            *cont = TransitionCont::AfterExitToHalt;
                            frames.push(self.make_frame_with_optional_payload(
                                xfid,
                                Value::Null,
                                None,
                            )?);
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
                    self.halt_actor(a_idx);
                    *cont = TransitionCont::None;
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
        self.machines[actor_idx].queue.clear();
        self.machines[actor_idx].stage = MachineStage::Idle;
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
        telemetry: &mut StepTelemetry,
        budget: &mut Option<usize>,
    ) -> Result<(), VmError> {
        let mon_count = self.monitors.len();
        for mon_idx in 0..mon_count {
            let mon_mid = self.monitors[mon_idx].machine_id;
            let observes = self.code.machines[mon_mid as usize]
                .observes
                .contains(&event_id);
            if !observes {
                continue;
            }
            let monitored = match sender_iface {
                Some(iid) => self.monitors[mon_idx].monitored_interfaces.contains(&iid),
                None => true,
            };
            if !monitored {
                continue;
            }

            telemetry.reads_shared_spec = true;
            let prev_state = self.monitors[mon_idx].state;
            let mut frames = Vec::new();
            let mut cont = TransitionCont::None;

            self.dispatch_event_in_state(
                ExecOwner::Monitor(mon_idx),
                event_id,
                payload.clone(),
                false,
                false,
                &mut frames,
                &mut cont,
                telemetry,
            )?;

            if !frames.is_empty() {
                match self.run_frames(
                    ExecOwner::Monitor(mon_idx),
                    frames,
                    cont,
                    telemetry,
                    budget,
                )? {
                    StepOutcome::Done => {}
                    StepOutcome::SuspendReceive { .. }
                    | StepOutcome::SuspendChoose { .. }
                    | StepOutcome::SuspendYield { .. } => {
                        return Err(VmError::InvalidOperation(
                            "monitor cannot suspend on receive or choose".into(),
                        ));
                    }
                }
            }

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

    fn run_frames(
        &mut self,
        owner: ExecOwner,
        mut frames: Vec<CallFrame>,
        mut cont: TransitionCont,
        telemetry: &mut StepTelemetry,
        budget: &mut Option<usize>,
    ) -> Result<StepOutcome, VmError> {
        loop {
            while let Some(frame) = frames.last_mut() {
                if let Some(rem) = budget.as_mut() {
                    if *rem == 0 {
                        return Err(VmError::InvalidOperation(
                            "instruction budget exceeded in single step".into(),
                        ));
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
                            .container_contains_with(&frame.regs[elem as usize], &self.strings)?;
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
                            .index_get_with(&frame.regs[idx as usize], &self.strings)?;
                        frame.regs[dst as usize] = v;
                    }
                    Instr::IndexSet(coll, idx, val) => {
                        let k = frame.regs[idx as usize].clone();
                        let v = frame.regs[val as usize].clone();
                        frame.regs[coll as usize].index_set_with(k, v, &self.strings)?;
                    }
                    Instr::SeqInsert(seq, idx, val) => {
                        let i = frame.regs[idx as usize].as_i64()?;
                        let v = frame.regs[val as usize].clone();
                        frame.regs[seq as usize].seq_insert(i, v)?;
                    }
                    Instr::SetAdd(set, val) => {
                        let v = frame.regs[val as usize].clone();
                        frame.regs[set as usize].set_add_with(v, &self.strings)?;
                    }
                    Instr::MapInsert(map, key, val) => {
                        let k = frame.regs[key as usize].clone();
                        let v = frame.regs[val as usize].clone();
                        frame.regs[map as usize].map_insert_new_with(k, v, &self.strings)?;
                    }
                    Instr::Remove(coll, key) => {
                        let k = frame.regs[key as usize].clone();
                        frame.regs[coll as usize].container_remove_with(&k, &self.strings)?;
                    }
                    Instr::Keys(dst, map) => {
                        let ks = frame.regs[map as usize].map_keys()?;
                        frame.regs[dst as usize] = ks;
                    }
                    Instr::Values(dst, map) => {
                        let vs = frame.regs[map as usize].map_values()?;
                        frame.regs[dst as usize] = vs;
                    }
                    Instr::Sizeof(dst, coll) => {
                        let len = frame.regs[coll as usize].container_len()?;
                        frame.regs[dst as usize] = Value::Int(len as i64);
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
                        let args = frame.regs[start..end].to_vec();
                        let callee = self.code.funs.get(callee_id as usize).ok_or_else(|| {
                            VmError::InvalidOperation(format!("invalid callee func_id {callee_id}"))
                        })?;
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
                    Instr::Return(opt_reg) => {
                        let ret_val = opt_reg
                            .map(|r| frame.regs[r as usize].clone())
                            .unwrap_or(Value::Null);
                        let popped = frames.pop().unwrap();
                        if let Some(caller) = frames.last_mut()
                            && let Some(dst) = popped.return_dst
                        {
                            caller.regs[dst as usize] = ret_val;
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
                        telemetry.created.push(child_id);
                        frames.last_mut().unwrap().regs[dst as usize] = Value::Machine(child_id);
                        if self.should_yield_after_comm(actor_idx, &frames, &cont) {
                            return Ok(StepOutcome::SuspendYield { frames, cont });
                        }
                    }
                    Instr::Send(target_reg, ev_reg, opt_payload) => {
                        let ExecOwner::Actor(actor_idx) = owner else {
                            return Err(VmError::InvalidOperation(
                                "monitor cannot send events".into(),
                            ));
                        };
                        let sender_id = self.machines[actor_idx].id;
                        let sender_iface = self.machines[actor_idx].interface_id;
                        let target_val = frame.regs[target_reg as usize].clone();
                        let ev_val = frame.regs[ev_reg as usize].clone();
                        let raw_payload = opt_payload.map(|r| frame.regs[r as usize].clone());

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

                        let payload = self.resolve_event_payload(ev_id, raw_payload)?;

                        let target_idx = self.actor_index(target_id).ok_or_else(|| {
                            VmError::InvalidOperation(format!(
                                "invalid target machine id {}",
                                target_id.0
                            ))
                        })?;

                        if ev_id != CODE_EVENT_HALT && !self.machines[target_idx].halted {
                            let target_mid = self.machines[target_idx].machine_id;
                            if !self.code.machines[target_mid as usize]
                                .receives
                                .contains(&ev_id)
                            {
                                return Err(VmError::InvalidOperation(format!(
                                    "machine '{}' cannot receive event '{}'",
                                    self.code.machines[target_mid as usize].name,
                                    self.code.event_name(ev_id),
                                )));
                            }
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
                        self.notify_monitors(sender_iface, ev_id, &payload, telemetry, budget)?;

                        telemetry.sends.push(SendTarget {
                            receiver: target_id,
                            event_id: ev_id,
                        });

                        // In P, sending to a halted machine is a silent no-op (NOT an error).
                        let mut yield_for_null_target = false;
                        if !self.machines[target_idx].halted {
                            if let Some(limit) = self.config.max_queue_size
                                && self.machines[target_idx].queue.len() >= limit
                            {
                                return Err(VmError::QueueOverflow { machine: target_id });
                            }
                            self.machines[target_idx].queue.push_back(QueuedEvent {
                                event_id: ev_id,
                                payload,
                                sender: Some(sender_id),
                            });
                            self.mark_machine_dirty(target_idx);
                            if target_idx != actor_idx
                                && self
                                    .machine_has_null_handler(self.machines[target_idx].machine_id)
                            {
                                yield_for_null_target = true;
                            }
                        }
                        if self.config.yield_on_comm
                            && (yield_for_null_target
                                || self.should_yield_after_comm(actor_idx, &frames, &cont))
                        {
                            return Ok(StepOutcome::SuspendYield { frames, cont });
                        }
                    }
                    Instr::Announce(ev_reg, opt_payload) => {
                        let ExecOwner::Actor(actor_idx) = owner else {
                            return Err(VmError::InvalidOperation(
                                "monitor cannot execute 'announce'".into(),
                            ));
                        };
                        let ev_val = frame.regs[ev_reg as usize].clone();
                        let raw_payload = opt_payload.map(|r| frame.regs[r as usize].clone());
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

                        let payload = self.resolve_event_payload(ev_id, raw_payload)?;
                        let sender_iface = self.machines[actor_idx].interface_id;
                        let sender_id = self.machines[actor_idx].id;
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

                        telemetry.reads_shared_spec = true;
                        self.notify_monitors(sender_iface, ev_id, &payload, telemetry, budget)?;
                        if self.should_yield_after_comm(actor_idx, &frames, &cont) {
                            return Ok(StepOutcome::SuspendYield { frames, cont });
                        }
                    }
                    Instr::Raise(ev_reg, opt_payload) => {
                        let ev_val = frame.regs[ev_reg as usize].clone();
                        let raw_payload = opt_payload.map(|r| frame.regs[r as usize].clone());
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

                        let payload = self.resolve_event_payload(ev_id, raw_payload)?;

                        if !matches!(cont, TransitionCont::None) {
                            if ev_id == CODE_EVENT_HALT
                                && let ExecOwner::Actor(a_idx) = owner
                            {
                                self.halt_actor(a_idx);
                                return Ok(StepOutcome::Done);
                            }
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
                            telemetry,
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
                            telemetry,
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
                                    // In P runtime semantics (`chooseExpr1`), `choose(0)` evaluates to `0`.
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
                                    ChooseDomain::Int(bound)
                                }
                                Value::Seq(rc) => {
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
                                Value::Set(rc) => {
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
                                    let mut vals = rc.as_ref().clone();
                                    vals.sort_by(|a, b| cmp_values_canonical(a, b, &self.strings));
                                    ChooseDomain::Values(vals)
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
                                    let mut keys: Vec<Value> =
                                        rc.iter().map(|(k, _)| k.clone()).collect();
                                    keys.sort_by(|a, b| cmp_values_canonical(a, b, &self.strings));
                                    ChooseDomain::Values(keys)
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
                    if let Some(tfid) = transition_fn {
                        cont = TransitionCont::AfterTransitionFn {
                            target,
                            payload: payload.clone(),
                        };
                        frames.push(self.make_frame_with_optional_payload(tfid, payload, None)?);
                    } else {
                        self.enter_state(
                            owner,
                            machine_id,
                            target,
                            payload,
                            &mut frames,
                            &mut cont,
                            telemetry,
                        );
                    }
                }
                TransitionCont::AfterTransitionFn { target, payload } => {
                    let machine_id = self.owner_machine_id(owner);
                    self.enter_state(
                        owner,
                        machine_id,
                        target,
                        payload,
                        &mut frames,
                        &mut cont,
                        telemetry,
                    );
                }
                TransitionCont::AfterExitToHalt => {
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
                    if let ExecOwner::Actor(a_idx) = owner {
                        self.halt_actor(a_idx);
                    }
                    return Ok(StepOutcome::Done);
                }
            }
        }
    }

    fn value_matches_type(&self, val: &Value, ty: &PType) -> bool {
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
        let inst = &self.machines[idx];
        let actual = &self.code.machines[inst.machine_id as usize].receives;
        required.is_subset(actual)
    }

    fn coerce_value(&self, val: Value, target_ty: &PType) -> Result<Value, VmError> {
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
            trace.record(
                self.step_count,
                TraceEventKind::Error { error: err.clone() },
                None,
            );
        }
    }

    fn execute_step(&mut self, action: StepAction) -> Result<TransitionMeta, VmError> {
        self.execute_step_with_index(action, None)
    }

    fn execute_step_with_index(
        &mut self,
        action: StepAction,
        explicit_inbox_index: Option<usize>,
    ) -> Result<TransitionMeta, VmError> {
        let mut telemetry = StepTelemetry::default();
        let mut budget = self.config.max_instructions_per_step;

        let (actor, actor_idx, kind, frames, cont) = match action {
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
            StepAction::RunActor(actor) => {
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
                self.mark_machine_dirty(actor_idx);
                let stage =
                    std::mem::replace(&mut self.machines[actor_idx].stage, MachineStage::Idle);
                match stage {
                    MachineStage::PendingEntry { payload } => {
                        if explicit_inbox_index.is_some() {
                            self.machines[actor_idx].stage = MachineStage::PendingEntry { payload };
                            return Err(VmError::InvalidOperation(format!(
                                "actor {} is in PendingEntry and cannot deliver an inbox index",
                                actor.0
                            )));
                        }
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
                            &mut telemetry,
                        );
                        (actor, actor_idx, ActionKind::Control, frames, cont)
                    }
                    MachineStage::Idle => {
                        let resolved_idx = if let Some(q_idx) = explicit_inbox_index {
                            let m = &self.machines[actor_idx];
                            let Some(qe) = m.queue.get(q_idx) else {
                                return Err(VmError::InvalidOperation(format!(
                                    "inbox index {q_idx} out of bounds for actor {} (queue len {})",
                                    actor.0,
                                    m.queue.len()
                                )));
                            };
                            let state_def =
                                &self.code.machines[m.machine_id as usize].states[m.state as usize];
                            if matches!(
                                state_def.handlers.get(&qe.event_id),
                                Some(StateActionCode::Defer)
                            ) {
                                return Err(VmError::InvalidOperation(format!(
                                    "inbox index {q_idx} on actor {} is deferred in state '{}'",
                                    actor.0, state_def.name
                                )));
                            }
                            Some(q_idx)
                        } else {
                            self.find_next_dequeue_index(&self.machines[actor_idx])
                        };

                        if let Some(q_idx) = resolved_idx {
                            let qe = self.machines[actor_idx].queue.remove(q_idx).unwrap();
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
                            self.dispatch_event_in_state(
                                ExecOwner::Actor(actor_idx),
                                qe.event_id,
                                qe.payload,
                                false,
                                false,
                                &mut frames,
                                &mut cont,
                                &mut telemetry,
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
                            self.dispatch_event_in_state(
                                ExecOwner::Actor(actor_idx),
                                CODE_EVENT_NULL,
                                Value::Null,
                                false,
                                false,
                                &mut frames,
                                &mut cont,
                                &mut telemetry,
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
                        let resolved_match = if let Some(q_idx) = explicit_inbox_index {
                            let Some(qe) = self.machines[actor_idx].queue.get(q_idx) else {
                                self.machines[actor_idx].stage = MachineStage::WaitingReceive {
                                    frames,
                                    cont,
                                    cases,
                                };
                                return Err(VmError::InvalidOperation(format!(
                                    "inbox index {q_idx} out of bounds for actor {} in receive",
                                    actor.0
                                )));
                            };
                            let matched_case = cases
                                .iter()
                                .position(|case| case.events.contains(&qe.event_id));
                            if let Some(c_idx) = matched_case {
                                Some((q_idx, Some(c_idx)))
                            } else if qe.event_id == CODE_EVENT_HALT {
                                Some((q_idx, None))
                            } else {
                                self.machines[actor_idx].stage = MachineStage::WaitingReceive {
                                    frames,
                                    cont,
                                    cases,
                                };
                                return Err(VmError::InvalidOperation(format!(
                                    "inbox index {q_idx} on actor {} does not match any receive case",
                                    actor.0
                                )));
                            }
                        } else {
                            Self::find_receive_match_or_halt(
                                &self.machines[actor_idx].queue,
                                &cases,
                            )
                        };

                        if let Some((q_idx, opt_c_idx)) = resolved_match {
                            let qe = self.machines[actor_idx].queue.remove(q_idx).unwrap();
                            match opt_c_idx {
                                None => {
                                    // Incoming `halt` event ahead of any matching `receive` case:
                                    // honor the enclosing state's `halt` handler (`on halt do`,
                                    // `on halt goto`, `ignore halt`, or unhandled -> `exit` then halt).
                                    let mid = self.machines[actor_idx].machine_id;
                                    let cur_state = self.machines[actor_idx].state;
                                    let halt_action = self.code.machines[mid as usize].states
                                        [cur_state as usize]
                                        .handlers
                                        .get(&CODE_EVENT_HALT)
                                        .cloned();

                                    if let Some(ref mut trace) = self.trace {
                                        let mdef = &self.code.machines[mid as usize];
                                        let payload_str =
                                            qe.payload.format_display(&self.strings, &self.code);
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
                                                payload: payload_str,
                                            },
                                            None,
                                        );
                                    }

                                    if matches!(halt_action, Some(StateActionCode::Ignore)) {
                                        if let Some(ref mut cov) = self.coverage {
                                            cov.record_handler(mid, cur_state, CODE_EVENT_HALT);
                                        }
                                        self.machines[actor_idx].stage =
                                            MachineStage::WaitingReceive {
                                                frames,
                                                cont,
                                                cases,
                                            };
                                        (
                                            actor,
                                            actor_idx,
                                            ActionKind::Deliver {
                                                sender: qe.sender,
                                                receiver: actor,
                                                event_id: qe.event_id,
                                            },
                                            Vec::new(),
                                            TransitionCont::None,
                                        )
                                    } else {
                                        let already_exiting = matches!(
                                            cont,
                                            TransitionCont::AfterExit { .. }
                                                | TransitionCont::AfterExitToHalt
                                        );
                                        frames.clear();
                                        let mut next_cont = TransitionCont::None;
                                        self.dispatch_event_in_state(
                                            ExecOwner::Actor(actor_idx),
                                            CODE_EVENT_HALT,
                                            qe.payload,
                                            false,
                                            already_exiting,
                                            &mut frames,
                                            &mut next_cont,
                                            &mut telemetry,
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
                                            next_cont,
                                        )
                                    }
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
                }
            }
        };

        if !frames.is_empty() || !matches!(cont, TransitionCont::None) {
            match self.run_frames(
                ExecOwner::Actor(actor_idx),
                frames,
                cont,
                &mut telemetry,
                &mut budget,
            )? {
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
            }
            self.mark_machine_dirty(actor_idx);
        }

        Ok(TransitionMeta {
            actor,
            kind,
            sends: telemetry.sends,
            created: telemetry.created,
            reads_shared_spec: telemetry.reads_shared_spec,
            cold_visited_monitors: telemetry.cold_visited_monitors,
            monitor_transitions: telemetry.monitor_transitions,
        })
    }
}

impl VmStepper for Runtime {
    fn enabled_actions(&self) -> Vec<StepAction> {
        let mut actions = Vec::new();
        for m in &self.machines {
            if m.halted {
                continue;
            }
            match &m.stage {
                MachineStage::PendingEntry { .. } | MachineStage::Yielded { .. } => {
                    actions.push(StepAction::RunActor(m.id));
                }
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

fn compare_ordered(
    lhs: &Value,
    rhs: &Value,
    strings: &StringInterner,
) -> Result<Option<Ordering>, VmError> {
    match (lhs, rhs) {
        (Value::Int(a), Value::Int(b)) => Ok(Some(a.cmp(b))),
        (Value::Float(a), Value::Float(b)) => {
            Ok(f64::from_bits(*a).partial_cmp(&f64::from_bits(*b)))
        }
        (Value::Str(a), Value::Str(b)) => Ok(Some(strings.get(*a).cmp(strings.get(*b)))),
        (a, b) => Err(VmError::InvalidOperation(format!(
            "invalid ordered comparison between tag {} and tag {}",
            a.tag(),
            b.tag()
        ))),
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
fn format_p_string(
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
