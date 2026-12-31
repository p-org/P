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
            machines: None,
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
    assert!(matches!(err.error, StepError::AssertionFailed(_)));
    assert!(err.effects.is_empty());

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
            machines: None,
            emit_monitors: true,
            p_observe_core_path: None,
        },
    )
    .expect("emit distributed lock");

    // Verification constructs (`Theorem`, `Proof`, `init-condition`) must be completely stripped
    assert!(!emitted.types_rs.contains("unique_holder"));
    assert!(!emitted.machines_rs.contains("inflight"));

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
            // The other machines use `choose` and `receive`.
            machines: Some(vec!["Database".to_string()]),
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
    start state Ready { ignore eResult; }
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
            machines: None,
            emit_monitors: false,
            p_observe_core_path: None,
        },
    )
    .expect("emit accumulator");

    assert!(emitted.monitors_rs.contains("emit_monitors = false"));

    let harness = r#"
use accumulator_gen::machines::{Accumulator, AccumulatorState};
use accumulator_gen::types::{Effect, Event, MachineId, NewMachine};

fn main() {
    let mut new_id = || MachineId(12);
    let mut acc = Accumulator::new(MachineId(7));
    acc.start(None, &mut new_id).unwrap();
    assert_eq!(acc.state, AccumulatorState::Idle);

    // sumPositive([10, -5, 20, 999, 100]) = 10 + 20 + 2 (while loop) = 32
    let fx = acc.step(Event::ESum(vec![10, -5, 20, 999, 100]), &mut new_id).unwrap();
    assert_eq!(acc.total, 32);
    assert!((acc.ratio - 16.0).abs() < 1e-9);
    assert_eq!(fx.len(), 3);
    assert_eq!(
        fx[0],
        Effect::Create {
            id: MachineId(12),
            machine: NewMachine::Worker,
        }
    );
    assert_eq!(fx[1], Effect::Print("total=32".to_string()));
    assert_eq!(
        fx[2],
        Effect::Send {
            target: MachineId(12),
            event: Event::EResult(32),
        }
    );

    // on eJump goto Active with (pair: (int, string)) runs exit of Idle once, then transition fn, then enters Active
    acc.step(Event::EJump((8, "ok".to_string())), &mut new_id).unwrap();
    assert_eq!(acc.state, AccumulatorState::Active);
    assert_eq!(acc.exitCount, 1);
    assert_eq!(acc.total, 40);
    assert_eq!(acc.lastTag, "ok");

    // In Active, eSum executes `goto Bonus, sumPositive([3])` -> bonus = 3 + 2 = 5 -> total = 45
    acc.step(Event::ESum(vec![3]), &mut new_id).unwrap();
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
            machines: None,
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

    // 4. Map `+=` duplicate key returns StepError::InvalidOperation; `-=` on missing key is a silent no-op
    m3.step(Event::EMapInsert((10, 100))).unwrap();
    let dup_err = m3
        .step(Event::EMapInsert((10, 200)))
        .expect_err("duplicate map += must fail");
    assert!(matches!(dup_err.error, StepError::InvalidOperation(_)));
    m3.step(Event::EMapRemove(999))
        .expect("missing map -= must be a silent no-op");
    assert_eq!(m3.mp.get(&10), Some(&100));
    m3.step(Event::EMapRemove(10)).unwrap();
    assert!(m3.mp.is_empty());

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

#[test]
fn on_null_transitions_and_bounded_loop_guard_compile_and_run() {
    let src = r#"
event ePing;

machine AutoStepper {
    var count: int;
    var pings: int;

    start state Boot {
        on null goto Counting;
    }

    state Counting {
        on null do {
            count = count + 1;
            if (count == 3) {
                goto Ready;
            }
        }
    }

    state Ready {
        on ePing do {
            pings = pings + 1;
        }
    }
}

machine InfiniteNull {
    var n: int;

    start state Spin {
        on null do {
            n = n + 1;
        }
    }
}
"#;

    let core = compile_source("OnNull.p", src);
    let emitted = emit_rust(
        &core,
        &RustEmitOptions {
            crate_name: Some("on_null_gen".to_string()),
            emit_machines: true,
            machines: None,
            emit_monitors: false,
            p_observe_core_path: None,
        },
    )
    .expect("emit OnNull");

    let harness = r#"
use on_null_gen::machines::{AutoStepper, AutoStepperState, InfiniteNull};
use on_null_gen::types::{Event, MachineId, StepError};

fn main() {
    let mut stepper = AutoStepper::new(MachineId(1));
    stepper.start(None).unwrap();
    assert_eq!(stepper.state, AutoStepperState::Ready);
    assert_eq!(stepper.count, 3);
    stepper.step(Event::EPing).unwrap();
    assert_eq!(stepper.pings, 1);

    let mut inf = InfiniteNull::new(MachineId(2));
    let err = inf
        .start(None)
        .expect_err("unbounded on null loop must hit MAX_NULL_STEPS guard");
    assert!(
        matches!(err.error, StepError::InvalidOperation(ref s) if s.contains("1024")),
        "unexpected error: {err:?}"
    );
}
"#;

    compile_and_run_generated("on_null", &emitted, Some(harness));
}

#[test]
fn ghost_asserts_and_wrapping_int_arithmetic_compile_and_run() {
    let src = r#"
event eRun: (a: int, b: int);
event eCheckGhostMsg: int;
event eDivZero: int;

machine ArithAndGhost {
    ghost var gCount: int;
    var q: int;
    var rem: int;
    var negMin: int;
    var wrapAdd: int;
    var wrapSub: int;
    var wrapMul: int;

    start state Ready {
        on eRun do (p: (a: int, b: int)) {
            gCount = gCount + 1;
            // Ghost-reading assert must be stripped (must NOT lower `gCount` to 0 and fail!).
            assert gCount > 0, format("ghost count was {0}", gCount);
            q = p.a / p.b;
            rem = p.a % p.b;
            negMin = -p.a;
            wrapAdd = (p.a - 1) + 1;
            wrapSub = p.a - 1;
            wrapMul = p.a * 2;
        }

        on eCheckGhostMsg do (x: int) {
            // Non-ghost condition with ghost message: condition still checked, message replaced safely.
            assert x > 0, format("ghost={0}", gCount);
        }

        on eDivZero do (x: int) {
            q = x / 0;
        }
    }
}
"#;

    let core = compile_source("ArithAndGhost.p", src);
    let emitted = emit_rust(
        &core,
        &RustEmitOptions {
            crate_name: Some("arith_ghost_gen".to_string()),
            emit_machines: true,
            machines: None,
            emit_monitors: false,
            p_observe_core_path: None,
        },
    )
    .expect("emit ArithAndGhost");

    let harness = r#"
use arith_ghost_gen::machines::ArithAndGhost;
use arith_ghost_gen::types::{ERunPayload, Event, MachineId, StepError};

fn main() {
    let mut m = ArithAndGhost::new(MachineId(1));
    m.start(None).unwrap();

    // i64::MIN / -1, i64::MIN % -1, -i64::MIN, wrapping add/sub/mul must NOT panic.
    m.step(Event::ERun(ERunPayload { a: i64::MIN, b: -1 })).unwrap();
    assert_eq!(m.q, i64::MIN);
    assert_eq!(m.rem, 0);
    assert_eq!(m.negMin, i64::MIN);
    assert_eq!(m.wrapSub, i64::MAX);
    assert_eq!(m.wrapAdd, i64::MIN);
    assert_eq!(m.wrapMul, 0);

    // Non-ghost assert with ghost msg still checks condition!
    m.step(Event::ECheckGhostMsg(5)).unwrap();
    let aerr = m
        .step(Event::ECheckGhostMsg(0))
        .expect_err("non-ghost assert false must fail");
    assert!(matches!(aerr.error, StepError::AssertionFailed(_)));

    // Division by zero still returns StepError::InvalidOperation.
    let derr = m
        .step(Event::EDivZero(10))
        .expect_err("div by zero must return InvalidOperation");
    assert!(matches!(derr.error, StepError::InvalidOperation(_)));
}
"#;

    compile_and_run_generated("arith_ghost", &emitted, Some(harness));
}

#[test]
fn pfloat_pany_checked_casts_data_and_covariant_collections_compile_and_run() {
    let src = r#"
enum Color { RED = 1, GREEN = 2 }
event eTest;
event eBadCast;
event eBadData;
event eBadNestedData;

machine DynamicTypes {
    var fset: set[float];
    var fmap: map[float, int];
    var amap: map[any, any];
    var eset: set[event];
    var aseq: seq[any];
    var nanEq: bool;
    var negZeroEq: bool;
    var nanLt: bool;
    var anyEqInt: bool;
    var intInAnySet: bool;
    var strInIntSet: bool;
    var foreachSum: int;
    var castOkInt: int;
    var castOkColor: Color;

    start state Ready {
        on eTest do {
            var nan1: float;
            var nan2: float;
            var nz: float;
            var pz: float;
            var a: any;
            var d: data;
            var iseq: seq[int];
            var iset: set[int];
            var aset: set[any];
            var item: any;

            nan1 = 0.0 / 0.0;
            nan2 = 0.0 / 0.0;
            nz = -0.0;
            pz = 0.0;
            nanEq = (nan1 == nan2);
            negZeroEq = (nz == pz);
            nanLt = (nan1 < 1.0);

            fset += (nan1);
            fset += (nan2);
            fset += (nz);
            fset += (pz);
            fmap[1.5] = 10;
            fmap[nz] = 20;

            eset += (eTest);
            eset += (eBadCast);

            a = 42;
            anyEqInt = (a == 42);
            castOkInt = a as int;
            d = a as data;

            a = GREEN;
            castOkColor = a as Color;

            amap[1] = "one";
            amap["two"] = 2;

            iseq += (0, 3);
            iseq += (1, 4);
            aseq = iseq;

            aset += (42);
            intInAnySet = 42 in aset;

            a = "not_an_int";
            strInIntSet = a in aset;

            foreach (item in iseq) {
                foreachSum = foreachSum + (item as int);
            }
        }

        on eBadCast do {
            var a: any;
            var x: int;
            a = "hello";
            x = a as int;
        }

        on eBadData do {
            var a: any;
            var d: data;
            a = this;
            d = a as data;
        }

        on eBadNestedData do {
            var a: any;
            var d: data;
            a = (1, this);
            d = a as data;
        }
    }
}
"#;

    let core = compile_source("DynamicTypes.p", src);
    let emitted = emit_rust(
        &core,
        &RustEmitOptions {
            crate_name: Some("dynamic_types_gen".to_string()),
            emit_machines: true,
            machines: None,
            emit_monitors: false,
            p_observe_core_path: None,
        },
    )
    .expect("emit DynamicTypes");

    let harness = r#"
use dynamic_types_gen::machines::DynamicTypes;
use dynamic_types_gen::types::{Color, Event, MachineId, PAny, PFloat, StepError};

fn main() {
    let mut m = DynamicTypes::new(MachineId(5));
    m.start(None).unwrap();
    m.step(Event::ETest).unwrap();

    assert!(m.nanEq, "NaN == NaN must be true matching p-vm");
    assert!(m.negZeroEq, "-0.0 == 0.0 must be true");
    assert!(!m.nanLt, "IEEE NaN < 1.0 must be false");
    assert_eq!(m.fset.len(), 2, "fset must deduplicate NaN and -0.0/0.0");
    assert_eq!(m.fmap.get(&PFloat::new(1.5)), Some(&10));
    assert_eq!(m.fmap.get(&PFloat::new(0.0)), Some(&20));
    assert_eq!(m.eset.len(), 2);
    assert!(m.anyEqInt);
    assert_eq!(m.castOkInt, 42);
    assert_eq!(m.castOkColor, Color::GREEN);
    assert_eq!(m.amap.get(&PAny::Int(1)), Some(&PAny::String("one".to_string())));
    assert_eq!(m.amap.get(&PAny::String("two".to_string())), Some(&PAny::Int(2)));
    assert_eq!(m.aseq, vec![PAny::Int(3), PAny::Int(4)]);
    assert!(m.intInAnySet);
    assert!(!m.strInIntSet);
    assert_eq!(m.foreachSum, 7);

    // Checked `as` downcast must return InvalidOperation on mismatch (never silently 0).
    let bad_cast = m.step(Event::EBadCast).expect_err("string as int must error");
    assert!(matches!(bad_cast.error, StepError::InvalidOperation(_)));

    // `data` cast must reject machines directly or inside tuples.
    let bad_data = m.step(Event::EBadData).expect_err("machine as data must error");
    assert!(matches!(bad_data.error, StepError::InvalidOperation(_)));

    let bad_nested = m
        .step(Event::EBadNestedData)
        .expect_err("(1, this) as data must error");
    assert!(matches!(bad_nested.error, StepError::InvalidOperation(_)));
}
"#;

    compile_and_run_generated("dynamic_types", &emitted, Some(harness));
}

#[test]
fn event_null_dynamic_send_child_ids_defer_raise_halt_exit_and_lifecycle_compile_and_run() {
    let src = r#"
enum Priority { HIGH = 10, LOW = -5, MID = 0 }

event eVal: int;
event eOneTuple: (int);
event eDeferred;
event eRaiseDeferred;
event eSendNull;
event eRaiseNull;
event eAnnounceNull;
event eDynSend: int;
event eSpawnTwo;

machine Worker {
    start state S {}
}

machine Lifecycle {
    var defEvIsHalt: bool;
    var defPri: Priority;
    var seenAny: int;
    var seenUnpacked: int;
    var tfSeen: int;
    var entrySeen: int;
    var exitRuns: int;
    var spawn1: Worker;
    var spawn2: Worker;

    start state Ready {
        entry {
            var d: event;
            d = default(event);
            defEvIsHalt = (d == halt);
            defPri = default(Priority);
        }

        exit {
            exitRuns = exitRuns + 1;
        }

        defer eDeferred;

        on eRaiseDeferred do {
            raise eDeferred;
        }

        on eSendNull do {
            var d: event;
            send this, d;
        }

        on eRaiseNull do {
            var d: event;
            raise d;
        }

        on eAnnounceNull do {
            var d: event;
            announce d;
        }

        on eDynSend do (v: int) {
            var ev: event;
            ev = eVal;
            send this, ev, v;
        }

        on eSpawnTwo do {
            spawn1 = new Worker();
            spawn2 = new Worker();
        }

        on eOneTuple do (x: int) {
            seenUnpacked = x;
        }

        on eVal goto Target with (a: any) {
            tfSeen = a as int;
        }
    }

    state Target {
        entry (v: any) {
            entrySeen = v as int;
            seenAny = entrySeen;
        }

        on eDeferred do {
            seenAny = seenAny + 100;
        }
    }

    state Done {}
}

machine NeedsPayload {
    var v: int;
    start state S {
        entry (x: int) {
            v = x;
        }
        on eVal do (x: int) {
            v = v + x;
        }
    }
}
"#;

    let core = compile_source("Lifecycle.p", src);
    let emitted = emit_rust(
        &core,
        &RustEmitOptions {
            crate_name: Some("lifecycle_gen".to_string()),
            emit_machines: true,
            machines: None,
            emit_monitors: false,
            p_observe_core_path: None,
        },
    )
    .expect("emit Lifecycle");

    let harness = r#"
use lifecycle_gen::machines::{Lifecycle, LifecycleState, NeedsPayload};
use lifecycle_gen::types::{Effect, Event, MachineId, NewMachine, Priority, StepError, StepFailure};

fn main() {
    // 1. Unit-payload machine auto-starts on first step() if start() was not called,
    //    and double-start() fails with InvalidOperation.
    let mut ids = 100..;
    let mut new_id = || MachineId(ids.next().unwrap());
    let mut m = Lifecycle::new(MachineId(3));
    assert!(!m.started);
    let fx = m.step(Event::EDynSend(99), &mut new_id).unwrap();
    assert!(m.started);
    assert!(!m.defEvIsHalt, "default(event) must be Event::Null, never Event::Halt");
    assert_eq!(Event::default(), Event::Null);
    assert_ne!(Event::default(), Event::Halt);
    assert_eq!(m.defPri, Priority::LOW, "enum default must be minimum numeric value (-5)");
    assert_eq!(
        fx,
        vec![Effect::Send {
            target: MachineId(3),
            event: Event::EVal(99),
        }]
    );
    let dbl = m.start(None, &mut new_id).expect_err("double start() must fail");
    assert!(matches!(dbl.error, StepError::InvalidOperation(_)));

    // 2. Payload-requiring machine rejects step() before start(Some(payload)).
    let mut np = NeedsPayload::new(MachineId(9));
    let pre = np
        .step(Event::EVal(1))
        .expect_err("payload-requiring machine must reject step() before start()");
    assert!(matches!(pre.error, StepError::InvalidOperation(_)));
    np.start(Some(10)).unwrap();
    np.step(Event::EVal(5)).unwrap();
    assert_eq!(np.v, 15);

    // 3. Reject Event::Null in step, send, raise, announce.
    assert!(matches!(m.step(Event::Null, &mut new_id), Err(StepFailure { error: StepError::InvalidOperation(_), .. })));
    assert!(matches!(m.step(Event::ESendNull, &mut new_id), Err(StepFailure { error: StepError::InvalidOperation(_), .. })));
    assert!(matches!(m.step(Event::ERaiseNull, &mut new_id), Err(StepFailure { error: StepError::InvalidOperation(_), .. })));
    assert!(matches!(m.step(Event::EAnnounceNull, &mut new_id), Err(StepFailure { error: StepError::InvalidOperation(_), .. })));

    // 4. `new Worker()` uses the ids that the host gives out.
    let spawn_fx = m.step(Event::ESpawnTwo, &mut new_id).unwrap();
    assert_eq!(spawn_fx.len(), 2);
    assert_eq!((m.spawn1, m.spawn2), (MachineId(100), MachineId(101)));
    assert_eq!(
        spawn_fx,
        vec![
            Effect::Create { id: MachineId(100), machine: NewMachine::Worker },
            Effect::Create { id: MachineId(101), machine: NewMachine::Worker },
        ]
    );

    // 5. `raise` of deferred event fails, while external `step(EDeferred)` defers cleanly.
    assert!(matches!(m.step(Event::ERaiseDeferred, &mut new_id), Err(StepFailure { error: StepError::InvalidOperation(_), .. })));
    m.step(Event::EDeferred, &mut new_id).unwrap();
    assert_eq!(m.state, LifecycleState::Ready);

    // 6. 1-tuple unpacking on `on eOneTuple do (x: int)`
    m.step(Event::EOneTuple((77,)), &mut new_id).unwrap();
    assert_eq!(m.seenUnpacked, 77);

    // 7. `on eVal goto Target with (a: any)` + `Target::entry(v: any)` + deferred drain in Target!
    m.step(Event::EVal(23), &mut new_id).unwrap();
    assert_eq!(m.state, LifecycleState::Target);
    assert_eq!(m.tfSeen, 23);
    assert_eq!(m.entrySeen, 23);
    assert_eq!(m.seenAny, 123); // 23 from entry + 100 from drained deferred eDeferred!

    // 8. Unhandled `Event::Halt` runs exit handler and clears deferred queue.
    let mut mh = Lifecycle::new(MachineId(4));
    mh.start(None, &mut new_id).unwrap();
    mh.step(Event::EDeferred, &mut new_id).unwrap();
    assert_eq!(mh.exitRuns, 0);
    let hfx = mh.step(Event::Halt, &mut new_id).unwrap();
    assert!(mh.halted);
    assert_eq!(mh.exitRuns, 1, "unhandled Event::Halt must invoke current state's exit handler");
    assert_eq!(hfx, vec![Effect::Halt]);
}
"#;

    compile_and_run_generated("lifecycle", &emitted, Some(harness));

    // 9. HIGH-3 defense-in-depth: even if IR contains goto/raise inside exit or `with tf`,
    //    both machines and monitors reject it at runtime with StepError::InvalidOperation.
    let bad_flow_src = r#"
event eTfJump;
event eExitJump;

machine BadFlowMachine {
    fun jump() { goto Done; }
    start state S {
        on eTfJump goto Done with { jump(); }
        on eExitJump goto BadExit;
    }
    state BadExit {
        exit { jump(); }
        on eExitJump goto Done;
    }
    state Done {}
}

spec BadFlowSpec observes eTfJump, eExitJump {
    fun jump() { goto Done; }
    start state S {
        on eTfJump goto Done with { jump(); }
        on eExitJump goto BadExit;
    }
    state BadExit {
        exit { jump(); }
        on eExitJump goto Done;
    }
    state Done {
        ignore eTfJump, eExitJump;
    }
}
"#;
    let mut sm = SourceMap::new();
    let fid = sm.add_file("BadFlow.p", bad_flow_src);
    let parsed = p_syntax::parse(fid, bad_flow_src);
    assert!(
        parsed.errors.is_empty(),
        "parse errors: {:?}",
        parsed.errors
    );
    let (prog, _sdiag) = p_sema::analyze(&sm, &[parsed.file], true);
    let (bad_core, _) = p_ir::lower(
        &prog,
        &LowerOptions {
            inline_machine_helpers: false,
            continue_on_error: true,
        },
    );
    let bad_emitted = emit_rust(
        &bad_core,
        &RustEmitOptions {
            crate_name: Some("bad_flow_gen".to_string()),
            emit_machines: true,
            machines: None,
            emit_monitors: true,
            p_observe_core_path: None,
        },
    )
    .expect("emit BadFlow");

    let bad_harness = r#"
use bad_flow_gen::machines::BadFlowMachine;
use bad_flow_gen::monitors::BadFlowSpecMonitor;
use bad_flow_gen::types::{Event, MachineId, StepError, StepFailure};

fn main() {
    let mut m_tf = BadFlowMachine::new(MachineId(1));
    m_tf.start(None).unwrap();
    assert!(matches!(m_tf.step(Event::ETfJump), Err(StepFailure { error: StepError::InvalidOperation(_), .. })));

    let mut m_ex = BadFlowMachine::new(MachineId(2));
    m_ex.start(None).unwrap();
    m_ex.step(Event::EExitJump).unwrap();
    assert!(matches!(m_ex.step(Event::EExitJump), Err(StepFailure { error: StepError::InvalidOperation(_), .. })));

    let mut s_tf = BadFlowSpecMonitor::try_new().unwrap();
    assert!(matches!(s_tf.on_event(&Event::ETfJump), Err(StepError::InvalidOperation(_))));

    let mut s_ex = BadFlowSpecMonitor::try_new().unwrap();
    s_ex.on_event(&Event::EExitJump).unwrap();
    assert!(matches!(s_ex.on_event(&Event::EExitJump), Err(StepError::InvalidOperation(_))));
}
"#;
    compile_and_run_generated("bad_flow", &bad_emitted, Some(bad_harness));
}

#[test]
fn hygienic_temps_prelude_collisions_and_monitor_init_error_observed_any_compile_and_run() {
    let src = r#"
enum Default { foo = 0, Foo = 1 }
event eCheck: int;
event eRec: (a: int, b: Default);

machine Result {
    var out: int;

    fun helper(_l: int, _r: int, _arg0: int, __p_tmp_l: int) : int {
        var _val: int;
        var _idx: int;
        var _key: int;
        var _rhs: int;
        var _lv_ref: int;
        _val = _l / _r;
        _idx = _arg0 + __p_tmp_l;
        _key = _val + _idx;
        _rhs = _key;
        _lv_ref = _rhs;
        return _lv_ref;
    }

    start state S {
        on eCheck do (x: int) {
            out = helper(x, 2, 3, 4);
        }
    }
}

scenario StrictScenario observes eCheck {
    start cold state Init {
        on eCheck do (x: int) {
            assert x > 0, "must be positive";
        }
    }
}

spec InitFailSpec observes eCheck, eRec {
    start state S {
        entry {
            assert false, "bad init";
        }
        ignore eCheck, eRec;
    }
}
"#;

    let core = compile_source("Hygiene.p", src);
    let emitted = emit_rust(
        &core,
        &RustEmitOptions {
            crate_name: Some("hygiene_gen".to_string()),
            emit_machines: true,
            machines: None,
            emit_monitors: true,
            p_observe_core_path: Some("crates/p-observe-core".to_string()),
        },
    )
    .expect("emit Hygiene");

    // CRIT-5: Monitor impl must override `take_init_error` with event "<entry>".
    assert!(
        emitted
            .monitors_rs
            .contains("fn take_init_error(&mut self)"),
        "expected take_init_error override in:\n{}",
        emitted.monitors_rs
    );
    assert!(
        emitted
            .monitors_rs
            .contains("event: \"<entry>\".to_string()"),
        "expected <entry> event in take_init_error:\n{}",
        emitted.monitors_rs
    );

    // HIGH-7: FromJsonVal improvements present in types.rs.
    assert!(
        emitted.types_rs.contains("fn from_map_key_str(k: &str)"),
        "expected from_map_key_str in types.rs"
    );
    assert!(
        emitted.types_rs.contains("MachineId(h | (1u64 << 63))"),
        "expected machine names above the high bit, apart from null and numbers, in types.rs"
    );
    assert!(
        emitted
            .types_rs
            .contains("\"foo\" => return std::result::Result::Ok("),
        "expected exact original enum name pass in types.rs"
    );
    assert!(
        emitted
            .types_rs
            .contains("obj.contains_key(\"key\") && obj.contains_key(\"value\")"),
        "expected key/value object map decoding in types.rs"
    );

    let harness = r#"
use hygiene_gen::machines::Result_1;
use hygiene_gen::monitors::{InitFailSpecMonitor, StrictScenarioMonitor};
use hygiene_gen::types::{Default_1, Event, MachineId, StepError};

fn main() {
    // 1. Machine named `Result`, enum named `Default`, and locals named `_l`, `_r`, `_arg0`, `__p_tmp_l`
    //    all compile with -D warnings and evaluate without shadowing!
    let mut m = Result_1::new(MachineId(1));
    m.start(None).unwrap();
    m.step(Event::ECheck(20)).unwrap();
    assert_eq!(m.out, 17); // 20/2 + (3 + 4) = 17
    assert_eq!(Default_1::default(), Default_1::Foo);

    // 2. MED-3: `observed_any` must remain `false` when the first event fails an assertion!
    let mut scen = StrictScenarioMonitor::try_new().unwrap();
    assert!(!scen.observed_any);
    let err = scen.on_event(&Event::ECheck(-1)).expect_err("negative must fail");
    assert!(matches!(err, StepError::AssertionFailed(_)));
    assert!(
        !scen.observed_any,
        "observed_any must stay false when on_event fails"
    );
    scen.on_event(&Event::ECheck(5)).unwrap();
    assert!(scen.observed_any);

    // 3. InitFailSpec captures init_error on construction.
    let bad = InitFailSpecMonitor::new();
    assert!(bad.init_error.is_some());
}
"#;

    compile_and_run_generated("hygiene", &emitted, Some(harness));
}

fn emit_only(core: &CoreProgram, machines: &[&str]) -> Result<EmittedRust, Vec<String>> {
    emit_rust(
        core,
        &RustEmitOptions {
            crate_name: Some("selected_gen".to_string()),
            machines: Some(machines.iter().map(|m| m.to_string()).collect()),
            ..RustEmitOptions::default()
        },
    )
    .map_err(|diags| {
        diags
            .into_iter()
            .map(|d| format!("{}: {}", d.code.unwrap_or_default(), d.message))
            .collect()
    })
}

/// A construct that generated Rust cannot run makes the export fail, if an exported machine
/// uses it, directly or through a function.
#[test]
fn unsupported_constructs_are_errors_in_the_machines_that_use_them() {
    let src = r#"
event eGo;
event eReply: int;

fun waitForReply() : int {
    var got: int;
    receive { case eReply: (x: int) { got = x; } }
    return got;
}

fun waitTwice() : int { return waitForReply() + waitForReply(); }

fun clock() : int;

pure limit(x: int) : int;
const top: int;

machine Chooses {
    start state S { entry { var x: int; x = choose(3); } }
}

machine Flips {
    start state S { entry { if ($) { goto S; } } }
}

machine Waits {
    start state S { entry { var x: int; x = waitTwice(); } }
}

machine CallsForeign {
    start state S { entry { var x: int; x = clock(); } }
}

machine CallsPureWithoutBody {
    start state S { entry { var x: int; x = limit(2); } }
}

machine ReadsConstantWithoutValue {
    start state S { entry { var x: int; x = top; } }
}

machine Fine {
    var n: int;
    start state S { on eGo do { n = n + 1; } }
}

machine Driver {
    start state S { entry { define top = 3; define limit(x) = x; send new Fine(), eGo; } }
}
"#;
    let core = compile_source("Unsupported.p", src);
    for (machine, what) in [
        ("Chooses", "the choice `choose`"),
        ("Flips", "the choice `$`"),
        ("Waits", "`receive`, which waits inside a handler"),
        ("CallsForeign", "the foreign function 'clock'"),
        (
            "CallsPureWithoutBody",
            "'limit', a `pure` function without a body",
        ),
        (
            "ReadsConstantWithoutValue",
            "'top', a constant without a value",
        ),
    ] {
        assert_eq!(
            emit_only(&core, &[machine, "Fine"]).unwrap_err(),
            vec![format!("R0101: generated Rust cannot run {what}")],
            "for {machine}"
        );
    }

    let errors = emit_rust(&core, &RustEmitOptions::default()).unwrap_err();
    assert_eq!(errors.len(), 6, "one error per construct: {errors:?}");

    // A definition does nothing where nobody uses the name.
    let fine = emit_only(&core, &["Fine", "Driver"]).expect("machines that use none of them");
    compile_and_run_generated("selected", &fine, None);

    assert_eq!(
        emit_only(&core, &["Fine", "Missing"]).unwrap_err(),
        vec!["R0102: there is no machine 'Missing'".to_string()]
    );
}

/// A monitor of a running system cannot discard the run, and an error would look like a violation.
#[test]
fn an_assume_that_a_spec_can_reach_is_an_error() {
    let program = |in_handler: &str, in_function: &str| {
        let src = format!(
            r#"
event eStep: int;

fun check(n: int) {{ {in_function} }}
fun checkTwice(n: int) {{ check(n); check(n + 1); }}

machine Worker {{
    start state S {{ on eStep do (n: int) {{ checkTwice(n); assume n < 100; }} }}
}}

spec Grows observes eStep {{
    start state S {{ on eStep do (n: int) {{ checkTwice(n); {in_handler} }} }}
}}
"#
        );
        compile_source("AssumeInSpec.p", &src)
    };
    let export = |core: &CoreProgram, emit_monitors: bool| {
        let opts = RustEmitOptions {
            emit_monitors,
            ..RustEmitOptions::default()
        };
        emit_rust(core, &opts).map_err(|errors| {
            errors
                .iter()
                .map(|e| format!("{}: {}", e.code.unwrap_or("none"), e.message))
                .collect::<Vec<_>>()
        })
    };
    let refused = vec!["R0101: generated Rust cannot run `assume` in a spec".to_string()];

    export(&program("", "assert n > 0;"), true).expect("only the machine has an `assume`");
    for core in [
        program("assume n > 0;", "assert n > 0;"),
        program("", "assume n > 0;"),
    ] {
        assert_eq!(export(&core, true).unwrap_err(), refused);
        export(&core, false).expect("a machine can use the same functions");
    }
}

#[test]
fn a_failed_step_returns_its_effects_and_new_machines_get_their_id_from_the_host() {
    let src = r#"
event eJob: (id: int, reply: machine);
event eGo: machine;

machine Worker {
    start state S {
        entry (job: (id: int, reply: machine)) { send job.reply, eJob, job; }
        ignore eJob;
    }
}

machine Boss {
    var worker: Worker;
    start state S {
        on eGo do (client: machine) {
            worker = new Worker((id = 7, reply = client));
            send worker, eJob, (id = 8, reply = this);
            assert false, "stop here";
        }
    }
}
"#;
    let core = compile_source("Boss.p", src);
    let emitted = emit_rust(
        &core,
        &RustEmitOptions {
            crate_name: Some("boss_gen".to_string()),
            ..RustEmitOptions::default()
        },
    )
    .expect("emit Boss");

    let harness = r#"
use boss_gen::machines::{Boss, Worker};
use boss_gen::types::{EJobPayload, Effect, Event, MachineId, NewMachine, StepError};

fn main() {
    let mut boss = Boss::new(MachineId(1));
    let mut new_id = || MachineId(40);
    boss.start(None, &mut new_id).unwrap();
    let failure = boss.step(Event::EGo(MachineId(2)), &mut new_id).unwrap_err();
    assert_eq!(failure.error, StepError::AssertionFailed("stop here".to_string()));
    assert_eq!(failure.to_string(), "assertion failed: stop here");
    assert_eq!(boss.worker, MachineId(40));
    let mut effects = failure.effects.into_iter();

    // The argument is a value of the type that the constructor takes.
    let Some(Effect::Create { id, machine: NewMachine::Worker(arg) }) = effects.next() else {
        panic!("expected the new worker first");
    };
    assert_eq!(id, MachineId(40));
    let mut worker = Worker::new(id);
    let started = worker.start(Some(arg)).unwrap();
    assert_eq!(
        started,
        vec![Effect::Send {
            target: MachineId(2),
            event: Event::EJob(EJobPayload { id: 7, reply: MachineId(2) }),
        }]
    );

    assert_eq!(
        effects.next(),
        Some(Effect::Send {
            target: MachineId(40),
            event: Event::EJob(EJobPayload { id: 8, reply: MachineId(1) }),
        })
    );
    assert_eq!(effects.next(), None);

    // 0 is `null`, so it cannot be the id of a machine.
    let mut other = Boss::new(MachineId(3));
    let mut no_id = || MachineId(0);
    other.start(None, &mut no_id).unwrap();
    let failure = other.step(Event::EGo(MachineId(2)), &mut no_id).unwrap_err();
    assert!(matches!(failure.error, StepError::InvalidOperation(_)));
    assert!(failure.effects.is_empty());

    // A machine that needs an argument does not start without one.
    let failure = Worker::new(MachineId(4)).start(None).unwrap_err();
    assert!(matches!(failure.error, StepError::InvalidOperation(_)));
}
"#;
    compile_and_run_generated("boss", &emitted, Some(harness));
}

#[test]
fn generated_machines_tell_the_host_which_order_they_need() {
    // The names in the model must not clash with the generated ones.
    let src = r#"
enum BufferKind { SMALL, LARGE }
event eSize: BufferKind;

machine Disk [buffer = queue] {
    var size: BufferKind;
    start state S {
        on eSize do (k: BufferKind) { size = k; BUFFER(); }
    }
    fun BUFFER() { size = LARGE; }
}
machine Server [buffer = perSender] { start state S {} }
machine Gossip [buffer = bag] { start state S {} }
machine Plain { start state S {} }
"#;
    let core = compile_source("Buffers.p", src);
    let options = RustEmitOptions {
        crate_name: Some("buffers_gen".to_string()),
        ..RustEmitOptions::default()
    };
    let emitted = emit_rust(&core, &options).expect("emit Buffers");
    let harness = r#"
use buffers_gen::machines::{Disk, Gossip, Plain, Server};
use buffers_gen::types::BufferKind;

fn main() {
    assert_eq!(Disk::BUFFER, Some(BufferKind::Queue));
    assert_eq!(Server::BUFFER, Some(BufferKind::PerSender));
    assert_eq!(Gossip::BUFFER, Some(BufferKind::Bag));
    assert_eq!(Plain::BUFFER, None);
}
"#;
    compile_and_run_generated("buffers", &emitted, Some(harness));
}

#[test]
fn the_host_asks_for_the_possible_actions_and_starts_one() {
    // The names in the model must not clash with the generated ones.
    let src = r#"
event eReq: int;
event eResp;

machine Client {
    var server: machine;
    var next: int;
    var items: seq[int];
    var ClientAction: int;

    start state Asking {
        entry (s: machine) { server = s; }
        action ask when next < 2 {
            next = next + 1;
            send server, eReq, next;
        }
        fair action enabled_actions when next == 2 { goto Done; }
        on eResp do { next = 0; }
    }
    state Done {
        entry { send server, eReq, 0; }
        action act { raise halt; }
        action broken when items[next] == 1 {}
        ignore eResp;
    }
}
machine Spawner {
    start state S {
        action spawn { new Client(this); }
    }
}
machine Plain { start state S { ignore eResp; } }
"#;
    let core = compile_source("Actions.p", src);
    let options = RustEmitOptions {
        crate_name: Some("actions_gen".to_string()),
        ..RustEmitOptions::default()
    };
    let emitted = emit_rust(&core, &options).expect("emit Actions");
    let harness = r#"
use actions_gen::machines::{Client, ClientAction, Plain, Spawner, SpawnerAction};
use actions_gen::types::{Effect, Event, MachineId, StepError};

fn main() {
    let server = MachineId(9);
    let request = |n| Effect::Send { target: server, event: Event::EReq(n) };
    let mut c = Client::new(MachineId(1));
    // Not started yet.
    assert_eq!(c.enabled_actions().unwrap(), []);
    assert!(c.start(Some(server)).unwrap().is_empty());

    let ask = c.enabled_actions().unwrap();
    assert_eq!(ask.len(), 1);
    assert_eq!(ask[0].name(), "Asking.ask");
    assert!(!ask[0].is_fair());
    assert_eq!(c.act(ask[0]).unwrap(), [request(1)]);
    assert_eq!(c.act(ask[0]).unwrap(), [request(2)]);

    // `ask` is not possible any more, and nothing happens if the host starts it.
    let leave = c.enabled_actions().unwrap();
    assert_eq!(leave.len(), 1);
    assert_eq!(leave[0].name(), "Asking.enabled_actions");
    assert!(leave[0].is_fair());
    let failure = c.act(ask[0]).unwrap_err();
    assert!(matches!(failure.error, StepError::InvalidOperation(_)), "{failure}");
    assert!(failure.effects.is_empty());
    assert_eq!(c.next, 2);

    // The entry code of the next state belongs to the action.
    let mut other = c.clone();
    assert_eq!(c.act(leave[0]).unwrap(), [request(0)]);

    // A condition that fails is an error, not an action that is impossible.
    let error = c.enabled_actions().unwrap_err();
    assert!(!error.to_string().is_empty());
    c.items = vec![0, 0, 1];
    let names = |c: &mut Client| -> Vec<&str> {
        c.enabled_actions().unwrap().into_iter().map(ClientAction::name).collect()
    };
    assert_eq!(names(&mut c), ["Done.act", "Done.broken"]);
    // An action of another state.
    assert!(c.act(ask[0]).is_err());
    let halt = c.enabled_actions().unwrap()[0];
    assert_eq!(c.act(halt).unwrap(), [Effect::Halt]);
    assert!(c.halted);
    assert_eq!(c.enabled_actions().unwrap(), []);
    assert!(c.act(halt).is_err());

    // A message can make an action possible again.
    assert!(other.step(Event::EResp).unwrap().is_empty());
    assert_eq!(names(&mut other), ["Asking.ask"]);

    // The host gives the ids of new machines, as for `step`.
    let mut s = Spawner::new(MachineId(2));
    let mut new_id = || MachineId(40);
    s.start(None, &mut new_id).unwrap();
    let spawn: SpawnerAction = s.enabled_actions().unwrap()[0];
    let effects = s.act(spawn, &mut new_id).unwrap();
    assert!(matches!(effects[..], [Effect::Create { id: MachineId(40), .. }]));

    let mut p = Plain::new(MachineId(3));
    p.start(None).unwrap();
}
"#;
    compile_and_run_generated("actions", &emitted, Some(harness));
    // A machine without actions has none of this.
    let plain = &emitted.machines_rs[emitted.machines_rs.find("impl Plain {").unwrap()..];
    assert!(!plain.contains("fn enabled_actions") && !plain.contains("fn act("));
    assert!(!emitted.machines_rs.contains("PlainAction"));
}

#[test]
fn a_monitor_takes_the_parameters_of_its_spec() {
    let core = compile_source(
        "spec_parameters.p",
        r#"
event eNumber: int;
spec AtMost(most: int, name: string, bad: set[int]) observes eNumber {
    var seen: int;
    start state S {
        entry { assert most > 0, "nothing can be allowed"; seen = most; }
        on eNumber do (n: int) {
            seen = seen + 1;
            assert n <= most && !(n in bad), format("{0}: {1} after {2}", name, n, seen);
        }
    }
}
spec Positive observes eNumber { on eNumber do (n: int) { assert n > 0; } }
machine Driver { entry { announce eNumber, 1; } }
test tc { system { Driver }; main Driver; check AtMost(5, "low", default(set[int])), Positive; }
"#,
    );
    let options = RustEmitOptions {
        crate_name: Some("spec_parameters".to_string()),
        emit_machines: false,
        emit_monitors: true,
        ..RustEmitOptions::default()
    };
    let emitted = emit_rust(&core, &options).unwrap();
    // A spec without parameters needs no arguments, and only it has a default.
    assert!(
        !emitted
            .monitors_rs
            .contains("impl std::default::Default for AtMostMonitor")
    );
    assert!(
        emitted
            .monitors_rs
            .contains("impl std::default::Default for PositiveMonitor")
    );
    let harness = r##"
use std::collections::BTreeSet;
use spec_parameters::monitors::{AtMostMonitor, PositiveMonitor};
use spec_parameters::types::Event;

fn main() {
    let bad = BTreeSet::from([3]);
    let mut low = AtMostMonitor::new(5, "low".to_string(), bad.clone());
    let mut high = AtMostMonitor::new(9, "high".to_string(), BTreeSet::new());
    low.on_event(&Event::ENumber(5)).unwrap();
    for n in [3, 5, 7] {
        high.on_event(&Event::ENumber(n)).unwrap();
    }
    // The start state's entry code has run, with the arguments.
    let error = |r: Result<_, _>| format!("{:?}", r.map(|_: ()| ()).unwrap_err());
    let found = error(low.on_event(&Event::ENumber(3)).map(|_| ()));
    assert!(found.contains("low: 3 after 7"), "{found}");
    let found = error(high.on_event(&Event::ENumber(10)).map(|_| ()));
    assert!(found.contains("high: 10 after 13"), "{found}");
    let found = format!("{:?}", AtMostMonitor::try_new(0, String::new(), bad).err().unwrap());
    assert!(found.contains("nothing can be allowed"), "{found}");
    PositiveMonitor::default().on_event(&Event::ENumber(1)).unwrap();
}
"##;
    compile_and_run_generated("spec_parameters", &emitted, Some(harness));
}
