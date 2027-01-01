//! End-to-end runtime, operational semantics, differential incremental-hash fuzz,
//! canonical codec round-trip, and deterministic replay tests for `p-vm` (Wave 2B `W2B-2`).

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use p_ir::{LowerOptions, lower};
use p_span::SourceMap;
use p_vm::VmStepper;
use p_vm::code::{CODE_EVENT_HALT, Code, Instr};
use p_vm::codec::{decode_canonical, decode_canonical_with, encode_canonical, encode_state_key};
use p_vm::compile::compile_program;
use p_vm::foreign::{ForeignRegistry, PForeignValue};
use p_vm::hash::{hash_full, incremental_state_hash};
use p_vm::meta::{ActionKind, MachineInstanceId, StepAction, TemperatureSummary, VmError};
use p_vm::replay::{ReplayDriver, TraceEventKind};
use p_vm::runtime::{MachineStage, Runtime, RuntimeConfig, TransitionCont};
use p_vm::value::{ForeignBox, Value};

fn compile_p_sources(files: &[(&str, &str)]) -> Arc<Code> {
    let mut sm = SourceMap::new();
    let mut parsed_files = Vec::new();
    for &(name, src) in files {
        let fid = sm.add_file(name, src);
        let parsed = p_syntax::parse(fid, src);
        assert!(
            parsed.errors.is_empty(),
            "parse errors in {name}: {:?}",
            parsed.errors
        );
        parsed_files.push(parsed.file);
    }
    let (prog, sdiag) = p_sema::analyze(&sm, &parsed_files, true);
    assert!(
        !sdiag.has_errors(),
        "sema errors: {:?}",
        sdiag
            .diagnostics
            .iter()
            .map(|d| d.render_short(&sm))
            .collect::<Vec<_>>()
    );
    let (core, irdiag) = lower(&prog, &LowerOptions::default());
    assert!(!irdiag.has_errors(), "ir errors: {:?}", irdiag.diagnostics);
    compile_program(&core).expect("compile_program should succeed")
}

fn collect_p_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    fn walk(p: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(p) else {
            return;
        };
        let mut entries: Vec<_> = entries.filter_map(Result::ok).collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let path = entry.path();
            if path.is_dir() {
                if !path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with('.'))
                {
                    walk(&path, out);
                }
            } else if path.extension().and_then(|e| e.to_str()) == Some("p") {
                out.push(path);
            }
        }
    }
    walk(dir, &mut out);
    out
}

fn compile_tutorial_dir(rel_dir: &str) -> Arc<Code> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let dir = root.join(rel_dir);
    let paths = collect_p_files(&dir);
    assert!(!paths.is_empty(), "no .p files found in {}", dir.display());
    let owned: Vec<(String, String)> = paths
        .iter()
        .map(|p| {
            (
                p.display().to_string(),
                std::fs::read_to_string(p).expect("read .p file"),
            )
        })
        .collect();
    let refs: Vec<(&str, &str)> = owned
        .iter()
        .map(|(n, s)| (n.as_str(), s.as_str()))
        .collect();
    compile_p_sources(&refs)
}

/// Simple deterministic SplitMix64 PRNG (zero external crates).
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn pick(&mut self, len: usize) -> usize {
        (self.next_u64() as usize) % len
    }
}

fn run_random_schedule(
    rt: &mut Runtime,
    seed: u64,
    max_steps: usize,
    verify_hash_every_step: bool,
) -> Result<Vec<StepAction>, VmError> {
    let mut rng = Rng::new(seed);
    let mut actions = Vec::new();
    if verify_hash_every_step {
        assert_eq!(rt.state_hash_u128(), hash_full(rt), "initial hash mismatch");
    }
    for step_idx in 0..max_steps {
        let enabled = rt.enabled_actions();
        if enabled.is_empty() {
            break;
        }
        let act = enabled[rng.pick(enabled.len())];
        rt.step(act)?;
        actions.push(act);
        if verify_hash_every_step {
            let inc = rt.state_hash_u128();
            let full = hash_full(rt);
            assert_eq!(
                inc, full,
                "incremental hash diverged from full hash at step {step_idx}"
            );
        }
    }
    Ok(actions)
}

// ============================================================================
// 1. Real Tutorial P Programs (`1_ClientServer`, `6_Raft`)
// ============================================================================

#[test]
fn runs_tutorial_client_server_single_abstract_and_param() {
    let code = compile_tutorial_dir("Tutorial/1_ClientServer");
    let reg = Arc::new(ForeignRegistry::new());

    for plan_name in [
        "tcSingleClient",
        "tcParameterizedMultipleClients_nClients_value_2",
    ] {
        let (plan_idx, _) = code
            .plan_by_name(plan_name)
            .unwrap_or_else(|| panic!("missing plan {plan_name}"));
        let mut rt = Runtime::new(code.clone(), plan_idx, reg.clone()).expect("runtime init");
        let actions = run_random_schedule(&mut rt, 0xC0FFEE, 2_000, true).unwrap_or_else(|e| {
            panic!("plan {plan_name} failed unexpectedly: {e:?}");
        });
        assert!(
            !actions.is_empty(),
            "plan {plan_name} should execute actions"
        );
        // If it ran to quiescence, verify no deadlock and no hot liveness monitor remains.
        if rt.enabled_actions().is_empty() {
            assert!(!rt.is_deadlocked(), "plan {plan_name} deadlocked");
            assert!(
                !rt.has_hot_monitor(),
                "plan {plan_name} ended with hot monitor"
            );
        }
    }

    // `tcAbstractServer` puts `AbstractBankServer` in the place of `BankServer` (`replace`)
    // and contains the intentional `> 10` tutorial bug in `AbstractBankServer.p`, which
    // `BankBalanceIsAlwaysCorrect` catches as an `AssertionFailed`.
    let (abs_idx, _) = code
        .plan_by_name("tcAbstractServer")
        .expect("missing tcAbstractServer");
    let mut caught_bug = false;
    for seed in 0..20u64 {
        let mut rt = Runtime::new(code.clone(), abs_idx, reg.clone()).expect("abstract init");
        match run_random_schedule(&mut rt, 0xC0FFEE + seed, 1_000, true) {
            Ok(_) => {}
            Err(VmError::AssertionFailed { machine, message }) => {
                assert_eq!(rt.machine_name(machine), Some("BankBalanceIsAlwaysCorrect"));
                assert!(
                    message.contains("Bank must accept the withdraw request"),
                    "unexpected assertion message: {message}"
                );
                caught_bug = true;
                break;
            }
            Err(other) => panic!("unexpected non-assertion error in tcAbstractServer: {other:?}"),
        }
    }
    assert!(
        caught_bug,
        "expected tcAbstractServer to catch the intentional AbstractBankServer > 10 bug"
    );
}

#[test]
fn runs_tutorial_raft_bounded_random_schedules() {
    let code = compile_tutorial_dir("Tutorial/6_Raft");
    let reg = Arc::new(ForeignRegistry::new());
    assert!(!code.plans.is_empty());

    // Execute 3 distinct random seeds for 250 steps each (750+ steps total) with full
    // incremental-hash verification at every step.
    for seed in [1u64, 42, 1337] {
        let mut rt = Runtime::new(code.clone(), 0, reg.clone()).expect("raft runtime init");
        let res = run_random_schedule(&mut rt, seed, 250, true);
        // Raft tutorial schedules should never trigger VM internal InvalidOperation errors.
        if let Err(err) = res {
            assert!(
                !matches!(err, VmError::InvalidOperation(_)),
                "Raft seed {seed} hit VM InvalidOperation: {err:?}"
            );
        }
    }
}

// ============================================================================
// 2. Core P Operational Semantics & Dynamic Errors
// ============================================================================

#[test]
fn assertion_failure_with_formatted_message() {
    let src = r#"
machine Main {
    start state S {
        entry {
            var x: int;
            x = 42;
            assert x == 0, format("expected 0, got {0} {{ok}}", x);
        }
    }
}
"#;
    let code = compile_p_sources(&[("assert.p", src)]);
    let mut rt = Runtime::new(code, 0, Arc::new(ForeignRegistry::new())).unwrap();
    let act = rt.enabled_actions()[0];
    let err = rt.step(act).unwrap_err();
    match err {
        VmError::AssertionFailed { message, .. } => {
            assert_eq!(message, "expected 0, got 42 {ok}");
        }
        other => panic!("expected AssertionFailed, got {other:?}"),
    }
}

#[test]
fn unhandled_event_returns_structured_error() {
    let src = r#"
event eSurprise: int;
machine Main {
    var me: machine;
    start state Waiting {
        entry {
            me = this;
            send me, eSurprise, 7;
        }
    }
}
"#;
    let code = compile_p_sources(&[("unhandled.p", src)]);
    let mut rt = Runtime::new(code, 0, Arc::new(ForeignRegistry::new())).unwrap();
    // Step 1: entry sends eSurprise to self
    let act1 = rt.enabled_actions()[0];
    rt.step(act1).unwrap();
    // Step 2: dequeue eSurprise -> UnhandledEvent
    let act2 = rt.enabled_actions()[0];
    let err = rt.step(act2).unwrap_err();
    assert!(matches!(
        err,
        VmError::UnhandledEvent { ref state, ref event, .. }
            if state == "Waiting" && event == "eSurprise"
    ));
}

#[test]
fn send_to_null_returns_null_target_error() {
    let src = r#"
event ePing;
machine Main {
    var peer: machine;
    start state S {
        entry {
            send peer, ePing;
        }
    }
}
"#;
    let code = compile_p_sources(&[("null_target.p", src)]);
    let mut rt = Runtime::new(code, 0, Arc::new(ForeignRegistry::new())).unwrap();
    let act = rt.enabled_actions()[0];
    let err = rt.step(act).unwrap_err();
    assert!(matches!(err, VmError::NullTarget { .. }));
}

#[test]
fn choose_includes_its_upper_bound_and_rejects_negative_too_large_and_empty() {
    // 1. choose(3) produces exactly {0, 1, 2, 3}.
    let src = r#"
machine Main {
    var picked: int;
    start state S {
        entry {
            picked = choose(3);
            assert picked >= 0 && picked <= 3;
        }
    }
}
"#;
    let code = compile_p_sources(&[("choose_n.p", src)]);
    let base = Runtime::new(code.clone(), 0, Arc::new(ForeignRegistry::new())).unwrap();
    let mut rt0 = base.clone();
    let entry_act = rt0.enabled_actions()[0];
    rt0.step(entry_act).unwrap();

    let choose_acts = rt0.enabled_actions();
    assert_eq!(choose_acts.len(), 4);
    let mut seen = Vec::new();
    for (i, &act) in choose_acts.iter().enumerate() {
        let mut branch = rt0.clone();
        let meta = branch.step(act).unwrap();
        assert_eq!(
            meta.kind,
            ActionKind::Choose {
                bound: 4,
                chosen: i
            }
        );
        seen.push(branch.machines()[0].fields[0].clone());
    }
    assert_eq!(
        seen,
        vec![Value::Int(0), Value::Int(1), Value::Int(2), Value::Int(3)]
    );

    // 2. choose(0) evaluates to 0, while negative or > 10_000 bounds return InvalidOperation.
    let src_zero = r#"
machine Main {
    var out: int;
    start state S {
        entry {
            out = choose(0);
        }
    }
}
"#;
    let code0 = compile_p_sources(&[("choose0.p", src_zero)]);
    let mut rt_z = Runtime::new(code0, 0, Arc::new(ForeignRegistry::new())).unwrap();
    let act = rt_z.enabled_actions()[0];
    rt_z.step(act).expect("choose(0) should succeed");
    assert_eq!(rt_z.machines()[0].fields[0], Value::Int(0));

    let src_neg = r#"
machine Main {
    start state S {
        entry {
            var n: int;
            var x: int;
            n = -1;
            x = choose(n);
        }
    }
}
"#;
    let code_neg = compile_p_sources(&[("choose_neg.p", src_neg)]);
    let mut rt_neg = Runtime::new(code_neg, 0, Arc::new(ForeignRegistry::new())).unwrap();
    let act = rt_neg.enabled_actions()[0];
    assert!(matches!(
        rt_neg.step(act),
        Err(VmError::InvalidOperation(_))
    ));

    // The largest allowed argument is 10_000 itself, which gives 10_001 choices.
    let src_max = r#"
machine Main {
    start state S {
        entry {
            var x: int;
            x = choose(10000);
        }
    }
}
"#;
    let code_max = compile_p_sources(&[("choose_max.p", src_max)]);
    let mut rt_max = Runtime::new(code_max, 0, Arc::new(ForeignRegistry::new())).unwrap();
    let act = rt_max.enabled_actions()[0];
    rt_max.step(act).expect("choose(10000) is allowed");
    assert_eq!(rt_max.enabled_actions().len(), 10_001);

    let src_big = r#"
machine Main {
    start state S {
        entry {
            var n: int;
            var x: int;
            n = 10001;
            x = choose(n);
        }
    }
}
"#;
    let code_big = compile_p_sources(&[("choose_big.p", src_big)]);
    let mut rt_big = Runtime::new(code_big, 0, Arc::new(ForeignRegistry::new())).unwrap();
    let act = rt_big.enabled_actions()[0];
    assert!(matches!(
        rt_big.step(act),
        Err(VmError::InvalidOperation(_))
    ));

    // 3. choose(empty_seq) returns InvalidOperation.
    let src_empty = r#"
machine Main {
    start state S {
        entry {
            var s: seq[int];
            var x: int;
            x = choose(s);
        }
    }
}
"#;
    let code_e = compile_p_sources(&[("choose_empty.p", src_empty)]);
    let mut rt_e = Runtime::new(code_e, 0, Arc::new(ForeignRegistry::new())).unwrap();
    let act = rt_e.enabled_actions()[0];
    assert!(matches!(rt_e.step(act), Err(VmError::InvalidOperation(_))));

    // 4. choose() bool, choose(seq), choose(set), choose(map) keys all work cleanly.
    let src_all = r#"
machine Main {
    var b: bool;
    var k: int;
    start state S {
        entry {
            var m: map[int, string];
            m[10] = "a";
            m[20] = "b";
            b = choose();
            k = choose(m);
            assert k == 10 || k == 20;
        }
    }
}
"#;
    let code_a = compile_p_sources(&[("choose_all.p", src_all)]);
    let mut rt_a = Runtime::new(code_a, 0, Arc::new(ForeignRegistry::new())).unwrap();
    run_random_schedule(&mut rt_a, 99, 50, true).unwrap();
    assert!(rt_a.enabled_actions().is_empty());
}

#[test]
fn defer_ignore_and_receive_fifo_skipping() {
    let src = r#"
event eA: int;
event eB: int;
event eC: int;
event eSkip;

machine Main {
    var log: seq[int];

    start state S1 {
        entry {
            send this, eA, 1;
            send this, eSkip;
            send this, eB, 2;
            send this, eC, 3;
        }
        defer eA;
        ignore eSkip;
        on eB do (v: int) {
            log += (sizeof(log), v);
            goto S2;
        }
    }

    state S2 {
        entry {
            // Queue now has [eA(1), eC(3)]. Receive eC first, leaving eA(1) in FIFO queue!
            receive {
                case eC: (v: int) {
                    log += (sizeof(log), v);
                }
            }
        }
        on eA do (v: int) {
            log += (sizeof(log), v);
            assert sizeof(log) == 3;
            assert log[0] == 2;
            assert log[1] == 3;
            assert log[2] == 1;
        }
    }
}
"#;
    let code = compile_p_sources(&[("fifo.p", src)]);
    let mut rt = Runtime::new(code, 0, Arc::new(ForeignRegistry::new())).unwrap();
    let actions = run_random_schedule(&mut rt, 7, 50, true).unwrap();
    assert!(actions.len() >= 4);
    assert!(rt.enabled_actions().is_empty());
    assert!(!rt.is_deadlocked());
    assert_eq!(
        rt.machines()[0].fields[0],
        Value::seq(vec![Value::Int(2), Value::Int(3), Value::Int(1)])
    );
}

#[test]
fn raise_goto_exit_transition_fn_entry_ordering() {
    let src = r#"
event eGo: int;

machine Main {
    var trace: seq[int];

    fun helper() {
        trace += (sizeof(trace), 1);
        raise eGo, 100;
        // Unreachable after raise
        trace += (sizeof(trace), 999);
    }

    start state S1 {
        entry {
            helper();
        }
        exit {
            trace += (sizeof(trace), 2);
        }
        on eGo goto S2 with (x: int) {
            trace += (sizeof(trace), 3);
            trace += (sizeof(trace), x);
        }
    }

    state S2 {
        entry (x: int) {
            trace += (sizeof(trace), 4);
            trace += (sizeof(trace), x + 1);
            assert sizeof(trace) == 6;
            assert trace[0] == 1;
            assert trace[1] == 2;
            assert trace[2] == 3;
            assert trace[3] == 100;
            assert trace[4] == 4;
            assert trace[5] == 101;
        }
    }
}
"#;
    let code = compile_p_sources(&[("goto_order.p", src)]);
    let mut rt = Runtime::new(code, 0, Arc::new(ForeignRegistry::new())).unwrap();
    run_random_schedule(&mut rt, 1, 20, true).unwrap();
    assert!(rt.enabled_actions().is_empty());
    assert_eq!(
        rt.machines()[0].fields[0],
        Value::seq(vec![
            Value::Int(1),
            Value::Int(2),
            Value::Int(3),
            Value::Int(100),
            Value::Int(4),
            Value::Int(101),
        ])
    );
}

#[test]
fn halt_and_sending_to_halted_machine_is_noop() {
    let src = r#"
event ePing;

machine Worker {
    start state Alive {
        entry {
            raise halt;
        }
        ignore ePing;
    }
}

machine Main {
    var w: Worker;
    start state S {
        entry {
            w = new Worker();
            send this, ePing;
        }
        on ePing do {
            // Send to halted worker should silently succeed (no error).
            send w, ePing;
            send w, halt;
        }
    }
}
"#;
    let code = compile_p_sources(&[("halt.p", src)]);
    let mut rt = Runtime::new(code, 0, Arc::new(ForeignRegistry::new())).unwrap();
    // Run Main entry (creates Worker, yields before `send this, ePing`, then sends ePing to self).
    let main_id = rt.machines()[0].id;
    rt.run_handler(StepAction::RunActor(main_id)).unwrap();
    // Run Worker entry first so Worker halts!
    let worker_id = rt.machines()[1].id;
    rt.step(StepAction::RunActor(worker_id)).unwrap();
    assert!(rt.machines()[1].halted);
    assert_eq!(rt.live_machine_count(), 1);
    // Finish Main entry (`send this, ePing`) and drain `on ePing` (`send w, ePing; send w, halt;`).
    while let Some(act) = rt.enabled_actions().first().copied() {
        rt.step(act).unwrap();
    }
    assert!(rt.enabled_actions().is_empty());
    assert!(rt.machines()[1].queue.is_empty());
}

#[test]
fn announce_and_monitor_temperature_transitions() {
    let src = r#"
event eStart;
event eFinish;

spec Progress observes eStart, eFinish {
    start cold state Idle {
        on eStart goto Busy;
    }
    hot state Busy {
        on eFinish goto Done;
    }
    state Done {}
}

machine Main {
    start state S {
        entry {
            announce eStart;
            send this, eFinish;
        }
        on eFinish do {}
    }
}

test tc [main=Main]:
    assert Progress in { Main };
"#;
    let code = compile_p_sources(&[("temp.p", src)]);
    let mut rt = Runtime::new(code, 0, Arc::new(ForeignRegistry::new())).unwrap();
    // Initially monitor is in `cold` state Idle.
    assert_eq!(
        rt.is_accepting_or_hot(),
        TemperatureSummary {
            any_hot: false,
            all_cold: true
        }
    );

    // Step 1: `announce eStart` moves monitor to `hot` state Busy and yields before `send this, eFinish`.
    let main_id = rt.machines()[0].id;
    let meta1 = rt.step(StepAction::RunActor(main_id)).unwrap();
    assert!(meta1.reads_shared_spec);
    assert_eq!(
        rt.is_accepting_or_hot(),
        TemperatureSummary {
            any_hot: true,
            all_cold: false
        }
    );

    // Step 2: `send this, eFinish` notifies monitor synchronously -> moves monitor to `warm` state Done!
    let meta2 = rt.step(StepAction::RunActor(main_id)).unwrap();
    assert!(meta2.reads_shared_spec);
    assert_eq!(
        rt.is_accepting_or_hot(),
        TemperatureSummary {
            any_hot: false,
            all_cold: false
        }
    );

    let src3 = r#"
event eReq;
event eDone;
event eTrigger;

spec Live observes eReq, eDone {
    start cold state Init {
        on eReq goto Pending;
    }
    hot state Pending {
        on eDone goto Init;
    }
}

machine Main {
    start state S {
        entry {
            announce eReq;
            send this, eTrigger;
        }
        on eTrigger do {
            announce eDone;
        }
    }
}

test tc3 [main=Main]:
    assert Live in { Main };
"#;
    let code3 = compile_p_sources(&[("temp3.p", src3)]);
    let mut rt3 = Runtime::new(code3, 0, Arc::new(ForeignRegistry::new())).unwrap();
    assert_eq!(
        rt3.is_accepting_or_hot(),
        TemperatureSummary {
            any_hot: false,
            all_cold: true
        }
    );
    let m3 = rt3.machines()[0].id;
    // Step 1: `announce eReq` transitions Live to Hot `Pending` and yields before `send this, eTrigger`.
    rt3.step(StepAction::RunActor(m3)).unwrap();
    assert_eq!(
        rt3.is_accepting_or_hot(),
        TemperatureSummary {
            any_hot: true,
            all_cold: false
        }
    );
    assert!(rt3.has_hot_monitor());
    // Step 2: resume entry -> `send this, eTrigger`; Step 3: handle `eTrigger` -> `announce eDone` -> cold `Init`.
    rt3.step(StepAction::RunActor(m3)).unwrap();
    rt3.step(StepAction::RunActor(m3)).unwrap();
    assert_eq!(
        rt3.is_accepting_or_hot(),
        TemperatureSummary {
            any_hot: false,
            all_cold: true
        }
    );
}

#[test]
fn unhashed_write_only_field_is_excluded_from_state_hash() {
    let src = r#"
event eBump: int;

machine Main {
    var readField: int;
    var writeOnlyField: int;

    start state S {
        entry {
            readField = 1;
            writeOnlyField = 10;
            send this, eBump, 999;
        }
        on eBump do (v: int) {
            writeOnlyField = v;
            assert readField == 1;
        }
    }
}
"#;
    let code = compile_p_sources(&[("unhashed.p", src)]);
    let main_def = code.machine_by_name("Main").unwrap();
    assert!(!code.is_field_unhashed(main_def.id, 0));
    assert!(code.is_field_unhashed(main_def.id, 1));

    let mut rt = Runtime::new(code.clone(), 0, Arc::new(ForeignRegistry::new())).unwrap();
    run_random_schedule(&mut rt, 1, 20, true).unwrap();

    // Clone runtime, mutate ONLY the write-only unhashed field -> hash MUST stay identical!
    let rt_same = rt.clone();
    let h1 = incremental_state_hash(&mut rt);
    // Construct a state identical except `writeOnlyField` differs:
    // Use two executions with different values written to `writeOnlyField`.
    let src_cmp = r#"
event eSetWriteOnly: int;
machine Main {
    var readField: int;
    var writeOnlyField: int;
    start state S {
        entry {
            readField = 5;
            writeOnlyField = choose(1);
            assert readField == 5;
        }
    }
}
"#;
    let code_cmp = compile_p_sources(&[("unhashed_cmp.p", src_cmp)]);
    let mut r_base = Runtime::new(code_cmp, 0, Arc::new(ForeignRegistry::new())).unwrap();
    let act0 = r_base.enabled_actions()[0];
    r_base.step(act0).unwrap();
    let choices = r_base.enabled_actions();
    assert_eq!(choices.len(), 2);

    let mut b0 = r_base.clone();
    let mut b1 = r_base.clone();
    b0.step(choices[0]).unwrap();
    b1.step(choices[1]).unwrap();
    assert_ne!(b0.machines()[0].fields[1], b1.machines()[0].fields[1]);
    assert_eq!(b0.state_hash_u128(), b1.state_hash_u128());
    assert_eq!(hash_full(&b0), hash_full(&b1));
    assert_eq!(h1, hash_full(&rt_same));
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Hash)]
struct TestForeignCounter(i64);

impl PForeignValue for TestForeignCounter {
    fn encode_canonical(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.0.to_le_bytes());
    }

    fn type_name(&self) -> &'static str {
        "tCounter"
    }
}

#[test]
fn foreign_type_default_and_foreign_function_call() {
    let src = r#"
type tCounter;
fun IncCounter(c: tCounter, delta: int): tCounter;
fun ReadCounter(c: tCounter): int;

machine Main {
    var ctr: tCounter;
    var result: int;
    start state S {
        entry {
            ctr = IncCounter(ctr, 7);
            ctr = IncCounter(ctr, 5);
            result = ReadCounter(ctr);
            assert result == 12;
        }
    }
}
"#;
    let code = compile_p_sources(&[("foreign.p", src)]);
    let mut reg = ForeignRegistry::new();
    reg.register_default_type::<TestForeignCounter>();
    reg.register_fn("IncCounter", |args| match args {
        [Value::Foreign(fb), Value::Int(delta)] => {
            let cur =
                fb.0.as_any()
                    .downcast_ref::<TestForeignCounter>()
                    .ok_or_else(|| VmError::InvalidOperation("expected tCounter".into()))?;
            Ok(Value::Foreign(Rc::new(ForeignBox(Box::new(
                TestForeignCounter(cur.0 + *delta),
            )))))
        }
        _ => Err(VmError::InvalidOperation("bad IncCounter args".into())),
    });
    reg.register_fn("ReadCounter", |args| match args {
        [Value::Foreign(fb)] => {
            let cur =
                fb.0.as_any()
                    .downcast_ref::<TestForeignCounter>()
                    .ok_or_else(|| VmError::InvalidOperation("expected tCounter".into()))?;
            Ok(Value::Int(cur.0))
        }
        _ => Err(VmError::InvalidOperation("bad ReadCounter args".into())),
    });
    let reg = Arc::new(reg);

    let mut rt = Runtime::new(code.clone(), 0, reg.clone()).unwrap();
    // Before running entry, default foreign field snapshot round-trips cleanly without custom decoder!
    let snap0 = encode_canonical(&rt);
    let dec0 = decode_canonical(code.clone(), reg.clone(), &snap0).unwrap();
    assert_eq!(hash_full(&dec0), hash_full(&rt));

    run_random_schedule(&mut rt, 1, 10, true).unwrap();
    assert_eq!(rt.machines()[0].fields[1], Value::Int(12));

    // After mutating foreign field to non-default (12):
    // - default `decode_canonical` returns a clean error (no custom decoder)
    // - `decode_canonical_with` with a custom decoder succeeds with identical hash & bytes!
    let snap1 = encode_canonical(&rt);
    assert!(decode_canonical(code.clone(), reg.clone(), &snap1).is_err());

    let custom_dec = |ty: &str, bytes: &[u8]| -> Result<Box<dyn p_vm::ForeignType>, String> {
        if ty == "tCounter" && bytes.len() == 8 {
            let n = i64::from_le_bytes(bytes.try_into().unwrap());
            Ok(Box::new(TestForeignCounter(n)))
        } else {
            Err(format!("unknown foreign type {ty}"))
        }
    };
    let dec1 = decode_canonical_with(code, reg, &snap1, Some(&custom_dec)).unwrap();
    assert_eq!(encode_canonical(&dec1), snap1);
    assert_eq!(hash_full(&dec1), hash_full(&rt));
}

#[test]
fn queue_overflow_infinite_loop_guard_assume_and_deadlock_helpers() {
    // 1. Queue overflow
    let src_q = r#"
event eMsg;
machine Main {
    start state S {
        entry {
            send this, eMsg;
            send this, eMsg;
            send this, eMsg;
        }
        ignore eMsg;
    }
}
"#;
    let code_q = compile_p_sources(&[("q.p", src_q)]);
    let cfg = RuntimeConfig {
        max_queue_size: Some(2),
        ..Default::default()
    };
    let mut rt_q =
        Runtime::new_with_config(code_q, 0, Arc::new(ForeignRegistry::new()), cfg).unwrap();
    let mut overflow_err = None;
    for _ in 0..8 {
        let act = rt_q.enabled_actions()[0];
        if let Err(err) = rt_q.step(act) {
            overflow_err = Some(err);
            break;
        }
    }
    assert!(matches!(overflow_err, Some(VmError::QueueOverflow { .. })));

    // 2. Infinite loop instruction budget guard
    let src_loop = r#"
machine Main {
    start state S {
        entry {
            while (true) {}
        }
    }
}
"#;
    let code_l = compile_p_sources(&[("loop.p", src_loop)]);
    let cfg_l = RuntimeConfig {
        max_queue_size: None,
        max_instructions_per_step: Some(500),
        ..Default::default()
    };
    let mut rt_l =
        Runtime::new_with_config(code_l, 0, Arc::new(ForeignRegistry::new()), cfg_l).unwrap();
    let act = rt_l.enabled_actions()[0];
    let err = rt_l.step(act).unwrap_err();
    assert!(matches!(err, VmError::InvalidOperation(ref s) if s.contains("budget")));

    // 3. Assume false
    let src_assume = r#"
machine Main {
    start state S {
        entry {
            assume false, "impossible path";
        }
    }
}
"#;
    let code_a = compile_p_sources(&[("assume.p", src_assume)]);
    let mut rt_a = Runtime::new(code_a, 0, Arc::new(ForeignRegistry::new())).unwrap();
    let act = rt_a.enabled_actions()[0];
    let err = rt_a.step(act).unwrap_err();
    assert!(Runtime::is_assumption_failure(&err));

    // 4. Deadlock classification (`WaitingReceive` + deferred-only queue)
    let src_dl = r#"
event eNever;
machine Main {
    start state S {
        entry {
            receive {
                case eNever: {}
            }
        }
    }
}
"#;
    let code_dl = compile_p_sources(&[("dl.p", src_dl)]);
    let mut rt_dl = Runtime::new(code_dl, 0, Arc::new(ForeignRegistry::new())).unwrap();
    let act = rt_dl.enabled_actions()[0];
    rt_dl.step(act).unwrap();
    assert!(rt_dl.enabled_actions().is_empty());
    assert!(rt_dl.has_blocked_receives());
    assert!(rt_dl.is_deadlocked());
}

#[test]
fn string_comparison_casts_coercions_and_container_errors() {
    let src = r#"
enum Color { Red = 2, Blue = 0, Green = 1 }

machine Main {
    start state S {
        entry {
            var s1: string;
            var s2: string;
            var c: Color;
            var a: any;
            var i: int;
            var f: float;
            var m: map[int, int];

            // Intern "zebra" BEFORE "apple" so StrId("zebra") < StrId("apple"),
            // verifying lexicographical string comparison (NOT StrId ordering!).
            s1 = "zeb" + "ra";
            s2 = "app" + "le";
            assert s2 < s1;
            assert s2 <= s1;
            assert s1 > s2;
            assert s1 >= s2;
            assert !(s1 < s2);

            c = default(Color);
            assert (c to int) == 0;
            c = 2 to Color;
            assert c == Red;
            f = 7 to float;
            i = f to int;
            assert i == 7;
            a = i;
            assert (a as int) == 7;

            m += (1, 10);
            assert m[1] == 10;
            assert 1 in m;
            assert sizeof(keys(m)) == 1;
            assert values(m)[0] == 10;
        }
    }
}
"#;
    let code = compile_p_sources(&[("ops.p", src)]);
    let mut rt = Runtime::new(code, 0, Arc::new(ForeignRegistry::new())).unwrap();
    run_random_schedule(&mut rt, 1, 20, true).unwrap();
    assert!(rt.enabled_actions().is_empty());

    // Duplicate `m += (k, v)` key must fail with InvalidOperation
    let src_dup = r#"
machine Main {
    start state S {
        entry {
            var m: map[int, int];
            m += (1, 10);
            m += (1, 20);
        }
    }
}
"#;
    let code_dup = compile_p_sources(&[("dup.p", src_dup)]);
    let mut rt_dup = Runtime::new(code_dup, 0, Arc::new(ForeignRegistry::new())).unwrap();
    let act = rt_dup.enabled_actions()[0];
    assert!(matches!(
        rt_dup.step(act),
        Err(VmError::InvalidOperation(_))
    ));

    // Division by zero must fail with InvalidOperation
    let src_div = r#"
machine Main {
    start state S {
        entry {
            var x: int;
            x = 10 / 0;
        }
    }
}
"#;
    let code_div = compile_p_sources(&[("div0.p", src_div)]);
    let mut rt_div = Runtime::new(code_div, 0, Arc::new(ForeignRegistry::new())).unwrap();
    let act = rt_div.enabled_actions()[0];
    assert!(matches!(
        rt_div.step(act),
        Err(VmError::InvalidOperation(_))
    ));
}

// ============================================================================
// 3. Differential Incremental-Hash Fuzz Test (500+ Steps Across Multi-Machine)
// ============================================================================

#[test]
fn differential_incremental_hash_matches_full_hash_every_step() {
    let custom_src = r#"
event eReq: (from: Worker, seqNo: int, tag: string);
event eResp: (seqNo: int, ok: bool);
event eStop;

spec Audit observes eReq, eResp {
    var seen: set[int];
    start state Watch {
        on eReq do (r: (from: Worker, seqNo: int, tag: string)) {
            seen += (r.seqNo);
        }
        on eResp do (r: (seqNo: int, ok: bool)) {
            assert r.seqNo in seen;
        }
    }
}

machine Server {
    var handled: int;

    start state Serving {
        on eReq do (r: (from: Worker, seqNo: int, tag: string)) {
            handled = handled + 1;
            send r.from, eResp, (seqNo = r.seqNo, ok = true);
        }
        on eStop do {
            raise halt;
        }
    }
}

machine Worker {
    var peer: Server;
    var id: int;
    var count: int;
    var notes: map[string, seq[int]];

    start state Init {
        entry (cfg: (id: int, peer: Server)) {
            id = cfg.id;
            peer = cfg.peer;
            goto Active;
        }
    }

    state Active {
        entry {
            var k: string;
            var n: int;
            n = choose(2);
            k = format("w{0}_{1}", id, n);
            notes[k] = default(seq[int]);
            notes[k] += (0, count);
            send peer, eReq, (from = this, seqNo = id * 100 + count, tag = k);
            receive {
                case eResp: (resp: (seqNo: int, ok: bool)) {
                    assert resp.ok;
                    count = count + 1;
                }
            }
            if (count < 5) {
                goto Active;
            } else {
                send peer, eStop;
                raise halt;
            }
        }
    }
}

machine Main {
    start state Boot {
        entry {
            var srv: Server;
            var i: int;
            srv = new Server();
            i = 1;
            while (i <= 3) {
                new Worker((id = i, peer = srv));
                i = i + 1;
            }
        }
    }
}

test tcMulti [main=Main]:
    assert Audit in { Main, Server, Worker };
"#;
    let code = compile_p_sources(&[("fuzz_multi.p", custom_src)]);
    let reg = Arc::new(ForeignRegistry::new());
    let mut total_steps = 0usize;
    for seed in 10..30 {
        let mut rt = Runtime::new(code.clone(), 0, reg.clone()).unwrap();
        let acts = run_random_schedule(&mut rt, seed, 200, true).unwrap();
        total_steps += acts.len();
    }
    assert!(
        total_steps >= 500,
        "expected >= 500 differential-verified steps, got {total_steps}"
    );
}

// ============================================================================
// 4. Canonical Codec Round-Trip Test (Including WaitingReceive & WaitingChoose)
// ============================================================================

#[test]
fn canonical_codec_round_trips_all_stages_and_preserves_future_steps() {
    let code = compile_tutorial_dir("Tutorial/1_ClientServer");
    let reg = Arc::new(ForeignRegistry::new());
    let (plan_idx, _) = code.plan_by_name("tcMultipleClients").unwrap();

    let mut rt = Runtime::new(code.clone(), plan_idx, reg.clone()).unwrap();
    let mut rng = Rng::new(0xDEADBEEF);

    let mut saw_waiting_choose = false;
    let mut saw_waiting_receive = false;
    let mut saw_non_empty_queue = false;

    for step in 0..200 {
        let enabled = rt.enabled_actions();
        if enabled.is_empty() {
            break;
        }
        let act = enabled[rng.pick(enabled.len())];
        rt.step(act).unwrap();

        let has_choose = rt
            .machines()
            .iter()
            .any(|m| matches!(m.stage, MachineStage::WaitingChoose { .. }));
        let has_recv = rt
            .machines()
            .iter()
            .any(|m| matches!(m.stage, MachineStage::WaitingReceive { .. }));
        let has_q = rt.machines().iter().any(|m| !m.queue.is_empty());

        if has_choose {
            saw_waiting_choose = true;
        }
        if has_recv {
            saw_waiting_receive = true;
        }
        if has_q {
            saw_non_empty_queue = true;
        }

        // Snapshot at interesting states and periodically every 25 steps.
        if step % 25 == 0 || (has_choose && !saw_waiting_choose) || has_recv {
            let bytes = encode_canonical(&rt);
            let mut decoded =
                decode_canonical(code.clone(), reg.clone(), &bytes).expect("decode snapshot");
            assert_eq!(
                encode_canonical(&decoded),
                bytes,
                "canonical bytes changed after round-trip at step {step}"
            );
            assert_eq!(hash_full(&decoded), hash_full(&rt));
            assert_eq!(decoded.state_hash_u128(), rt.state_hash_u128());

            // Advance BOTH a clone of `rt` and `decoded` for 50 identical steps!
            let mut orig_copy = rt.clone();
            let mut sim_rng = Rng::new(step as u64 + 777);
            for sub in 0..50 {
                let e1 = orig_copy.enabled_actions();
                let e2 = decoded.enabled_actions();
                assert_eq!(e1, e2, "enabled_actions diverged at sub-step {sub}");
                if e1.is_empty() {
                    break;
                }
                let a = e1[sim_rng.pick(e1.len())];
                let m1 = orig_copy.step(a).unwrap();
                let m2 = decoded.step(a).unwrap();
                assert_eq!(m1.actor, m2.actor);
                assert_eq!(m1.kind, m2.kind);
                assert_eq!(m1.sends, m2.sends);
                assert_eq!(m1.reads_shared_spec, m2.reads_shared_spec);
                assert_eq!(orig_copy.state_hash_u128(), decoded.state_hash_u128());
                assert_eq!(encode_canonical(&orig_copy), encode_canonical(&decoded));
            }
        }
    }

    assert!(saw_waiting_choose, "expected to observe WaitingChoose");
    assert!(saw_waiting_receive, "expected to observe WaitingReceive");
    assert!(saw_non_empty_queue, "expected to observe non-empty queue");

    // Corrupt / truncated input returns clean Err.
    assert!(decode_canonical(code.clone(), reg.clone(), b"").is_err());
    assert!(decode_canonical(code.clone(), reg.clone(), b"BAD!").is_err());
    let valid = encode_canonical(&rt);
    assert!(decode_canonical(code, reg, &valid[..valid.len() - 1]).is_err());
}

// ============================================================================
// 5. Deterministic Replay & Coverage Test
// ============================================================================

#[test]
fn deterministic_replay_produces_structured_trace_and_coverage() {
    let code = compile_tutorial_dir("Tutorial/1_ClientServer");
    let reg = Arc::new(ForeignRegistry::new());
    let (plan_idx, _) = code.plan_by_name("tcSingleClient").unwrap();

    // Fast untraced run recording only compact `StepAction`s.
    let mut rt = Runtime::new(code.clone(), plan_idx, reg.clone()).unwrap();
    let actions = run_random_schedule(&mut rt, 0x5EED, 400, false).unwrap();
    assert!(!actions.is_empty());

    // Replay with tracing & structural coverage enabled.
    let (trace, cov, outcome) = ReplayDriver::replay(code.clone(), plan_idx, reg.clone(), &actions);
    assert!(outcome.is_ok(), "replay failed: {outcome:?}");
    assert_eq!(trace.plan_name, "tcSingleClient");
    assert!(!trace.events.is_empty());

    assert!(
        trace
            .events
            .iter()
            .any(|e| matches!(e.kind, TraceEventKind::CreateMonitor { .. }))
    );
    assert!(
        trace
            .events
            .iter()
            .any(|e| matches!(e.kind, TraceEventKind::CreateMachine { .. }))
    );
    assert!(
        trace
            .events
            .iter()
            .any(|e| matches!(e.kind, TraceEventKind::SendEvent { .. }))
    );
    assert!(
        trace
            .events
            .iter()
            .any(|e| matches!(e.kind, TraceEventKind::ReceiveEvent { .. }))
    );
    assert!(
        trace
            .events
            .iter()
            .any(|e| matches!(e.kind, TraceEventKind::MonitorTransition { .. }))
    );
    assert!(
        trace
            .events
            .iter()
            .any(|e| matches!(e.kind, TraceEventKind::Choose { .. }))
    );

    assert!(!cov.states.is_empty());
    assert!(!cov.handlers.is_empty());
    assert!(!cov.instructions.is_empty());
    assert!(!cov.branches.is_empty());
    assert!(cov.statements_pct(&code) > 0.0);
    assert!(cov.branches_pct(&code) > 0.0);

    // Replay of a buggy schedule reproduces the exact VmError and records TraceEventKind::Error.
    let buggy_src = r#"
machine Main {
    start state S {
        entry {
            var x: int;
            x = choose(1);
            assert x != 1, "boom on 1";
        }
    }
}
"#;
    let bug_code = compile_p_sources(&[("bug.p", buggy_src)]);
    let mut bug_rt = Runtime::new(bug_code.clone(), 0, reg.clone()).unwrap();
    let a0 = bug_rt.enabled_actions()[0];
    bug_rt.step(a0).unwrap();
    let a1 = bug_rt.enabled_actions()[1]; // choice = 1 -> triggers assert
    let orig_err = bug_rt.step(a1).unwrap_err();

    let (bug_trace, _bug_cov, replay_res) = ReplayDriver::replay(bug_code, 0, reg, &[a0, a1]);
    assert_eq!(replay_res.unwrap_err(), orig_err);
    assert!(
        bug_trace
            .events
            .iter()
            .any(|e| matches!(e.kind, TraceEventKind::Error { .. }))
    );
}

#[test]
fn handler_pauses_between_sends_and_between_specs_and_enqueue() {
    let src = r#"
event eSeen;
event eHidden;

spec Count observes eSeen {
    var n: int;
    start state S {
        on eSeen do { n = n + 1; }
    }
}

machine Box {
    start state S {
        ignore eSeen, eHidden;
    }
}

machine Main {
    start state S {
        entry {
            var b: machine;
            b = new Box();
            send b, eSeen;
            send b, eHidden;
            send b, eSeen;
        }
    }
}

test tc [main=Main]: assert Count in { Main, Box };
"#;
    let code = compile_p_sources(&[("pauses.p", src)]);
    let reg = Arc::new(ForeignRegistry::new());
    let mut rt = Runtime::new(code.clone(), 0, reg.clone()).unwrap();
    let main_id = rt.machines()[0].id;

    // (messages in Box, times the spec ran, sends listed by the step, specs ran in the step)
    let expected = [
        (0, 0, 0, false), // new Box, then a pause before the first observed send
        (0, 1, 0, true),  // the spec runs, the message is not in the queue yet
        (1, 1, 1, false), // it is now; pause before the next send
        (2, 1, 1, false), // nothing observes eHidden, so it is one step
        (2, 2, 0, true),
        (3, 2, 1, false),
    ];
    for (i, (queued, seen, sends, specs_ran)) in expected.into_iter().enumerate() {
        assert!(i == 0 || rt.is_mid_handler(main_id), "step {i}");
        let before = rt.state_hash_u128();
        let meta = rt.step(StepAction::RunActor(main_id)).unwrap();
        assert_eq!(rt.machines()[1].queue.len(), queued, "step {i}");
        assert_eq!(rt.monitors()[0].fields[0], Value::Int(seen), "step {i}");
        assert_eq!(meta.sends.len(), sends, "step {i}");
        assert_eq!(meta.reads_shared_spec, specs_ran, "step {i}");
        assert_eq!(
            matches!(rt.machines()[0].stage, MachineStage::SendInFlight { .. }),
            specs_ran,
            "step {i}"
        );

        // Every pause is part of the state: hash, full hash and canonical encoding agree.
        assert_ne!(rt.state_hash_u128(), before, "step {i}");
        assert_eq!(incremental_state_hash(&mut rt), hash_full(&rt), "step {i}");
        let bytes = encode_canonical(&rt);
        let mut back = decode_canonical(code.clone(), reg.clone(), &bytes).unwrap();
        assert_eq!(encode_canonical(&back), bytes, "step {i}");
        assert_eq!(back.state_hash_u128(), rt.state_hash_u128(), "step {i}");
        assert_eq!(back.enabled_actions(), rt.enabled_actions(), "step {i}");
    }
    assert!(!rt.is_mid_handler(main_id));
}

// ============================================================================
// 6. DF-2 Formal Semantics, Bisimulation & Telemetry Regression Suite
// ============================================================================

/// Helper: exhaustive BFS over `Runtime` (capped at `max_states`) returning the first `VmError` found.
fn bfs_find_first_error(
    code: Arc<Code>,
    plan_idx: usize,
    reg: Arc<ForeignRegistry>,
    max_states: usize,
) -> Option<VmError> {
    use std::collections::{HashSet, VecDeque};

    let mut init = Runtime::new(code, plan_idx, reg).expect("Runtime::new");
    let mut visited: HashSet<Box<[u8]>> = HashSet::new();
    visited.insert(encode_state_key(&init, true));
    let mut queue = VecDeque::new();
    queue.push_back(init.clone());
    // Also exercise state_hash_u128 sanity on init
    let _ = init.state_hash_u128();

    while let Some(cur) = queue.pop_front() {
        for act in cur.enabled_actions() {
            let mut next = cur.clone();
            match next.step(act) {
                Err(err) => return Some(err),
                Ok(_) => {
                    let key = encode_state_key(&next, true);
                    if visited.insert(key) {
                        if visited.len() >= max_states {
                            return None;
                        }
                        queue.push_back(next);
                    }
                }
            }
        }
    }
    None
}

#[test]
fn c1_canonical_utf8_set_map_and_choose_bisimulation() {
    // Exact FA-2 C1 counterexample: two interleavings intern "alpha" and "beta" in opposite order,
    // yet both MUST produce canonical UTF-8 sorted set ["alpha", "beta"], canonical map key order,
    // canonical choose(s) / choose(m) ordering, and identical hashes + state keys!
    let src = r#"
event eAdd: string;

machine Collector {
    var s: set[string];
    var mp: map[string, int];
    var count: int;

    start state Wait {
        on eAdd do (k: string) {
            s += (k);
            mp[k] = count;
            count = count + 1;
            if (count == 2) {
                assert s[0] == "alpha", format("expected alpha first, got {0}", s[0]);
                assert s[1] == "beta", format("expected beta second, got {0}", s[1]);
                assert keys(mp)[0] == "alpha";
                assert keys(mp)[1] == "beta";
                goto Pick;
            }
        }
    }

    state Pick {
        entry {
            var pickedSet: string;
            var pickedMap: string;
            pickedSet = choose(s);
            pickedMap = choose(mp);
            assert pickedSet == "alpha" || pickedSet == "beta";
            assert pickedMap == "alpha" || pickedMap == "beta";
        }
    }
}

machine SenderAlpha {
    start state S {
        entry (c: Collector) {
            send c, eAdd, format("alp{0}", "ha");
        }
    }
}

machine SenderBeta {
    start state S {
        entry (c: Collector) {
            send c, eAdd, format("be{0}", "ta");
        }
    }
}

machine Main {
    start state S {
        entry {
            var c: Collector;
            c = new Collector();
            new SenderAlpha(c);
            new SenderBeta(c);
        }
    }
}
"#;
    let code = compile_p_sources(&[("c1_bisim.p", src)]);
    let reg = Arc::new(ForeignRegistry::new());

    // Exhaustively check that NO interleaving violates `assert s[0] == "alpha"`.
    let err = bfs_find_first_error(code.clone(), 0, reg.clone(), 2_000);
    assert!(
        err.is_none(),
        "C1: canonical UTF-8 ordering must never fail: {err:?}"
    );

    // Drive both opposite arrival orders to `Pick` (WaitingChoose on `choose(s)`) and compare hashes/keys.
    let drive_order = |beta_first: bool| -> Runtime {
        let mut rt = Runtime::new(code.clone(), 0, reg.clone()).unwrap();
        // Main spawns Collector (1), SenderAlpha (2), SenderBeta (3).
        rt.step(StepAction::RunActor(MachineInstanceId(0))).unwrap();
        // Collector enters Wait.
        rt.step(StepAction::RunActor(MachineInstanceId(1))).unwrap();
        let (first, second) = if beta_first {
            (MachineInstanceId(3), MachineInstanceId(2))
        } else {
            (MachineInstanceId(2), MachineInstanceId(3))
        };
        rt.step(StepAction::RunActor(first)).unwrap();
        rt.step(StepAction::RunActor(MachineInstanceId(1))).unwrap();
        rt.step(StepAction::RunActor(second)).unwrap();
        rt.step(StepAction::RunActor(MachineInstanceId(1))).unwrap();
        rt
    };

    let mut rt_ab = drive_order(false);
    let mut rt_ba = drive_order(true);

    // At Pick's `choose(s)`, choice 0 must resolve to `"alpha"` and choice 1 to `"beta"` on BOTH paths.
    for rt in [&rt_ab, &rt_ba] {
        let MachineStage::WaitingChoose { choices, .. } = &rt.machines()[1].stage else {
            panic!("expected Collector in WaitingChoose");
        };
        assert_eq!(choices.len(), 2);
        let c0 = choices.resolve(0).unwrap();
        let c1 = choices.resolve(1).unwrap();
        assert_eq!(c0.format_display(rt.strings(), rt.code()), "alpha");
        assert_eq!(c1.format_display(rt.strings(), rt.code()), "beta");
    }

    // Also test direct identical state equivalence (same map values, opposite interning order).
    let eq_src = r#"
machine Main {
    var s: set[string];
    var mp: map[string, int];
    start state S {
        entry {
            var b: bool;
            b = choose();
            if (b) {
                s += (format("be{0}", "ta"));
                s += (format("alp{0}", "ha"));
                mp[format("be{0}", "ta")] = 2;
                mp[format("alp{0}", "ha")] = 1;
            } else {
                s += (format("alp{0}", "ha"));
                s += (format("be{0}", "ta"));
                mp[format("alp{0}", "ha")] = 1;
                mp[format("be{0}", "ta")] = 2;
            }
            assert s[0] == "alpha";
            assert s[1] == "beta";
        }
    }
}
"#;
    let eq_code = compile_p_sources(&[("c1_eq.p", eq_src)]);
    let mut r0 = Runtime::new(eq_code.clone(), 0, reg.clone()).unwrap();
    r0.step(StepAction::RunActor(MachineInstanceId(0))).unwrap();
    let mut r1 = r0.clone();
    r0.step(StepAction::Choose {
        actor: MachineInstanceId(0),
        choice: 0,
    })
    .unwrap();
    r1.step(StepAction::Choose {
        actor: MachineInstanceId(0),
        choice: 1,
    })
    .unwrap();
    assert_eq!(r0.state_hash_u128(), r1.state_hash_u128());
    assert_eq!(hash_full(&r0), hash_full(&r1));
    assert_eq!(encode_state_key(&r0, true), encode_state_key(&r1, true));

    // Codec round-trip preserves canonical ordering and hashes.
    let snap = encode_canonical(&rt_ba);
    let mut decoded = decode_canonical(code, reg, &snap).unwrap();
    assert_eq!(decoded.state_hash_u128(), rt_ba.state_hash_u128());
    assert_eq!(
        encode_state_key(&decoded, true),
        encode_state_key(&rt_ba, true)
    );
    let _ = rt_ab.state_hash_u128();
}

#[test]
fn c2_unhandled_halt_executes_exit_handler_and_survives_codec_roundtrip() {
    // Unhandled `raise halt;` AND sent `halt` must run `exit { announce eCleanup; }` before halting,
    // and `TransitionCont::HaltAfterExit` must survive canonical codec & hashing if `exit` suspends.
    let src = r#"
event eCleanup;

spec MustCleanup observes eCleanup {
    start hot state Pending {
        on eCleanup goto Cleaned;
    }
    cold state Cleaned {}
}

machine Worker {
    start state Active {
        entry {
            raise halt;
        }
        exit {
            var x: int;
            x = choose(1);
            announce eCleanup;
        }
    }
}

test tc [main=Worker]:
    assert MustCleanup in { Worker };
"#;
    let code = compile_p_sources(&[("c2_halt_exit.p", src)]);
    let reg = Arc::new(ForeignRegistry::new());
    let mut rt = Runtime::new(code.clone(), 0, reg.clone()).unwrap();
    let worker_id = rt.machines()[0].id;

    // Step 1: Worker runs entry -> `raise halt` -> pushes `exit` with `HaltAfterExit`, suspends on `choose(1)`.
    rt.step(StepAction::RunActor(worker_id)).unwrap();
    assert!(
        !rt.machines()[0].halted,
        "Worker must not halt before exit finishes"
    );
    assert!(matches!(
        rt.machines()[0].stage,
        MachineStage::WaitingChoose {
            cont: TransitionCont::HaltAfterExit,
            ..
        }
    ));

    // Codec round-trip + full/incremental hash parity while suspended in `HaltAfterExit`!
    let bytes = encode_canonical(&rt);
    let mut decoded = decode_canonical(code, reg, &bytes).expect("decode HaltAfterExit");
    assert_eq!(decoded.state_hash_u128(), rt.state_hash_u128());
    assert_eq!(hash_full(&decoded), hash_full(&rt));
    assert_eq!(
        encode_state_key(&decoded, true),
        encode_state_key(&rt, true)
    );

    // Step 2: resolve choose -> `exit` announces `eCleanup` -> `HaltAfterExit` halts Worker!
    let meta = decoded
        .step(StepAction::Choose {
            actor: worker_id,
            choice: 1,
        })
        .unwrap();
    assert!(decoded.machines()[0].halted);
    assert_eq!(
        decoded.is_accepting_or_hot(),
        TemperatureSummary {
            any_hot: false,
            all_cold: true
        }
    );
    assert!(
        !meta.cold_visited_monitors.is_empty(),
        "MustCleanup must visit cold state Cleaned via exit handler on halt"
    );
}

#[test]
fn c3_halt_during_waiting_receive_follows_the_rule_of_the_state() {
    // (a) Exact FA-2 C3 counterexample: Worker blocked in `receive` inside state with `on halt goto Cleanup;`.
    let src_goto = r#"
event eNever;
event eCleaned;

spec CleanupSpec observes eCleaned {
    start hot state Waiting {
        on eCleaned goto Done;
    }
    cold state Done {}
}

machine Worker {
    start state Busy {
        entry {
            receive {
                case eNever: {}
            }
        }
        on halt goto Cleanup;
    }
    state Cleanup {
        entry {
            announce eCleaned;
        }
    }
}

machine Main {
    start state S {
        entry {
            var w: Worker;
            w = new Worker();
            send w, halt;
        }
    }
}

test tc [main=Main]:
    assert CleanupSpec in { Main, Worker };
"#;
    let code_g = compile_p_sources(&[("c3_goto.p", src_goto)]);
    let reg = Arc::new(ForeignRegistry::new());
    let mut rt = Runtime::new(code_g, 0, reg.clone()).unwrap();
    let main_id = rt.machines()[0].id;
    // Main spawns Worker, yields.
    rt.step(StepAction::RunActor(main_id)).unwrap();
    let worker_id = rt.machines()[1].id;
    // Worker enters Busy -> blocks in WaitingReceive.
    rt.step(StepAction::RunActor(worker_id)).unwrap();
    assert!(matches!(
        rt.machines()[1].stage,
        MachineStage::WaitingReceive { .. }
    ));
    // Main sends `halt` to Worker.
    rt.step(StepAction::RunActor(main_id)).unwrap();
    // Worker dequeues `halt` during WaitingReceive -> transitions to Cleanup (ALIVE, NOT halted!).
    rt.step(StepAction::RunActor(worker_id)).unwrap();
    assert!(
        !rt.machines()[1].halted,
        "C3: on halt goto Cleanup must NOT halt Worker"
    );
    assert_eq!(
        rt.is_accepting_or_hot(),
        TemperatureSummary {
            any_hot: false,
            all_cold: true
        }
    );

    // (b) Taking `halt` abandons the waiting handler, also if the state ignores `halt`: Worker is
    //     idle again and `eResume` has no handler (`Docs/p4-rust/SEMANTICS.md`, 2.8).
    let src_ign = r#"
event eResume;
machine Worker {
    var resumed: bool;
    start state S {
        ignore halt;
        entry {
            receive {
                case eResume: {
                    resumed = true;
                }
            }
        }
    }
}
machine Main {
    start state S {
        entry {
            var w: Worker;
            w = new Worker();
            send w, halt;
            send w, eResume;
        }
    }
}
"#;
    let code_i = compile_p_sources(&[("c3_ignore.p", src_ign)]);
    let mut rt_i = Runtime::new(code_i, 0, reg.clone()).unwrap();
    // Main creates Worker (yields), Worker blocks in receive.
    rt_i.step(StepAction::RunActor(MachineInstanceId(0)))
        .unwrap();
    rt_i.step(StepAction::RunActor(MachineInstanceId(1)))
        .unwrap();
    // Main sends halt (yields), Worker takes and ignores it.
    rt_i.step(StepAction::RunActor(MachineInstanceId(0)))
        .unwrap();
    rt_i.step(StepAction::RunActor(MachineInstanceId(1)))
        .unwrap();
    assert!(!rt_i.machines()[1].halted);
    assert!(matches!(rt_i.machines()[1].stage, MachineStage::Idle));
    rt_i.step(StepAction::RunActor(MachineInstanceId(0)))
        .unwrap();
    assert!(matches!(
        rt_i.step(StepAction::RunActor(MachineInstanceId(1))),
        Err(VmError::UnhandledEvent { .. })
    ));
    assert_eq!(rt_i.machines()[1].fields[0], Value::Bool(false));

    // (c) Incoming `halt` while `exit` is blocked in `receive` must halt immediately without double-running `exit`!
    let src_exit_recv = r#"
event eNever;
event eGo;
machine Worker {
    var exitCount: int;
    start state S1 {
        on eGo goto S2;
        exit {
            exitCount = exitCount + 1;
            assert exitCount == 1, "exit ran twice!";
            receive {
                case eNever: {}
            }
        }
    }
    state S2 {}
}
machine Main {
    start state S {
        entry {
            var w: Worker;
            w = new Worker();
            send w, eGo;
            send w, halt;
        }
    }
}
"#;
    let code_e = compile_p_sources(&[("c3_exit_recv.p", src_exit_recv)]);
    let mut rt_e = Runtime::new(code_e, 0, reg).unwrap();
    while let Some(act) = rt_e.enabled_actions().first().copied() {
        rt_e.step(act).unwrap();
    }
    assert!(rt_e.machines()[1].halted);
    assert_eq!(rt_e.machines()[1].fields[0], Value::Int(1));
}

#[test]
fn a_test_gives_its_driver_and_specs_their_arguments() {
    let src = r#"
event eGo: int;
spec Late(most: int, name: string) observes eGo {
    var n: int;
    start state S { entry { n = most + 1; } ignore eGo; }
}
spec Early(all: seq[int]) observes eGo { ignore eGo; }
fun Up(n: int): seq[int] {
    var all: seq[int];
    while (sizeof(all) < n) { all += (sizeof(all), n); }
    return all;
}
machine Driver(count: int, strict: bool) { entry { announce eGo, count; } }
test tcGo(n: int in [1, 2], s: bool in [true]) {
    system { Driver };
    main Driver(strict = s, count = 10 * n);
    check Early(Up(n));
    check Late(name = format("limit {0}", n), most = n), Late(-1, "x");
}
"#;
    let code = compile_p_sources(&[("test_block.p", src)]);
    let registry = || Arc::new(ForeignRegistry::new());
    let (plan, _) = code.plan_by_name("tcGo_n_2_s_true").unwrap();
    let mut rt = Runtime::new(Arc::clone(&code), plan, registry()).unwrap();

    // The specs run in the order in which the program declares them.
    let shown = |rt: &Runtime, fields: &[Value]| -> Vec<String> {
        let show = |v: &Value| v.format_display(rt.strings(), &code);
        fields.iter().map(show).collect()
    };
    let specs: Vec<Vec<String>> = (rt.monitors().iter())
        .map(|m| shown(&rt, &m.fields))
        .collect();
    assert_eq!(
        specs,
        [
            vec!["2", "limit 2", "3"],
            vec!["-1", "x", "0"],
            vec!["[2, 2]"]
        ]
    );
    assert_eq!(rt.machines().len(), 1);
    assert_eq!(shown(&rt, &rt.machines()[0].fields), ["20", "true"]);
    assert_eq!(hash_full(&rt), incremental_state_hash(&mut rt));

    // A log monitor asks for the arguments alone.
    let (args, strings) = Runtime::spec_arguments(Arc::clone(&code), plan, registry()).unwrap();
    let args: Vec<String> = (args.iter())
        .map(|args| args.format_display(&strings, &code))
        .collect();
    assert_eq!(
        args,
        [
            "(most = 2, name = limit 2)",
            "(most = -1, name = x)",
            "(all = [2, 2])"
        ]
    );
}

#[test]
fn the_arguments_of_a_test_do_not_count_as_covered_code() {
    let src = |arg: &str| {
        format!(
            "machine Driver(count: int, loud: bool) {{
                 entry {{ if (count > 1) {{ print \"many\"; }} }}
             }}
             test tcA {{ system {{ Driver }}; main Driver({arg}); }}"
        )
    };
    let coverage = |arg: &str| {
        let code = compile_p_sources(&[("coverage.p", &src(arg))]);
        let main = [StepAction::RunActor(MachineInstanceId(0))];
        let registry = Arc::new(ForeignRegistry::new());
        let (_, coverage, outcome) = ReplayDriver::replay(Arc::clone(&code), 0, registry, &main);
        outcome.unwrap();
        (coverage.statements_pct(&code), coverage.branches_pct(&code))
    };
    let short = coverage("2, true");
    assert_eq!(short, (100.0, 50.0));
    // `||` skips its right side, but that is no branch of the model.
    assert_eq!(coverage("1 + 1, true || 2 == 3"), short);
}

#[test]
fn a_machine_has_its_parameters_before_its_entry_code_runs() {
    let src = r#"
machine Worker(id: int, parent: machine, tags: seq[int]) {
    var n: int;
    start state S { entry { n = id + 1; } }
}
machine Main {
    start state S {
        entry {
            var tags: seq[int];
            tags += (0, 7);
            new Worker(4, this, tags);
            tags += (1, 8);
            new Worker(tags = tags, parent = this, id = 5);
        }
    }
}
"#;
    let code = compile_p_sources(&[("parameters.p", src)]);
    let mut rt = Runtime::new(code, 0, Arc::new(ForeignRegistry::new())).unwrap();
    let main = MachineInstanceId(0);
    while rt.machines().len() < 3 {
        rt.step(StepAction::RunActor(main)).unwrap();
    }
    let fields = |rt: &Runtime, i: usize| rt.machines()[i].fields.to_vec();
    let created = |id: i64, tags: &[i64], n: i64| {
        let tags = tags.iter().map(|&t| Value::Int(t)).collect::<Vec<_>>();
        vec![
            Value::Int(id),
            Value::Machine(main),
            Value::Seq(Rc::new(tags)),
            Value::Int(n),
        ]
    };
    // The entry code, which sets `n`, has not run.
    assert_eq!(fields(&rt, 1), created(4, &[7], 0));
    assert_eq!(fields(&rt, 2), created(5, &[7, 8], 0));
    assert_eq!(hash_full(&rt), incremental_state_hash(&mut rt));
    rt.step(StepAction::RunActor(MachineInstanceId(2))).unwrap();
    assert_eq!(fields(&rt, 1), created(4, &[7], 0));
    assert_eq!(fields(&rt, 2), created(5, &[7, 8], 6));
    assert_eq!(hash_full(&rt), incremental_state_hash(&mut rt));
}

#[test]
fn c4_yield_on_comm_exposes_all_three_interleaving_counterexamples() {
    let reg = Arc::new(ForeignRegistry::new());

    // (a) Spec monitor race: `new B(); send b, eReq; announce eAfter;` vs B's `announce eBefore;`.
    let src_spec_race = r#"
event eReq;
event eBefore;
event eAfter;

spec OrderSpec observes eBefore, eAfter {
    var sawAfter: bool;
    start state S {
        on eAfter do {
            sawAfter = true;
        }
        on eBefore do {
            assert sawAfter, "C4a: B announced eBefore before Main announced eAfter!";
        }
    }
}

machine B {
    start state S {
        on eReq do {
            announce eBefore;
        }
    }
}

machine Main {
    start state S {
        entry {
            var b: B;
            b = new B();
            send b, eReq;
            announce eAfter;
        }
    }
}

test tc [main=Main]:
    assert OrderSpec in { Main, B };
"#;
    let err_a = bfs_find_first_error(
        compile_p_sources(&[("c4a.p", src_spec_race)]),
        0,
        reg.clone(),
        500,
    );
    assert!(
        matches!(err_a, Some(VmError::AssertionFailed { ref message, .. }) if message.contains("C4a")),
        "C4a spec race must be exposed by default yield_on_comm: {err_a:?}"
    );

    // (b) 3-machine FIFO inversion: `send c, eTrig, b; send b, e1;` vs C's `send b, e2;`.
    let src_fifo_inv = r#"
event eTrig: B;
event e1;
event e2;

machine B {
    var got1: bool;
    start state S {
        on e1 do { got1 = true; }
        on e2 do { assert got1, "C4b: e2 arrived at B before e1!"; }
    }
}

machine C {
    start state S {
        on eTrig do (b: B) {
            send b, e2;
        }
    }
}

machine Main {
    start state S {
        entry {
            var b: B;
            var c: C;
            b = new B();
            c = new C();
            send c, eTrig, b;
            send b, e1;
        }
    }
}
"#;
    let err_b = bfs_find_first_error(
        compile_p_sources(&[("c4b.p", src_fifo_inv)]),
        0,
        reg.clone(),
        500,
    );
    assert!(
        matches!(err_b, Some(VmError::AssertionFailed { ref message, .. }) if message.contains("C4b")),
        "C4b 3-machine FIFO inversion must be exposed by default yield_on_comm: {err_b:?}"
    );

    // (c) `receive { case null }`: `b = new B(); send b, eF;` where B can hit `case null` before `send b, eF;`.
    let src_recv_null = r#"
event eF;

machine B {
    start state S {
        entry {
            receive {
                case eF: {}
                case null: {
                    assert false, "C4c: B took null receive before Main sent eF!";
                }
            }
        }
    }
}

machine Main {
    start state S {
        entry {
            var b: B;
            b = new B();
            send b, eF;
        }
    }
}
"#;
    let err_c = bfs_find_first_error(compile_p_sources(&[("c4c.p", src_recv_null)]), 0, reg, 500);
    assert!(
        matches!(err_c, Some(VmError::AssertionFailed { ref message, .. }) if message.contains("C4c")),
        "C4c receive case null interleaving must be exposed: {err_c:?}"
    );
}

#[test]
fn c5_inlined_helper_in_loop_resets_locals_at_runtime() {
    let src = r#"
machine Main {
    var total: int;
    fun addOnce(v: int) {
        var acc: int;
        acc = acc + v;
        total = total + acc;
    }
    start state S {
        entry {
            var i: int;
            while (i < 4) {
                addOnce(i);
                i = i + 1;
            }
            assert total == 6, format("expected 0+1+2+3=6, got {0}", total);
        }
    }
}
"#;
    let mut sm = SourceMap::new();
    let fid = sm.add_file("c5_e2e.p", src);
    let parsed = p_syntax::parse(fid, src);
    assert!(parsed.errors.is_empty());
    let (prog, sdiag) = p_sema::analyze(&sm, &[parsed.file], true);
    assert!(!sdiag.has_errors());
    let (core, irdiag) = lower(
        &prog,
        &LowerOptions {
            inline_machine_helpers: true,
            continue_on_error: true,
        },
    );
    assert!(!irdiag.has_errors());
    let code = compile_program(&core).unwrap();
    let mut rt = Runtime::new(code, 0, Arc::new(ForeignRegistry::new())).unwrap();
    rt.step(StepAction::RunActor(MachineInstanceId(0))).unwrap();
    assert_eq!(rt.machines()[0].fields[0], Value::Int(6));
}

#[test]
fn c7_goto_and_raise_inside_exit_or_transition_fn_rejected() {
    let reg = Arc::new(ForeignRegistry::new());

    // Base program with `S1 -> S2` (via entry goto or `on eGo goto S2 with { ... }`), `exit`, and `S3`.
    let base_src = r#"
event eGo;
event eOther;
machine Main {
    var exits: int;
    start state S1 {
        entry { goto S2; }
        on eOther do {}
        exit {
            exits = exits + 1;
            assert exits == 1;
        }
    }
    state S2 {}
    state S3 {}
}
"#;
    let base_code = compile_p_sources(&[("c7_base.p", base_src)]);
    let exit_fid = base_code.machines[0].states[0].exit.expect("S1 exit");
    let e_other_id = base_code
        .events
        .iter()
        .find(|e| e.name == "eOther")
        .unwrap()
        .id;

    // 1. `Instr::Goto(S3)` inside `exit` (`TransitionCont::AfterExit`) rejected!
    let mut c_goto_exit: Code = (*base_code).clone();
    {
        let f = &mut c_goto_exit.funs[exit_fid as usize];
        f.instructions = vec![Instr::Goto(2, None), Instr::Return(None)];
        f.spans = vec![f.span; 2];
    }
    let mut rt1 = Runtime::new(Arc::new(c_goto_exit), 0, reg.clone()).unwrap();
    let err1 = rt1
        .step(StepAction::RunActor(rt1.machines()[0].id))
        .unwrap_err();
    assert!(
        matches!(err1, VmError::InvalidOperation(ref s) if s.contains("goto")),
        "expected goto-in-exit error, got {err1:?}"
    );

    // 2. `Instr::Raise(eOther)` inside `exit` rejected!
    let mut c_raise_exit: Code = (*base_code).clone();
    let c_other = c_raise_exit.consts.len() as u32;
    c_raise_exit
        .consts
        .push(p_vm::code::CodeConst::Event(e_other_id));
    {
        let f = &mut c_raise_exit.funs[exit_fid as usize];
        f.num_regs = f.num_regs.max(1);
        f.instructions = vec![
            Instr::LoadConst(0, c_other),
            Instr::Raise(0, None),
            Instr::Return(None),
        ];
        f.spans = vec![f.span; 3];
    }
    let mut rt2 = Runtime::new(Arc::new(c_raise_exit), 0, reg.clone()).unwrap();
    let err2 = rt2
        .step(StepAction::RunActor(rt2.machines()[0].id))
        .unwrap_err();
    assert!(
        matches!(err2, VmError::InvalidOperation(ref s) if s.contains("raise")),
        "expected raise-in-exit error, got {err2:?}"
    );

    // 3. `Instr::Goto(S3)` inside transition function (`TransitionCont::AfterTransitionFn`) rejected!
    let tf_src = r#"
event eGo;
machine Main {
    var touched: bool;
    start state S1 {
        entry { raise eGo; }
        on eGo goto S2 with { touched = true; }
    }
    state S2 {}
    state S3 {}
}
"#;
    let tf_base = compile_p_sources(&[("c7_tf.p", tf_src)]);
    let mut c_goto_tf: Code = (*tf_base).clone();
    let e_go_id = c_goto_tf
        .events
        .iter()
        .find(|e| e.name == "eGo")
        .unwrap()
        .id;
    let Some(p_vm::code::StateActionCode::Goto {
        transition_fn: Some(tf_fid),
        ..
    }) = c_goto_tf.machines[0].states[0]
        .handlers
        .get(&e_go_id)
        .cloned()
    else {
        panic!("expected transition_fn");
    };
    {
        let f = &mut c_goto_tf.funs[tf_fid as usize];
        f.instructions = vec![Instr::Goto(2, None), Instr::Return(None)];
        f.spans = vec![f.span; 2];
    }
    let mut rt3 = Runtime::new(Arc::new(c_goto_tf), 0, reg.clone()).unwrap();
    let err3 = rt3
        .step(StepAction::RunActor(rt3.machines()[0].id))
        .unwrap_err();
    assert!(
        matches!(err3, VmError::InvalidOperation(ref s) if s.contains("goto")),
        "expected goto-in-tf error, got {err3:?}"
    );

    // 4. `raise halt` inside `exit` is no exception.
    let mut c_halt_exit: Code = (*base_code).clone();
    let c_halt = c_halt_exit.consts.len() as u32;
    c_halt_exit
        .consts
        .push(p_vm::code::CodeConst::Event(CODE_EVENT_HALT));
    {
        let f = &mut c_halt_exit.funs[exit_fid as usize];
        let tmp = f.num_regs;
        f.num_regs = tmp + 1;
        // Pop trailing `Return(None)` and append `raise halt;` after `exits = exits + 1; assert exits == 1;`.
        if matches!(f.instructions.last(), Some(Instr::Return(_))) {
            f.instructions.pop();
            f.spans.pop();
        }
        let sp = f.span;
        f.instructions.push(Instr::LoadConst(tmp, c_halt));
        f.spans.push(sp);
        f.instructions.push(Instr::Raise(tmp, None));
        f.spans.push(sp);
        f.instructions.push(Instr::Return(None));
        f.spans.push(sp);
    }
    let mut rt4 = Runtime::new(Arc::new(c_halt_exit), 0, reg).unwrap();
    let err4 = rt4
        .step(StepAction::RunActor(rt4.machines()[0].id))
        .unwrap_err();
    assert!(
        matches!(err4, VmError::InvalidOperation(ref s) if s.contains("raise")),
        "expected raise-in-exit error, got {err4:?}"
    );
}

#[test]
fn h1_runtime_uses_plan_main_interface_for_multi_interface_main_binding() {
    // When `Main` is bound to both `IAlias` and `Main` in `interface_def`, `Runtime::new` must
    // assign `Main`'s implicit interface (from `plan.main_interface`) so monitors attached to
    // `{ Main }` observe `Main`'s events!
    let src = r#"
event ePing;
interface IAlias() receives ePing;

spec WatchMain observes ePing {
    start hot state Waiting {
        on ePing goto Seen;
    }
    cold state Seen {}
}

machine Main receives ePing; {
    start state S {
        entry {
            announce ePing;
        }
        ignore ePing;
    }
}

test tc [main=Main]:
    union (rename Main to IAlias in { Main }), (assert WatchMain in { Main });
"#;
    let code = compile_p_sources(&[("h1_rt.p", src)]);
    let mut rt = Runtime::new(code, 0, Arc::new(ForeignRegistry::new())).unwrap();
    let main_id = rt.machines()[0].id;
    rt.step(StepAction::RunActor(main_id)).unwrap();
    assert_eq!(
        rt.is_accepting_or_hot(),
        TemperatureSummary {
            any_hot: false,
            all_cold: true
        },
        "H1: monitor attached to Main's implicit interface must observe Main's announcement"
    );
}

#[test]
fn h2_and_m4_dynamic_event_payload_validation_receives_and_monitor_announce() {
    let reg = Arc::new(ForeignRegistry::new());

    // 1. A send of an event held in a variable must have the declared payload: leaving it out is
    //    an error, not a default value (`Docs/p4-rust/SEMANTICS.md`, 10.5).
    let src_default = r#"
event eNum: int;
machine Main {
    var got: int;
    start state S {
        entry {
            var ev: event;
            got = -1;
            ev = eNum;
            send this, ev;
        }
        on eNum do (x: int) {
            got = x + 10;
            assert got == 10;
        }
    }
}
"#;
    let mut rt_def = Runtime::new(
        compile_p_sources(&[("h2_def.p", src_default)]),
        0,
        reg.clone(),
    )
    .unwrap();
    let err_def = rt_def
        .step(StepAction::RunActor(MachineInstanceId(0)))
        .unwrap_err();
    assert!(
        matches!(err_def, VmError::InvalidOperation(ref s) if s.contains("payload")),
        "expected a payload error, got {err_def:?}"
    );

    // 2. Dynamic `event`-var send with wrong payload type rejected!
    let src_bad_payload = r#"
event eNum: int;
machine Main {
    start state S {
        entry {
            var ev: event;
            ev = eNum;
            send this, ev, "not_an_int";
        }
        on eNum do (x: int) {}
    }
}
"#;
    let mut rt_bad = Runtime::new(
        compile_p_sources(&[("h2_bad.p", src_bad_payload)]),
        0,
        reg.clone(),
    )
    .unwrap();
    let err_bad = rt_bad
        .step(StepAction::RunActor(rt_bad.machines()[0].id))
        .unwrap_err();
    assert!(
        matches!(err_bad, VmError::InvalidOperation(ref s) if s.contains("payload")),
        "expected dynamic payload mismatch error, got {err_bad:?}"
    );

    // 3. Dynamic `announce halt;` rejected!
    let src_ann_halt = r#"
machine Main {
    start state S {
        entry {
            var ev: event;
            ev = halt;
            announce ev;
        }
    }
}
"#;
    let mut rt_ah = Runtime::new(
        compile_p_sources(&[("h2_ah.p", src_ann_halt)]),
        0,
        reg.clone(),
    )
    .unwrap();
    let err_ah = rt_ah
        .step(StepAction::RunActor(rt_ah.machines()[0].id))
        .unwrap_err();
    assert!(
        matches!(err_ah, VmError::InvalidOperation(ref s) if s.contains("halt")),
        "expected announce-halt error, got {err_ah:?}"
    );

    // 4. Dynamic `send` of an event outside target's explicit `receives` set rejected!
    let src_unlisted = r#"
event eAllowed;
event eForbidden;
machine Target receives eAllowed; {
    start state S {
        ignore eAllowed;
    }
}
machine Main {
    start state S {
        entry {
            var t: Target;
            var ev: event;
            t = new Target();
            ev = eForbidden;
            send t, ev;
        }
    }
}
"#;
    let mut rt_ul = Runtime::new(
        compile_p_sources(&[("h2_ul.p", src_unlisted)]),
        0,
        reg.clone(),
    )
    .unwrap();
    let err_ul = rt_ul
        .step(StepAction::RunActor(MachineInstanceId(0)))
        .unwrap_err();
    assert!(
        matches!(err_ul, VmError::InvalidOperation(ref s) if s.contains("receives set")),
        "expected explicit receives violation, got {err_ul:?}"
    );

    // 5. M4: Monitor attempting `Instr::Announce` is rejected with `InvalidOperation`.
    let src_mon = r#"
event eTrig;
spec BadMon observes eTrig {
    start state S {
        on eTrig do {}
    }
}
machine Main {
    start state S {
        entry { announce eTrig; }
    }
}
test tc [main=Main]: assert BadMon in { Main };
"#;
    let base_code = compile_p_sources(&[("m4_mon.p", src_mon)]);
    let mut mutated: Code = (*base_code).clone();
    let mon_def = mutated.machine_by_name("BadMon").unwrap();
    let mon_mid = mon_def.id;
    let e_trig_id = mutated
        .events
        .iter()
        .find(|e| e.name == "eTrig")
        .unwrap()
        .id;
    let Some(p_vm::code::StateActionCode::Do { handler }) = mutated.machines[mon_mid as usize]
        .states[0]
        .handlers
        .get(&e_trig_id)
        .cloned()
    else {
        panic!("expected Do handler on BadMon");
    };
    let const_idx = mutated.consts.len() as u32;
    mutated.consts.push(p_vm::code::CodeConst::Event(e_trig_id));
    let f = &mut mutated.funs[handler as usize];
    f.num_regs = f.num_regs.max(1);
    f.instructions = vec![
        Instr::LoadConst(0, const_idx),
        Instr::Announce(0, None),
        Instr::Return(None),
    ];
    f.spans = vec![f.span; 3];
    let mut rt_m4 = Runtime::new(Arc::new(mutated), 0, reg).unwrap();
    let main_m4 = rt_m4.machines()[0].id;
    let err_m4 = rt_m4.step(StepAction::RunActor(main_m4)).unwrap_err();
    assert!(
        matches!(err_m4, VmError::InvalidOperation(ref s) if s.contains("monitor")),
        "M4: monitor announce must be rejected, got {err_m4:?}"
    );
}

#[test]
fn h3_named_tuple_preserves_schema_in_equality_casts_defaults_and_codec() {
    let src = r#"
type tAB = (a: int, b: int);
type tPQ = (p: int, q: int);

machine Main {
    var nt: tAB;
    start state S {
        entry {
            var a1: any;
            var a2: any;
            var a3: any;
            var okCast: tAB;

            assert nt == (a = 0, b = 0);
            nt = (a = 1, b = 2);
            a1 = nt;
            a2 = (1, 2);
            a3 = (p = 1, q = 2);

            // NamedTuple != positional Tuple, and different schemas are NOT equal!
            assert a1 != a2;
            assert a1 != a3;
            assert a2 != a3;

            // Matching schema cast succeeds.
            okCast = a1 as tAB;
            assert okCast.a == 1 && okCast.b == 2;
        }
    }
}
"#;
    let code = compile_p_sources(&[("h3_ok.p", src)]);
    let reg = Arc::new(ForeignRegistry::new());
    let mut rt = Runtime::new(code.clone(), 0, reg.clone()).unwrap();
    rt.step(StepAction::RunActor(MachineInstanceId(0))).unwrap();
    assert!(matches!(rt.machines()[0].fields[0], Value::NamedTuple(_)));

    // Codec round-trip & hash parity on Value::NamedTuple.
    let bytes = encode_canonical(&rt);
    let mut decoded = decode_canonical(code, reg.clone(), &bytes).unwrap();
    assert_eq!(decoded.state_hash_u128(), rt.state_hash_u128());
    assert_eq!(hash_full(&decoded), hash_full(&rt));
    assert_eq!(
        encode_state_key(&decoded, true),
        encode_state_key(&rt, true)
    );

    // Mismatched NamedTuple schema cast `a as (p: int, q: int)` MUST fail at runtime!
    let src_bad_cast = r#"
machine Main {
    start state S {
        entry {
            var a: any;
            var bad: (p: int, q: int);
            a = (a = 1, b = 2);
            bad = a as (p: int, q: int);
        }
    }
}
"#;
    let mut rt_bad = Runtime::new(
        compile_p_sources(&[("h3_bad.p", src_bad_cast)]),
        0,
        reg.clone(),
    )
    .unwrap();
    let err = rt_bad
        .step(StepAction::RunActor(MachineInstanceId(0)))
        .unwrap_err();
    assert!(
        matches!(err, VmError::InvalidOperation(ref s) if s.contains("as")),
        "H3: casting (a:int,b:int) to (p:int,q:int) must fail, got {err:?}"
    );

    // Positional tuple cast to NamedTuple MUST also fail!
    let src_pos_to_named = r#"
machine Main {
    start state S {
        entry {
            var a: any;
            var bad: (a: int, b: int);
            a = (1, 2);
            bad = a as (a: int, b: int);
        }
    }
}
"#;
    let mut rt_pos =
        Runtime::new(compile_p_sources(&[("h3_pos.p", src_pos_to_named)]), 0, reg).unwrap();
    let err2 = rt_pos
        .step(StepAction::RunActor(MachineInstanceId(0)))
        .unwrap_err();
    assert!(
        matches!(err2, VmError::InvalidOperation(ref s) if s.contains("as")),
        "H3: casting positional tuple to named tuple must fail, got {err2:?}"
    );
}

#[test]
fn h4_runtime_permissions_eventset_narrow_interface_event_instance_and_data_foreign() {
    #[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
    struct OpaqueHandle(i64);
    impl PForeignValue for OpaqueHandle {
        fn encode_canonical(&self, out: &mut Vec<u8>) {
            out.extend_from_slice(&self.0.to_le_bytes());
        }
        fn type_name(&self) -> &'static str {
            "tHandle"
        }
    }
    let mut reg = ForeignRegistry::new();
    reg.register_type("tHandle", || Box::new(OpaqueHandle(7)));
    let reg = Arc::new(reg);

    // 1. `(this as any) as Worker` succeeds when instantiated via narrower interface `INarrow -> Worker`,
    //    AND `EventSet` checks actual machine receives!
    let src_perm = r#"
event eA;
event eB;
eventset esAB = { eA, eB };
interface INarrow() receives eA;

machine Worker receives eA, eB; {
    start state S {
        entry {
            var a: any;
            var selfRef: Worker;
            var esRef: esAB;
            a = this;
            selfRef = a as Worker;
            esRef = a as esAB;
            assert selfRef == this;
            assert esRef == this;
        }
        ignore eA, eB;
    }
}

machine Main {
    start state S {
        entry {
            var w: INarrow;
            w = new INarrow();
        }
    }
}

test tc [main=Main]:
    union { Main }, { Worker -> INarrow };
"#;
    let mut rt_p = Runtime::new(
        compile_p_sources(&[("h4_perm.p", src_perm)]),
        0,
        reg.clone(),
    )
    .unwrap();
    while let Some(act) = rt_p.enabled_actions().first().copied() {
        rt_p.step(act).unwrap();
    }

    // 2. Casting a machine that only receives `eA` to `eventset esAB = { eA, eB }` MUST fail!
    let src_es_fail = r#"
event eA;
event eB;
eventset esAB = { eA, eB };

machine OnlyA receives eA; {
    start state S {
        entry {
            var a: any;
            var bad: esAB;
            a = this;
            bad = a as esAB;
        }
        ignore eA;
    }
}
test tc [main=OnlyA]: { OnlyA };
"#;
    let mut rt_es = Runtime::new(
        compile_p_sources(&[("h4_es_fail.p", src_es_fail)]),
        0,
        reg.clone(),
    )
    .unwrap();
    assert!(matches!(
        rt_es.step(StepAction::RunActor(rt_es.machines()[0].id)),
        Err(VmError::InvalidOperation(_))
    ));

    // 3. `PType::Data` MUST reject `Value::Foreign(_)` (even nested in a NamedTuple)!
    let src_data_foreign = r#"
type tHandle;
machine Main {
    var h: tHandle;
    start state S {
        entry {
            var a: any;
            var d: data;
            a = (wrap = h, n = 1);
            d = a as data;
        }
    }
}
"#;
    let mut rt_df = Runtime::new(
        compile_p_sources(&[("h4_df.p", src_data_foreign)]),
        0,
        reg.clone(),
    )
    .unwrap();
    assert!(matches!(
        rt_df.step(StepAction::RunActor(rt_df.machines()[0].id)),
        Err(VmError::InvalidOperation(_))
    ));

    // 4. `PType::EventInstance(eA)` rejects `eB` even when a `ghost event` shifts dense runtime event IDs!
    let src_ev_inst = r#"
ghost event eGhost;
event eA;
event eB;
machine Main {
    start state S {
        entry {
            var a: any;
            a = eB;
        }
    }
}
"#;
    let mut sm = SourceMap::new();
    let fid = sm.add_file("h4_ev_inst.p", src_ev_inst);
    let parsed = p_syntax::parse(fid, src_ev_inst);
    let (prog, _) = p_sema::analyze(&sm, &[parsed.file], true);
    let (core, _) = lower(&prog, &LowerOptions::default());
    let e_a_hir_id = core.events.iter().find(|e| e.name == "eA").unwrap().id;
    let base = compile_program(&core).unwrap();
    let mut mutated: Code = (*base).clone();
    // Append `PType::EventInstance(eA)` and inject `CastAs` of `eB` to `EventInstance(eA)` in Main.entry.
    let ty_idx = mutated.types.len() as u32;
    mutated
        .types
        .push(p_ir::p_sema::ty::PType::EventInstance(e_a_hir_id));
    let e_b_code_id = mutated.events.iter().find(|e| e.name == "eB").unwrap().id;
    let e_a_code_id = mutated.events.iter().find(|e| e.name == "eA").unwrap().id;
    assert_ne!(
        e_a_hir_id.0, e_a_code_id,
        "ghost event must shift dense code ID"
    );
    let c_eb = mutated.consts.len() as u32;
    mutated
        .consts
        .push(p_vm::code::CodeConst::Event(e_b_code_id));
    let entry_fid = mutated.machines[0].states[0].entry.unwrap();
    let f = &mut mutated.funs[entry_fid as usize];
    f.num_regs = f.num_regs.max(2);
    f.instructions = vec![
        Instr::LoadConst(0, c_eb),
        Instr::CastAs(1, 0, ty_idx),
        Instr::Return(None),
    ];
    f.spans = vec![f.span; 3];
    let mut rt_ev = Runtime::new(Arc::new(mutated), 0, reg).unwrap();
    assert!(
        matches!(
            rt_ev.step(StepAction::RunActor(rt_ev.machines()[0].id)),
            Err(VmError::InvalidOperation(_))
        ),
        "H4: EventInstance(eA) must reject eB even when ghost events shift runtime IDs"
    );
}

/// `assume` about a function without a body holds or not as the test defines the function. Skipping
/// it would check runs that a proof leaves out.
#[test]
fn an_assumption_uses_the_definition_of_the_test() {
    let run = |define: &str| {
        let src = format!(
            "pure isValidNode(x: int): bool;
            machine Main {{
                var v: int;
                start state S {{
                    entry {{
                        {define}
                        v = 42;
                        assume isValidNode(v);
                        v = 43;
                    }}
                }}
            }}"
        );
        let code = compile_p_sources(&[("assume.p", &src)]);
        let mut rt = Runtime::new(code, 0, Arc::new(ForeignRegistry::new())).unwrap();
        let result = rt.step(StepAction::RunActor(rt.machines()[0].id));
        (result.map(|_| ()), rt.machines()[0].fields[0].clone())
    };
    assert_eq!(
        run("define isValidNode(x) = x > 0;"),
        (Ok(()), Value::Int(43))
    );
    let (result, _) = run("define isValidNode(x) = x > 42;");
    assert!(Runtime::is_assumption_failure(&result.unwrap_err()));
    let (result, _) = run("");
    let expected = "neither the test nor its driver defines 'isValidNode'";
    assert_eq!(result, Err(VmError::InvalidOperation(expected.to_string())));
}

#[test]
fn m3_and_m6_out_of_bounds_choose_preserves_stage_and_codec_rejects_invalid_fair_byte() {
    let src = r#"
machine Main {
    var x: int;
    start state S {
        entry {
            x = choose(1);
            assert x == 0 || x == 1;
        }
    }
}
"#;
    let code = compile_p_sources(&[("m3_m6.p", src)]);
    let reg = Arc::new(ForeignRegistry::new());
    let mut rt = Runtime::new(code.clone(), 0, reg.clone()).unwrap();
    let main_id = rt.machines()[0].id;
    rt.step(StepAction::RunActor(main_id)).unwrap();
    assert!(matches!(
        rt.machines()[0].stage,
        MachineStage::WaitingChoose { .. }
    ));

    // M3: Out-of-bounds choice must fail AND preserve WaitingChoose stage!
    let err = rt
        .step(StepAction::Choose {
            actor: main_id,
            choice: 99,
        })
        .unwrap_err();
    assert!(matches!(err, VmError::InvalidOperation(_)));
    assert!(
        matches!(rt.machines()[0].stage, MachineStage::WaitingChoose { .. }),
        "M3: failed Choose must preserve WaitingChoose stage"
    );

    // M6: In canonical snapshot layout, WaitingChoose ends with `[fair=0, ChooseDomain::Int=1, bound=2]`.
    let mut bytes = encode_canonical(&rt);
    let len = bytes.len();
    assert_eq!(&bytes[len - 3..], &[0u8, 1u8, 2u8]);
    bytes[len - 3] = 2; // invalid boolean byte
    let dec_err = decode_canonical(code, reg, &bytes);
    assert!(
        dec_err.is_err(),
        "M6: decode_canonical must reject invalid fair byte (2)"
    );

    // Subsequent valid choice 0 on `rt` still succeeds!
    rt.step(StepAction::Choose {
        actor: main_id,
        choice: 0,
    })
    .unwrap();
    assert_eq!(rt.machines()[0].fields[0], Value::Int(0));
}

#[test]
fn df3_transition_meta_records_transient_cold_visits_and_monitor_transitions() {
    // Spec monitor transitions Hot -> Cold -> Hot in a single step (`on eBounce goto ColdBounce`,
    // `ColdBounce { entry { goto HotWait; } }`), AND a scenario monitor transitions via `Do` + `goto`.
    let src = r#"
event eBounce;
event eScenarioStep;

spec BounceSpec observes eBounce {
    start hot state HotWait {
        on eBounce goto ColdBounce;
    }
    cold state ColdBounce {
        entry {
            goto HotWait;
        }
    }
}

scenario FlowScenario observes eScenarioStep {
    start hot state Init {
        on eScenarioStep do {
            goto Reached;
        }
    }
    cold state Reached {}
}

machine Main {
    start state S {
        entry {
            announce eBounce;
            announce eScenarioStep;
        }
    }
}

test tc [main=Main]:
    assert BounceSpec, FlowScenario in { Main };
"#;
    let code = compile_p_sources(&[("df3_hooks.p", src)]);
    let reg = Arc::new(ForeignRegistry::new());
    let mut rt = Runtime::new(code.clone(), 0, reg).unwrap();
    let main_id = rt.machines()[0].id;

    let bounce_mon_id = rt.monitors()[0].id;
    let scen_mon_id = rt.monitors()[1].id;
    let bounce_mdef = code.machine_by_name("BounceSpec").unwrap();
    let hot_state = bounce_mdef
        .states
        .iter()
        .find(|s| s.name == "HotWait")
        .unwrap()
        .id;
    let cold_state = bounce_mdef
        .states
        .iter()
        .find(|s| s.name == "ColdBounce")
        .unwrap()
        .id;
    let scen_mdef = code.machine_by_name("FlowScenario").unwrap();
    let reached_state = scen_mdef
        .states
        .iter()
        .find(|s| s.name == "Reached")
        .unwrap()
        .id;

    // Step 1: `announce eBounce` causes `BounceSpec` to bounce `HotWait -> ColdBounce -> HotWait`!
    // Even though `BounceSpec` ends in `HotWait` (`any_hot == true`), `cold_visited_monitors` MUST
    // contain `bounce_mon_id`, and `monitor_transitions` MUST record both `(bounce_mon_id, cold_state)`
    // and `(bounce_mon_id, hot_state)`.
    let meta1 = rt.step(StepAction::RunActor(main_id)).unwrap();
    assert!(rt.is_accepting_or_hot().any_hot);
    assert_eq!(meta1.cold_visited_monitors, vec![bounce_mon_id]);
    assert_eq!(
        meta1.monitor_transitions,
        vec![(bounce_mon_id, cold_state), (bounce_mon_id, hot_state)]
    );

    // Step 2: `announce eScenarioStep` transitions `FlowScenario` via `Do` handler `goto Reached`.
    // Scenario monitors are recorded in `monitor_transitions`, NOT `cold_visited_monitors`!
    let meta2 = rt.step(StepAction::RunActor(main_id)).unwrap();
    assert!(
        meta2.cold_visited_monitors.is_empty(),
        "scenario monitors must not appear in cold_visited_monitors"
    );
    assert_eq!(
        meta2.monitor_transitions,
        vec![(scen_mon_id, reached_state)]
    );
}
