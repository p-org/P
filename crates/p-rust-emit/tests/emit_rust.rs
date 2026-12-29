//! End-to-end integration tests for `p-rust-emit`, including live `rustc --edition 2024`
//! compilation and execution of generated runtime-free Sans-I/O machines and native monitors.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use p_ir::{CoreProgram, LowerOptions};
use p_project::{LoadOptions, ProjectFs, load_project};
use p_rust_emit::{EmittedRust, RustEmitOptions, emit_rust};
use p_span::SourceMap;

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

struct StdProjectFs;

impl ProjectFs for StdProjectFs {
    fn read_to_string(&self, path: &str) -> Result<String, String> {
        std::fs::read_to_string(path).map_err(|e| e.to_string())
    }

    fn exists(&self, path: &str) -> bool {
        Path::new(path).exists()
    }

    fn is_dir(&self, path: &str) -> bool {
        Path::new(path).is_dir()
    }

    fn read_dir(&self, dir: &str) -> Result<Vec<String>, String> {
        let mut out = Vec::new();
        for entry in std::fs::read_dir(dir).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            out.push(entry.path().to_string_lossy().into_owned());
        }
        out.sort();
        Ok(out)
    }

    fn canonicalize(&self, path: &str) -> Result<String, String> {
        std::fs::canonicalize(path)
            .map(|p| p.to_string_lossy().into_owned())
            .map_err(|e| e.to_string())
    }
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

fn compile_source(name: &str, src: &str) -> CoreProgram {
    let mut sm = SourceMap::new();
    let fid = sm.add_file(name, src);
    let parsed = p_syntax::parse(fid, src);
    assert!(
        parsed.errors.is_empty(),
        "parse errors for {name}: {:?}",
        parsed.errors
    );
    let (prog, sdiag) = p_sema::analyze(&sm, &[parsed.file], true);
    assert!(
        !sdiag.has_errors(),
        "sema errors for {name}: {:?}",
        sdiag.diagnostics
    );
    let (core, irdiag) = p_ir::lower(
        &prog,
        &LowerOptions {
            inline_machine_helpers: false,
            continue_on_error: true,
        },
    );
    assert!(
        !irdiag.has_errors(),
        "ir errors for {name}: {:?}",
        irdiag.diagnostics
    );
    core
}

fn compile_project(rel_pproj: &str) -> CoreProgram {
    let pproj = repo_root().join(rel_pproj);
    let pproj_str = pproj.to_string_lossy().into_owned();
    let mut sm = SourceMap::new();
    let loaded = load_project(&StdProjectFs, &pproj_str, &LoadOptions::default())
        .unwrap_or_else(|diags| panic!("project load errors for {rel_pproj}: {diags:?}"));
    let mut files = Vec::new();
    for src_path in &loaded.p_files {
        let text = std::fs::read_to_string(src_path).expect("read .p file");
        let fid = sm.add_file(src_path.as_str(), &text);
        let parsed = p_syntax::parse(fid, &text);
        assert!(
            parsed.errors.is_empty(),
            "parse errors in {src_path}: {:?}",
            parsed.errors
        );
        files.push(parsed.file);
    }
    let (prog, sdiag) = p_sema::analyze(&sm, &files, true);
    assert!(
        !sdiag.has_errors(),
        "sema errors for {rel_pproj}: {:?}",
        sdiag.diagnostics
    );
    let (core, irdiag) = p_ir::lower(
        &prog,
        &LowerOptions {
            inline_machine_helpers: false,
            continue_on_error: true,
        },
    );
    assert!(
        !irdiag.has_errors(),
        "ir errors for {rel_pproj}: {:?}",
        irdiag.diagnostics
    );
    core
}

/// Writes an emitted Sans-I/O crate to a temp dir, compiles it with `rustc --edition 2024`,
/// optionally compiles and runs a test harness binary against the compiled `.rlib`.
fn compile_and_run_generated(tag: &str, emitted: &EmittedRust, harness_rs: Option<&str>) {
    let uniq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("p_rust_emit_test_{tag}_{pid}_{uniq}"));
    let src_dir = dir.join("src");
    std::fs::create_dir_all(&src_dir).expect("create temp crate src dir");

    std::fs::write(dir.join("Cargo.toml"), &emitted.cargo_toml).unwrap();
    std::fs::write(src_dir.join("lib.rs"), &emitted.lib_rs).unwrap();
    std::fs::write(src_dir.join("types.rs"), &emitted.types_rs).unwrap();
    std::fs::write(src_dir.join("machines.rs"), &emitted.machines_rs).unwrap();
    std::fs::write(src_dir.join("monitors.rs"), &emitted.monitors_rs).unwrap();

    let rlib_path = dir.join(format!("lib{}.rlib", emitted.crate_name));
    let lib_out = Command::new("rustc")
        .args([
            "--edition",
            "2024",
            "--crate-type",
            "lib",
            "-D",
            "warnings",
            "--crate-name",
            &emitted.crate_name,
        ])
        .arg(src_dir.join("lib.rs"))
        .arg("-o")
        .arg(&rlib_path)
        .output()
        .expect("invoke rustc for generated library");

    if !lib_out.status.success() {
        panic!(
            "rustc failed to compile generated crate '{}' in {}:\nstdout:\n{}\nstderr:\n{}\n--- types.rs ---\n{}\n--- machines.rs ---\n{}\n--- monitors.rs ---\n{}",
            emitted.crate_name,
            dir.display(),
            String::from_utf8_lossy(&lib_out.stdout),
            String::from_utf8_lossy(&lib_out.stderr),
            emitted.types_rs,
            emitted.machines_rs,
            emitted.monitors_rs,
        );
    }

    if let Some(harness) = harness_rs {
        let harness_file = dir.join("harness.rs");
        let bin_path = dir.join("harness_bin");
        std::fs::write(&harness_file, harness).unwrap();

        let bin_out = Command::new("rustc")
            .args(["--edition", "2024"])
            .arg("--extern")
            .arg(format!("{}={}", emitted.crate_name, rlib_path.display()))
            .arg(&harness_file)
            .arg("-o")
            .arg(&bin_path)
            .output()
            .expect("invoke rustc for test harness");

        assert!(
            bin_out.status.success(),
            "rustc failed to compile harness for '{}':\nstdout:\n{}\nstderr:\n{}",
            emitted.crate_name,
            String::from_utf8_lossy(&bin_out.stdout),
            String::from_utf8_lossy(&bin_out.stderr),
        );

        let run_out = Command::new(&bin_path)
            .output()
            .expect("execute compiled harness binary");

        assert!(
            run_out.status.success(),
            "harness binary failed for '{}':\nstdout:\n{}\nstderr:\n{}",
            emitted.crate_name,
            String::from_utf8_lossy(&run_out.stdout),
            String::from_utf8_lossy(&run_out.stderr),
        );
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn stateful_lock_server_compiles_and_executes_with_rustc() {
    let src = r#"
enum LockStatus {
    GRANTED = 1,
    RELEASED = 5
}

type tLockReq = (client: machine, ref: int);
type tLockResp = (status: LockStatus, match: int);

event eLockReq: tLockReq;
event eLockResp: tLockResp;
event eUnlock: machine;
event eAudit: int;
event eInternalDone;
ghost event eGhostTrace: int;

machine LockServer {
    var owner: machine;
    var grants: map[machine, int];
    var active: set[machine];
    var history: seq[int];
    ghost var ghostCount: int;

    fun recordGrant(c: machine, tag: int) {
        if (c in grants) {
            grants[c] = grants[c] + 1;
        } else {
            grants[c] = 1;
        }
        active += (c);
        history += (sizeof(history), tag);
    }

    start state Free {
        on eLockReq do (req: tLockReq) {
            owner = req.client;
            ghostCount = ghostCount + 1;
            ghost send req.client, eGhostTrace, 999;
            recordGrant(req.client, req.ref);
            send req.client, eLockResp, (status = GRANTED, match = grants[req.client]);
            announce eAudit, grants[req.client];
            goto Locked;
        }

        ignore eUnlock;
    }

    state Locked {
        defer eLockReq;

        on eUnlock do (c: machine) {
            assert c == owner, format("only owner {0} may unlock, got {1}", owner, c);
            active -= (c);
            send c, eLockResp, (status = RELEASED, match = grants[c]);
            raise eInternalDone;
        }

        on eInternalDone goto Free;
    }
}

spec MutualExclusion observes eLockResp {
    var holders: int;

    start cold state Idle {
        on eLockResp do (resp: tLockResp) {
            if (resp.status == GRANTED) {
                holders = holders + 1;
                assert holders == 1, "double lock grant detected!";
                goto Held;
            } else {
                assert false, "release without grant!";
            }
        }
    }

    hot state Held {
        on eLockResp do (resp: tLockResp) {
            if (resp.status == RELEASED) {
                holders = holders - 1;
                assert holders == 0, "holder count mismatch";
                goto Idle;
            } else {
                assert false, "mutual exclusion violated: second grant while held!";
            }
        }
    }
}

scenario GrantThenRelease observes eLockResp {
    start hot state WaitingGrant {
        on eLockResp do (resp: tLockResp) {
            if (resp.status == GRANTED) {
                goto WaitingRelease;
            }
        }
    }

    hot state WaitingRelease {
        on eLockResp do (resp: tLockResp) {
            if (resp.status == RELEASED) {
                goto Done;
            }
        }
    }

    cold state Done {
        ignore eLockResp;
    }
}
"#;

    let core = compile_source("LockServer.p", src);
    let emitted = emit_rust(
        &core,
        &RustEmitOptions {
            crate_name: Some("lock_server_gen".to_string()),
            emit_machines: true,
            emit_monitors: true,
            p_observe_core_path: Some("../p-observe-core".to_string()),
        },
    )
    .expect("emit_rust");

    // Verify 100% ghost stripping
    assert!(!emitted.types_rs.contains("EGhostTrace"));
    assert!(!emitted.types_rs.contains("eGhostTrace"));
    assert!(!emitted.machines_rs.contains("ghostCount"));
    // Verify Rust keyword sanitization (`ref` -> `p_ref`, `match` -> `p_match`)
    assert!(emitted.types_rs.contains("pub p_ref: i64"));
    assert!(emitted.types_rs.contains("pub p_match: i64"));
    // Verify Cargo.toml includes optional p-observe feature when path is provided
    assert!(emitted.cargo_toml.contains("p-observe ="));
    assert!(
        emitted
            .monitors_rs
            .contains("impl p_observe_core::Monitor for MutualExclusionMonitor")
    );
    assert!(
        emitted
            .monitors_rs
            .contains("impl p_observe_core::Monitor for GrantThenReleaseMonitor")
    );

    let harness = r#"
use lock_server_gen::machines::{LockServer, LockServerState};
use lock_server_gen::monitors::{
    GrantThenReleaseMonitor, MutualExclusionMonitor, MutualExclusionState,
};
use lock_server_gen::types::{
    ELockReqPayload, ELockRespPayload, Effect, Event, LockStatus, MachineId, StepError,
};

fn main() {
    // 1. Test LockServer Sans-I/O state machine (including defer, raise, goto, map/set/seq, halt)
    let mut srv = LockServer::new(MachineId(1));
    assert_eq!(srv.state, LockServerState::Free);
    let init_fx = srv.start(None).expect("start ok");
    assert!(init_fx.is_empty());

    // Client 10 acquires lock
    let fx1 = srv
        .step(Event::ELockReq(ELockReqPayload {
            client: MachineId(10),
            p_ref: 42,
        }))
        .expect("grant to client 10");
    assert_eq!(srv.state, LockServerState::Locked);
    assert_eq!(srv.owner, MachineId(10));
    assert_eq!(srv.history, vec![42]);
    assert_eq!(
        fx1,
        vec![
            Effect::Send {
                target: MachineId(10),
                event: Event::ELockResp(ELockRespPayload {
                    status: LockStatus::GRANTED,
                    p_match: 1,
                }),
            },
            Effect::Announce {
                event: Event::EAudit(1),
            },
        ]
    );

    // Client 20 requests lock while Locked -> deferred!
    let fx2 = srv
        .step(Event::ELockReq(ELockReqPayload {
            client: MachineId(20),
            p_ref: 77,
        }))
        .expect("deferred client 20");
    assert!(fx2.is_empty());
    assert_eq!(srv.state, LockServerState::Locked);

    // Wrong client tries to unlock -> assertion failure!
    let err = srv
        .step(Event::EUnlock(MachineId(20)))
        .expect_err("wrong owner must fail assertion");
    assert!(matches!(err, StepError::AssertionFailed(_)));

    // Client 10 unlocks -> raises eInternalDone -> goto Free -> automatically drains deferred client 20!
    let fx3 = srv
        .step(Event::EUnlock(MachineId(10)))
        .expect("unlock by client 10");
    assert_eq!(srv.state, LockServerState::Locked);
    assert_eq!(srv.owner, MachineId(20));
    assert_eq!(srv.history, vec![42, 77]);
    assert_eq!(
        fx3,
        vec![
            Effect::Send {
                target: MachineId(10),
                event: Event::ELockResp(ELockRespPayload {
                    status: LockStatus::RELEASED,
                    p_match: 1,
                }),
            },
            Effect::Send {
                target: MachineId(20),
                event: Event::ELockResp(ELockRespPayload {
                    status: LockStatus::GRANTED,
                    p_match: 1,
                }),
            },
            Effect::Announce {
                event: Event::EAudit(1),
            },
        ]
    );

    // Halt event
    let fx_halt = srv.step(Event::Halt).expect("halt");
    assert!(srv.halted);
    assert_eq!(fx_halt, vec![Effect::Halt]);

    // 2. Test compiled native Rust `spec` monitor (`MutualExclusionMonitor`)
    let mut spec = MutualExclusionMonitor::new();
    assert!(!spec.is_scenario());
    assert!(spec.is_cold());
    assert!(!spec.is_hot());

    // Unobserved event is silently ignored
    spec.on_event(&Event::EAudit(1)).expect("unobserved ignored");
    assert!(!spec.observed_any);

    // Valid grant -> release trace
    spec.on_event(&Event::ELockResp(ELockRespPayload {
        status: LockStatus::GRANTED,
        p_match: 1,
    }))
    .expect("first grant ok");
    assert!(spec.observed_any);
    assert_eq!(spec.state, MutualExclusionState::Held);
    assert!(spec.is_hot());

    spec.on_event(&Event::ELockResp(ELockRespPayload {
        status: LockStatus::RELEASED,
        p_match: 1,
    }))
    .expect("release ok");
    assert_eq!(spec.state, MutualExclusionState::Idle);
    assert!(spec.is_cold());
    assert!(!spec.is_hot());

    // Invalid trace: two grants in a row -> AssertionFailed!
    spec.on_event(&Event::ELockResp(ELockRespPayload {
        status: LockStatus::GRANTED,
        p_match: 2,
    }))
    .expect("grant ok");
    let spec_err = spec
        .on_event(&Event::ELockResp(ELockRespPayload {
            status: LockStatus::GRANTED,
            p_match: 3,
        }))
        .expect_err("double grant must fail spec monitor");
    assert!(matches!(spec_err, StepError::AssertionFailed(_)));

    // 3. Test compiled native Rust `scenario` monitor (`GrantThenReleaseMonitor`)
    let mut scen = GrantThenReleaseMonitor::new();
    assert!(scen.is_scenario());
    assert!(scen.is_hot());
    assert!(!scen.is_cold());
    scen.on_event(&Event::ELockResp(ELockRespPayload {
        status: LockStatus::GRANTED,
        p_match: 1,
    }))
    .expect("scenario grant");
    assert!(!scen.is_cold());
    scen.on_event(&Event::ELockResp(ELockRespPayload {
        status: LockStatus::RELEASED,
        p_match: 1,
    }))
    .expect("scenario release");
    assert!(scen.is_cold());
    assert_eq!(scen.current_state_name(), "Done");

    // 4. Test enum i64 helpers
    assert_eq!(LockStatus::GRANTED.as_i64(), 1);
    assert_eq!(LockStatus::RELEASED.as_i64(), 5);
    assert_eq!(LockStatus::from_i64(5), Some(LockStatus::RELEASED));
    assert_eq!(LockStatus::from_i64(99), None);
}
"#;

    compile_and_run_generated("lock_server", &emitted, Some(harness));
}

#[test]
fn tutorial_distributed_lock_emits_compiles_and_runs() {
    let core = compile_project("Tutorial/Advanced/6_DistributedLock/DistributedLock.pproj");
    let emitted = emit_rust(
        &core,
        &RustEmitOptions {
            crate_name: Some("distributed_lock".to_string()),
            emit_machines: true,
            emit_monitors: true,
            p_observe_core_path: None,
        },
    )
    .expect("emit distributed lock");

    // Verification constructs (`Theorem`, `Proof`, `init-condition`) must be completely stripped
    assert!(!emitted.types_rs.contains("unique_holder"));
    assert!(!emitted.machines_rs.contains("inflight"));
    assert!(emitted.warnings.is_empty());

    let harness = r#"
use distributed_lock::machines::{Node, NodeState};
use distributed_lock::types::{EAcceptPayload, EGrantPayload, Effect, Event, MachineId};

fn main() {
    let mut n1 = Node::new(MachineId(1));
    let mut n2 = Node::new(MachineId(2));
    n1.start(None).unwrap();
    n2.start(None).unwrap();
    assert_eq!(n1.state, NodeState::Act);

    // Initialize n1 as epoch 1 lock holder
    n1.held = true;
    n1.epoch = 1;

    // Grant from n1 -> n2 at epoch 2
    let fx = n1
        .step(Event::EGrant(EGrantPayload {
            node: MachineId(2),
            epoch: 2,
        }))
        .unwrap();
    assert!(!n1.held);
    assert_eq!(
        fx,
        vec![Effect::Send {
            target: MachineId(2),
            event: Event::EAccept(EAcceptPayload {
                epoch: 2,
                source: MachineId(1),
            }),
        }]
    );

    // Deliver eAccept to n2
    let Effect::Send { event, .. } = fx.into_iter().next().unwrap() else {
        panic!("expected Send");
    };
    let fx2 = n2.step(event).unwrap();
    assert!(fx2.is_empty());
    assert!(n2.held);
    assert_eq!(n2.epoch, 2);
}
"#;

    compile_and_run_generated("distributed_lock", &emitted, Some(harness));
}

#[test]
fn tutorial_client_server_monitors_and_machines_compile_and_run() {
    let core = compile_project("Tutorial/1_ClientServer/ClientServer.pproj");
    let emitted = emit_rust(
        &core,
        &RustEmitOptions {
            crate_name: Some("client_server".to_string()),
            emit_machines: true,
            emit_monitors: true,
            p_observe_core_path: None,
        },
    )
    .expect("emit client server");

    // Both spec monitors must be emitted
    assert!(
        emitted
            .monitors_rs
            .contains("pub struct BankBalanceIsAlwaysCorrectMonitor")
    );
    assert!(
        emitted
            .monitors_rs
            .contains("pub struct GuaranteedWithDrawProgressMonitor")
    );
    // Non-deterministic `choose` in Client and blocking `receive` in ReadBankBalance emit warnings
    assert!(
        !emitted.warnings.is_empty(),
        "expected warnings for choose/receive in 1_ClientServer"
    );

    let harness = r#"
use std::collections::BTreeMap;
use client_server::machines::Database;
use client_server::monitors::{
    BankBalanceIsAlwaysCorrectMonitor, GuaranteedWithDrawProgressMonitor,
};
use client_server::types::{
    EReadQueryPayload, EReadQueryRespPayload, EUpdateQueryPayload, EWithDrawReqPayload,
    EWithDrawRespPayload, Effect, Event, MachineId, StepError, TWithDrawRespStatus,
};

fn main() {
    // 1. Run BankBalanceIsAlwaysCorrectMonitor & GuaranteedWithDrawProgressMonitor on valid trace
    let mut safety = BankBalanceIsAlwaysCorrectMonitor::new();
    let mut progress = GuaranteedWithDrawProgressMonitor::new();

    let mut init_bal = BTreeMap::new();
    init_bal.insert(1i64, 100i64);
    let init_ev = Event::ESpec_BankBalanceIsAlwaysCorrect_Init(init_bal.clone());
    safety.on_event(&init_ev).expect("safety init");
    progress.on_event(&init_ev).expect("progress ignores init");
    assert!(!progress.is_hot());

    let req = Event::EWithDrawReq(EWithDrawReqPayload {
        source: MachineId(10),
        accountId: 1,
        amount: 30,
        rId: 101,
    });
    safety.on_event(&req).expect("safety req");
    progress.on_event(&req).expect("progress req");
    assert!(progress.is_hot(), "pending request should make progress monitor hot");

    let good_resp = Event::EWithDrawResp(EWithDrawRespPayload {
        status: TWithDrawRespStatus::WITHDRAW_SUCCESS,
        accountId: 1,
        balance: 70,
        rId: 101,
    });
    safety.on_event(&good_resp).expect("safety accepts valid balance 70");
    progress.on_event(&good_resp).expect("progress resolves request 101");
    assert!(!progress.is_hot(), "all pending requests resolved");

    // 2. Feed a lying response (claims balance is 90 instead of 50 after withdrawing 20)
    let req2 = Event::EWithDrawReq(EWithDrawReqPayload {
        source: MachineId(10),
        accountId: 1,
        amount: 20,
        rId: 102,
    });
    safety.on_event(&req2).expect("safety req2");
    let bad_resp = Event::EWithDrawResp(EWithDrawRespPayload {
        status: TWithDrawRespStatus::WITHDRAW_SUCCESS,
        accountId: 1,
        balance: 90,
        rId: 102,
    });
    let err = safety
        .on_event(&bad_resp)
        .expect_err("safety monitor must catch lying bank balance");
    assert!(matches!(err, StepError::AssertionFailed(_)));

    // 3. Test Sans-I/O Database machine directly
    let mut db = Database::new(MachineId(2));
    db.start(Some(client_server::types::DatabaseInitPayload {
        server: MachineId(1),
        initialBalance: init_bal,
    }))
    .expect("db start");
    let fx_upd = db
        .step(Event::EUpdateQuery(EUpdateQueryPayload {
            accountId: 1,
            balance: 70,
        }))
        .expect("db update");
    assert!(fx_upd.is_empty());
    let fx_read = db
        .step(Event::EReadQuery(EReadQueryPayload { accountId: 1 }))
        .expect("db read");
    assert_eq!(
        fx_read,
        vec![Effect::Send {
            target: MachineId(1),
            event: Event::EReadQueryResp(EReadQueryRespPayload {
                accountId: 1,
                balance: 70,
            }),
        }]
    );
}
"#;

    compile_and_run_generated("client_server", &emitted, Some(harness));
}

#[test]
fn advanced_features_loops_tuples_casts_exits_compile_and_run() {
    let src = r#"
event eSum: seq[int];
event eJump: (int, string);
event eResult: int;

machine Worker {
    start state Ready {}
}

machine Accumulator {
    var total: int;
    var exitCount: int;
    var lastTag: string;
    var ratio: float;

    fun sumPositive(items: seq[int]) : int {
        var acc: int;
        var item: int;
        var i: int;
        foreach (item in items) {
            if (item < 0) {
                continue;
            }
            if (item == 999) {
                break;
            }
            acc = acc + item;
        }
        i = 0;
        while (i < 2) {
            acc = acc + 1;
            i = i + 1;
        }
        return acc;
    }

    start state Idle {
        exit {
            exitCount = exitCount + 1;
        }

        on eSum do (xs: seq[int]) {
            var w: Worker;
            w = new Worker();
            total = sumPositive(xs);
            ratio = (total to float) / 2.0;
            print format("total={0}", total);
            send w, eResult, total;
        }

        on eJump goto Active with (pair: (int, string)) {
            total = total + pair.0;
            lastTag = pair.1;
        }
    }

    state Active {
        on eSum do (xs: seq[int]) {
            goto Bonus, sumPositive(xs);
        }
    }

    state Bonus {
        entry (bonus: int) {
            total = total + bonus;
        }
    }
}
"#;

    let core = compile_source("Accumulator.p", src);
    let emitted = emit_rust(
        &core,
        &RustEmitOptions {
            crate_name: Some("accumulator_gen".to_string()),
            emit_machines: true,
            emit_monitors: false,
            p_observe_core_path: None,
        },
    )
    .expect("emit accumulator");

    assert!(emitted.monitors_rs.contains("emit_monitors = false"));

    let harness = r#"
use accumulator_gen::machines::{Accumulator, AccumulatorState};
use accumulator_gen::types::{Effect, Event, MachineId};

fn main() {
    let mut acc = Accumulator::new(MachineId(7));
    acc.start(None).unwrap();
    assert_eq!(acc.state, AccumulatorState::Idle);

    // sumPositive([10, -5, 20, 999, 100]) = 10 + 20 + 2 (while loop) = 32
    let fx = acc.step(Event::ESum(vec![10, -5, 20, 999, 100])).unwrap();
    assert_eq!(acc.total, 32);
    assert!((acc.ratio - 16.0).abs() < 1e-9);
    assert_eq!(
        fx,
        vec![
            Effect::Create {
                machine_type: "Worker",
                payload: None,
            },
            Effect::Print("total=32".to_string()),
            Effect::Send {
                target: MachineId(0),
                event: Event::EResult(32),
            },
        ]
    );

    // on eJump goto Active with (pair: (int, string)) runs exit of Idle once, then transition fn, then enters Active
    acc.step(Event::EJump((8, "ok".to_string()))).unwrap();
    assert_eq!(acc.state, AccumulatorState::Active);
    assert_eq!(acc.exitCount, 1);
    assert_eq!(acc.total, 40);
    assert_eq!(acc.lastTag, "ok");

    // In Active, eSum executes `goto Bonus, sumPositive([3])` -> bonus = 3 + 2 = 5 -> total = 45
    acc.step(Event::ESum(vec![3])).unwrap();
    assert_eq!(acc.state, AccumulatorState::Bonus);
    assert_eq!(acc.total, 45);
}
"#;

    compile_and_run_generated("accumulator", &emitted, Some(harness));
}

#[test]
fn helper_goto_transition_payload_recursive_event_map_errors_and_scenario_monitors_compile_and_run()
{
    let src = r#"
event eTrigger: int;
event eStep: int;
event eWrap: event;
event eWrapRec: (ev: event, tag: int);
event eMapInsert: (int, int);
event eMapRemove: int;

machine FlowAndMaps {
    var log: seq[int];
    var mp: map[int, int];
    var wrappedSeen: int;

    fun jumpViaHelper(v: int) {
        log += (sizeof(log), v);
        goto Target, v;
    }

    start state Start {
        on eTrigger do (v: int) {
            jumpViaHelper(v);
        }

        on eStep goto Target with (v: int) {
            log += (sizeof(log), v * 10);
        }

        on eWrap do (inner: event) {
            var tmp: event;
            tmp = inner;
            wrappedSeen = wrappedSeen + 1;
        }

        on eWrapRec do (r: (ev: event, tag: int)) {
            wrappedSeen = wrappedSeen + r.tag;
        }

        on eMapInsert do (kv: (int, int)) {
            mp += (kv.0, kv.1);
        }

        on eMapRemove do (k: int) {
            mp -= k;
        }
    }

    state Target {
        entry (receivedVal: int) {
            log += (sizeof(log), receivedVal + 1);
        }

        on eStep goto Start;
    }
}

scenario ColdStartScenario observes eStep {
    var seen: int;

    start cold state Initial {
        on eStep goto Done with (v: int) {
            seen = v;
        }
    }

    cold state Done {
        entry (v: int) {
            seen = seen + v;
        }
        ignore eStep;
    }
}

spec FailingInitSpec observes eStep {
    start state Bad {
        entry {
            assert false, "boom on start entry";
        }
        ignore eStep;
    }
}
"#;

    let core = compile_source("FlowAndMaps.p", src);
    let emitted = emit_rust(
        &core,
        &RustEmitOptions {
            crate_name: Some("flow_and_maps_gen".to_string()),
            emit_machines: true,
            emit_monitors: true,
            p_observe_core_path: None,
        },
    )
    .expect("emit FlowAndMaps");

    // Verify `p_observe_core::Monitor::finish()` requires `self.observed_any && self.is_cold()`.
    assert!(
        emitted
            .monitors_rs
            .contains("if self.init_error.is_none() && self.observed_any && self.is_cold()"),
        "scenario finish() must check observed_any && is_cold:\n{}",
        emitted.monitors_rs
    );
    // Verify recursive Event payloads are boxed in Event enum.
    assert!(
        emitted.types_rs.contains("EWrap(Box<Event>),"),
        "expected boxed EWrap(Box<Event>) in:\n{}",
        emitted.types_rs
    );
    assert!(
        emitted.types_rs.contains("EWrapRec(Box<EWrapRecPayload>),"),
        "expected boxed EWrapRec(Box<EWrapRecPayload>) in:\n{}",
        emitted.types_rs
    );

    let harness = r#"
use flow_and_maps_gen::machines::{FlowAndMaps, FlowAndMapsState};
use flow_and_maps_gen::monitors::{ColdStartScenarioMonitor, FailingInitSpecMonitor};
use flow_and_maps_gen::types::{EWrapRecPayload, Event, MachineId, StepError};

fn main() {
    // 1. Helper method triggering `goto` (exercises `{flow}::Enter(_g)` arm)
    let mut m1 = FlowAndMaps::new(MachineId(1));
    m1.start(None).unwrap();
    m1.step(Event::ETrigger(5)).unwrap();
    assert_eq!(m1.state, FlowAndMapsState::Target);
    assert_eq!(m1.log, vec![5, 6]);

    // 2. `on eStep goto Target with (v: int)` passes cloned payload to Target::entry(v)
    let mut m2 = FlowAndMaps::new(MachineId(2));
    m2.start(None).unwrap();
    m2.step(Event::EStep(7)).unwrap();
    assert_eq!(m2.state, FlowAndMapsState::Target);
    // Transition fn pushed 70, Target entry received 7 (not default 0!) and pushed 8
    assert_eq!(m2.log, vec![70, 8]);

    // 3. Recursive boxed Event payloads compile and dispatch cleanly
    let mut m3 = FlowAndMaps::new(MachineId(3));
    m3.start(None).unwrap();
    m3.step(Event::EWrap(Box::new(Event::EStep(1)))).unwrap();
    m3.step(Event::EWrapRec(Box::new(EWrapRecPayload {
        ev: Event::EWrap(Box::new(Event::Halt)),
        tag: 41,
    })))
    .unwrap();
    assert_eq!(m3.wrappedSeen, 42);

    // 4. Map `+=` duplicate key and `-=` missing key return StepError::InvalidOperation
    m3.step(Event::EMapInsert((10, 100))).unwrap();
    let dup_err = m3
        .step(Event::EMapInsert((10, 200)))
        .expect_err("duplicate map += must fail");
    assert!(matches!(dup_err, StepError::InvalidOperation(_)));
    let miss_err = m3
        .step(Event::EMapRemove(999))
        .expect_err("missing map -= must fail");
    assert!(matches!(miss_err, StepError::InvalidOperation(_)));
    m3.step(Event::EMapRemove(10)).unwrap();

    // 5. Scenario monitor: `observed_any == false` initially even in `start cold state`,
    //    and `on eStep goto Done with tf` forwards payload to `Done::entry`.
    let mut scen = ColdStartScenarioMonitor::try_new().unwrap();
    assert!(scen.is_scenario());
    assert!(scen.is_cold());
    assert!(!scen.observed_any);
    scen.on_event(&Event::EStep(9)).unwrap();
    assert!(scen.observed_any);
    assert!(scen.is_cold());
    assert_eq!(scen.seen, 18); // 9 from transition fn + 9 from Done entry

    // 6. Start-state entry error is captured in `init_error` and surfaced by `try_new` and `on_event`
    let try_err = FailingInitSpecMonitor::try_new()
        .expect_err("start-state entry assertion failure must surface from try_new");
    assert!(matches!(try_err, StepError::AssertionFailed(ref s) if s.contains("boom on start entry")));

    let mut bad = FailingInitSpecMonitor::new();
    assert!(bad.init_error.is_some());
    let ev_err = bad
        .on_event(&Event::EStep(1))
        .expect_err("init_error must surface on on_event");
    assert!(matches!(ev_err, StepError::AssertionFailed(ref s) if s.contains("boom on start entry")));
}
"#;

    compile_and_run_generated("flow_and_maps", &emitted, Some(harness));
}
