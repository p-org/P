#![forbid(unsafe_code)]
//! Lockstep differential conformance harness between Rust `p-vm` and live Lean 4 `PLean`
//! (`NetSem.fifo`).
//!
//! Compiles shared verifiable-subset P protocols through the real Rust frontend
//! (`p-syntax` -> `p-sema` -> `p-ir`) into BOTH:
//! 1. `p-vm::compile::compile_program` -> live Rust `p_vm::runtime::Runtime`
//! 2. `p-plean-emit::emit_protocol_lean` -> `pmodule <M> ... end <M>`
//!
//! Executes concrete deterministic schedules in `p-vm`, records every actor's state, concrete
//! fields (`Int`, `Bool`, `MachineRef`, `PSet`, `PMap`), halted flag, exact FIFO inbox queue,
//! and error status after every step `t = 0..K`, and generates a Lean 4 verification module
//! (`ConformanceCheck.lean`) that executes the exact same steps through `PLean.step` under
//! `PLean.NetSem.fifo` and proves 100% step-by-step state equality in Lean 4.

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use p_backend_plean::{
    DEFAULT_TSTACK_KB, LEAN_TOOLCHAIN, LakeLibSpec, build_plean_path, discover_plean_root,
    plean_required_in_env, render_lakefile, resolve_lake_binary,
};
use p_ir::p_sema::ty::PType;
use p_ir::{CoreProgram, LowerOptions};
use p_plean_emit::{EmitOptions, EmittedLean, emit_protocol_lean};
use p_span::SourceMap;
use p_vm::VmStepper;
use p_vm::code::{Code, StateActionCode};
use p_vm::compile::compile_program;
use p_vm::foreign::ForeignRegistry;
use p_vm::meta::{MachineInstanceId, StepAction, VmError};
use p_vm::runtime::{ChooseDomain, MachineStage, Runtime};
use p_vm::value::Value;

// ============================================================================
// Shared P test protocols
// ============================================================================

/// Protocol 1: 3-machine lockstep protocol exercising `new`, typed `entry`, `send`,
/// `goto`, `ignore`, `defer` (skipped while deferred, delivered after transition),
/// `receive` (suspend + resume), `set[int]`, `map[int, int]`, arithmetic, and `raise halt`.
const PROTO_LOCKSTEP_P: &str = r#"
event eReady : Worker;
event eLedgerReady : Ledger;
event eTask : int;
event eCommit : int;
event eAck : int;
event eNoise : int;
event eDeferred : int;
event eStop;

machine Main {
  var worker : Worker;
  var ledger : Ledger;
  var readyCount : int;
  var sum : int;
  var ackCount : int;
  var done : bool;
  var seen : set[int];
  var scores : map[int, int];

  start state Boot {
    entry {
      readyCount = 0;
      sum = 0;
      ackCount = 0;
      done = false;
      new Worker(this);
      new Ledger(this);
      goto WaitReady;
    }
  }

  state WaitReady {
    on eReady do (w : Worker) {
      worker = w;
      readyCount = readyCount + 1;
      if (readyCount == 2) {
        goto Active;
      }
    }

    on eLedgerReady do (l : Ledger) {
      ledger = l;
      readyCount = readyCount + 1;
      if (readyCount == 2) {
        goto Active;
      }
    }
  }

  state Active {
    entry {
      seen += (10);
      seen += (20);
      seen += (30);
      scores[10] = 100;
      scores[20] = 200;
      scores[30] = 300;
      send worker, eNoise, 999;
      send worker, eDeferred, 7;
      send worker, eTask, 10;
      send worker, eTask, 20;
      send worker, eTask, 30;
      receive {
        case eAck: (v : int) {
          sum = sum + v;
          ackCount = ackCount + 1;
          seen -= (10);
          scores -= (10);
        }
      }
      send ledger, eCommit, sum;
      goto Closing;
    }
  }

  state Closing {
    on eAck do (v : int) {
      sum = sum + v;
      ackCount = ackCount + 1;
      if (ackCount == 3) {
        seen -= (20);
        scores -= (20);
        send ledger, eCommit, sum;
      }
      if (ackCount == 5) {
        done = true;
        send worker, eStop;
        send ledger, eStop;
        raise halt;
      }
    }

    ignore eNoise;
  }
}

machine Worker {
  var master : Main;
  var processed : int;
  var deferredVal : int;
  var tags : set[int];

  start state Init {
    entry (m : Main) {
      master = m;
      processed = 0;
      deferredVal = 0;
      send master, eReady, this;
      goto Busy;
    }
  }

  state Busy {
    defer eDeferred;
    ignore eNoise;

    on eTask do (x : int) {
      processed = processed + 1;
      tags += (x);
      send master, eAck, x + 5;
      if (processed == 3) {
        goto Drain;
      }
    }
  }

  state Drain {
    on eDeferred do (d : int) {
      deferredVal = d;
    }

    on eStop do {
      raise halt;
    }
  }
}

machine Ledger {
  var master : Main;
  var entries : map[int, int];
  var commits : int;
  var total : int;

  start state Start {
    entry (m : Main) {
      master = m;
      commits = 0;
      total = 0;
      send master, eLedgerReady, this;
      goto Open;
    }
  }

  state Open {
    on eCommit do (amt : int) {
      commits = commits + 1;
      entries[commits] = amt;
      total = total + amt;
      send master, eAck, total;
    }

    on eStop do {
      raise halt;
    }
  }
}

test tcLockstep [main=Main]: { Main, Worker, Ledger };
"#;

/// Protocol 2: Strict FIFO message ordering (`eA(1)` then `eB(2)` then `eA(3)`).
const PROTO_FIFO_P: &str = r#"
event eReg : Receiver;
event eA : int;
event eB : int;

machine Main {
  var rx : Receiver;
  var sentBatch : bool;

  start state Start {
    entry {
      sentBatch = false;
      new Receiver(this);
      goto WaitReg;
    }
  }

  state WaitReg {
    on eReg do (r : Receiver) {
      rx = r;
      sentBatch = true;
      send rx, eA, 1;
      send rx, eB, 2;
      send rx, eA, 3;
      goto Done;
    }
  }

  state Done {
    ignore eReg;
  }
}

machine Receiver {
  var sender : Main;
  var orderCode : int;
  var countA : int;
  var countB : int;

  start state Init {
    entry (m : Main) {
      sender = m;
      orderCode = 0;
      countA = 0;
      countB = 0;
      send sender, eReg, this;
      goto Listening;
    }
  }

  state Listening {
    on eA do (v : int) {
      countA = countA + 1;
      orderCode = orderCode * 10 + v;
    }

    on eB do (v : int) {
      countB = countB + 1;
      orderCode = orderCode * 10 + v;
    }
  }
}

test tcFifo [main=Main]: { Main, Receiver };
"#;

/// Protocol 3: `choose(n)` `[0, n-1]` exclusive vs `PLean` `[0, n]` inclusive boundary,
/// boolean `choose()`, and `choose(0)` error parity.
const PROTO_CHOOSE_P: &str = r#"
event ePick;
event ePickZero;
event eFlip;

machine Main {
  var picked : int;
  var flipped : bool;
  var stepCount : int;

  start state Init {
    entry {
      picked = -1;
      flipped = false;
      stepCount = 0;
      goto Ready;
    }
  }

  state Ready {
    on ePick do {
      picked = choose(3);
      stepCount = stepCount + 1;
    }

    on ePickZero do {
      picked = choose(0);
      stepCount = stepCount + 1;
    }

    on eFlip do {
      flipped = choose();
      stepCount = stepCount + 1;
    }
  }
}

test tcChoose [main=Main]: { Main };
"#;

/// Protocol 3b (executable driver for `choose(n)` `[0, n-1]` exclusive vs `PLean` `[0, n]`
/// inclusive boundary, boolean `choose()`, and negative-bound `choose(-1)` error parity).
///
/// Note: passes `Int`-typed local variables (`n3`, `n1`, `nNeg`) to `choose(...)` so Lean 4
/// resolves `PChoose Int Int` on `choose (n3 - 1)` (unannotated numeric literals like `3 - 1`
/// default to `Nat` in Lean 4 without `: Int`).
const PROTO_CHOOSE_DRIVER_P: &str = r#"
event eGoPick;
event eGoPickOne;
event eGoFlip;
event eGoNeg;

machine Main {
  var picked : int;
  var pickedOne : int;
  var flipped : bool;
  var calls : int;

  start state Boot {
    entry {
      picked = -1;
      pickedOne = -1;
      flipped = false;
      calls = 0;
      send this, eGoPick;
      send this, eGoPickOne;
      send this, eGoFlip;
      send this, eGoNeg;
      goto Ready;
    }
  }

  state Ready {
    on eGoPick do {
      var n3 : int;
      n3 = 3;
      picked = choose(n3);
      calls = calls + 1;
    }

    on eGoPickOne do {
      var n1 : int;
      n1 = 1;
      pickedOne = choose(n1);
      calls = calls + 1;
    }

    on eGoFlip do {
      flipped = choose();
      calls = calls + 1;
    }

    on eGoNeg do {
      var nNeg : int;
      nNeg = -1;
      picked = choose(nNeg);
      calls = calls + 1;
    }
  }
}

test tcChooseDriver [main=Main]: { Main };
"#;

/// Protocol 4: Failing `assert (x < 0)` when `x = 1`, and unhandled event `eUnexpected`.
const PROTO_ERRORS_P: &str = r#"
event eCheckAssert;
event eUnexpected;

machine Main {
  var x : int;
  var mode : int;

  start state Boot {
    entry {
      var nModes : int;
      x = 1;
      nModes = 2;
      mode = choose(nModes);
      if (mode == 0) {
        send this, eCheckAssert;
      } else {
        send this, eUnexpected;
      }
      goto Active;
    }
  }

  state Active {
    on eCheckAssert do {
      assert x < 0;
    }
  }
}

test tcErrors [main=Main]: { Main };
"#;

// ============================================================================
// Shared Rust compilation helpers
// ============================================================================

struct CompiledProtocol {
    module_name: String,
    code: Arc<Code>,
    emitted: EmittedLean,
}

fn compile_shared_protocol(module_name: &str, p_src: &str) -> CompiledProtocol {
    let mut sm = SourceMap::new();
    let filename = format!("{module_name}.p");
    let fid = sm.add_file(filename.clone(), p_src.to_string());
    let parsed = p_syntax::parse(fid, p_src);
    assert!(
        parsed.errors.is_empty(),
        "parse errors in {filename}: {:?}",
        parsed.errors
    );
    let (prog, sdiag) = p_sema::analyze(&sm, &[parsed.file], true);
    assert!(
        !sdiag.has_errors(),
        "sema errors in {filename}: {:?}",
        sdiag
            .diagnostics
            .iter()
            .map(|d| d.render_short(&sm))
            .collect::<Vec<_>>()
    );
    let (core, irdiag): (CoreProgram, _) = p_ir::lower(
        &prog,
        &LowerOptions {
            inline_machine_helpers: true,
            continue_on_error: true,
        },
    );
    assert!(
        !irdiag.has_errors(),
        "ir errors in {filename}: {:?}",
        irdiag.diagnostics
    );

    let code = compile_program(&core)
        .unwrap_or_else(|e| panic!("p-vm compile_program failed for {module_name}: {e:?}"));

    let emitted = emit_protocol_lean(
        &sm,
        &core,
        &EmitOptions {
            module_name: module_name.to_string(),
            emit_span_markers: false,
            auto_machine_kind_invariants: false,
        },
    );
    assert!(
        !emitted
            .diagnostics
            .iter()
            .any(|d| d.severity == p_diag::Severity::Error),
        "p-plean-emit errors for {module_name}: {:?}",
        emitted.diagnostics
    );

    CompiledProtocol {
        module_name: emitted.module_name.clone(),
        code,
        emitted,
    }
}

// ============================================================================
// Typed VM state snapshots & lockstep trace recorder
// ============================================================================

#[derive(Clone, Debug, PartialEq, Eq)]
enum FieldVal {
    Int(i64),
    Bool(bool),
    MachineRef(u32),
    SetInt(Vec<i64>),
    MapIntInt(Vec<(i64, i64)>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum EventPayloadVal {
    Unit,
    Int(i64),
    Bool(bool),
    MachineRef(u32),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct EventSnapshot {
    event_name: String,
    payload: EventPayloadVal,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct MachineSnapshot {
    plean_ref: u32,
    machine_name: String,
    state_name: String,
    halted: bool,
    fields: Vec<(String, FieldVal)>,
    inbox: Vec<EventSnapshot>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ExpectedError {
    None,
    AssertFail,
    BadChoose,
    Unhandled,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct WorldSnapshot {
    next_ref: u32,
    error: ExpectedError,
    machines: Vec<MachineSnapshot>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum StepKind {
    Control,
    Deliver { expected_event: EventSnapshot },
}

#[derive(Clone, Debug)]
struct RecordedStep {
    actor_ref: u32,
    kind: StepKind,
    coins: Vec<u32>,
    post: WorldSnapshot,
}

#[derive(Clone, Debug)]
struct RecordedTrace {
    name: String,
    init: WorldSnapshot,
    steps: Vec<RecordedStep>,
}

fn value_to_field_val(val: &Value, ty: &PType) -> FieldVal {
    match ty {
        PType::Int => FieldVal::Int(val.as_i64().expect("int field")),
        PType::Bool => FieldVal::Bool(val.as_bool().expect("bool field")),
        PType::Machine | PType::NamedMachine(_) | PType::Interface(_) => match val {
            Value::Null => FieldVal::MachineRef(0),
            Value::Machine(id) => FieldVal::MachineRef(id.0 + 1),
            other => panic!("unexpected machine ref value: {other:?}"),
        },
        PType::Set(inner) if matches!(inner.as_ref(), PType::Int) => {
            let Value::Set(rc) = val else {
                panic!("expected Set value, got {val:?}");
            };
            let elems = rc.iter().map(|v| v.as_i64().expect("int elem")).collect();
            FieldVal::SetInt(elems)
        }
        PType::Map(k, v)
            if matches!(k.as_ref(), PType::Int) && matches!(v.as_ref(), PType::Int) =>
        {
            let Value::Map(rc) = val else {
                panic!("expected Map value, got {val:?}");
            };
            let pairs = rc
                .iter()
                .map(|(kv, vv)| (kv.as_i64().expect("int key"), vv.as_i64().expect("int val")))
                .collect();
            FieldVal::MapIntInt(pairs)
        }
        other => panic!("unsupported field type in conformance snapshot: {other:?}"),
    }
}

fn value_to_event_payload(val: &Value, ty: &PType) -> EventPayloadVal {
    match ty {
        PType::Null => EventPayloadVal::Unit,
        PType::Int => EventPayloadVal::Int(val.as_i64().expect("int payload")),
        PType::Bool => EventPayloadVal::Bool(val.as_bool().expect("bool payload")),
        PType::Machine | PType::NamedMachine(_) | PType::Interface(_) => match val {
            Value::Null => EventPayloadVal::MachineRef(0),
            Value::Machine(id) => EventPayloadVal::MachineRef(id.0 + 1),
            other => panic!("unexpected machine ref payload: {other:?}"),
        },
        other => panic!("unsupported event payload type in conformance snapshot: {other:?}"),
    }
}

fn snapshot_runtime(rt: &Runtime, error: ExpectedError) -> WorldSnapshot {
    let code = rt.code();
    let mut machines = Vec::with_capacity(rt.machines().len());
    for m in rt.machines() {
        let mdef = &code.machines[m.machine_id as usize];
        let sdef = &mdef.states[m.state as usize];
        let mut fields = Vec::with_capacity(mdef.fields.len());
        for (slot, fdef) in mdef.fields.iter().enumerate() {
            let fty = &code.types[fdef.ty as usize];
            fields.push((
                fdef.name.to_string(),
                value_to_field_val(&m.fields[slot], fty),
            ));
        }
        let mut inbox = Vec::with_capacity(m.queue.len());
        for qe in &m.queue {
            let edef = &code.events[qe.event_id as usize];
            let pty = &code.types[edef.payload_ty as usize];
            inbox.push(EventSnapshot {
                event_name: edef.name.to_string(),
                payload: value_to_event_payload(&qe.payload, pty),
            });
        }
        machines.push(MachineSnapshot {
            plean_ref: m.id.0 + 1,
            machine_name: mdef.name.to_string(),
            state_name: sdef.name.to_string(),
            halted: m.halted,
            fields,
            inbox,
        });
    }
    WorldSnapshot {
        next_ref: (rt.machines().len() as u32) + 1,
        error,
        machines,
    }
}

/// Peeks the exact `StepKind` (Control vs Deliver with expected FIFO event + payload)
/// that `rt.step(StepAction::RunActor(actor))` will execute next.
fn peek_next_step_kind(rt: &Runtime, actor: MachineInstanceId) -> StepKind {
    let code = rt.code();
    let m = rt
        .machines()
        .iter()
        .find(|m| m.id == actor)
        .expect("actor exists");
    match &m.stage {
        MachineStage::PendingEntry { .. } => StepKind::Control,
        MachineStage::Idle => {
            let sdef = &code.machines[m.machine_id as usize].states[m.state as usize];
            let qe = m
                .queue
                .iter()
                .find(|qe| {
                    !matches!(
                        sdef.handlers.get(&qe.event_id),
                        Some(StateActionCode::Defer)
                    )
                })
                .expect("idle actor has non-deferred event");
            let edef = &code.events[qe.event_id as usize];
            let pty = &code.types[edef.payload_ty as usize];
            StepKind::Deliver {
                expected_event: EventSnapshot {
                    event_name: edef.name.to_string(),
                    payload: value_to_event_payload(&qe.payload, pty),
                },
            }
        }
        MachineStage::WaitingReceive { cases, .. } => {
            let qe = m
                .queue
                .iter()
                .find(|qe| cases.iter().any(|c| c.events.contains(&qe.event_id)))
                .expect("waiting receive actor has matching event");
            let edef = &code.events[qe.event_id as usize];
            let pty = &code.types[edef.payload_ty as usize];
            StepKind::Deliver {
                expected_event: EventSnapshot {
                    event_name: edef.name.to_string(),
                    payload: value_to_event_payload(&qe.payload, pty),
                },
            }
        }
        other => panic!("unexpected stage when peeking RunActor step: {other:?}"),
    }
}

/// Executes one lockstep macro-step on `actor` in `rt`, resolving any inline `WaitingChoose`
/// decisions using `choose_picks` and translating them into `PLean` `coins`.
///
/// `PLean` runs a handler in one step. `p-vm` can switch machines before a visible operation, so
/// this continues `actor` through those pauses to follow the same schedule.
fn execute_macro_step(
    rt: &mut Runtime,
    actor: MachineInstanceId,
    choose_picks: &mut impl Iterator<Item = usize>,
) -> RecordedStep {
    let kind = peek_next_step_kind(rt, actor);
    let mut coins: Vec<u32> = Vec::new();

    let mut step_result = rt.step(StepAction::RunActor(actor));
    while step_result.is_ok() {
        let m = rt
            .machines()
            .iter()
            .find(|m| m.id == actor)
            .expect("actor exists");
        match &m.stage {
            MachineStage::WaitingChoose { choices, .. } => {
                let pick = choose_picks
                    .next()
                    .expect("choose_picks iterator exhausted");
                assert!(
                    pick < choices.len(),
                    "pick {pick} out of bounds for domain size {}",
                    choices.len()
                );
                // Map p-vm choice index -> PLean `H.coin` value:
                // - Int(n): p-vm uses `choice` directly; PLean `chooseInt (n - 1)` computes `coin % n`.
                // - Bool:   p-vm uses `0 => false, 1 => true`; PLean `H.flip` computes `coin % 2 == 0`
                //           (`0 => true, 1 => false`).
                let coin_val = match choices {
                    ChooseDomain::Int(_) => pick as u32,
                    ChooseDomain::Bool => {
                        if pick != 0 {
                            0
                        } else {
                            1
                        }
                    }
                    ChooseDomain::Values(_) => pick as u32,
                };
                coins.push(coin_val);
                step_result = rt.step(StepAction::Choose {
                    actor,
                    choice: pick,
                });
            }
            _ if rt.is_mid_handler(actor) => {
                step_result = rt.step(StepAction::RunActor(actor));
            }
            _ => break,
        }
    }

    let expected_err = match step_result {
        Ok(_) => ExpectedError::None,
        Err(VmError::AssertionFailed { .. }) => ExpectedError::AssertFail,
        Err(VmError::UnhandledEvent { .. }) => ExpectedError::Unhandled,
        Err(VmError::InvalidOperation(ref msg)) if msg.contains("choose") => {
            // `choose(n < 0)` lowers in `p-plean-emit` to `choose (if n = 0 then 0 else n - 1)`,
            // which passes a negative upper bound to `PLean.chooseInt` and throws `.badChoose`.
            ExpectedError::BadChoose
        }
        Err(other) => panic!("unexpected VM error during conformance trace: {other:?}"),
    };

    RecordedStep {
        actor_ref: actor.0 + 1,
        kind,
        coins,
        post: snapshot_runtime(rt, expected_err),
    }
}

/// Runs `rt` to quiescence (or first error) using round-robin actor scheduling, recording
/// every step and full world snapshot.
fn record_round_robin_trace(
    name: &str,
    code: Arc<Code>,
    choose_schedule: &[usize],
    max_steps: usize,
) -> RecordedTrace {
    let mut rt = Runtime::new(code, 0, Arc::new(ForeignRegistry::new())).expect("Runtime::new");
    let init = snapshot_runtime(&rt, ExpectedError::None);
    let mut steps = Vec::new();
    let mut picks = choose_schedule.iter().copied();
    let mut cursor: usize = 0;

    while steps.len() < max_steps {
        let enabled = rt.enabled_actions();
        if enabled.is_empty() {
            break;
        }
        let actor_ids: Vec<MachineInstanceId> = enabled
            .iter()
            .filter_map(|a| match a {
                StepAction::RunActor(id) => Some(*id),
                StepAction::Choose { .. } => None,
            })
            .collect();
        if actor_ids.is_empty() {
            break;
        }
        let chosen_actor = actor_ids[cursor % actor_ids.len()];
        cursor = cursor.wrapping_add(1);

        let rec = execute_macro_step(&mut rt, chosen_actor, &mut picks);
        let errored = rec.post.error != ExpectedError::None;
        steps.push(rec);
        if errored {
            break;
        }
    }

    RecordedTrace {
        name: name.to_string(),
        init,
        steps,
    }
}

// ============================================================================
// Lean 4 ConformanceCheck.lean generator
// ============================================================================

fn render_lean_int(n: i64) -> String {
    format!("({n} : Int)")
}

fn render_lean_event(mod_name: &str, ev: &EventSnapshot) -> String {
    match &ev.payload {
        EventPayloadVal::Unit => format!("{mod_name}.E.{}", ev.event_name),
        EventPayloadVal::Int(n) => {
            format!("({mod_name}.E.{} {})", ev.event_name, render_lean_int(*n))
        }
        EventPayloadVal::Bool(b) => format!("({mod_name}.E.{} {b})", ev.event_name),
        EventPayloadVal::MachineRef(r) => format!("({mod_name}.E.{} ({r} : Nat))", ev.event_name),
    }
}

fn render_lean_pset_int(elems: &[i64]) -> String {
    let mut acc = "(PLean.PSet.empty : PLean.PSet Int)".to_string();
    for &e in elems {
        acc = format!("(PLean.PSet.add {acc} {})", render_lean_int(e));
    }
    acc
}

fn render_lean_pmap_int_int(pairs: &[(i64, i64)]) -> String {
    let mut acc = "(PLean.PMap.empty : PLean.PMap Int Int)".to_string();
    for &(k, v) in pairs {
        acc = format!(
            "(PLean.PMap.put {acc} {} {})",
            render_lean_int(k),
            render_lean_int(v)
        );
    }
    acc
}

fn render_error_check(expr: &str, err: &ExpectedError) -> String {
    match err {
        ExpectedError::None => format!("({expr}).isNone"),
        ExpectedError::AssertFail => {
            format!("(match {expr} with | some (.assertFail _) => true | _ => false)")
        }
        ExpectedError::BadChoose => format!("({expr} == some PLean.PError.badChoose)"),
        ExpectedError::Unhandled => format!("({expr} == some PLean.PError.unhandled)"),
    }
}

fn render_snapshot_checker(mod_name: &str, snap: &WorldSnapshot) -> String {
    let mut conds: Vec<String> = Vec::new();
    conds.push(format!("(w.nextRef == {})", snap.next_ref));
    conds.push(render_error_check("w.error", &snap.error));

    for m in &snap.machines {
        let r = m.plean_ref;
        let state_ctor = format!("{mod_name}.S.{}_{}", m.machine_name, m.state_name);
        conds.push(format!("((w.machines {r}).state == some {state_ctor})"));
        conds.push(format!("((w.machines {r}).halted == {})", m.halted));

        for (fname, fval) in &m.fields {
            let proj = format!("(w.machines {r}).fields.{}_{fname}", m.machine_name);
            let check = match fval {
                FieldVal::Int(n) => format!("({proj} == {})", render_lean_int(*n)),
                FieldVal::Bool(b) => format!("({proj} == {b})"),
                FieldVal::MachineRef(mr) => format!("({proj} == ({mr} : Nat))"),
                FieldVal::SetInt(elems) => {
                    format!("(PLean.PSet.beq {proj} {})", render_lean_pset_int(elems))
                }
                FieldVal::MapIntInt(pairs) => {
                    format!(
                        "(PLean.PMap.beq {proj} {})",
                        render_lean_pmap_int_int(pairs)
                    )
                }
            };
            conds.push(check);
        }

        let inbox_elems: Vec<String> = m
            .inbox
            .iter()
            .map(|ev| render_lean_event(mod_name, ev))
            .collect();
        conds.push(format!("(inboxOf w {r} == [{}])", inbox_elems.join(", ")));
    }

    conds.join(" &&\n      ")
}

fn render_coins_fn(coins: &[u32]) -> String {
    if coins.is_empty() {
        "(fun _ => 0)".to_string()
    } else {
        let elems: Vec<String> = coins.iter().map(|c| c.to_string()).collect();
        format!(
            "(fun idx => ([{}] : List Nat).getD idx 0)",
            elems.join(", ")
        )
    }
}

/// Renders the generic `PLean.NetSem.fifo` stepper helpers + per-trace step-by-step lockstep
/// conformance proofs for module `mod_name`.
fn render_module_conformance_section(
    mod_name: &str,
    main_machine: &str,
    traces: &[&RecordedTrace],
    extra_lean_theorems: &str,
) -> String {
    let mut out = String::new();
    out.push_str(&format!("namespace Conformance_{mod_name}\n\n"));
    out.push_str(&format!(
        "abbrev Wld := PLean.World {mod_name}.S {mod_name}.E {mod_name}.F {mod_name}.G {mod_name}.W\n\n"
    ));

    out.push_str(&format!(
        "def initWorld : Wld :=\n  \
         {{ machines := fun r =>\n      \
             if r == 1 then PLean.MachineState.fresh {mod_name}.{main_machine}.start_st {mod_name}.G.none\n      \
             else default\n    \
           nextRef := 2\n    \
           net := fun _ => none\n    \
           clock := 0\n    \
           error := none }}\n\n"
    ));

    out.push_str(&format!(
        "def inboxOf (w : Wld) (r : PLean.MachineRef) : List {mod_name}.E :=\n  \
         (List.range w.clock).filterMap fun j =>\n    \
           match w.net j with\n    \
           | some p => if p.dst == r then some p.ev else none\n    \
           | none => none\n\n"
    ));

    out.push_str(&format!(
        "def oldestDeliverableFor (w : Wld) (r : PLean.MachineRef) : Option Nat :=\n  \
         (List.range w.clock).find? fun j =>\n    \
           match w.net j with\n    \
           | some p => p.dst == r && {mod_name}.prog.enabled .fifo w (.deliver j)\n    \
           | none => false\n\n"
    ));

    // Drain any `goto`-triggered pending entry on `r` (matching p-vm's atomic `goto + entry`),
    // checking `enabled .fifo` at every control micro-step.
    out.push_str(&format!(
        "def drainControl (fuel : Nat) (w : Wld) (r : PLean.MachineRef) (coins : Nat → Nat) : Option Wld :=\n  \
         match fuel with\n  \
         | 0 => some w\n  \
         | fuel' + 1 =>\n    \
           let ms := w.machines r\n    \
           if w.error.isNone && ms.pending.isSome && !ms.halted then\n      \
             if {mod_name}.prog.enabled .fifo w (.control r) then\n        \
               let w' := PLean.step {mod_name}.prog w (.control r) coins\n        \
               drainControl fuel' w' r (fun _ => 0)\n      \
             else none\n    \
           else some w\n\n"
    ));

    out.push_str(&format!(
        "def applyControl (w : Wld) (r : PLean.MachineRef) (coins : Nat → Nat) : Option Wld :=\n  \
         if {mod_name}.prog.enabled .fifo w (.control r) then\n    \
           let w1 := PLean.step {mod_name}.prog w (.control r) coins\n    \
           drainControl 8 w1 r (fun _ => 0)\n  \
         else none\n\n"
    ));

    out.push_str(&format!(
        "def applyDeliver (w : Wld) (r : PLean.MachineRef) (expectedEv : {mod_name}.E) (coins : Nat → Nat) : Option Wld :=\n  \
         match oldestDeliverableFor w r with\n  \
         | none => none\n  \
         | some pktId =>\n    \
           match w.net pktId with\n    \
           | some p =>\n      \
             if p.ev == expectedEv && {mod_name}.prog.enabled .fifo w (.deliver pktId) then\n        \
               let w1 := PLean.step {mod_name}.prog w (.deliver pktId) coins\n        \
               drainControl 8 w1 r (fun _ => 0)\n      \
             else none\n    \
           | none => none\n\n"
    ));

    for trace in traces {
        let tname = &trace.name;
        out.push_str(&format!("def check_{tname}_step_0 (w : Wld) : Bool :=\n  "));
        out.push_str(&render_snapshot_checker(mod_name, &trace.init));
        out.push_str("\n\n");

        for (i, step) in trace.steps.iter().enumerate() {
            let idx = i + 1;
            out.push_str(&format!(
                "def check_{tname}_step_{idx} (w : Wld) : Bool :=\n  "
            ));
            out.push_str(&render_snapshot_checker(mod_name, &step.post));
            out.push_str("\n\n");
        }

        out.push_str(&format!("def run_{tname} : Bool :=\n"));
        out.push_str("  let w0 := initWorld\n");
        out.push_str(&format!("  if !check_{tname}_step_0 w0 then false else\n"));
        for (i, step) in trace.steps.iter().enumerate() {
            let prev = i;
            let curr = i + 1;
            let coins_expr = render_coins_fn(&step.coins);
            let step_call = match &step.kind {
                StepKind::Control => {
                    format!("applyControl w{prev} {} {coins_expr}", step.actor_ref)
                }
                StepKind::Deliver { expected_event } => format!(
                    "applyDeliver w{prev} {} {} {coins_expr}",
                    step.actor_ref,
                    render_lean_event(mod_name, expected_event)
                ),
            };
            out.push_str(&format!("  match {step_call} with\n"));
            out.push_str("  | none => false\n");
            out.push_str(&format!("  | some w{curr} =>\n"));
            out.push_str(&format!(
                "    if !check_{tname}_step_{curr} w{curr} then false else\n"
            ));
        }
        out.push_str("  true\n\n");

        // Kernel-checked proof (`by decide` — zero sorry, zero axioms).
        out.push_str(&format!(
            "theorem lockstep_{tname} : run_{tname} = true := by decide\n\n"
        ));
    }

    if !extra_lean_theorems.is_empty() {
        out.push_str(extra_lean_theorems);
        out.push('\n');
    }

    out.push_str(&format!("end Conformance_{mod_name}\n\n"));
    out
}

// ============================================================================
// Main end-to-end differential conformance test
// ============================================================================

fn fresh_temp_workspace(prefix: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id();
    let dir = env::temp_dir().join(format!("{prefix}_{pid}_{nanos}"));
    if dir.exists() {
        let _ = fs::remove_dir_all(&dir);
    }
    fs::create_dir_all(&dir).expect("create temp conformance workspace");
    dir
}

#[test]
fn p_vm_and_live_plean_fifo_lockstep_differential_conformance() {
    let t_start = Instant::now();

    // ------------------------------------------------------------------------
    // 1. Compile all 4 shared verifiable-subset P protocols into BOTH p-vm & PLean
    // ------------------------------------------------------------------------
    let proto_lockstep = compile_shared_protocol("ProtoLockstep", PROTO_LOCKSTEP_P);
    let proto_fifo = compile_shared_protocol("ProtoFifo", PROTO_FIFO_P);
    let proto_choose = compile_shared_protocol("ProtoChoose", PROTO_CHOOSE_DRIVER_P);
    let proto_errors = compile_shared_protocol("ProtoErrors", PROTO_ERRORS_P);

    // Also compile the standalone choose protocol to double-check `p-plean-emit` lowering.
    let proto_choose_standalone = compile_shared_protocol("ProtoChooseStandalone", PROTO_CHOOSE_P);
    assert!(
        proto_choose_standalone.emitted.protocol_lean.contains(
            "choose (if ((3) : Int) = (0 : Int) then (0 : Int) else ((3) : Int) - (1 : Int))"
        ),
        "expected choose(3) inclusive adjustment in PLean emission:\n{}",
        proto_choose_standalone.emitted.protocol_lean
    );
    assert!(
        proto_choose_standalone.emitted.protocol_lean.contains(
            "choose (if ((0) : Int) = (0 : Int) then (0 : Int) else ((0) : Int) - (1 : Int))"
        ),
        "expected choose(0) == 0 parity lowering in PLean emission:\n{}",
        proto_choose_standalone.emitted.protocol_lean
    );

    // ------------------------------------------------------------------------
    // 2. Run concrete deterministic traces in Rust `p-vm`
    // ------------------------------------------------------------------------

    // 2a. Protocol 1: 18-step 3-machine lockstep trace (runs all the way to quiescence & halt!)
    let trace_lockstep = record_round_robin_trace("full", proto_lockstep.code.clone(), &[], 50);
    assert!(
        trace_lockstep.steps.len() >= 15,
        "expected >= 15 lockstep steps, got {}",
        trace_lockstep.steps.len()
    );
    let last_lockstep = &trace_lockstep.steps.last().unwrap().post;
    assert_eq!(last_lockstep.error, ExpectedError::None);
    assert_eq!(last_lockstep.machines.len(), 3);
    assert!(
        last_lockstep.machines.iter().all(|m| m.halted),
        "all 3 machines in ProtoLockstep should halt cleanly: {:#?}",
        last_lockstep.machines
    );
    assert!(
        last_lockstep.machines.iter().all(|m| m.inbox.is_empty()),
        "all inboxes should be empty at quiescence"
    );
    // Verify expected final field values in p-vm:
    // Tasks: 10 -> ack 15, 20 -> ack 25, 30 -> ack 35.
    // Commit 1: 15 -> total 15 -> ack 15.
    // After 3 acks (15 + 25 + 35 = 75), Commit 2: 75 -> total 90 -> ack 90.
    // Final sum = 15 + 25 + 35 + 15 + 90 = 180!
    // Worker deferredVal = 7, processed = 3, tags = {10, 20, 30}.
    let main_final = &last_lockstep.machines[0];
    assert!(
        main_final
            .fields
            .contains(&("done".to_string(), FieldVal::Bool(true))),
        "Main.done should be true: {:?}",
        main_final.fields
    );
    assert!(
        main_final
            .fields
            .contains(&("seen".to_string(), FieldVal::SetInt(vec![30]))),
        "Main.seen should be {{30}}: {:?}",
        main_final.fields
    );
    assert!(
        main_final
            .fields
            .contains(&("scores".to_string(), FieldVal::MapIntInt(vec![(30, 300)]))),
        "Main.scores should be {{30 -> 300}}: {:?}",
        main_final.fields
    );
    let worker_final = &last_lockstep.machines[1];
    assert!(
        worker_final
            .fields
            .contains(&("deferredVal".to_string(), FieldVal::Int(7))),
        "Worker.deferredVal should be 7 (deferred in Busy, delivered in Drain): {:?}",
        worker_final.fields
    );
    assert!(
        worker_final
            .fields
            .contains(&("tags".to_string(), FieldVal::SetInt(vec![10, 20, 30]))),
        "Worker.tags should be {{10, 20, 30}}: {:?}",
        worker_final.fields
    );

    // 2b. Protocol 2: Explicit FIFO message ordering (`eA(1)`, `eB(2)`, `eA(3)` -> orderCode 123)
    let trace_fifo = record_round_robin_trace("fifo_order", proto_fifo.code.clone(), &[], 20);
    assert_eq!(trace_fifo.steps.len(), 6);
    let fifo_final = &trace_fifo.steps.last().unwrap().post;
    assert_eq!(fifo_final.error, ExpectedError::None);
    let rx_final = &fifo_final.machines[1];
    assert!(
        rx_final
            .fields
            .contains(&("orderCode".to_string(), FieldVal::Int(123))),
        "Receiver.orderCode must be 123 proving strict FIFO delivery eA(1) < eB(2) < eA(3): {:?}",
        rx_final.fields
    );

    // 2c. Protocol 3: `choose(3)` domain boundary `[0, 2]` + `choose()` + `choose(0)` error parity
    // First explicitly verify Rust `p-vm` yields strictly `{0, 1, 2}` for `choose(3)` (NEVER `3`!):
    let mut observed_choose3: BTreeSet<i64> = BTreeSet::new();
    let mut choose_traces: Vec<RecordedTrace> = Vec::new();
    {
        let mut probe_rt = Runtime::new(
            proto_choose.code.clone(),
            0,
            Arc::new(ForeignRegistry::new()),
        )
        .expect("Runtime::new");
        let main_id = probe_rt.machines()[0].id;
        probe_rt.run_handler(StepAction::RunActor(main_id)).unwrap(); // Boot.entry
        probe_rt.step(StepAction::RunActor(main_id)).unwrap(); // enters eGoPick, suspends at choose(3)
        let choices = probe_rt.enabled_actions();
        assert_eq!(
            choices.len(),
            3,
            "p-vm choose(3) must offer strictly 3 choices [0, 1, 2], got {choices:?}"
        );
        for (idx, act) in choices.iter().enumerate() {
            assert_eq!(
                *act,
                StepAction::Choose {
                    actor: main_id,
                    choice: idx
                }
            );
            let mut branch = probe_rt.clone();
            branch.step(*act).unwrap();
            let picked = branch.machines()[0].fields[0].as_i64().unwrap();
            assert!(
                (0..3).contains(&picked),
                "choose(3) out of [0, 2]: {picked}"
            );
            observed_choose3.insert(picked);
        }
    }
    assert_eq!(
        observed_choose3,
        BTreeSet::from([0, 1, 2]),
        "p-vm choose(3) must produce exact set {{0, 1, 2}}"
    );

    // Record 3 full traces covering every `choose(3)` outcome (0, 1, 2), `choose(1)` == 0,
    // both `choose()` bool outcomes (false, true), and terminating on `choose(-1)` error parity!
    for (pick_int, pick_bool, label) in [
        (0usize, 0usize, "pick0_one0_false_errneg"),
        (1usize, 1usize, "pick1_one0_true_errneg"),
        (2usize, 0usize, "pick2_one0_false_errneg"),
    ] {
        let tr = record_round_robin_trace(
            label,
            proto_choose.code.clone(),
            &[pick_int, 0, pick_bool],
            10,
        );
        // Step 1: Boot.entry (sends eGoPick, eGoPickOne, eGoFlip, eGoNeg)
        // Step 2: eGoPick (`picked = pick_int` in {0, 1, 2})
        // Step 3: eGoPickOne (`pickedOne = 0`)
        // Step 4: eGoFlip (`flipped = pick_bool != 0`)
        // Step 5: eGoNeg (`choose(-1)` -> BadChoose parity)
        assert_eq!(tr.steps.len(), 5, "trace {label} should run 5 steps");
        assert_eq!(tr.steps[1].post.error, ExpectedError::None);
        assert_eq!(tr.steps[2].post.error, ExpectedError::None);
        assert_eq!(tr.steps[3].post.error, ExpectedError::None);
        assert_eq!(
            tr.steps[4].post.error,
            ExpectedError::BadChoose,
            "choose(-1) must error with BadChoose in p-vm"
        );
        choose_traces.push(tr);
    }

    // 2d. Protocol 4: Failing `assert (x < 0)` (when `x = 1`) and unhandled event `eUnexpected`
    let trace_err_assert =
        record_round_robin_trace("assert_fail", proto_errors.code.clone(), &[0], 10);
    assert_eq!(trace_err_assert.steps.len(), 2);
    assert_eq!(trace_err_assert.steps[0].post.error, ExpectedError::None);
    assert_eq!(
        trace_err_assert.steps[1].post.error,
        ExpectedError::AssertFail,
        "p-vm must return AssertionFailed when assert x < 0 runs with x = 1"
    );

    let trace_err_unhandled =
        record_round_robin_trace("unhandled_event", proto_errors.code.clone(), &[1], 10);
    assert_eq!(trace_err_unhandled.steps.len(), 2);
    assert_eq!(trace_err_unhandled.steps[0].post.error, ExpectedError::None);
    assert_eq!(
        trace_err_unhandled.steps[1].post.error,
        ExpectedError::Unhandled,
        "p-vm must return UnhandledEvent when eUnexpected arrives in Active"
    );

    // ------------------------------------------------------------------------
    // 3. Check live Lean 4 + PLean availability (panic if PLEAN_REQUIRED=1)
    // ------------------------------------------------------------------------
    let Some(plean_root_buf) = discover_plean_root() else {
        if plean_required_in_env() {
            panic!("PLEAN_REQUIRED=1 is set, but PLean repository was not found");
        }
        eprintln!("SKIPPED live Lean 4 conformance check: PLean repo not found (set PLEAN_ROOT)");
        return;
    };
    let plean_root = plean_root_buf.as_path();
    let lake_bin = resolve_lake_binary();
    if !plean_root.join(".lake/build/lib/lean/PLean.olean").exists() {
        if plean_required_in_env() {
            panic!(
                "PLEAN_REQUIRED=1 is set, but prebuilt PLean.olean not found at {}",
                plean_root.display()
            );
        }
        eprintln!(
            "SKIPPED live Lean 4 conformance check: prebuilt PLean not found at {}",
            plean_root.display()
        );
        return;
    }
    let lake_probe = Command::new(&lake_bin)
        .current_dir(plean_root)
        .arg("--version")
        .env(
            "PATH",
            build_plean_path(plean_root, env::var_os("PATH").as_deref()),
        )
        .output();
    if !lake_probe.as_ref().is_ok_and(|o| o.status.success()) {
        if plean_required_in_env() {
            panic!(
                "PLEAN_REQUIRED=1 is set, but lake binary '{}' unavailable",
                lake_bin.display()
            );
        }
        eprintln!(
            "SKIPPED live Lean 4 conformance check: lake binary '{}' unavailable",
            lake_bin.display()
        );
        return;
    }

    // ------------------------------------------------------------------------
    // 4. Prepare a single combined standalone Lake workspace for all 4 protocols
    // ------------------------------------------------------------------------
    let ws_dir = fresh_temp_workspace("p4_vm_conformance");

    fs::write(ws_dir.join("lean-toolchain"), format!("{LEAN_TOOLCHAIN}\n"))
        .expect("write lean-toolchain");

    let proto_modules = [&proto_lockstep, &proto_fifo, &proto_choose, &proto_errors];

    // Combine all 4 verbatim `pmodule ... end ...` blocks into a single `Protocols.lean`
    // so Lake only pays `import PLean` startup overhead once for protocols + once for checks.
    let mut protocols_lean = String::from(
        "-- Auto-generated combined pmodules from p-plean-emit (no #gen_module).\n\
         import PLean\n\n\
         open PLean Std.WP\n\n",
    );
    for p in &proto_modules {
        let pmodule_start = p
            .emitted
            .protocol_lean
            .find("pmodule ")
            .expect("emitted Protocol.lean must start a pmodule block");
        protocols_lean.push_str(&p.emitted.protocol_lean[pmodule_start..]);
        protocols_lean.push('\n');
    }
    fs::write(ws_dir.join("Protocols.lean"), &protocols_lean).expect("write Protocols.lean");

    let libs = vec![
        LakeLibSpec {
            name: "Protocols".to_string(),
            is_default: false,
            submodules_glob: false,
        },
        LakeLibSpec {
            name: "ConformanceCheck".to_string(),
            is_default: true,
            submodules_glob: false,
        },
    ];

    let lakefile = render_lakefile(plean_root, &libs, Some(DEFAULT_TSTACK_KB));
    fs::write(ws_dir.join("lakefile.lean"), lakefile).expect("write lakefile.lean");

    // ------------------------------------------------------------------------
    // 5. Generate ConformanceCheck.lean with step-by-step + boundary proofs
    // ------------------------------------------------------------------------
    let mut check_lean = String::new();
    check_lean.push_str("-- Auto-generated by p-backend-plean/tests/vm_conformance.rs\n");
    check_lean.push_str("import Protocols\n\n");
    for p in &proto_modules {
        check_lean.push_str(&format!("#gen_module {}\n", p.module_name));
        check_lean.push_str(&format!("#pwf {}\n\n", p.module_name));
    }

    // Section 1: ProtoLockstep (full multi-machine trace)
    check_lean.push_str(&render_module_conformance_section(
        "ProtoLockstep",
        "Main",
        &[&trace_lockstep],
        "",
    ));

    // Section 2: ProtoFifo + explicit proof that `NetSem.fifo` blocks out-of-order `eB(2)` and `eA(3)`!
    let extra_fifo_proofs = "\
/-- After Main sends `eA(1)` (pkt 1), `eB(2)` (pkt 2), `eA(3)` (pkt 3) to Receiver (ref 2),\n\
    `NetSem.fifo` enables ONLY pkt 1 (`eA(1)`), strictly blocking out-of-order delivery of\n\
    pkt 2 (`eB(2)`) and pkt 3 (`eA(3)`). -/\n\
def checkFifoBlocksOutOfOrder : Bool :=\n\
  match applyControl initWorld 1 (fun _ => 0) with\n\
  | none => false\n\
  | some w1 =>\n\
    match applyControl w1 2 (fun _ => 0) with\n\
    | none => false\n\
    | some w2 =>\n\
      match applyDeliver w2 1 (ProtoFifo.E.eReg 2) (fun _ => 0) with\n\
      | none => false\n\
      | some w3 =>\n\
        -- Packet 0 was `eReg 2` (consumed); in-flight packets to Receiver (2) are 1: eA(1), 2: eB(2), 3: eA(3).\n\
        (ProtoFifo.prog.enabled .fifo w3 (.deliver 1) == true) &&\n\
        (ProtoFifo.prog.enabled .fifo w3 (.deliver 2) == false) &&\n\
        (ProtoFifo.prog.enabled .fifo w3 (.deliver 3) == false) &&\n\
        (inboxOf w3 2 == [ProtoFifo.E.eA 1, ProtoFifo.E.eB 2, ProtoFifo.E.eA 3])\n\
\n\
theorem fifo_strictly_blocks_out_of_order : checkFifoBlocksOutOfOrder = true := by decide\n";

    check_lean.push_str(&render_module_conformance_section(
        "ProtoFifo",
        "Main",
        &[&trace_fifo],
        extra_fifo_proofs,
    ));

    // Section 3: ProtoChoose + explicit proof that PLean `choose (3 - 1)` yields EXACTLY `{0, 1, 2}`
    // across all coin values `c ∈ [0..8]` (NEVER `3`!), matching Rust `p-vm`'s `[0, n-1]` exclusive bound!
    let extra_choose_proofs = "\
/-- Verify PLean's lowered `choose (3 - 1)` produces strictly `{0, 1, 2}` across coin values\n\
    `0..8`, never yielding `3`, 100% aligned with Rust `p-vm`'s exclusive `[0, n-1]` bound. -/\n\
def checkChoose3ExactDomain : Bool :=\n\
  match applyControl initWorld 1 (fun _ => 0) with\n\
  | none => false\n\
  | some w1 =>\n\
    let coins := [0, 1, 2, 3, 4, 5, 6, 7, 8]\n\
    let outcomes : List Int := coins.filterMap fun c =>\n\
      match applyDeliver w1 1 ProtoChoose.E.eGoPick (fun _ => c) with\n\
      | some w2 =>\n\
        if w2.error.isNone then some (w2.machines 1).fields.Main_picked else none\n\
      | none => none\n\
    (outcomes.length == 9) &&\n\
    (outcomes.all fun x => decide (0 ≤ x ∧ x < 3)) &&\n\
    (outcomes.contains (0 : Int)) &&\n\
    (outcomes.contains (1 : Int)) &&\n\
    (outcomes.contains (2 : Int)) &&\n\
    (!outcomes.contains (3 : Int))\n\
\n\
theorem choose3_domain_matches_pvm_exclusive : checkChoose3ExactDomain = true := by decide\n";

    let choose_trace_refs: Vec<&RecordedTrace> = choose_traces.iter().collect();
    check_lean.push_str(&render_module_conformance_section(
        "ProtoChoose",
        "Main",
        &choose_trace_refs,
        extra_choose_proofs,
    ));

    // Section 4: ProtoErrors (assert failure + unhandled event parity)
    check_lean.push_str(&render_module_conformance_section(
        "ProtoErrors",
        "Main",
        &[&trace_err_assert, &trace_err_unhandled],
        "",
    ));

    fs::write(ws_dir.join("ConformanceCheck.lean"), &check_lean)
        .expect("write ConformanceCheck.lean");

    // ------------------------------------------------------------------------
    // 6. Execute live Lean 4 `lake build ConformanceCheck` and assert success!
    // ------------------------------------------------------------------------
    let pinned_path = build_plean_path(plean_root, env::var_os("PATH").as_deref());
    let lake_start = Instant::now();
    let build_out = Command::new(&lake_bin)
        .current_dir(&ws_dir)
        .env("PATH", &pinned_path)
        .env("PVERIFY_JOBS", "1")
        .args(["build", "ConformanceCheck"])
        .output()
        .unwrap_or_else(|e| panic!("failed to invoke lake at '{}': {e}", lake_bin.display()));

    let lake_elapsed = lake_start.elapsed();
    let stdout = String::from_utf8_lossy(&build_out.stdout);
    let stderr = String::from_utf8_lossy(&build_out.stderr);

    assert!(
        build_out.status.success(),
        "LIVE Lean 4 `lake build ConformanceCheck` FAILED (exit {:?}, workspace: {})\n\
         --- stdout ---\n{stdout}\n--- stderr ---\n{stderr}",
        build_out.status.code(),
        ws_dir.display()
    );

    // Also run `lake env leanchecker ConformanceCheck` to guarantee kernel-checked soundness!
    let checker_out = Command::new(&lake_bin)
        .current_dir(&ws_dir)
        .env("PATH", &pinned_path)
        .args(["env", "leanchecker", "ConformanceCheck"])
        .output()
        .unwrap_or_else(|e| panic!("failed to invoke leanchecker: {e}"));
    let checker_stdout = String::from_utf8_lossy(&checker_out.stdout);
    let checker_stderr = String::from_utf8_lossy(&checker_out.stderr);
    assert!(
        checker_out.status.success(),
        "leanchecker failed for ConformanceCheck (exit {:?}):\n{checker_stdout}\n{checker_stderr}",
        checker_out.status.code()
    );

    let total_steps = trace_lockstep.steps.len()
        + trace_fifo.steps.len()
        + choose_traces.iter().map(|t| t.steps.len()).sum::<usize>()
        + trace_err_assert.steps.len()
        + trace_err_unhandled.steps.len();

    println!(
        "PASS: p-vm <-> live PLean (NetSem.fifo) differential conformance verified!\n\
         - ProtoLockstep : {} lockstep steps (3 machines, set/map, defer/ignore, receive, goto, halt)\n\
         - ProtoFifo     : {} lockstep steps + out-of-order FIFO blocking proof\n\
         - ProtoChoose   : {} lockstep steps across 3 traces + exact choose(3)=={{0,1,2}} & choose(-1) error proof\n\
         - ProtoErrors   : {} lockstep steps (AssertionFailed + UnhandledEvent parity)\n\
         - Total         : {} lockstep transitions kernel-checked (`lake build` {:.2}s, total {:.2}s)",
        trace_lockstep.steps.len(),
        trace_fifo.steps.len(),
        choose_traces.iter().map(|t| t.steps.len()).sum::<usize>(),
        trace_err_assert.steps.len() + trace_err_unhandled.steps.len(),
        total_steps,
        lake_elapsed.as_secs_f64(),
        t_start.elapsed().as_secs_f64(),
    );

    // Clean up temporary workspace on success.
    let _ = fs::remove_dir_all(&ws_dir);
}
