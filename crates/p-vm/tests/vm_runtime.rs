//! End-to-end runtime, operational semantics, differential incremental-hash fuzz,
//! canonical codec round-trip, and deterministic replay tests for `p-vm` (Wave 2B `W2B-2`).

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use p_ir::{LowerOptions, lower};
use p_span::SourceMap;
use p_vm::VmStepper;
use p_vm::code::Code;
use p_vm::codec::{decode_canonical, decode_canonical_with, encode_canonical};
use p_vm::compile::compile_program;
use p_vm::foreign::{ForeignRegistry, PForeignValue};
use p_vm::hash::{hash_full, incremental_state_hash};
use p_vm::meta::{ActionKind, StepAction, TemperatureSummary, VmError};
use p_vm::replay::{ReplayDriver, TraceEventKind};
use p_vm::runtime::{MachineStage, Runtime, RuntimeConfig};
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
        "tcParameterizedMultipleClients_nClients_2",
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

    // `tcAbstractServer` exercises module interface binding (`BankServer -> AbstractBankServer`)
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
    start state Waiting {
        entry {
            send this, eSurprise, 7;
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
fn choose_is_strictly_exclusive_and_rejects_zero_or_empty() {
    // 1. choose(4) produces strictly {0, 1, 2, 3}, never 4.
    let src = r#"
machine Main {
    var picked: int;
    start state S {
        entry {
            picked = choose(4);
            assert picked >= 0 && picked < 4;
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

    // 2. choose(0) evaluates to 0 (matching `Feature3Exprs/Correct/chooseExpr1`),
    // while negative or > 10_000 bounds return InvalidOperation.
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
    // Run Main entry (creates Worker, sends ePing to self)
    let main_id = rt.machines()[0].id;
    rt.run_handler(StepAction::RunActor(main_id)).unwrap();
    // Run Worker entry first so Worker halts!
    let worker_id = rt.machines()[1].id;
    rt.step(StepAction::RunActor(worker_id)).unwrap();
    assert!(rt.machines()[1].halted);
    assert_eq!(rt.live_machine_count(), 1);
    // Now Main handles ePing and sends to halted Worker -> no error!
    rt.run_handler(StepAction::RunActor(main_id)).unwrap();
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

    // Step 1: Main executes entry:
    //   - `announce eStart` moves monitor to `hot` state Busy
    //   - `send this, eFinish` ALSO notifies monitor synchronously -> moves monitor to `warm` state Done!
    // Let's also check intermediate hot state with a two-step program below.
    let main_id = rt.machines()[0].id;
    let meta = rt.run_handler(StepAction::RunActor(main_id)).unwrap();
    assert!(meta.reads_shared_spec);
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
    rt3.run_handler(StepAction::RunActor(m3)).unwrap();
    assert_eq!(
        rt3.is_accepting_or_hot(),
        TemperatureSummary {
            any_hot: true,
            all_cold: false
        }
    );
    assert!(rt3.has_hot_monitor());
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
            writeOnlyField = choose(2);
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
    let act = rt_q.enabled_actions()[0];
    assert!(matches!(
        rt_q.run_handler(act),
        Err(VmError::QueueOverflow { .. })
    ));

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
            n = choose(3);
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
            x = choose(2);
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
