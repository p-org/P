//! Monitors that run on `p-vm` and the ones that `p-rust-emit` compiles must give the same verdict
//! on logs with problems, down to which events they understand.
//!
//! The other observe oracle (`diff_observe.rs`) decodes payloads itself and calls the compiled
//! monitors directly. Here the emitted crate is built with its `p-observe` feature, so the
//! generated decoders and `impl p_observe_core::Monitor` are what runs.

use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;

use p_driver::{CompileOptions, MemHost, compile};
use p_observe_core::{EventRecord, ObserveEngineConfig, ParallelObserveEngine, VmMonitorFactory};
use p_rust_emit::{RustEmitOptions, emit_rust};
use p_vm::ForeignRegistry;

#[path = "support/observe_cases.rs"]
mod observe_cases;

const SPECS: &str = r#"
enum tColor { RED, BLUE }
event eGrant: (client: int, lock: int);
event eRelease: (client: int, lock: int);
event eAsk;
event eTick;
event eOther: int;
event eValue: (name: string, color: tColor, extra: any);
event eAbout: event;
event eScores: map[machine, int];
event eSeen: machine;

type tHandle;
event tBool: bool;
event tFloat: float;
event tString: string;
event eColor: tColor;
event tAny: any;
event tSeq: seq[int];
event tSet: set[int];
event tTuple: (int, string);
event tNamed: (a: int, b: string);
event tStringMap: map[string, int];
event tBoolMap: map[bool, int];
event tColorMap: map[tColor, int];
event tFloatMap: map[float, int];
event tEventMap: map[event, int];
event tTupleMap: map[(int, int), int];
event tForeign: tHandle;
event tSeqOfAny: seq[any];

spec OneHolder observes eGrant, eRelease {
  var holder: map[int, int];
  start state S {
    on eGrant do (g: (client: int, lock: int)) {
      assert !(g.lock in holder), format("lock {0} granted twice", g.lock);
      holder[g.lock] = g.client;
    }
    on eRelease do (r: (client: int, lock: int)) {
      assert r.lock in holder && holder[r.lock] == r.client, "released by a stranger";
      holder -= (r.lock);
    }
  }
}

spec Answered observes eAsk, eTick {
  start cold state Idle {
    on eAsk goto Waiting;
    ignore eTick;
  }
  hot state Waiting {
    on eTick goto Idle;
    ignore eAsk;
  }
}

spec Values observes eValue, eAbout, eScores, eSeen {
  var seen: set[machine];
  start state S {
    on eValue do (v: (name: string, color: tColor, extra: any)) {
      assert v.name != "" && (v.color == RED || v.extra == null), "a value was made up";
    }
    on eAbout do (e: event) {
      assert e != eTick, "about eTick";
    }
    on eScores do (m: map[machine, int]) {
      assert sizeof(m) == 3, "two machines were taken for one";
    }
    on eSeen do (m: machine) {
      assert !(m in seen), "two machines were taken for one";
      seen += (m);
    }
  }
}
"#;

const MAIN: &str = r#"
mod observe_cases;
use observe_specs::monitors::{AnsweredMonitor, OneHolderMonitor, ValuesMonitor};
use p_observe_core::Monitor;

fn main() {
    let factory = || {
        vec![
            Box::new(OneHolderMonitor::new()) as Box<dyn Monitor>,
            Box::new(AnsweredMonitor::new()),
            Box::new(ValuesMonitor::new()),
        ]
    };
    print!("{}{}", observe_cases::run(factory), observe_cases::understood(factory));
}
"#;

fn run_compiled(core: &p_ir::CoreProgram) -> String {
    let crates_dir = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let emitted = emit_rust(
        core,
        &RustEmitOptions {
            crate_name: Some("observe_specs".to_string()),
            emit_machines: false,
            p_observe_core_path: Some(crates_dir.join("p-observe-core").display().to_string()),
            ..RustEmitOptions::default()
        },
    )
    .expect("emit the specs as Rust");

    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("observe_vm_vs_compiled");
    let write = |name: &str, text: &str| fs::write(dir.join(name), text).unwrap();
    fs::create_dir_all(dir.join("src")).unwrap();
    // The empty table keeps the crate out of the workspace around it.
    write(
        "Cargo.toml",
        &format!("{}\n[workspace]\n", emitted.cargo_toml),
    );
    write("src/lib.rs", &emitted.lib_rs);
    write("src/types.rs", &emitted.types_rs);
    write("src/machines.rs", &emitted.machines_rs);
    write("src/monitors.rs", &emitted.monitors_rs);
    write("src/main.rs", MAIN);
    write(
        "src/observe_cases.rs",
        include_str!("support/observe_cases.rs"),
    );
    fs::copy(crates_dir.join("../Cargo.lock"), dir.join("Cargo.lock")).unwrap();

    let output = Command::new(env!("CARGO"))
        .args(["run", "--quiet", "--offline", "--features", "p-observe"])
        .arg("--manifest-path")
        .arg(dir.join("Cargo.toml"))
        .arg("--target-dir")
        .arg(dir.join("target"))
        .env("CARGO_PROFILE_DEV_DEBUG", "0")
        .output()
        .expect("run cargo");
    assert!(
        output.status.success(),
        "the compiled monitors do not build or run:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn compile_specs() -> p_ir::CoreProgram {
    let mut host = MemHost::new();
    host.add_file("specs.p", SPECS);
    let compiled = compile(
        &host,
        &CompileOptions {
            pfiles: vec!["specs.p".to_string()],
            ..CompileOptions::default()
        },
    );
    assert!(compiled.ok, "{:?}", compiled.diagnostics);
    compiled.core_ir.unwrap()
}

fn vm_factory(core: &p_ir::CoreProgram) -> VmMonitorFactory {
    let code = p_vm::compile::compile_program(core).expect("compile to bytecode");
    VmMonitorFactory::from_code(code, &[], Arc::new(ForeignRegistry::new())).unwrap()
}

#[test]
fn vm_and_compiled_monitors_agree_on_logs_with_problems() {
    let core = compile_specs();
    let factory = vm_factory(&core);
    let on_vm = observe_cases::run(|| factory.instantiate())
        + &observe_cases::understood(|| factory.instantiate());

    for (name, _, verdict) in observe_cases::CASES {
        let prefix = format!("{name} [default]: ");
        let line = on_vm.lines().find_map(|l| l.strip_prefix(&prefix)).unwrap();
        let actual = line.split_whitespace().next().unwrap().to_lowercase();
        assert_eq!(&actual, verdict, "{name}: {line}");
        // The number of workers never changes a report.
        let with_workers = format!("{name} [4-workers]: {line}");
        assert!(on_vm.lines().any(|l| l == with_workers), "{with_workers}");
    }

    let compiled = run_compiled(&core);
    let differences: Vec<_> = (on_vm.lines().zip(compiled.lines()))
        .filter(|(vm, compiled)| vm != compiled)
        .collect();
    assert!(differences.is_empty(), "VM, compiled: {differences:#?}");
    assert_eq!(on_vm.lines().count(), compiled.lines().count());
}

/// The VM numbers names in the order in which it meets them, so any of these could be `alice`.
#[test]
fn a_machine_name_is_never_the_same_as_a_number() {
    let seen = |ts: u64, payload: serde_json::Value| EventRecord {
        timestamp_ns: Some(ts),
        seq: None,
        key: None,
        event: "eSeen".to_string(),
        payload,
        source: None,
    };
    let factory = vm_factory(&compile_specs());
    let engine =
        ParallelObserveEngine::new(|| factory.instantiate(), ObserveEngineConfig::default());
    for first in [1, 1u64 << 31] {
        let numbers = (0..500).map(|i| seen(i + 1, (first + i).into()));
        let report = engine.observe_iter(numbers.chain([seen(501, "alice".into())]));
        assert!(report.ok, "{report:?}");
    }
}
