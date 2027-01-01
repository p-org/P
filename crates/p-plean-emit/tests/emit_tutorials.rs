//! Integration and semantic-fidelity tests for `p-plean-emit`.

use std::path::{Path, PathBuf};

use p_ir::{CoreProgram, LowerOptions};
use p_plean_emit::{EmitOptions, EmittedLean, emit_protocol_lean};
use p_project::{LoadOptions, ProjectFs, load_project};
use p_span::SourceMap;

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

fn compile_source(name: &str, src: &str) -> (SourceMap, CoreProgram) {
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
            inline_machine_helpers: true,
            continue_on_error: true,
        },
    );
    assert!(
        !irdiag.has_errors(),
        "ir errors for {name}: {:?}",
        irdiag.diagnostics
    );
    (sm, core)
}

fn compile_pproj(rel_pproj: &str) -> (String, SourceMap, CoreProgram) {
    let full = repo_root().join(rel_pproj);
    let full_str = full.to_string_lossy().into_owned();
    let resolved = load_project(&StdProjectFs, &full_str, &LoadOptions::default())
        .unwrap_or_else(|e| panic!("failed to load {rel_pproj}: {e:?}"));

    let mut sm = SourceMap::new();
    let mut files = Vec::with_capacity(resolved.p_files.len());
    for pfile in &resolved.p_files {
        let src = std::fs::read_to_string(pfile)
            .unwrap_or_else(|e| panic!("failed to read {pfile}: {e}"));
        let fid = sm.add_file(pfile.clone(), src.clone());
        let parsed = p_syntax::parse(fid, &src);
        assert!(
            parsed.errors.is_empty(),
            "parse errors in {pfile}: {:?}",
            parsed.errors
        );
        files.push(parsed.file);
    }

    let (prog, sdiag) = p_sema::analyze(&sm, &files, true);
    assert!(
        !sdiag.has_errors(),
        "sema errors in {rel_pproj}: {:?}",
        sdiag.diagnostics
    );
    let (core, irdiag) = p_ir::lower(
        &prog,
        &LowerOptions {
            inline_machine_helpers: true,
            continue_on_error: true,
        },
    );
    assert!(
        !irdiag.has_errors(),
        "ir errors in {rel_pproj}: {:?}",
        irdiag.diagnostics
    );
    (resolved.name, sm, core)
}

fn assert_common_invariants(label: &str, emitted: &EmittedLean) {
    let lean = &emitted.protocol_lean;
    // Mandatory Contract 3 negative assertions: Protocol.lean MUST NEVER trigger materialisation/verification.
    assert!(
        !lean.contains("#gen_module"),
        "{label}: Protocol.lean must NEVER contain #gen_module"
    );
    assert!(
        !lean.contains("#pwf"),
        "{label}: Protocol.lean must NEVER contain #pwf"
    );
    assert!(
        !lean.contains("#pverify"),
        "{label}: Protocol.lean must NEVER contain #pverify"
    );
    assert!(
        !lean.contains("prove default"),
        "{label}: redundant `prove default` must be omitted"
    );
    assert!(
        !lean.contains("init-condition"),
        "{label}: legacy `init-condition` must be lowered to `init-holds`"
    );

    assert!(
        lean.contains("import PLean"),
        "{label}: missing import PLean"
    );
    assert!(
        lean.contains("open PLean Std.WP"),
        "{label}: missing open PLean Std.WP"
    );
    assert!(
        lean.contains(&format!("pmodule {}", emitted.module_name)),
        "{label}: missing pmodule header"
    );
    assert!(lean.contains("system s"), "{label}: missing system s");
    assert!(
        lean.contains(&format!("end {}", emitted.module_name)),
        "{label}: missing end <module>"
    );

    // Every recorded SpanMarker must point to an exact `-- @p-span` line.
    let lines: Vec<&str> = lean.lines().collect();
    assert!(
        !emitted.span_markers.is_empty(),
        "{label}: expected at least one -- @p-span marker"
    );
    for marker in &emitted.span_markers {
        let idx = (marker.lean_line as usize)
            .checked_sub(1)
            .expect("lean_line must be 1-indexed");
        let line_text = lines.get(idx).copied().unwrap_or("");
        assert!(
            line_text.trim_start().starts_with("-- @p-span "),
            "{label}: span marker {:?} points to non-marker line {}: {:?}",
            marker,
            marker.lean_line,
            line_text
        );
    }
}

#[test]
fn emits_all_ten_tutorial_advanced_projects() {
    let projects = [
        (
            "ChainReplication",
            "Tutorial/Advanced/1_ChainReplicationVerification/p.toml",
        ),
        (
            "TwoPhaseCommitKV",
            "Tutorial/Advanced/2_TwoPhaseCommitVerification/KeyValue/p.toml",
        ),
        (
            "TwoPhaseCommitRounds",
            "Tutorial/Advanced/2_TwoPhaseCommitVerification/Rounds/p.toml",
        ),
        (
            "TwoPhaseCommitSingle",
            "Tutorial/Advanced/2_TwoPhaseCommitVerification/Single/p.toml",
        ),
        (
            "RingLeader",
            "Tutorial/Advanced/3_RingLeaderVerification/p.toml",
        ),
        ("Paxos", "Tutorial/Advanced/4_Paxos/p.toml"),
        ("Consensus", "Tutorial/Advanced/5_Consensus/p.toml"),
        (
            "DistributedLock",
            "Tutorial/Advanced/6_DistributedLock/p.toml",
        ),
        ("ShardedKV", "Tutorial/Advanced/7_ShardedKV/p.toml"),
        ("LockServer", "Tutorial/Advanced/8_LockServer/p.toml"),
    ];

    for (mod_name, rel_pproj) in projects {
        let (_proj_name, sm, core) = compile_pproj(rel_pproj);
        let opts = EmitOptions {
            module_name: mod_name.to_string(),
            emit_span_markers: true,
            auto_machine_kind_invariants: true,
        };
        let emitted = emit_protocol_lean(&sm, &core, &opts);
        assert_common_invariants(rel_pproj, &emitted);

        if let Ok(dump_dir) = std::env::var("PLEAN_EMIT_DUMP_DIR") {
            let out_path = Path::new(&dump_dir).join(format!("{mod_name}.lean"));
            std::fs::write(&out_path, &emitted.protocol_lean).expect("write dump lean");
        }

        // Determinism check: emitting twice produces byte-identical output & markers.
        let emitted2 = emit_protocol_lean(&sm, &core, &opts);
        assert_eq!(
            emitted.protocol_lean, emitted2.protocol_lean,
            "{rel_pproj}: non-deterministic Lean output"
        );
        assert_eq!(
            emitted.span_markers, emitted2.span_markers,
            "{rel_pproj}: non-deterministic span markers"
        );
    }
}

#[test]
fn emits_plean_full_surface_fixture() {
    let path =
        repo_root().join("Tst/P4Tests/Verification/Correct/PLeanFullSurface/PLeanFullSurface.p");
    let src = std::fs::read_to_string(&path).expect("read PLeanFullSurface.p");
    let (sm, core) = compile_source(&path.to_string_lossy(), &src);
    let opts = EmitOptions {
        module_name: "PLeanFullSurface".to_string(),
        emit_span_markers: true,
        auto_machine_kind_invariants: true,
    };
    let emitted = emit_protocol_lean(&sm, &core, &opts);
    assert_common_invariants("PLeanFullSurface.p", &emitted);

    let lean = &emitted.protocol_lean;
    // Ghost event, ghost field, and ghost send are lowered to standard PLean declarations.
    assert!(lean.contains("event eGhostAudit : Int"));
    assert!(lean.contains("var ghostSent : Int"));
    assert!(lean.contains("send this.ref, eGhostAudit, count"));
    assert!(!lean.contains("ghost event"));
    assert!(!lean.contains("ghost var"));
    assert!(!lean.contains("ghost send"));

    // Option & Set types, default(option[int]) -> none.
    assert!(lean.contains("event ePong : Option Int"));
    assert!(lean.contains("var peers : PSet PLean.MachineRef"));
    assert!(lean.contains("send p, ePong, (none : Option Int)"));

    // Loop verification clauses (`while` + `foreach` + `new_sends`).
    assert!(lean.contains("invariant bound :"));
    assert!(lean.contains("done_with"));
    assert!(lean.contains("decreasing"));
    assert!(lean.contains("new_sends e =>"));

    // Named paxiom, init-holds, received, sent, precedes `≺`, stateOf, Proof.
    assert!(lean.contains("paxiom positive_quorum :"));
    assert!(lean.contains("init-holds ("));
    assert!(lean.contains("received q s"));
    assert!(lean.contains("sent p s"));
    assert!(lean.contains("≺"));
    assert!(lean.contains("stateOf n.ref s"));
    assert!(lean.contains("prove helpers ;"));
    assert!(lean.contains("prove safety using helpers ;"));
}

#[test]
fn lowers_choose_int_bounds_safely() {
    let src = r#"
event ePick: int;
machine Picker {
    var chosen: int;
    var items: set[int];
    start state S {
        on ePick do (n: int) {
            var x: int;
            chosen = choose(n);
            x = choose(items);
            if (choose()) {
                chosen = chosen + 1;
            }
        }
    }
}
"#;
    let (sm, core) = compile_source("choose_test.p", src);
    let emitted = emit_protocol_lean(
        &sm,
        &core,
        &EmitOptions {
            module_name: "ChooseTest".to_string(),
            emit_span_markers: true,
            auto_machine_kind_invariants: true,
        },
    );
    assert_common_invariants("choose_test.p", &emitted);
    let lean = &emitted.protocol_lean;

    // `choose(n)` is one of 0 .. n in P and in PLean, so `n` is passed as it is.
    assert!(
        lean.contains("let __choose_0 ← choose ((n) : Int)"),
        "expected `choose(n)` unchanged in:\n{lean}"
    );
    assert!(
        lean.contains("chosen = __choose_0"),
        "expected field assignment `chosen = __choose_0` in:\n{lean}"
    );
    // So is a set.
    assert!(
        lean.contains("let __choose_1 ← choose (items)"),
        "expected set choose in:\n{lean}"
    );
    // Zero-arg `choose()` lowers via `PLean.H.flip`.
    assert!(
        lean.contains("PLean.H.flip"),
        "expected `PLean.H.flip` for choose() in:\n{lean}"
    );
}

#[test]
fn lowers_ghost_vars_events_and_sends_without_ghost_keyword() {
    let src = r#"
ghost event eShadow: (x: int);
machine Worker {
    var realCount: int;
    ghost var shadowCount: int;
    start state Run {
        entry {
            realCount = 1;
            shadowCount = 2;
            ghost send this, eShadow, (x = shadowCount,);
        }
    }
}
"#;
    let (sm, core) = compile_source("ghost_test.p", src);
    let emitted = emit_protocol_lean(&sm, &core, &EmitOptions::default());
    assert_common_invariants("ghost_test.p", &emitted);
    let lean = &emitted.protocol_lean;

    assert!(lean.contains("event eShadow : t_eShadow"));
    assert!(lean.contains("var shadowCount : Int"));
    assert!(lean.contains("send this.ref, eShadow, (x = shadowCount)"));
    assert!(
        lean.contains("ignore eShadow"),
        "concrete machine should auto-ignore unhandled ghost events:\n{lean}"
    );
    assert!(!lean.contains("ghost "));
}

#[test]
fn lowers_init_condition_and_machine_state_event_is() {
    let src = r#"
event ePing;
machine Server {
    var ready: bool;
    start state Idle {
        on ePing goto Active;
    }
    state Active {
        ignore ePing;
    }
}

init forall (sv: Server) :: !sv.ready;

theorem props {
    invariant ev_kind: forall (e: event, m: machine) :: e is ePing && e targets m ==> m is Server;
    invariant st_kind: forall (sv: Server) :: sv is Active ==> sv.ready;
}
proof {
    prove props;
    prove default;
}
"#;
    let (sm, core) = compile_source("is_test.p", src);
    let emitted = emit_protocol_lean(
        &sm,
        &core,
        &EmitOptions {
            module_name: "IsTest".to_string(),
            emit_span_markers: true,
            auto_machine_kind_invariants: true,
        },
    );
    assert_common_invariants("is_test.p", &emitted);
    let lean = &emitted.protocol_lean;

    // `init-condition` -> `init-holds`
    assert!(lean.contains("init-holds (∀ (sv : Server), (sv.ready = false))"));
    // Event-kind `is` retained natively
    assert!(lean.contains("(e is ePing)"));
    // `(e targets m)` retained natively
    assert!(lean.contains("(e targets m)"));
    // Machine-kind `m is Server` -> `is_Server m s`
    assert!(lean.contains("(is_Server m s)"));
    // State-kind `sv is Active` -> `stateOf sv.ref s = some Server.Active_st`
    assert!(lean.contains("(stateOf sv.ref s = some Server.Active_st)"));
    // `prove default;` omitted, `prove props ;` preserved
    assert!(lean.contains("prove props ;"));
    assert!(!lean.contains("prove default"));
}

#[test]
fn synthesizes_auto_machine_kind_invariants_and_avoids_duplicates() {
    // 1. DistributedLock says nothing about `eAccept.source`, but it does about `eGrant.node`.
    let (_name, sm, core) = compile_pproj("Tutorial/Advanced/6_DistributedLock/p.toml");
    let emitted_on = emit_protocol_lean(
        &sm,
        &core,
        &EmitOptions {
            module_name: "DistributedLock".to_string(),
            emit_span_markers: true,
            auto_machine_kind_invariants: true,
        },
    );
    assert_common_invariants("DistributedLock", &emitted_on);
    assert!(!emitted_on.protocol_lean.contains("auto_kind_eGrant_node"));
    assert!(
        emitted_on.protocol_lean.contains(
            "invariant auto_kind_eAccept_source : ∀ e : eAccept, inflight e s → is_Node e.source s"
        ),
        "expected auto_kind_eAccept_source in:\n{}",
        emitted_on.protocol_lean
    );

    // Disabling `auto_machine_kind_invariants` suppresses synthesis.
    let emitted_off = emit_protocol_lean(
        &sm,
        &core,
        &EmitOptions {
            module_name: "DistributedLock".to_string(),
            emit_span_markers: true,
            auto_machine_kind_invariants: false,
        },
    );
    assert!(!emitted_off.protocol_lean.contains("auto_kind_"));

    // 2. LockServer ALREADY defines `node_send_lock` (`e.sender is Node`) and `node_send_unlock`
    //    -> must NOT duplicate them! Also check `s: Server` binder does not shadow `system s`.
    let (_name2, sm2, core2) = compile_pproj("Tutorial/Advanced/8_LockServer/p.toml");
    let emitted_ls = emit_protocol_lean(
        &sm2,
        &core2,
        &EmitOptions {
            module_name: "LockServer".to_string(),
            emit_span_markers: true,
            auto_machine_kind_invariants: true,
        },
    );
    assert_common_invariants("LockServer", &emitted_ls);
    assert!(
        !emitted_ls.protocol_lean.contains("auto_kind_eLock_sender"),
        "should not duplicate existing node_send_lock"
    );
    assert!(
        !emitted_ls
            .protocol_lean
            .contains("auto_kind_eUnlock_sender"),
        "should not duplicate existing node_send_unlock"
    );
    assert!(
        emitted_ls.protocol_lean.contains("(s_ : Server)"),
        "binder `s : Server` must be alpha-renamed to avoid shadowing `system s`:\n{}",
        emitted_ls.protocol_lean
    );
}

#[test]
fn lowers_receive_pnew_container_eq_and_span_markers_deterministically() {
    let src = r#"
event eReq: (src: Client);
event eResp: (ok: bool);

machine Server {
    var seen: set[machine];
    var expected: set[machine];
    start state Serve {
        on eReq do (r: (src: Client)) {
            seen.add(r.src);
            if (seen == expected) {
                send r.src, eResp, (ok = true,);
            }
        }
    }
}

machine Client {
    var srv: Server;
    start state Start {
        entry {
            srv = new Server();
            new Server();
            send srv, eReq, (src = this,);
            receive {
                case eResp (p: (ok: bool)) {
                    assert p.ok;
                }
            }
        }
    }
}
"#;
    let (sm, core) = compile_source("recv_pnew.p", src);
    let opts = EmitOptions {
        module_name: "RecvPnew".to_string(),
        emit_span_markers: true,
        auto_machine_kind_invariants: true,
    };
    let e1 = emit_protocol_lean(&sm, &core, &opts);
    let e2 = emit_protocol_lean(&sm, &core, &opts);
    assert_common_invariants("recv_pnew.p", &e1);
    assert_eq!(e1.protocol_lean, e2.protocol_lean);
    assert_eq!(e1.span_markers, e2.span_markers);

    let lean = &e1.protocol_lean;
    // Container equality in handler uses `==` (never `=`)
    assert!(lean.contains("(seen == expected)"));
    // `x = new Server()` needs the reference, which `pnew` does not return.
    assert!(lean.contains("PLean.H.new (PLean.MachineState.fresh Server.start_st"));
    // Statement `new Server();` -> `pnew Server`
    assert!(lean.contains("pnew Server"));
    // `receive` syntax
    assert!(lean.contains("receive {"));
    assert!(lean.contains("case eResp (p : t_eResp) => {"));
    // Auto-synthesized machine-field kind invariant for `var srv: Server` (guarded for default null, H4)
    assert!(
        lean.contains(
            "invariant auto_kind_Client_srv : ∀ m : Client, m.srv ≠ PLean.MachineRef.null → is_Server m.srv s"
        ),
        "expected H4 guarded auto_kind_Client_srv in:\n{lean}"
    );

    // Span markers disabled -> empty markers and no `-- @p-span` comments.
    let e_no_span = emit_protocol_lean(
        &sm,
        &core,
        &EmitOptions {
            emit_span_markers: false,
            ..opts
        },
    );
    assert!(e_no_span.span_markers.is_empty());
    assert!(!e_no_span.protocol_lean.contains("-- @p-span"));
}

#[test]
fn lowers_defaults_enums_pures_and_axioms() {
    let src = r#"
enum Color { RED, BLUE }
event eGo;

pure is_valid(c: Color): bool;
pure is_red(c: Color): bool = c == RED;
axiom forall (c: Color) :: is_valid(c) ==> (c == RED || c == BLUE);

machine Painter {
    var s: set[int];
    var m: map[int, string];
    var q: seq[int];
    var o: option[int];
    var c: Color;
    var ok: bool;
    var count: int;

    start state Init {
        entry {
            s = default(set[int]);
            m = default(map[int, string]);
            q = default(seq[int]);
            o = default(option[int]);
            c = default(Color);
            ok = default(bool);
            count = default(int);
        }
        on eGo do {
            if (is_red(c)) {
                count = count + 1;
            }
        }
    }
}
"#;
    let (sm, core) = compile_source("defaults_test.p", src);
    let emitted = emit_protocol_lean(
        &sm,
        &core,
        &EmitOptions {
            module_name: "DefaultsTest".to_string(),
            emit_span_markers: true,
            auto_machine_kind_invariants: true,
        },
    );
    assert_common_invariants("defaults_test.p", &emitted);
    let lean = &emitted.protocol_lean;

    assert!(lean.contains("enum Color { RED, BLUE }"));
    assert!(lean.contains("function is_valid (c : Color) : Bool"));
    assert!(lean.contains("function is_red (c : Color) : Bool = decide ((c = Color.RED))"));
    assert!(lean.contains("paxiom axiom_0 :"));
    assert!(lean.contains("s = (PSet.empty : PSet Int)"));
    assert!(lean.contains("m = (PMap.empty : PMap "));
    assert!(lean.contains("q = ([] : List "));
    assert!(lean.contains("o = (none : Option "));
    assert!(lean.contains("c = Color.RED"));
    assert!(lean.contains("ok = false"));
    assert!(lean.contains("count = (0 : Int)"));
}

#[test]
fn inlines_world_reading_pure_functions_in_sharded_kv() {
    let (_name, sm, core) = compile_pproj("Tutorial/Advanced/7_ShardedKV/p.toml");
    let emitted = emit_protocol_lean(
        &sm,
        &core,
        &EmitOptions {
            module_name: "ShardedKV".to_string(),
            emit_span_markers: true,
            auto_machine_kind_invariants: true,
        },
    );
    assert_common_invariants("ShardedKV", &emitted);
    let lean = &emitted.protocol_lean;

    // World-reading `pure owns(n: Node, k: tKey): bool = k in n.kv;` must be inlined at call sites
    // and NOT emitted as an opaque `(s : GW)`-taking `function owns`.
    assert!(
        !lean.contains("function owns"),
        "world-reading pure `owns` should be inlined rather than emitted as opaque function:\n{lean}"
    );
    assert!(
        lean.contains("(e1.key ∈ n.kv)"),
        "expected inlined `e1.key ∈ n.kv` in:\n{lean}"
    );
    assert!(
        lean.contains("(e.key ∈ ((s.machines e.source).fields.Node_kv))"),
        "expected inlined MachineRef lookup for `e.source` in:\n{lean}"
    );
    assert!(
        lean.contains("(((k ∈ n1.kv) ∧ (k ∈ n2.kv)) → (n1 = n2))"),
        "expected inlined unique_owner body in:\n{lean}"
    );
    // An `init-condition` reads `kv`, through `owns`, and another says nothing about `shard`.
    assert!(!lean.contains("m.kv = (PMap.empty"));
    assert!(
        lean.contains("init-holds (∀ (m : Client), (m.shard = (0 : Int)))"),
        "expected the default of Client.shard in:\n{lean}"
    );
}

#[test]
fn emits_v0101_for_exit_handlers_tuple_index_assign_and_non_inlined_calls() {
    let src = r#"
fun globalCompute(x: int): int {
    return x + 1;
}

machine M {
    var x: int;
    var pair: (int, int);

    fun earlyHelper(flag: bool) {
        if (flag) {
            return;
        }
        x = 2;
    }

    start state S {
        entry {
            pair.0 = 42;
            earlyHelper(true);
            x = globalCompute(1);
        }
        exit {
            x = 0;
        }
    }
}
"#;
    let (sm, core) = compile_source("v0101_checks.p", src);
    let emitted = emit_protocol_lean(
        &sm,
        &core,
        &EmitOptions {
            module_name: "V0101Checks".to_string(),
            emit_span_markers: true,
            auto_machine_kind_invariants: true,
        },
    );
    let v0101: Vec<_> = emitted
        .diagnostics
        .iter()
        .filter(|d| d.code == Some(p_diag::codes::V_UNSUPPORTED_PLEAN))
        .collect();
    assert!(
        v0101.iter().any(|d| d.message.contains("exit handler")),
        "expected V0101 for state exit handler, got: {v0101:?}"
    );
    assert!(
        v0101
            .iter()
            .any(|d| d.message.contains("element of a tuple")),
        "expected V0101 for TupleIndex lvalue assignment, got: {v0101:?}"
    );
    assert!(
        v0101.iter().any(|d| d.message.contains("earlyHelper")),
        "expected V0101 for non-inlined FunCall 'earlyHelper', got: {v0101:?}"
    );
    assert!(
        v0101.iter().any(|d| d.message.contains("globalCompute")),
        "expected V0101 for non-inlined expression Call 'globalCompute', got: {v0101:?}"
    );
}

fn emit_with_diagnostics(src: &str) -> EmittedLean {
    let (sm, core) = compile_source("claims.p", src);
    emit_protocol_lean(&sm, &core, &EmitOptions::default())
}

fn error_messages(emitted: &EmittedLean) -> Vec<&str> {
    (emitted.diagnostics.iter())
        .filter(|d| d.severity == p_diag::Severity::Error)
        .map(|d| d.message.as_str())
        .collect()
}

const TWO_INVARIANTS: &str = "machine M { var n: int; start state S { } }
invariant a: forall (m: M) :: m.n == 0;
lemma L { invariant b: forall (m: M) :: m.n < 5; }
";

#[test]
fn a_state_without_a_name_gets_one_that_lean_accepts() {
    let emitted = emit_with_diagnostics(
        "event eA;
        machine Main { var n: int; entry { n = 1; } on eA do { n = 2; } }
        test tc { system { Main }; main Main; }",
    );
    let errors = error_messages(&emitted);
    assert!(errors.is_empty(), "{errors:?}");
    // `start` is a keyword of PLean.
    let lean = &emitted.protocol_lean;
    assert!(lean.contains("start state start_ {"), "{lean}");
    assert!(!lean.contains("state start {"), "{lean}");
}

#[test]
fn parameters_are_set_when_the_machine_is_created_and_start_with_any_value() {
    let src = |create: &str| {
        format!(
            "event e;
            machine Node(id: int, next: Node, all: set[machine]) {{
                var n: int;
                start state S {{ ignore e; }}
            }}
            machine Main {{
                var other: Node; var all: set[machine];
                start state S {{ entry {{ var i: int; {create} }} ignore e; }}
            }}
            invariant z: forall (m: Node) :: m.n == 0;
            test tc {{ system {{ Main, Node }}; main Main; }}"
        )
    };
    let emitted = emit_with_diagnostics(&src("new Node(all = all, id = 3, next = other);"));
    let errors = error_messages(&emitted);
    assert!(errors.is_empty(), "{errors:?}");
    let lean = &emitted.protocol_lean;
    let fields = "with fields := { (default : Protocol.F) with Node_id := 3, Node_next := other, \
                  Node_all := all }";
    assert!(lean.contains("PLean.H.spawn ("), "{lean}");
    assert!(lean.contains(fields), "{lean}");
    // The parameters are machines that exist; only the field has its default.
    let init = "init-holds (∀ (m : Node), (m.next ≠ PLean.MachineRef.null → is_Node m.next s) ∧ \
                (∀ r, r ∈ m.all → stateOf r s ≠ none) ∧ (m.n = (0 : Int)))";
    assert!(lean.contains(init), "{lean}");

    let in_loop = src("while (i < 3) { new Node(i, other, all); i = i + 1; }");
    assert_eq!(
        error_messages(&emit_with_diagnostics(&in_loop)),
        ["PLean cannot follow a machine with parameters created inside a loop"]
    );
}

#[test]
fn a_new_machine_starts_with_the_values_of_its_fields() {
    let src = |params: &str, fields: &str, create: &str| {
        format!(
            "event e;
            machine Node{params} {{
                {fields}
                start state S {{ entry {{ }} ignore e; }}
            }}
            machine Main {{
                start state S {{ entry {{ var i: int; {create} }} ignore e; }}
            }}
            invariant z: forall (m: Node) :: m.n == m.n;
            test tc {{ system {{ Main, Node }}; main Main; }}"
        )
    };
    let with_value = "var n: int = 1; var other: int; var row: (a: int, b: bool);";
    let state = "{ (PLean.MachineState.fresh Node.start_st Protocol.G.none : \
                 PLean.MachineState Protocol.S Protocol.E Protocol.F Protocol.G Protocol.W) with \
                 fields := { (default : Protocol.F) with Node_first := 7, Node_n := 1, ";
    for create in ["new Node(7);", "var m = new Node(7);"] {
        let emitted = emit_with_diagnostics(&src("(first: int)", with_value, create));
        assert!(error_messages(&emitted).is_empty(), "{emitted:?}");
        let lean = &emitted.protocol_lean;
        assert!(lean.contains(state), "{lean}");
        assert!(lean.contains("Node_row := "), "{lean}");
        assert!(!lean.contains("Node_other :="), "{lean}");
    }

    // Without values, `pnew` starts the machine in the same way.
    let in_loop = "while (i < 3) { new Node(); i = i + 1; }";
    let fields = "var n: int; var row: (a: int, b: bool);";
    let plain = emit_with_diagnostics(&src("", fields, in_loop));
    assert!(error_messages(&plain).is_empty(), "{plain:?}");
    assert!(plain.protocol_lean.contains("pnew Node"));
    assert_eq!(
        error_messages(&emit_with_diagnostics(&src("", with_value, in_loop))),
        ["PLean cannot follow a machine with a value for a field created inside a loop"]
    );
}

#[test]
fn every_invariant_is_a_claim_and_is_proved_by_default() {
    let plain = emit_with_diagnostics(TWO_INVARIANTS);
    let claims: Vec<_> = (plain.claims.iter())
        .map(|c| (c.name.as_str(), c.lean_name.as_str()))
        .collect();
    assert_eq!(claims, [("a", "a_prop"), ("b", "b")]);
    assert!(plain.protocol_lean.contains("prove a using L ;"));
    assert!(plain.protocol_lean.contains("prove L using a ;"));

    let star = emit_with_diagnostics(&format!("{TWO_INVARIANTS}Proof {{ prove *; }}"));
    assert!(star.protocol_lean.contains("prove a ;"));
    assert!(star.protocol_lean.contains("prove L ;"));

    let one = emit_with_diagnostics(&format!("{TWO_INVARIANTS}Proof {{ prove L; }}"));
    assert_eq!(
        one.claims.len(),
        2,
        "an unproved invariant is still a claim"
    );
    assert!(!one.protocol_lean.contains("prove a"));
}

#[test]
fn specs_run_when_an_observed_event_is_released() {
    let src = "event e: int; event f; event quiet;
spec W observes e, f { var n: int; start state S {
  on e do (x: int) { assert x > n; n = x; }
  on f do { n = 0; } } }
machine M { start state S {
  entry { send this, e, 1; send this, f; send this, quiet; }
  ignore e, f, quiet; } }
invariant w: forall (a: e) :: unsent a ==> W.n == 0;
invariant q: forall (a: quiet) :: !(unsent a);
";
    let lean = emit_with_diagnostics(src).protocol_lean;
    let observe = &lean[lean.find("observe e (p' : Int) {").expect("e is observed")..];
    assert!(observe.contains("ghost assert (") && observe.contains("ghost.W = { "));
    assert!(lean.contains("observe f {"));
    assert!(!lean.contains("observe quiet"));
    // The handler only sends: PLean decides when the events leave.
    let machine = &lean[lean.find("machine M {").unwrap()..];
    let machine = &machine[..machine.find("Theorem").unwrap()];
    assert!(!machine.contains("ghost") && !machine.contains("receive"));
    assert_eq!(machine.matches("send this.ref").count(), 3);
    assert!(lean.contains("unsent a s"));

    // Without a spec that is verified, nothing ever waits.
    let no_spec = "event e; machine M { start state S { } }
invariant q: forall (a: e) :: !(unsent a);
";
    let lean = emit_with_diagnostics(no_spec).protocol_lean;
    assert!(!lean.contains("unsent") && lean.contains("False"));
}

#[test]
fn repeated_prove_directives_merge_their_premises() {
    let src = "machine M { var n: int; start state S { } }
lemma A { invariant a: forall (m: M) :: m.n == 0; }
lemma B { invariant b: forall (m: M) :: m.n < 5; }
theorem T { invariant t: forall (m: M) :: m.n < 9; }
proof { prove T using A; prove A; prove B; prove T using B; }
";
    let emitted = emit_with_diagnostics(src);
    assert!(emitted.protocol_lean.contains("prove T using A, B ;"));
    assert_eq!(emitted.protocol_lean.matches("prove T").count(), 1);
}

/// PLean starts without messages, so what no machine sends never happens in the proof.
#[test]
fn events_that_cannot_occur_are_reported() {
    let never = |src: &str| -> Vec<String> {
        (emit_with_diagnostics(src).not_covered.into_iter())
            .map(|n| n.what)
            .filter(|w| w.starts_with("no machine that can run sends"))
            .collect()
    };
    let server = "event eAsk; event eReply; event eMore;
machine Server { var c: machine; start state S {
  on eAsk do { send c, eReply; }
  on eReply goto T;
  ignore eMore;
}
state T { entry { send c, eMore; } on eMore do { raise eAsk; } on eAsk do { } } }
";
    // Without `eAsk` there is no `eReply`, so `T` and its `eMore` are out of reach.
    assert_eq!(
        never(server),
        [
            "no machine that can run sends 'eAsk', 'eReply', 'eMore', so the proof only covers \
          runs without them"
        ]
    );
    let client = "machine Client { var s: machine; start state A { entry { ask(); } }
fun ask() { send s, eAsk; } }
";
    assert!(never(&format!("{server}{client}")).is_empty());

    // A `receive` counts, and so does an event that a machine raises itself.
    let waits = "event a; event b;
machine M { start state S { entry { receive { case a { raise b; } } } on b do { } } }
";
    assert_eq!(never(waits).len(), 1);
    assert!(never(waits)[0].contains("'a', 'b'"));
    let raises = "event b; machine M { start state S { entry { raise b; } on b do { } } }";
    assert!(never(raises).is_empty());
    // The event is a variable: it could be any.
    let unknown = "event a; machine M { var e: event; var m: machine;
start state S { entry { send m, e; } on a do { } } }";
    assert!(never(unknown).is_empty());
    // An event that is only ignored has no code that the proof would miss.
    assert!(never("event a; machine M { start state S { ignore a; } }").is_empty());
}

/// A proof holds for every order of messages, so it says nothing about a declared one.
#[test]
fn a_declared_message_order_is_reported_as_unused() {
    let notes = |src: &str| -> Vec<(String, bool)> {
        (emit_with_diagnostics(src).not_covered.into_iter())
            .map(|n| (n.what, n.blocks_pass))
            .collect()
    };
    let found = notes(
        "machine A [buffer = queue] { start state S { } }
machine B [buffer = perSender] { start state S { } }
machine C [buffer = bag] { start state S { } }
machine D { start state S { } }
",
    );
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].0.contains("the buffer of 'A', 'B' keeps"));
    assert!(!found[0].1, "the proof is still good");
    assert!(notes("machine C [buffer = bag] { start state S { } }").is_empty());
}

#[test]
fn constructs_the_proof_would_skip_are_reported() {
    let spec_state = emit_with_diagnostics(
        "event e;
spec W observes e { var n: int; start state S { on e do { n = n + 1; } } }
machine M { start state S { } }
invariant w: W.n == 0;
",
    );
    assert!(spec_state.claims[0].meaningless.is_none());
    assert!(spec_state.has_specs);
    // The claim is about the times between handlers, and the report says so.
    assert_eq!(spec_state.not_covered.len(), 1);
    assert!(!spec_state.not_covered[0].blocks_pass);
    assert!(spec_state.not_covered[0].what.contains("('w')"));

    let one_node = emit_with_diagnostics(
        "event e;
machine M { start state S { entry { send this, e; } ignore e; } }
init forall (a: M, b: M) :: a == b;
",
    );
    assert!(
        (one_node.not_covered.iter())
            .any(|n| !n.blocks_pass && n.what.contains("the init condition says"))
    );

    // A proof says what always holds, so it cannot say that something happens.
    let one = "event e;
machine M { start state S { entry { send this, e; } ignore e; } }
invariant fine: forall (m: M) :: m is S;
";
    let with_reachable = emit_with_diagnostics(&format!(
        "{one}reachable started: exists (x: e) :: sent x;\n"
    ));
    assert_eq!(
        with_reachable.protocol_lean,
        emit_with_diagnostics(one).protocol_lean
    );
    assert_eq!(with_reachable.not_covered.len(), 1);
    assert!(!with_reachable.not_covered[0].blocks_pass);
    assert!((with_reachable.not_covered[0].what).contains("reachable 'started'"));

    // What a test says about itself is for `p check` alone. A proof covers every run, whatever a
    // test does, so there is nothing to report either.
    let with_test = |clauses: &str| {
        emit_with_diagnostics(&format!(
            "{one}machine D {{ start state S {{ entry {{ new M(); }} }} }}
test tc {{ system {{ M }}; main D; {clauses} }}
"
        ))
    };
    let plain = with_test("");
    for clauses in [
        "expect violation fine;",
        "reachable started: exists (x: e) :: sent x;",
    ] {
        let emitted = with_test(clauses);
        assert_eq!(emitted.protocol_lean, plain.protocol_lean, "{clauses}");
        assert_eq!(emitted.not_covered.len(), plain.not_covered.len());
    }

    let looping_spec = emit_with_diagnostics(
        "event e;
spec W observes e { var n: int; start state S { on e do { while (n < 3) { n = n + 1; } } } }
machine M { start state S { } }
invariant w: W.n == 0;
",
    );
    assert!(looping_spec.claims[0].meaningless.is_some());
    assert!(
        looping_spec
            .not_covered
            .iter()
            .any(|n| n.blocks_pass && n.what.contains("'W'"))
    );

    let foreign = emit_with_diagnostics(
        "fun f(x: int) return (r: int); requires x > 0; ensures r > 1;
machine M { start state S { } }
",
    );
    // `requires` is checked at each call, unless it reads other machines.
    assert!(
        !foreign
            .not_covered
            .iter()
            .any(|n| n.what.contains("requires"))
    );
    // `ensures` is an assumption about each call, unless it reads other machines.
    assert!(foreign.not_covered.is_empty());
    assert_eq!(foreign.axioms, ["f_ensures"]);
    assert!(foreign.protocol_lean.contains("(x > 0)"));
    let about_system = emit_with_diagnostics(
        "event e; fun f(x: int) return (r: int); ensures forall (m: M) :: m.n < r;
machine M { var n: int; start state S { } }
",
    );
    assert!(about_system.axioms.is_empty());
    assert!((about_system.not_covered.iter()).any(|n| n.what.contains("ensures")));

    let looping = emit_with_diagnostics(
        "event e;
machine M { var n: int; start state S { entry {
  while (n < 3) invariant forall (o: M) :: o.n >= 0; { n = n + 1; }
} } }
",
    );
    assert!(
        looping
            .not_covered
            .iter()
            .any(|n| n.blocks_pass && n.what.contains("loop invariant"))
    );

    let new_exists = emit_with_diagnostics(
        "event e: int;
machine M { var n: int; start state S { entry {
  while (n < 3) invariant exists new (x: e) :: x.payload == 1; { n = n + 1; }
} ignore e; } }
",
    );
    assert!(error_messages(&new_exists).is_empty());
    assert!(new_exists.protocol_lean.contains("(¬ (new_sends x =>"));
}

/// A range loop is a `while` loop with what Lean needs to know about its hidden counter.
/// The emitter once ran in circles, because it tried to say `$` in a comment.
#[test]
fn an_assume_in_a_handler_is_left_out_with_a_warning() {
    let emitted = emit_with_diagnostics(
        "machine Main { start state S { entry { assume $ && !$; assume 1 < 2; } } }
         test tc { system { Main }; main Main; }",
    );
    let warnings = emitted.diagnostics.iter().map(|d| d.message.as_str());
    let expected = "handler `assume` statement is ignored by PLean: the proof also covers the runs \
                    it would discard";
    assert_eq!(warnings.collect::<Vec<_>>(), [expected, expected]);
    assert!(!emitted.protocol_lean.contains("1 < 2"));
}

#[test]
fn a_range_loop_brings_its_own_invariants() {
    let emitted = |body: &str| {
        let text = emit_with_diagnostics(&format!(
            "machine M {{ var n: int; start state S {{ entry {{
  for (i in 1 ..< n) invariant i >= 0; {{ {body} }}
}} }} }}"
        ))
        .protocol_lean;
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    };
    let plain = emitted("print format(\"{0}\", i);");
    for part in [
        "while ((next_i < end_i))",
        "(next_i ≥ 0)",
        "(1 ≤ next_i)",
        "((1 ≤ end_i) → (next_i ≤ end_i))",
        "decreasing ((end_i - next_i : Int)).toNat",
    ] {
        assert!(plain.contains(part), "no '{part}' in {plain}");
    }
    assert!(!plain.contains("done_with"), "{plain}");
    for early in ["break;", "return;", "while (true) { return; }"] {
        assert!(emitted(early).contains("done_with True"), "{early}");
    }
    let inner = emitted("while (true) { break; }");
    assert!(!inner.contains("done_with"), "{inner}");
}

/// A map literal fails in P if two of its keys are equal.
#[test]
fn a_map_literal_compares_its_keys() {
    let emitted = |stmt: &str| {
        emit_with_diagnostics(&format!(
            "machine M {{ var n: int; start state S {{ entry {{ {stmt} }} }} }}"
        ))
        .protocol_lean
    };
    let text = emitted("var m = {n: 1, 5: 2, 6: 3};");
    for keys in ["((n) ≠ (5))", "((n) ≠ (6))"] {
        assert!(text.contains(&format!("assert {keys}")), "{text}");
    }
    assert!(!text.contains("(5) ≠ (6)"), "{text}");
    assert!(emitted("print format(\"{0}\", {n: 1, 5: 2});").contains("assert ((n) ≠ (5))"));
    let lazy = emitted("if (n > 7 && 5 in {n: 1, 5: 2}) { n = 1; }");
    let test = lazy
        .find("then do")
        .expect("the right side runs only if needed");
    assert!(
        test < lazy.find("(n) ≠ (5)").expect("no comparison"),
        "{lazy}"
    );
}

#[test]
fn fa4_emitter_soundness_regressions() {
    // 1. Division truncates and checks that the divisor is not 0, enum sorted by min value,
    //    `on e goto T with { if (cond) return; }` forwards entry payload, `foreach` mutated var
    //    copies via `__iter_`, and a constant without a value lowers to `function`.
    let src_ok = r#"
enum Priority { HIGH = 10, LOW = 1, MED = 5 }
const LIMIT: int;
event eGo: int;

machine Worker {
    var total: int;
    var items: set[int];
    start state Idle {
        on eGo goto Done with (n: int) {
            var q: int;
            var r: int;
            var x: int;
            q = n / LIMIT;
            r = n % 2;
            total = q + r;
            foreach (x in items) {
                x = x + 1;
                total = total + x;
            }
            if (total > LIMIT) {
                return;
            }
        }
    }
    state Done {
        entry (v: int) {
            total = total + v;
        }
    }
}
"#;
    let (sm, core) = compile_source("fa4_ok.p", src_ok);
    let emitted = emit_protocol_lean(&sm, &core, &EmitOptions::default());
    assert_common_invariants("fa4_ok.p", &emitted);
    let lean = &emitted.protocol_lean;
    assert!(
        lean.contains("enum Priority { LOW, MED, HIGH }"),
        "enum must sort by min numeric value (C11):\n{lean}"
    );
    assert!(
        lean.contains("function LIMIT : Int"),
        "global param must emit as uninterpreted function (H12):\n{lean}"
    );
    assert!(
        lean.contains("let __rhs_0 : Int := (LIMIT)")
            && lean.contains("if n ≥ 0 then")
            && lean.contains("assert ((__rhs_0 : Int) ≠ 0)"),
        "division must truncate and check for 0 (C1/C7):\n{lean}"
    );
    assert!(
        lean.contains("let payload := n") && lean.contains("goto Done, payload"),
        "on e goto T with early return must forward original event payload (C6):\n{lean}"
    );
    assert!(
        lean.contains("__iter_x"),
        "mutated foreach binder must copy via __iter_x (C8):\n{lean}"
    );

    // 2. Unsound constructs MUST emit V0101 (`V_UNSUPPORTED_PLEAN`):
    //    - `on null` / `on halt` (`H10`)
    //    - `set[set[int]]` insertion (`C5`)
    let src_bad = r#"
event ePing;
machine M {
    var nested: set[set[int]];
    start state S {
        entry {
            var inner: set[int];
            nested.add(inner);
        }
        on idle do {}
        on halt do {}
        fair action retry when nested.size() > 0 {}
    }
}
"#;
    let (sm_bad, core_bad) = compile_source("fa4_bad.p", src_bad);
    let em_bad = emit_protocol_lean(&sm_bad, &core_bad, &EmitOptions::default());
    let errs: Vec<_> = em_bad
        .diagnostics
        .iter()
        .filter(|d| d.code == Some(p_diag::codes::V_UNSUPPORTED_PLEAN))
        .collect();
    assert!(
        errs.iter().any(|d| d.message.contains("`on idle`")),
        "expected V0101 for `on null` (H10): {errs:?}"
    );
    let action = (errs.iter()).find(|d| d.message.contains("retry"));
    let help = action.and_then(|d| d.help.as_deref()).unwrap_or_default();
    assert!(help.contains("write the step as the handler"), "{errs:?}");
    assert!(
        errs.iter().any(|d| d.message.contains("halt")),
        "expected V0101 for `on halt` (H10): {errs:?}"
    );
    assert!(
        errs.iter()
            .any(|d| d.message.contains("set or map inside a set")),
        "expected V0101 for set[set[int]] insertion (C5): {errs:?}"
    );
}

#[test]
fn the_parameters_of_a_spec_are_unknown_constants_in_a_proof() {
    let src = |tests: &str| {
        format!(
            "event eNumber: int;
            spec AtMost(most: int, name: string) observes eNumber {{
                var seen: int;
                on eNumber do (n: int) {{ assert n <= most; seen = seen + 1; }}
            }}
            fun Limit(n: int): int {{ var i: int; while (i < n) {{ i = i + 1; }} return i; }}
            machine Driver(n: int) {{ entry {{ send this, eNumber, n; }} ignore eNumber; }}
            init AtMost.most == 7;
            invariant most: AtMost.most > 0;
            {tests}"
        )
    };
    let one = src("test tc { system { Driver }; main Driver(1); check AtMost(Limit(7), \"a\"); }");
    let emitted = emit_with_diagnostics(&one);
    let errors = error_messages(&emitted);
    assert!(errors.is_empty(), "{errors:?}");
    let lean = &emitted.protocol_lean;
    // A constant, and no state that a step could change.
    assert!(lean.contains("function AtMost_most : Int"), "{lean}");
    assert!(lean.contains("type AtMost_State = (seen : Int)"), "{lean}");
    // The arguments, and the function that only they call, say nothing about a proof.
    assert!(!lean.contains("Limit"), "{lean}");

    // The proof does not depend on the test's arguments.
    let other = src("test tc { system { Driver }; main Driver(1); check AtMost(5, \"b\"); }");
    assert_eq!(emit_with_diagnostics(&other).protocol_lean, *lean);
}

#[test]
fn a_proof_says_that_its_specs_see_every_machine() {
    let src = |checks: &str| {
        format!(
            "event eGo;
            spec Quiet observes eGo {{ ignore eGo; }}
            machine Other {{ entry {{ announce eGo; }} }}
            machine Driver {{ entry {{ new Other(); }} }}
            module Others = {{ Other }};
            invariant same: forall (d: Driver) :: d == d;
            test tcA {{ system {{ Driver, Other }}; main Driver; {checks} }}
            test tcB {{ system {{ Driver, Other }}; main Driver; {checks} }}"
        )
    };
    let everywhere = emit_with_diagnostics(&src("check Quiet;"));
    assert!(everywhere.not_covered.is_empty());
    let part = emit_with_diagnostics(&src("check Quiet in Others;"));
    assert_eq!(part.protocol_lean, everywhere.protocol_lean);
    // Once, and not for every test.
    let said: Vec<(&str, bool)> = (part.not_covered.iter())
        .map(|n| (n.what.as_str(), n.blocks_pass))
        .collect();
    let expected = "`check Quiet in Others`: in the proof, the spec sees what all machines send";
    assert_eq!(said, [(expected, false)]);
}

#[test]
fn a_proof_warns_about_invariants_of_a_spec_that_a_test_shows_less() {
    let warnings = |tests: &str| -> Vec<(p_diag::Severity, String, u32)> {
        let src = format!(
            "event eGo; event eStop;
            spec Count(most: int) observes eGo {{ var n: int; start state On {{ on eGo do {{ n += 1; }} }} }}
            spec Other observes eStop {{ var n: int; on eStop do {{ n += 1; }} }}
            machine Sender {{ entry {{ announce eGo; announce eStop; }} }}
            machine Driver(n: int) {{ entry {{ new Sender(); }} }}
            module Senders = {{ Sender }};
            pure counted(): int = Count.n;
            invariant field: Count.n >= 0;
            invariant function: counted() >= 0;
            invariant both: Other.n + Count.n >= 0;
            lemma group {{ invariant state_of: Count is On; }}
            invariant parameter: Count.most > 0;
            invariant no_spec: forall (d: Driver) :: d == d;
            {tests}"
        );
        let (sm, core) = compile_source("narrower.p", &src);
        let emitted = emit_protocol_lean(&sm, &core, &EmitOptions::default());
        assert!(error_messages(&emitted).is_empty());
        (emitted.diagnostics.iter())
            .filter(|d| d.code == Some(p_diag::codes::V_NARROWER_SPEC))
            .map(|d| {
                let json = d.to_json(&sm);
                (json.severity, json.message, json.span.unwrap().line)
            })
            .collect()
    };
    let system = "system { Driver, Sender }; main Driver";
    // Every test shows `Count` everything.
    let all = format!("test tc {{ {system}(1); check Count(1), Other; }}");
    assert_eq!(warnings(&all), []);

    // A test with a parameter counts once.
    let part = format!(
        "{all}
        test tcPart(n: int in [1, 2]) {{ {system}(n); check Count(n) in Senders; check Other; }}
        test tcOther {{ {system}(1); check Count(1) in Senders; }}"
    );
    let warning = |name: &str, line: u32| {
        let message = format!(
            "the proof of invariant '{name}' says nothing about `check Count in Senders` in tests \
             'tcPart', 'tcOther': there 'Count' sees only what 'Senders' sends, and in the proof \
             what all machines send"
        );
        (p_diag::Severity::Warning, message, line)
    };
    let mut found = warnings(&part);
    found.sort_by_key(|(_, _, line)| *line);
    let expected = [
        warning("field", 8),
        warning("function", 9),
        warning("both", 10),
        warning("state_of", 11),
    ];
    assert_eq!(found, expected);
}

/// `{ B -> A }` and `replace A with B` both run B where the program creates A.
#[test]
fn a_proof_says_which_machine_it_is_about_when_a_test_runs_another() {
    let said = |test: &str| -> Vec<(String, bool)> {
        let emitted = emit_with_diagnostics(&format!(
            "event eGo;
            machine Real {{ entry {{ announce eGo; }} }}
            machine Fake {{ entry {{ announce eGo; }} }}
            machine Driver {{ entry {{ new Real(); }} }}
            invariant same: forall (d: Driver) :: d == d;
            {test}"
        ));
        (emitted.not_covered.into_iter())
            .map(|n| (n.what, n.blocks_pass))
            .collect()
    };
    let expected = "test 'tc' runs machine 'Fake' in place of 'Real'; the proof is about 'Real'";
    let own = said("test tc { system { Driver, Real }; main Driver; }");
    assert!(own.is_empty(), "{own:?}");
    for system in [
        "{ Driver, Fake -> Real }",
        "replace Real with Fake in { Driver, Real, Fake }",
    ] {
        let other = said(&format!("test tc {{ system {system}; main Driver; }}"));
        assert_eq!(other, [(expected.to_string(), false)], "{system}");
    }
}

#[test]
fn options_stop_a_proof_where_they_stop_a_run() {
    let emitted = emit_with_diagnostics(
        "event eAsk: option[int];
        event eName: int;
        machine Node {
            var nodes: map[int, Node];
            var up: option[Node];
            var n: int;
            on eAsk do (x) { n = x.value(); print f\"{x.value()}\"; }
            on eName do (k) { up = nodes.get(k); up = nodes[k]; }
        }
        spec Last observes eAsk, eName {
            var last: option[int];
            var top: int;
            on eAsk do (x) { last = x; }
            on eName do (k) { top = last.value(); }
        }
        machine Main {
            entry { var n = new Node(); send n, eAsk, 1; send n, eName, 1; }
            ignore eAsk, eName;
        }
        test tc { system { Main, Node }; main Main; check Last; }",
    );
    let errors = error_messages(&emitted);
    assert!(errors.is_empty(), "{errors:?}");
    let lean = &emitted.protocol_lean;
    // Both the assignment and the `print` need a value.
    assert_eq!(lean.matches("assert ((x) ≠ none)").count(), 2, "{lean}");
    assert!(
        lean.contains("ghost assert ((ghost.Last.last ≠ none))"),
        "{lean}"
    );
    // A machine that is `null` gives an empty option.
    for text in [
        "up = (if ((nodes).get k) = some PLean.MachineRef.null then none else ((nodes).get k))",
        "up = (if nodes[k] = PLean.MachineRef.null then none else some nodes[k])",
    ] {
        assert!(lean.contains(text), "{lean}");
    }
}

#[test]
fn the_library_in_lean() {
    let src = |fields: &str, steps: &str| {
        format!(
            "event e;
            machine Main {{
                var s: seq[int]; var t: seq[int]; var a: set[int]; var b: set[int];
                var n: int; var x: float; var ok: bool; var place: option[int];
                {fields}
                entry {{ send this, e; {steps} }}
                ignore e;
            }}
            test tc {{ system {{ Main }}; main Main; }}"
        )
    };
    for (step, expected) in [
        ("s = s + t;", "s = ((s) ++ (t))"),
        ("s = s + [n];", "s = ((s) ++ (__arg_0))"),
        (
            "s = s.slice(1, n);",
            "assert ((0 : Int) ≤ (1) ∧ (1) ≤ (n) ∧ (n) ≤ Int.ofNat (s).length)\n\
             s = (((s).drop ((1) : Int).toNat).take (((n) - (1)) : Int).toNat)",
        ),
        (
            "place = s.indexOf(n);",
            "place = (((s).idxOf? (n)).map Int.ofNat)",
        ),
        ("a = a.union(b);", "a = (PSet.union (a) (b))"),
        ("a = a.intersect(b);", "a = (PSet.inter (a) (b))"),
        ("a = a.difference(b);", "a = (PSet.sdiff (a) (b))"),
        (
            "ok = a.isSubsetOf(b);",
            "ok = (decide (∀ elem__of_subset ∈ a.support, elem__of_subset ∈ (b)))",
        ),
        ("n = s.sum();", "n = ((s).sum)"),
        ("n = a.sum();", "n = ((a).support.sum)"),
        (
            "n = s.min();",
            "assert (Int.ofNat (s).length > 0)\nn = (((s).min?).getD 0)",
        ),
        (
            "n = a.max();",
            "assert (Int.ofNat (a).card > 0)\nn = (((a).support.max?).getD 0)",
        ),
        ("n = min(n, 3);", "n = (if (3) < (n) then (3) else (n))"),
        ("n = max(n, 3);", "n = (if (n) < (3) then (3) else (n))"),
        ("n = abs(n);", "n = (if (n) < 0 then (- (n)) else (n))"),
        // What can fail stays, also where nothing uses the value.
        ("print f\"{s.max()}\";", "assert (Int.ofNat (s).length > 0)"),
        ("print f\"{a.min()}\";", "assert (Int.ofNat (a).card > 0)"),
        (
            "print f\"{s.slice(0, n).size()}\";",
            "assert ((0 : Int) ≤ (0) ∧ (0) ≤ (n) ∧ (n) ≤ Int.ofNat (s).length)",
        ),
    ] {
        let emitted = emit_with_diagnostics(&src("", step));
        assert!(error_messages(&emitted).is_empty(), "{step}");
        let lines: Vec<&str> = emitted.protocol_lean.lines().map(str::trim).collect();
        assert!(
            lines.join("\n").contains(expected),
            "{step}\n{}",
            lines.join("\n")
        );
    }

    let by_history = "by the order in which they were filled";
    let deep = "var all: seq[set[int]];";
    for (fields, step, expected) in [
        (deep, "place = all.indexOf(a);", by_history),
        (
            "var words: seq[string]; var word: string;",
            "word = words.min();",
            "'min' and 'max' of a collection only for 'int'",
        ),
        (
            "var times: set[float];",
            "x = times.sum();",
            "the elements of a set have another order in Lean",
        ),
    ] {
        let emitted = emit_with_diagnostics(&src(fields, step));
        let errors = error_messages(&emitted);
        assert!(
            errors.len() == 1 && errors[0].contains(expected),
            "{step}: {errors:?}"
        );
    }
}

#[test]
fn the_library_in_a_spec_and_an_invariant_in_lean() {
    let emitted = emit_with_diagnostics(
        "event eIds: seq[int];
        spec Top observes eIds {
            var top: int;
            on eIds do (s) { top = max(s.max(), s.slice(1, top).sum()); }
        }
        machine Main {
            var a: set[int];
            entry { send this, eIds, [1]; }
            ignore eIds;
        }
        invariant sub: forall (m: Main) :: m.a.isSubsetOf(m.a.union({1}));
        test tc { system { Main }; main Main; check Top; }",
    );
    assert!(error_messages(&emitted).is_empty());
    let lean = &emitted.protocol_lean;
    for text in [
        "(Int.ofNat (p').length > 0)",
        "((0 : Int) ≤ (1) ∧ (1) ≤ (ghost.Top.top) ∧ (ghost.Top.top) ≤ Int.ofNat (p').length)",
        "(∀ elem__of_subset, elem__of_subset ∈ m.a → elem__of_subset ∈ ((PSet.union (m.a)",
    ] {
        assert!(lean.contains(text), "{text}\n{lean}");
    }
}

/// The handler, function or property around each step, without the lines that say where it is.
fn lines(emitted: &EmittedLean) -> String {
    let lines = emitted.protocol_lean.lines().map(str::trim);
    lines.collect::<Vec<_>>().join("\n")
}

fn model_with(functions: &str, steps: &str, properties: &str) -> String {
    format!(
        "event ePut: (n: int, votes: map[int, int]);
        {functions}
        machine Main {{
            var s: set[int]; var q: seq[int]; var n: int; var ok: bool;
            entry {{ send this, ePut, (n = 1, votes = {{1: 1}}); }}
            on ePut do (p) {{ {steps} }}
        }}
        {properties}
        test tc {{ system {{ Main }}; main Main; }}"
    )
}

#[test]
fn queries_in_a_handler_in_lean() {
    for (step, expected) in [
        (
            "ok = forall (x in s) :: x < p.n;",
            "ok = decide (∀ (x : Int), x ∈ s → (x < p.n))",
        ),
        // Lean can compute `∃` only for a list.
        (
            "ok = exists (x in s) :: x < p.n;",
            "ok = decide (¬ (∀ (x : Int), x ∈ s → ¬ ((x < p.n))))",
        ),
        (
            "ok = forall (x in q) :: x < p.n;",
            "ok = decide (∀ (x : Int), x ∈ q → (x < p.n))",
        ),
        (
            "ok = forall (k in p.votes) :: k > 0;",
            "ok = decide (∀ (k : Int), k ∈ p.votes.keySet → (k > 0))",
        ),
        // A pair is a key and a lookup, which cannot fail.
        (
            "ok = exists (k, v in p.votes) :: k == v;",
            "ok = decide (¬ (∀ (k : Int), k ∈ p.votes.keySet → \
             ¬ ((k = ((p.votes.get k).getD (0 : Int))))))",
        ),
        (
            "ok = forall (i in 0 ..< p.n) :: i in s;",
            "ok = decide (∀ (i : Int), 0 ≤ i → i < p.n → (i ∈ s))",
        ),
        (
            "s = {x for x in s if x > 1};",
            "s = (PLean.PSet.filter s (fun (x : Int) => (x > 1)))",
        ),
        ("s = {x for x in s};", "s = s"),
        (
            "s = {x + 1 for x in s if x > 1};",
            "s = (PLean.PSet.ofList ((s.support.filter (fun (x : Int) => decide ((x > 1))))\
             .map (fun (x : Int) => ((x + 1) : Int))))",
        ),
        // Bare numbers would be natural numbers.
        (
            "s = {2 for x in s};",
            "s = (PLean.PSet.ofList (s.support.map (fun (x : Int) => (2 : Int))))",
        ),
        (
            "q = [x for x in q if x != p.n];",
            "q = (q.filter (fun (x : Int) => decide ((x ≠ p.n))))",
        ),
        (
            "q = [i for i in 1 ..< p.n];",
            "q = ((List.range (p.n - 1 : Int).toNat).map (fun n__ => 1 + Int.ofNat n__))",
        ),
        // What an element needs is checked for all of them before the statement.
        (
            "s = {p.votes[x] for x in s};",
            "assert (∀ (x : Int), x ∈ s → (x ∈ p.votes))\n\
             s = (PLean.PSet.ofList (s.support.map \
             (fun (x : Int) => (((p.votes.get x).getD (0 : Int)) : Int))))",
        ),
        // The value needs its key only for elements that meet the condition.
        (
            "s = {p.votes[x] for x in s if x > 1};",
            "assert (∀ (x : Int), x ∈ s → ((x > 1) → (x ∈ p.votes)))\n",
        ),
        (
            "ok = exists (x in s) :: 4 / x > 0;",
            "assert (∀ (x : Int), x ∈ s → (x ≠ 0))\n",
        ),
        // The condition itself is evaluated for all of them.
        (
            "s = {x for x in s if p.votes[x] > 0};",
            "assert (∀ (x : Int), x ∈ s → (x ∈ p.votes))\n",
        ),
        (
            "s = {x for x in s if x == 0 || 4 / x > 1};",
            "assert (∀ (x : Int), x ∈ s → (¬ ((x = 0)) → (x ≠ 0)))\n",
        ),
        // The same for what a query inside a query goes through.
        (
            "ok = forall (x in s) :: forall (i in 0 ..< p.votes[x]) :: i < 9;",
            "assert (∀ (x : Int), x ∈ s → (x ∈ p.votes))\n",
        ),
        // The order does not matter here, so it may be another one in Lean.
        ("s = {k for k in p.votes.keys()};", "s = p.votes.keySet"),
        ("s = {k for k in keys(p.votes)};", "s = p.votes.keySet"),
        (
            "ok = forall (v in p.votes.values()) :: v > 0;",
            "List Int := ((p.votes).values)",
        ),
    ] {
        let emitted = emit_with_diagnostics(&model_with("", step, ""));
        assert!(error_messages(&emitted).is_empty(), "{step}");
        let lean = lines(&emitted);
        assert!(lean.contains(expected), "{step}\n{expected}\n{lean}");
        let range = step.contains("..<");
        assert_eq!(lean.contains("instance decidableRange"), range, "{step}");
        assert!(lean.contains("set_option synthInstance.maxSize"), "{step}");
    }
    let without = lines(&emit_with_diagnostics(&model_with("", "n = p.n;", "")));
    assert!(!without.contains("decidableRange") && !without.contains("set_option"));
}

#[test]
fn queries_in_functions_specs_and_properties_in_lean() {
    let emitted = emit_with_diagnostics(&model_with(
        "pure below(s: set[int], n: int): bool = forall (x in s) :: x < n;
        spec Sp observes ePut {
            var seen: set[int];
            on ePut do (p) {
                seen = {x for x in seen if x != p.n};
                assert exists (x in seen) :: p.votes[x] > 0;
            }
        }",
        "assert below(s, p.n);",
        "invariant some: forall (m: Main) :: exists (x in m.s) :: x > 0;
        invariant pairs: forall (m: Main, e: ePut) :: forall (k, v in e.votes) :: v > k;
        invariant few: forall (m: Main) :: {x for x in m.s if x > 0}.size() == 0;",
    ));
    assert!(error_messages(&emitted).is_empty());
    let lean = lines(&emitted);
    for text in [
        "function below (s : PSet Int) (n : Int) : Bool = decide ((∀ (x : Int), x ∈ s → (x < n)))",
        "(fun (x : Int) => (x ≠ p'.n))) :) → (x ∈ p'.votes))",
        // Nothing computes a property, so it can say `∃`.
        "(∃ (x : Int), x ∈ m.s ∧ (x > 0))",
        "((Int.ofNat ((PLean.PSet.filter m.s (fun (x : Int) => (x > 0)))).card) = 0)",
    ] {
        assert!(lean.contains(text), "{text}\n{lean}");
    }
}

/// A `pure` function is a term in Lean, and a term has no way to fail. Whoever calls one that can
/// fail in P has to show that it does not.
#[test]
fn a_call_of_a_function_that_can_fail_is_checked_in_lean() {
    let functions = "pure half(n: int, d: int): int = n / d;
        pure deep(n: int): int = if (n > 0) half(4, n) else 0;
        pure first(q: seq[int]): int = q[0];
        pure fine(n: int): int = n / 2;
        pure ratio(a: float, b: float): bool = a / b > 1.0;";
    for (step, expected) in [
        ("n = half(4, p.n);", "assert (p.n ≠ 0)\n"),
        ("n = deep(p.n);", "assert ((p.n > 0) → (p.n ≠ 0))\n"),
        ("n = first(q);", "Int.ofNat (q).length"),
        (
            "s = {fine(p.votes[x]) for x in s};",
            "assert (∀ (x : Int), x ∈ s → (x ∈ p.votes))\n",
        ),
    ] {
        let emitted = emit_with_diagnostics(&model_with(functions, step, ""));
        assert!(error_messages(&emitted).is_empty(), "{step}");
        let lean = lines(&emitted);
        assert!(lean.contains(expected), "{step}\n{expected}\n{lean}");
    }
    // Numbers with a fraction can be divided by zero.
    for step in ["n = fine(p.n);", "ok = ratio(1.5, 0.5);"] {
        let safe = lines(&emit_with_diagnostics(&model_with(functions, step, "")));
        assert!(!safe.contains("assert"), "{safe}");
    }

    let endless = "pure down(n: int): int = if (n == 0) 0 else 4 / n + down(n - 1);
        pure other(n: int): int = down(n) + 1;";
    for (step, property) in [
        ("n = down(p.n);", ""),
        ("n = other(p.n);", ""),
        (
            "",
            "invariant same: forall (m: Main) :: down(m.n) == down(m.n);",
        ),
        (
            "",
            "invariant same: forall (m: Main) :: other(m.n) == other(m.n);",
        ),
        ("", "axiom same: other(3) == 4;"),
    ] {
        let emitted = emit_with_diagnostics(&model_with(endless, step, property));
        let errors = error_messages(&emitted);
        assert!(
            errors
                .iter()
                .any(|e| e.contains("cannot check that 'down' does not fail")),
            "{step} {property}: {errors:?}"
        );
    }
    // Nothing is wrong with the function itself.
    assert!(error_messages(&emit_with_diagnostics(&model_with(endless, "", ""))).is_empty());
}

/// In Lean, `m[k]` has some value for a missing key too. So a property also says that it can be
/// evaluated, except where the formula around it says so already.
#[test]
fn a_property_says_that_it_has_a_value() {
    let invariant = |formula: &str| {
        let emitted = emit_with_diagnostics(&format!(
            "event eVote: int;
            pure at(v: map[int, bool], k: int): bool = v[k];
            pure voted(m: Main, k: int): bool = m.v[k];
            pure always(k: int): bool = true;
            machine Main {{ var v: map[int, bool]; var q: seq[int]; var n: int; ignore eVote; }}
            invariant claim: {formula};
            test tc {{ system {{ Main }}; main Main; }}"
        ));
        assert!(error_messages(&emitted).is_empty(), "{formula}");
        let lean = lines(&emitted);
        let text = (lean.lines()).find_map(|l| l.strip_prefix("invariant claim_prop : "));
        text.unwrap_or_else(|| panic!("{formula}\n{lean}"))
            .to_string()
    };
    let v = |k: &str| format!("((m.v.get {k}).getD false)");
    let (v1, v2, vk) = (v("1"), v("2"), v("k"));
    for (body, expected) in [
        // Without a lookup, nothing is added.
        ("m.n > 0", "(m.n > 0)".to_string()),
        ("m.v[1]", format!("((1 ∈ m.v) ∧ ({v1} = true))")),
        ("!m.v[1]", format!("((1 ∈ m.v) ∧ ({v1} = false))")),
        (
            "m.v[1] && m.v[2]",
            format!("(((1 ∈ m.v) ∧ ({v1} = true)) ∧ ((2 ∈ m.v) ∧ ({v2} = true)))"),
        ),
        // The right side only needs a value if it is evaluated, the left side always.
        (
            "m.v[1] || m.v[2]",
            format!("((1 ∈ m.v) ∧ (({v1} = true) ∨ ((2 ∈ m.v) ∧ ({v2} = true))))"),
        ),
        (
            "m.v[1] ==> m.v[2]",
            format!("((1 ∈ m.v) ∧ (({v1} = true) → ((2 ∈ m.v) ∧ ({v2} = true))))"),
        ),
        ("m.n > 0 ==> m.v[1]", format!("((m.n > 0) → ((1 ∈ m.v) ∧ ({v1} = true)))")),
        // The left side said already that the key is there.
        ("1 in m.v ==> m.v[1]", format!("((1 ∈ m.v) → ({v1} = true))")),
        ("1 in m.v && m.n > 0 ==> m.v[1]", format!("(((1 ∈ m.v) ∧ (m.n > 0)) → ({v1} = true))")),
        ("!(1 in m.v) || m.v[1]", format!("(¬ ((1 ∈ m.v)) ∨ ({v1} = true))")),
        ("m.v[1] || !m.v[1]", format!("((1 ∈ m.v) ∧ (({v1} = true) ∨ ({v1} = false)))")),
        // It said something else, or the opposite.
        (
            "1 in m.v || m.v[1]",
            format!("((1 ∈ m.v) ∨ ((1 ∈ m.v) ∧ ({v1} = true)))"),
        ),
        ("2 in m.v ==> m.v[1]", format!("((2 ∈ m.v) → ((1 ∈ m.v) ∧ ({v1} = true)))")),
        (
            "if (1 in m.v) m.v[1] else m.v[2]",
            format!("(((1 ∈ m.v) → ({v1} = true)) ∧ (¬ ((1 ∈ m.v)) → ((2 ∈ m.v) ∧ ({v2} = true))))"),
        ),
        (
            "forall (k: int) :: k > 5 ==> m.v[k]",
            format!("∀ (k : Int), ((k > 5) → ((k ∈ m.v) ∧ ({vk} = true)))"),
        ),
        // Every element needs a value, also where one is enough to make the formula true.
        (
            "exists (k: int) :: k > 5 && m.v[k]",
            format!("((∀ (k : Int), ((k > 5) → (k ∈ m.v))) ∧ (∃ (k : Int), ((k > 5) ∧ ({vk} = true))))"),
        ),
        (
            "!forall (k: int) :: m.v[k]",
            format!("((∀ (k : Int), (k ∈ m.v)) ∧ ¬ (∀ (k : Int), ({vk} = true)))"),
        ),
        ("forall (k in m.v) :: m.v[k]", format!("(∀ (k : Int), k ∈ m.v → ({vk} = true))")),
        (
            "exists (k in m.v) :: m.v[k]",
            format!("(∃ (k : Int), k ∈ m.v ∧ ({vk} = true))"),
        ),
        ("10 / m.n > 1", "((m.n ≠ 0) ∧ ((10 / m.n) > 1))".to_string()),
        // A function is evaluated with its arguments, and so are arguments that it does not use.
        ("at(m.v, 1)", "((1 ∈ m.v) ∧ ((at_ m.v 1) = true))".to_string()),
        ("voted(m, 1)", format!("((1 ∈ m.v) ∧ ({v1} = true))")),
        (
            "always(m.q[0])",
            "((0 ≤ 0 ∧ 0 < Int.ofNat (m.q).length) ∧ ((always ((m.q).getD (0 : Int).toNat (0 : Int))) = true))"
                .to_string(),
        ),
    ] {
        let formula = format!("forall (m: Main) :: {body}");
        assert_eq!(invariant(&formula), format!("∀ (m : Main), {expected}"), "{body}");
    }
}

/// The report only mentions values if the formula leaves open whether it has one.
#[test]
fn the_report_knows_which_properties_need_values() {
    for (body, needs_values) in [
        ("m.n > 0", false),
        ("m.n in m.v ==> m.v[m.n]", false),
        ("forall (k in m.v) :: m.v[k]", false),
        ("m.v[m.n]", true),
        ("10 / m.n == 1", true),
    ] {
        let emitted = emit_with_diagnostics(&format!(
            "event eVote: int;
            machine Main {{ var v: map[int, bool]; var n: int; ignore eVote; }}
            invariant claim: forall (m: Main) :: {body};
            test tc {{ system {{ Main }}; main Main; }}"
        ));
        assert_eq!(emitted.claims[0].needs_values, needs_values, "{body}");
    }
}

/// The same holds for everything else that a proof claims or takes as given.
#[test]
fn what_a_proof_assumes_has_a_value() {
    let emitted = emit_with_diagnostics(
        "event eAdd: set[int];
        const w: map[int, int];
        axiom heavy: w[1] > 0;
        fun Pick(n: int) return (r: int);
            requires w[n] > 1;
            ensures w[n] > r;
        machine Main {
            var m: map[int, int];
            var nodes: seq[Main];
            entry { send this, eAdd, {1}; }
            on eAdd do (ks) {
                var n: int;
                for (k in ks)
                    invariant same: w[n] > 3;
                { n = n + 1; }
                assert nodes[n] is Main;
            }
        }
        init forall (x: Main) :: x.m[3] == 0;
        test tc { system { Main }; main Main; }",
    );
    assert!(
        error_messages(&emitted).is_empty(),
        "{:?}",
        error_messages(&emitted)
    );
    let lean = lines(&emitted);
    for text in [
        "paxiom heavy : ((1 ∈ w) ∧ (((w.get 1).getD (0 : Int)) > 0))",
        "(((n ∈ w) ∧ (((w.get n).getD (0 : Int)) > 1))) → (((n ∈ w) ∧ (((w.get n).getD (0 : Int)) > (Pick n __call))))",
        "init-holds (∀ (x : Main), ((3 ∈ x.m) ∧ (((x.m.get 3).getD (0 : Int)) = 0)))",
        "invariant same : ((n ∈ w) ∧ (((w.get n).getD (0 : Int)) > 3))",
        "assert (0 ≤ n ∧ n < Int.ofNat (nodes).length)\nassert ((is_Main",
    ] {
        assert!(lean.contains(text), "{text}\n{lean}");
    }
}

/// A quantifier over messages ranges over those sent so far. Nothing may be asked about the others
/// before the formula says so.
#[test]
fn a_lookup_about_a_message_needs_one_that_was_sent() {
    let invariant = |formula: &str| {
        let lean = lines(&emit_with_diagnostics(&format!(
            "event eVote: (n: int, v: map[int, bool]);
            const w: map[int, bool];
            machine Main {{ entry {{ send this, eVote, (n = 1, v = {{1: true}}); }} ignore eVote; }}
            invariant claim: {formula};
            test tc {{ system {{ Main }}; main Main; }}"
        )));
        (lean.lines())
            .find_map(|l| l.strip_prefix("invariant claim_prop : "))
            .unwrap_or_else(|| panic!("{formula}\n{lean}"))
            .to_string()
    };
    let value = "((e.v.get e.n).getD false) = true";
    for (formula, expected) in [
        (
            "forall (e: eVote) :: e.v[e.n]",
            format!("∀ (e : eVote), sent e s → (((e.n ∈ e.v) ∧ ({value})))"),
        ),
        (
            "forall (e: eVote) :: sent e ==> e.v[e.n]",
            format!("∀ (e : eVote), ((sent e s) → ((e.n ∈ e.v) ∧ ({value})))"),
        ),
        (
            "forall (e: eVote) :: e.v[e.n] && inflight e ==> e.n > 0",
            format!(
                "∀ (e : eVote), sent e s → (((e.n ∈ e.v) ∧ ((({value}) ∧ (inflight e s)) → (e.n > 0))))"
            ),
        ),
        (
            "new_sends e => e is eVote ==> w[1]",
            "new_sends e => ((e is eVote) → ((1 ∈ w) ∧ (((w.get 1).getD false) = true)))".into(),
        ),
        (
            "!forall new (e: eVote) :: e.v[e.n]",
            format!(
                "((new_sends e => (e is eVote → (e.n ∈ e.v))) ∧ ¬ (new_sends e => (e is eVote → ({value}))))"
            ),
        ),
        (
            "exists (e: eVote) :: e.v[e.n]",
            format!(
                "((∀ (e : eVote), sent e s → ((e.n ∈ e.v))) ∧ (∃ (e : eVote), sent e s ∧ (({value}))))"
            ),
        ),
    ] {
        assert_eq!(invariant(formula), expected, "{formula}");
    }
}

/// Two sets are equal in P if they have the same elements. Inside another collection, Lean would
/// also look at the order in which they were filled.
#[test]
fn a_collection_of_sets_is_refused_in_lean() {
    for step in [
        "n = { {1, 2}, {2, 1} }.size();",
        "n = { {x, n} for x in s }.size();",
        "n = { {1, 2}: 1 }.size();",
    ] {
        let emitted = emit_with_diagnostics(&model_with("", step, ""));
        let errors = error_messages(&emitted);
        assert!(
            errors.len() == 1 && errors[0].contains("the order in which it was filled"),
            "{step}: {errors:?}"
        );
    }
}

/// `keys(m)` is a sequence, which has another order in Lean.
#[test]
fn a_sequence_built_from_the_keys_is_refused_in_lean() {
    let step = "q = [k for k in keys(p.votes)];";
    let emitted = emit_with_diagnostics(&model_with("", step, ""));
    let errors = error_messages(&emitted);
    assert!(
        errors.len() == 1 && errors[0].contains("have another order in Lean"),
        "{errors:?}"
    );
}

/// Lean takes numbers for natural ones unless something says otherwise, and there `3 - 5` is 0.
#[test]
fn a_difference_is_an_integer_in_lean() {
    for (step, expected) in [
        ("assert 3 - 5 == 0;", "assert (((3 - 5 : Int) = 0))"),
        ("n = p.n - 1;", "n = (p.n - 1 : Int)"),
    ] {
        let lean = lines(&emit_with_diagnostics(&model_with("", step, "")));
        assert!(lean.contains(expected), "{step}\n{expected}\n{lean}");
    }
    let property = "invariant I: forall (m: Main) :: 3 - 5 < m.n;";
    let lean = lines(&emit_with_diagnostics(&model_with("", "", property)));
    assert!(lean.contains("((3 - 5 : Int) < m.n)"), "{lean}");
}

/// A proof holds for every value, so what a test and its driver define changes nothing in it.
#[test]
fn definitions_do_not_change_a_proof() {
    let model = |in_driver: &str, test: &str| {
        let src = format!(
            "event eGo;
            const top: int;
            const all_of_them: set[M];
            pure weight(n: int): int;
            pure name(m: M): string;
            machine M {{ var n: int; start state S {{ on eGo do {{ n = weight(top); }} }} }}
            machine Driver {{ var made: map[int, M]; start state S {{ entry {{
                var m = new M();
                made[0] = m;
                {in_driver}
                send m, eGo;
            }} ignore eGo; }} }}
            invariant known: forall (m: M) :: m in all_of_them ==> m.n <= weight(top);
            {test}"
        );
        let emitted = emit_with_diagnostics(&src);
        assert_eq!(error_messages(&emitted), Vec::<&str>::new(), "{src}");
        let text = emitted.protocol_lean.lines().map(str::trim);
        let code: Vec<String> = text
            .filter(|line| !line.starts_with("--"))
            .map(str::to_string)
            .collect();
        (emitted.protocol_lean.clone(), code)
    };
    let (text, without) = model("", "");
    assert!(text.contains("function top : Int"), "{text}");
    assert!(
        text.contains("function all_of_them : PSet PLean.MachineRef"),
        "{text}"
    );
    assert!(text.contains("function weight (n : Int) : Int"), "{text}");

    let (text, with) = model(
        "define weight(n) = {{m, x} for x in made.values()}.size() + n;
         if (m == made[0]) { define name(x) = f\"{x} in {made}\"; }
         else { define name(m2) = \"another\"; }
         for (i in 0 ..< 1) invariant i >= 0; { define all_of_them = {m}; }",
        "test tc { system { M, Driver }; main Driver; define top = 3; }",
    );
    let loops = |line: &String| line.contains("while") || line.contains("invariant");
    assert!(with.iter().any(loops), "{text}");
    assert!(text.contains("-- define weight"), "{text}");

    let (_, with) = model(
        "define weight(n) = {{m, x} for x in made.values()}.size() + n;
         define all_of_them = {m};",
        "test tc { system { M, Driver }; main Driver; define top = 3; define name(x) = f\"{x}\"; }",
    );
    assert_eq!(with, without);
}

#[test]
fn questions_about_messages() {
    let emitted = emit_with_diagnostics(
        "event eGo: int;
        machine Main {
            var nodes: set[machine];
            start state S {
                entry { nodes = {this}; send all nodes, eGo, 1; }
                ignore eGo;
            }
        }
        init forall (m: Main) :: m.nodes == {};
        lemma one { invariant from: forall (e: eGo, m: Main) :: sent e && e sentBy m ==> e targets m; }
        theorem two { invariant order: forall (a: eGo, b: eGo) :: a before b ==> !(b before a); }
        proof { prove one; prove two using one; }",
    );
    assert_eq!(error_messages(&emitted), Vec::<&str>::new());
    let text = &emitted.protocol_lean;
    let has = |line: &str| assert!(text.contains(line), "{line}\n{text}");
    has("PLean.Msg.src e = m.ref");
    has("e targets m.ref");
    has("a ≺ b");
    has("¬ ((b ≺ a))");
    // What the loop of `send all` has sent.
    has("PLean.Msg.src sent = this.ref");
}
