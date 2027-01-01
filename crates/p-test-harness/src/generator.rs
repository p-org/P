//! Structured grammar-aware random P protocol differential generator.
//!
//! Pure clean-room deterministic SplitMix64 generator synthesizing well-typed, bounded,
//! runnable P protocols for:
//! 1. Multi-actor cross-engine `PEx` differential verification across all 7 explicit engine
//!    configurations (`pex`, `pex+dpor`, `pex+symmetry`, `pex+scalarset`, `pex+bfs`,
//!    `pex+iddfs`, `pex+exact`), plus `p fmt` and VM hash/codec round-trip invariants.
//! 2. Deterministic single-machine and `spec`-monitor protocols verified live via
//!    Oracle A (`p-vm` <-> `p-rust-emit` compiled with `rustc --edition 2024 -D warnings`)
//!    and Oracle B (`PObserve` 1 vs 4 workers vs compiled native Rust monitors).

use std::fmt::Write as _;
use std::sync::Arc;

use p_checker::{BufferKind, BugCategory, Verdict};
use p_observe_core::EventRecord;
use p_vm::compile::compile_program;

use crate::diff_observe::compare_observe;
use crate::diff_rust::{
    LockstepEvent, LockstepVal, compile_p_to_core, verify_machine_lockstep,
    verify_monitor_lockstep_with_args,
};
use crate::directives::EngineKind;
use crate::runner::{run_explicit_engine, verify_fmt_invariants, verify_vm_invariants};

/// Default PR case counts: 40 multi-actor protocols + 6 deterministic Rust-emit/Observe cases.
pub const DEFAULT_MULTI_ACTOR_CASES: usize = 40;
pub const DEFAULT_RUST_LOCKSTEP_CASES: usize = 6;

/// The number of the first random machine and spec, from `P4_FUZZ_FROM`: to go on after a program
/// that failed, or to run only that one.
pub fn first_random_program() -> u64 {
    std::env::var("P4_FUZZ_FROM")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0)
}

/// Reads optional `P4_FUZZ_CASES` environment variable (defaulting to 40 multi-actor + 6 Rust
/// lockstep cases for fast PR runs; e.g. `P4_FUZZ_CASES=200` runs 200 multi-actor + 30 Rust cases).
pub fn fuzz_case_counts() -> (usize, usize) {
    let multi = std::env::var("P4_FUZZ_CASES")
        .ok()
        .and_then(|v| v.trim().parse::<usize>().ok())
        .filter(|&n| n > 0)
        .unwrap_or(DEFAULT_MULTI_ACTOR_CASES);
    let rust_cases = if multi == DEFAULT_MULTI_ACTOR_CASES {
        DEFAULT_RUST_LOCKSTEP_CASES
    } else {
        (multi.saturating_mul(DEFAULT_RUST_LOCKSTEP_CASES) / DEFAULT_MULTI_ACTOR_CASES)
            .max(DEFAULT_RUST_LOCKSTEP_CASES)
    };
    (multi, rust_cases)
}

/// Deterministic clean-room SplitMix64 PRNG.
#[derive(Debug, Clone)]
pub struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    pub fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    #[inline]
    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    #[inline]
    pub fn gen_range(&mut self, upper: usize) -> usize {
        if upper <= 1 {
            0
        } else {
            (self.next_u64() as usize) % upper
        }
    }

    #[inline]
    pub fn gen_bool(&mut self, num: usize, den: usize) -> bool {
        self.gen_range(den) < num
    }
}

/// Generated multi-actor P protocol ready for cross-engine differential checking.
#[derive(Debug, Clone)]
pub struct GeneratedMultiActorProtocol {
    pub seed: u64,
    pub family: &'static str,
    pub intended_buggy: bool,
    pub source: String,
}

/// Generated deterministic single-machine protocol + event stream for Oracle A lockstep testing.
#[derive(Debug, Clone)]
pub struct GeneratedDeterministicMachine {
    pub seed: u64,
    pub machine_name: String,
    pub source: String,
    pub events: Vec<LockstepEvent>,
}

/// Generated deterministic `spec` monitor + event streams for Oracle A & Oracle B testing.
#[derive(Debug, Clone)]
pub struct GeneratedDeterministicMonitor {
    pub seed: u64,
    pub monitor_name: String,
    /// The arguments that the test in `source` gives it, if it has parameters.
    pub args: Vec<LockstepVal>,
    pub source: String,
    pub lockstep_events: Vec<LockstepEvent>,
    pub partitioned_records: Vec<EventRecord>,
}

/// Result of verifying one generated multi-actor protocol across all 7 explicit `PEx` engines.
#[derive(Debug, Clone)]
pub struct MultiActorDiffResult {
    pub seed: u64,
    pub family: &'static str,
    pub passed: bool,
    pub bug_category: Option<BugCategory>,
    pub baseline_states: usize,
    pub dpor_states: usize,
    pub scalarset_states: usize,
    pub bag_verified: bool,
}

/// Result of verifying one generated deterministic protocol via Oracle A (+ Oracle B for monitors).
#[derive(Debug, Clone)]
pub struct RustLockstepDiffResult {
    pub seed: u64,
    pub kind: &'static str,
    pub steps_compared: usize,
    pub had_error: bool,
}

/// All 7 explicit `PEx` engine configurations verified in lockstep on every generated protocol.
pub const ALL_EXPLICIT_ENGINES: [EngineKind; 8] = [
    EngineKind::Pex,
    EngineKind::PexDpor,
    EngineKind::PexAmple,
    EngineKind::PexSymmetry,
    EngineKind::PexScalarset,
    EngineKind::PexBfs,
    EngineKind::PexIddfs,
    EngineKind::PexExact,
];

/// Bag-compatible safety-only explicit `PEx` engine configurations.
pub const BAG_EXPLICIT_ENGINES: [EngineKind; 5] = [
    EngineKind::Pex,
    EngineKind::PexSymmetry,
    EngineKind::PexScalarset,
    EngineKind::PexBfs,
    EngineKind::PexExact,
];

/// Synthesizes a well-typed, bounded multi-actor P protocol from `seed`.
///
/// Roughly 35% of generated protocols contain a reachable single-category bug (`AssertionFailure`,
/// `UnhandledEvent`, or `Deadlock`), and ~65% pass cleanly across all interleavings.
pub fn generate_multi_actor_protocol(seed: u64) -> GeneratedMultiActorProtocol {
    let mut rng = SplitMix64::new(seed ^ 0x5034_4d55_4c54_4900);
    if rng.gen_bool(55, 100) {
        gen_symmetric_worker_pool(seed, &mut rng)
    } else {
        gen_concurrent_actors_protocol(seed, &mut rng)
    }
}

fn gen_symmetric_worker_pool(seed: u64, rng: &mut SplitMix64) -> GeneratedMultiActorProtocol {
    let has_spec = rng.gen_bool(45, 100);
    let use_hot_spec = has_spec && rng.gen_bool(50, 100);
    let choose_mode = rng.gen_range(4); // 0=none, 1=choose(1), 2=choose(2), 3=dead choose(1)
    let use_defer = rng.gen_bool(50, 100);
    let use_ignore = rng.gen_bool(50, 100);
    let inject_bug = rng.gen_bool(35, 100);
    let bug_variant = if inject_bug { rng.gen_range(3) } else { 99 };
    let base_weight = 1 + rng.gen_range(3) as i64;
    // Use 3 symmetric workers when no live multi-way choose multiplies the DPOR tree,
    // and 2 workers when live choose(1)/choose(2) or defer is active so all 7 engines finish fast.
    let num_workers = if choose_mode == 1 || choose_mode == 2 || use_defer {
        2
    } else {
        2 + rng.gen_range(2)
    };

    let mut s = String::new();
    let _ = writeln!(s, "// Generated symmetric worker pool (seed={seed})");
    s.push_str("event eWork: Worker;\n");
    s.push_str("event eAck: int;\n");
    s.push_str("event eDone: int;\n");
    s.push_str("event eNoop;\n");
    if use_defer {
        s.push_str("event ePrime;\n");
    }
    if bug_variant == 2 {
        s.push_str("event eUnexpected;\n");
    }
    s.push('\n');

    if has_spec {
        s.push_str("spec PoolSafety observes eWork, eDone {\n");
        s.push_str("    var started: int;\n");
        s.push_str("    var finished: int;\n");
        s.push_str("    var busy: bool;\n");
        s.push_str("    start state Ready {\n");
        s.push_str("        on eWork do (w: Worker) {\n");
        s.push_str("            started = started + 1;\n");
        s.push_str("            busy = true;\n");
        if bug_variant == 1 {
            // Reachable race: if 2 workers both send eWork before any eDone, started - finished >= 2.
            s.push_str(
                "            assert started - finished < 2, \"concurrent in-flight violation\";\n",
            );
        } else {
            let _ = writeln!(
                s,
                "            assert started <= {num_workers}, \"started exceeded pool\";"
            );
        }
        s.push_str("            goto Active;\n");
        s.push_str("        }\n");
        s.push_str("        ignore eDone;\n");
        s.push_str("    }\n");
        if use_hot_spec {
            s.push_str("    hot state Active {\n");
        } else {
            s.push_str("    state Active {\n");
        }
        s.push_str("        on eWork do (w: Worker) {\n");
        s.push_str("            started = started + 1;\n");
        if bug_variant == 1 {
            s.push_str(
                "            assert started - finished < 2, \"concurrent in-flight violation\";\n",
            );
        } else {
            let _ = writeln!(
                s,
                "            assert started <= {num_workers}, \"started exceeded pool\";"
            );
        }
        s.push_str("        }\n");
        s.push_str("        on eDone do (v: int) {\n");
        s.push_str("            finished = finished + 1;\n");
        s.push_str("            assert finished <= started, \"finished exceeded started\";\n");
        s.push_str("            if (finished == started) {\n");
        s.push_str("                busy = false;\n");
        s.push_str("                goto Ready;\n");
        s.push_str("            }\n");
        s.push_str("        }\n");
        s.push_str("    }\n");
        s.push_str("}\n\n");
    }

    // Coordinator machine
    s.push_str("machine Coordinator {\n");
    s.push_str("    var seen: int;\n");
    s.push_str("    var completed: int;\n");
    s.push_str("    var totalVal: int;\n");
    s.push_str("    var parity: bool;\n");
    s.push_str("    start state Running {\n");
    if use_ignore {
        s.push_str("        ignore eNoop;\n");
    }
    s.push_str("        on eWork do (w: Worker) {\n");
    s.push_str("            seen = seen + 1;\n");
    s.push_str("            parity = !parity;\n");
    if has_spec {
        s.push_str("            announce eWork, w;\n");
    }
    let _ = writeln!(s, "            send w, eAck, {base_weight};");
    s.push_str("        }\n");
    s.push_str("        on eDone do (v: int) {\n");
    s.push_str("            completed = completed + 1;\n");
    s.push_str("            totalVal = totalVal + v;\n");
    if has_spec {
        s.push_str("            announce eDone, v;\n");
    }
    if bug_variant == 0 || (bug_variant == 1 && !has_spec) {
        let _ = writeln!(
            s,
            "            assert completed < {num_workers}, \"injected coordinator cap bug\";"
        );
    } else {
        let _ = writeln!(
            s,
            "            assert completed <= {num_workers}, \"completed exceeded pool\";"
        );
    }
    if bug_variant == 2 {
        let _ = writeln!(s, "            if (completed == {num_workers}) {{");
        s.push_str("                var me: machine = this;\n");
        s.push_str("                send me, eUnexpected;\n");
        s.push_str("            }\n");
    }
    s.push_str("        }\n");
    s.push_str("    }\n");
    s.push_str("}\n\n");

    // Homogeneous Worker machine (scalarset-eligible!)
    s.push_str("machine Worker {\n");
    s.push_str("    var coord: Coordinator;\n");
    s.push_str("    var token: int;\n");
    s.push_str("    var active: bool;\n");
    s.push_str("    start state Init {\n");
    s.push_str("        entry (c: Coordinator) {\n");
    s.push_str("            var pick: int;\n");
    s.push_str("            coord = c;\n");
    s.push_str("            active = true;\n");
    match choose_mode {
        1 => {
            s.push_str("            pick = choose(1);\n");
            let _ = writeln!(s, "            token = {base_weight} + pick;");
        }
        2 => {
            s.push_str("            pick = choose(2);\n");
            let _ = writeln!(
                s,
                "            if (pick == 0) {{ token = {base_weight}; }} else {{ token = {base_weight} + 1; }}"
            );
        }
        3 => {
            // Dead choose(1) value (for `PEx+Symmetry` dead-choose reduction!)
            s.push_str("            pick = choose(1);\n");
            let _ = writeln!(s, "            token = {base_weight};");
        }
        _ => {
            let _ = writeln!(s, "            token = {base_weight};");
        }
    }
    if use_ignore {
        s.push_str("            send this, eNoop;\n");
        s.push_str("            send coord, eNoop;\n");
    }
    s.push_str("            send coord, eWork, this;\n");
    if use_defer {
        s.push_str("            send this, ePrime;\n");
        s.push_str("            goto Priming;\n");
    } else {
        s.push_str("            goto WaitingAck;\n");
    }
    s.push_str("        }\n");
    s.push_str("    }\n");
    if use_defer {
        s.push_str("    state Priming {\n");
        s.push_str("        defer eAck;\n");
        s.push_str("        ignore eNoop;\n");
        s.push_str("        on ePrime goto WaitingAck;\n");
        s.push_str("    }\n");
    }
    s.push_str("    state WaitingAck {\n");
    s.push_str("        ignore eNoop;\n");
    s.push_str("        on eAck do (reply: int) {\n");
    let _ = writeln!(
        s,
        "            assert reply == {base_weight}, \"ack mismatch\";"
    );
    s.push_str("            active = false;\n");
    s.push_str("            send coord, eDone, token;\n");
    s.push_str("            goto Finished;\n");
    s.push_str("        }\n");
    s.push_str("    }\n");
    s.push_str("    state Finished {\n");
    s.push_str("        ignore eNoop;\n");
    s.push_str("    }\n");
    s.push_str("}\n\n");

    // Main driver
    s.push_str("machine Main {\n");
    s.push_str("    start state Boot {\n");
    s.push_str("        entry {\n");
    s.push_str("            var c: Coordinator;\n");
    s.push_str("            c = new Coordinator();\n");
    for _ in 0..num_workers {
        s.push_str("            new Worker(c);\n");
    }
    s.push_str("        }\n");
    s.push_str("    }\n");
    s.push_str("}\n\n");

    if has_spec {
        s.push_str(
            "test tcGen { system { Main, Coordinator, Worker }; main Main; check PoolSafety; }\n",
        );
    } else {
        s.push_str("test tcGen { system { Main, Coordinator, Worker }; main Main; }\n");
    }

    GeneratedMultiActorProtocol {
        seed,
        family: "symmetric_worker_pool",
        intended_buggy: inject_bug,
        source: s,
    }
}

fn gen_concurrent_actors_protocol(seed: u64, rng: &mut SplitMix64) -> GeneratedMultiActorProtocol {
    let has_third = rng.gen_bool(45, 100);
    let use_choose = rng.gen_bool(60, 100);
    let use_defer = rng.gen_bool(50, 100);
    let use_spec = rng.gen_bool(40, 100);
    let inject_bug = rng.gen_bool(35, 100);
    let bug_kind = if inject_bug { rng.gen_range(3) } else { 99 }; // 0=assert, 1=unhandled, 2=deadlock
    let total_senders = if has_third { 3 } else { 2 };

    let mut s = String::new();
    let _ = writeln!(s, "// Generated concurrent actors protocol (seed={seed})");
    s.push_str("event ePing: int;\n");
    s.push_str("event ePong: int;\n");
    s.push_str("event eLocal;\n");
    s.push_str("event eReport: int;\n");
    if bug_kind == 1 {
        s.push_str("event eFault;\n");
    }
    s.push('\n');

    if use_spec {
        s.push_str("spec ReportOrder observes eReport {\n");
        s.push_str("    var count: int;\n");
        s.push_str("    var sawPositive: bool;\n");
        s.push_str("    start state Observing {\n");
        s.push_str("        on eReport do (x: int) {\n");
        s.push_str("            count = count + 1;\n");
        s.push_str("            if (x > 0) {\n");
        s.push_str("                sawPositive = true;\n");
        s.push_str("            }\n");
        let _ = writeln!(
            s,
            "            assert count <= {total_senders}, \"too many reports\";"
        );
        s.push_str("        }\n");
        s.push_str("    }\n");
        s.push_str("}\n\n");
    }

    // Sink / aggregator
    s.push_str("machine Collector {\n");
    s.push_str("    var received: int;\n");
    s.push_str("    var lastVal: int;\n");
    s.push_str("    var raced: bool;\n");
    s.push_str("    start state Wait {\n");
    s.push_str("        ignore eLocal;\n");
    s.push_str("        on ePing do (v: int) {\n");
    s.push_str("            received = received + 1;\n");
    s.push_str("            if (lastVal > 0 && v < lastVal) {\n");
    s.push_str("                raced = true;\n");
    s.push_str("            }\n");
    s.push_str("            lastVal = v;\n");
    if use_spec {
        s.push_str("            announce eReport, v;\n");
    }
    if bug_kind == 0 {
        // Race-dependent assertion: fails when v=1 arrives AFTER v=2 (out of sender order).
        s.push_str("            assert !raced, \"concurrent delivery race triggered\";\n");
    } else {
        let _ = writeln!(
            s,
            "            assert received <= {total_senders}, \"collector overflow\";"
        );
    }
    if bug_kind == 1 {
        s.push_str("            if (received == 2) {\n");
        s.push_str("                var me: machine = this;\n");
        s.push_str("                send me, eFault;\n");
        s.push_str("            }\n");
    }
    if bug_kind == 2 {
        s.push_str("            if (received == 2) {\n");
        s.push_str("                receive {\n");
        s.push_str("                    case ePong: (p: int) {\n");
        s.push_str("                        lastVal = p;\n");
        s.push_str("                    }\n");
        s.push_str("                }\n");
        s.push_str("            }\n");
    }
    s.push_str("        }\n");
    s.push_str("    }\n");
    s.push_str("}\n\n");

    // Distinct actors A, B (and optionally C) with local transitions to exercise DPOR.
    let actor_specs: &[(&str, i64)] = if has_third {
        &[("ActorA", 1), ("ActorB", 2), ("ActorC", 3)]
    } else {
        &[("ActorA", 1), ("ActorB", 2)]
    };

    for &(aname, tag_val) in actor_specs {
        let _ = writeln!(s, "machine {aname} {{");
        s.push_str("    var sink: Collector;\n");
        s.push_str("    var stepCnt: int;\n");
        s.push_str("    var done: bool;\n");
        s.push_str("    start state Prep {\n");
        if use_defer {
            s.push_str("        defer ePong;\n");
        }
        s.push_str("        entry (c: Collector) {\n");
        s.push_str("            var branch: int;\n");
        s.push_str("            sink = c;\n");
        s.push_str("            stepCnt = 1;\n");
        if use_choose && tag_val == 1 {
            s.push_str("            branch = choose(1);\n");
            s.push_str("            if (branch == 0) {\n");
            s.push_str("                stepCnt = stepCnt + 1;\n");
            s.push_str("            } else {\n");
            s.push_str("                stepCnt = stepCnt + 2;\n");
            s.push_str("            }\n");
        } else {
            s.push_str("            branch = 0;\n");
        }
        s.push_str("            send this, eLocal;\n");
        s.push_str("            goto Work;\n");
        s.push_str("        }\n");
        s.push_str("    }\n");
        s.push_str("    state Work {\n");
        s.push_str("        ignore ePong;\n");
        s.push_str("        on eLocal do {\n");
        s.push_str("            done = true;\n");
        let _ = writeln!(s, "            send sink, ePing, {tag_val};");
        s.push_str("            goto Done;\n");
        s.push_str("        }\n");
        s.push_str("    }\n");
        s.push_str("    state Done {\n");
        s.push_str("        ignore eLocal;\n");
        s.push_str("    }\n");
        s.push_str("}\n\n");
    }

    s.push_str("machine Main {\n");
    s.push_str("    start state Boot {\n");
    s.push_str("        entry {\n");
    s.push_str("            var col: Collector;\n");
    s.push_str("            col = new Collector();\n");
    for &(aname, _) in actor_specs {
        let _ = writeln!(s, "            new {aname}(col);");
    }
    s.push_str("        }\n");
    s.push_str("    }\n");
    s.push_str("}\n\n");

    let mut mach_list = vec!["Main", "Collector"];
    for &(aname, _) in actor_specs {
        mach_list.push(aname);
    }
    if use_spec {
        let _ = writeln!(
            s,
            "test tcGen {{ system {{ {} }}; main Main; check ReportOrder; }}",
            mach_list.join(", ")
        );
    } else {
        let _ = writeln!(
            s,
            "test tcGen {{ system {{ {} }}; main Main; }}",
            mach_list.join(", ")
        );
    }

    GeneratedMultiActorProtocol {
        seed,
        family: "concurrent_actors",
        intended_buggy: inject_bug,
        source: s,
    }
}

/// Synthesizes a deterministic single-machine P program + event stream for live Oracle A
/// (`p-vm` <-> `p-rust-emit`) lockstep differential verification.
pub fn generate_deterministic_machine(seed: u64) -> GeneratedDeterministicMachine {
    let mut rng = SplitMix64::new(seed ^ 0x5034_5255_5354_4d00);
    let init_acc = (rng.gen_range(5) as i64) + 1;
    let limit = init_acc + 8 + (rng.gen_range(6) as i64);
    let allow_err = rng.gen_bool(40, 100);
    let use_defer = rng.gen_bool(50, 100);

    let mut s = String::new();
    let _ = writeln!(s, "// Generated deterministic machine (seed={seed})");
    s.push_str("enum Mode { LOW, HIGH }\n");
    s.push_str("event eAdd: int;\n");
    s.push_str("event eToggle: bool;\n");
    s.push_str("event eSwitch;\n");
    s.push_str("event eNoop;\n");
    s.push_str("event eTrace: int;\n\n");

    s.push_str("machine DetMachine {\n");
    s.push_str("    var acc: int;\n");
    s.push_str("    var active: bool;\n");
    s.push_str("    var mode: Mode;\n");
    s.push_str("    start state Idle {\n");
    s.push_str("        entry {\n");
    let _ = writeln!(s, "            acc = {init_acc};");
    s.push_str("            active = false;\n");
    s.push_str("            mode = LOW;\n");
    s.push_str("        }\n");
    s.push_str("        ignore eNoop;\n");
    if use_defer {
        s.push_str("        defer eToggle;\n");
    } else {
        s.push_str("        on eToggle do (b: bool) {\n");
        s.push_str("            active = b;\n");
        s.push_str("        }\n");
    }
    s.push_str("        on eAdd do (delta: int) {\n");
    s.push_str("            acc = acc + delta;\n");
    s.push_str("            announce eTrace, acc;\n");
    s.push_str("            if (acc >= 6) {\n");
    s.push_str("                mode = HIGH;\n");
    s.push_str("                goto Busy;\n");
    s.push_str("            }\n");
    s.push_str("        }\n");
    s.push_str("        on eSwitch goto Busy;\n");
    s.push_str("    }\n");
    s.push_str("    state Busy {\n");
    s.push_str("        entry {\n");
    s.push_str("            active = true;\n");
    s.push_str("        }\n");
    s.push_str("        ignore eNoop;\n");
    s.push_str("        on eToggle do (b: bool) {\n");
    s.push_str("            active = b;\n");
    s.push_str("            if (!active) {\n");
    s.push_str("                acc = acc - 1;\n");
    s.push_str("            }\n");
    s.push_str("        }\n");
    s.push_str("        on eAdd do (delta: int) {\n");
    s.push_str("            acc = acc + delta * 2;\n");
    let _ = writeln!(
        s,
        "            assert acc <= {limit}, \"acc exceeded limit\";"
    );
    s.push_str("            announce eTrace, acc;\n");
    s.push_str("        }\n");
    s.push_str("        on eSwitch goto Idle with {\n");
    s.push_str("            mode = LOW;\n");
    s.push_str("        }\n");
    s.push_str("    }\n");
    s.push_str("}\n");

    let n_events = 6 + rng.gen_range(4);
    let mut events = Vec::with_capacity(n_events);
    for i in 0..n_events {
        let roll = rng.gen_range(10);
        if allow_err && i == n_events - 1 {
            // Large delta guaranteed to trip `assert acc <= limit` if in Busy, or push over cleanly.
            events.push(LockstepEvent::int("eAdd", limit + 10));
        } else if roll < 4 {
            let delta = (rng.gen_range(3) as i64) + 1;
            events.push(LockstepEvent::int("eAdd", delta));
        } else if roll < 6 {
            events.push(LockstepEvent::bool_ev("eToggle", rng.gen_bool(1, 2)));
        } else if roll < 8 {
            events.push(LockstepEvent::unit("eSwitch"));
        } else {
            events.push(LockstepEvent::unit("eNoop"));
        }
    }

    GeneratedDeterministicMachine {
        seed,
        machine_name: "DetMachine".to_string(),
        source: s,
        events,
    }
}

/// Synthesizes a deterministic safety `spec` monitor + both single-stream lockstep events
/// (Oracle A) and multi-partition JSONL `EventRecord`s (Oracle B).
pub fn generate_deterministic_monitor(seed: u64) -> GeneratedDeterministicMonitor {
    let mut rng = SplitMix64::new(seed ^ 0x5034_4d4f_4e49_5400);
    let max_ops = 2 + (rng.gen_range(3) as i64);
    let inject_violation = rng.gen_bool(45, 100);

    let mut s = String::new();
    let _ = writeln!(s, "// Generated deterministic monitor (seed={seed})");
    s.push_str("event eOpen: int;\n");
    s.push_str("event eOp: int;\n");
    s.push_str("event eClose: int;\n");
    s.push_str("event eHeartbeat;\n\n");

    let has_params = (seed / 2) % 3 == 1;
    if (seed / 2).is_multiple_of(3) {
        s.push_str("scenario SessionMonitor observes eOpen, eOp, eClose {\n");
        s.push_str("    var sessionId: int;\n");
        s.push_str("    var ops: int;\n");
        s.push_str("    var okFlag: bool;\n");
        s.push_str("    start hot state Closed {\n");
        s.push_str("        on eOpen goto Open with (sid: int) {\n");
        s.push_str("            sessionId = sid;\n");
        s.push_str("            ops = 0;\n");
        s.push_str("            okFlag = true;\n");
        s.push_str("        }\n");
        s.push_str("    }\n");
        s.push_str("    hot state Open {\n");
        s.push_str("        on eOp do (val: int) {\n");
        s.push_str("            ops = ops + 1;\n");
        let _ = writeln!(
            s,
            "            assert ops <= {max_ops}, \"too many ops in session\";"
        );
        s.push_str("            if (val < 0) {\n");
        s.push_str("                okFlag = false;\n");
        s.push_str("                assert okFlag, \"negative op payload\";\n");
        s.push_str("            }\n");
        s.push_str("        }\n");
        s.push_str("        on eClose do (sid: int) {\n");
        s.push_str("            assert sid == sessionId, \"close sessionId mismatch\";\n");
        s.push_str("            goto Satisfied;\n");
        s.push_str("        }\n");
        s.push_str("    }\n");
        s.push_str("    cold state Satisfied {\n");
        s.push_str("        on eOpen goto Open with (sid: int) {\n");
        s.push_str("            sessionId = sid;\n");
        s.push_str("            ops = 0;\n");
        s.push_str("            okFlag = true;\n");
        s.push_str("        }\n");
        s.push_str("    }\n");
        s.push_str("}\n");
    } else {
        let params = if has_params {
            "(maxOps: int, name: string, bad: set[int])"
        } else {
            ""
        };
        let _ = writeln!(
            s,
            "spec SessionMonitor{params} observes eOpen, eOp, eClose {{"
        );
        s.push_str("    var sessionId: int;\n");
        s.push_str("    var ops: int;\n");
        s.push_str("    var okFlag: bool;\n");
        s.push_str("    start state Closed {\n");
        s.push_str("        on eOpen goto Open with (sid: int) {\n");
        s.push_str("            sessionId = sid;\n");
        s.push_str("            ops = 0;\n");
        s.push_str("            okFlag = true;\n");
        s.push_str("        }\n");
        s.push_str("    }\n");
        s.push_str("    state Open {\n");
        s.push_str("        on eOp do (val: int) {\n");
        s.push_str("            ops = ops + 1;\n");
        let limit = if has_params {
            "maxOps".to_string()
        } else {
            max_ops.to_string()
        };
        let message = if has_params {
            "name"
        } else {
            "\"too many ops in session\""
        };
        let _ = writeln!(s, "            assert ops <= {limit}, {message};");
        let negative = if has_params { "val in bad" } else { "val < 0" };
        let _ = writeln!(s, "            if ({negative}) {{");
        s.push_str("                okFlag = false;\n");
        s.push_str("                assert okFlag, \"negative op payload\";\n");
        s.push_str("            }\n");
        s.push_str("        }\n");
        s.push_str("        on eClose do (sid: int) {\n");
        s.push_str("            assert sid == sessionId, \"close sessionId mismatch\";\n");
        s.push_str("            goto Closed;\n");
        s.push_str("        }\n");
        s.push_str("    }\n");
        s.push_str("}\n");
    }

    let mut args = Vec::new();
    if has_params {
        let name = format!("session {seed}");
        s.push_str("fun Bad(): set[int] {\n    var bad: set[int];\n    bad.add(-1);\n    bad.add(-2);\n    return bad;\n}\n\n");
        s.push_str("machine Sender {\n    entry {\n        announce eOpen, 1;\n        announce eOp, 1;\n        announce eClose, 1;\n    }\n}\n\n");
        let _ = writeln!(
            s,
            "test tcSession {{\n    system {{ Sender }};\n    main Sender;\n    check SessionMonitor(bad = Bad(), maxOps = {max_ops}, name = {name:?});\n}}"
        );
        args = vec![
            LockstepVal::Int(max_ops),
            LockstepVal::String(name),
            LockstepVal::Set(vec![LockstepVal::Int(-1), LockstepVal::Int(-2)]),
        ];
    }

    // Build single-stream lockstep events.
    let mut lockstep_events = Vec::new();
    let sid = 10 + (rng.gen_range(20) as i64);
    lockstep_events.push(LockstepEvent::int("eOpen", sid));
    for k in 0..max_ops {
        lockstep_events.push(LockstepEvent::int("eOp", k + 1));
    }
    if inject_violation {
        if rng.gen_bool(1, 2) {
            lockstep_events.push(LockstepEvent::int("eOp", 99)); // exceeds max_ops
        } else {
            lockstep_events.push(LockstepEvent::int("eClose", sid + 1)); // mismatched close
        }
    } else {
        lockstep_events.push(LockstepEvent::int("eClose", sid));
        lockstep_events.push(LockstepEvent::int("eOpen", sid + 1));
        lockstep_events.push(LockstepEvent::int("eOp", 5));
        lockstep_events.push(LockstepEvent::int("eClose", sid + 1));
    }

    // Build interleaved 4-partition EventRecord stream for Oracle B (`PObserve` 1w vs 4w vs Rust).
    let mut partitioned_records = Vec::new();
    let mut seq = 0u64;
    let bad_partition = if inject_violation {
        Some(rng.gen_range(4))
    } else {
        None
    };

    for step in 0..(max_ops as usize + 3) {
        for p in 0..4usize {
            let key = format!("sess-{p}");
            let psid = (p as i64 + 1) * 100;
            let (ev_name, payload) = if step == 0 {
                ("eOpen", LockstepVal::Int(psid))
            } else if step <= max_ops as usize {
                ("eOp", LockstepVal::Int(step as i64))
            } else if step == max_ops as usize + 1 {
                if bad_partition == Some(p) {
                    ("eOp", LockstepVal::Int(-1))
                } else {
                    ("eHeartbeat", LockstepVal::Unit)
                }
            } else {
                ("eClose", LockstepVal::Int(psid))
            };
            partitioned_records.push(EventRecord {
                timestamp_ns: Some((seq + 1) * 1_000),
                seq: Some(seq),
                key: Some(key),
                event: ev_name.to_string(),
                payload: payload.to_json_payload(0),
                source: Some("gen".to_string()),
            });
            seq += 1;
        }
    }

    GeneratedDeterministicMonitor {
        seed,
        monitor_name: "SessionMonitor".to_string(),
        args,
        source: s,
        lockstep_events,
        partitioned_records,
    }
}

/// Executes full cross-engine differential verification on one generated multi-actor protocol:
/// - `p fmt` idempotency + comment + AST equivalence
/// - `p-vm` `hash_incremental == hash_full` + canonical codec round-trip
/// - All 8 explicit `PEx` configurations (`pex`, `pex+dpor`, `pex+ample`, `pex+symmetry`, `pex+scalarset`,
///   `pex+bfs`, `pex+iddfs`, `pex+exact`) assert 100% identical `(ok, Option<BugCategory>)`!
/// - Selected bounded protocols additionally verify 5-way `BufferKind::Bag` agreement.
pub fn run_multi_actor_differential_case(seed: u64) -> Result<MultiActorDiffResult, String> {
    let proto = generate_multi_actor_protocol(seed);
    let label = format!("gen_multi_{seed}");

    verify_fmt_invariants(&label, &proto.source)?;

    let core = compile_p_to_core(&label, &proto.source)?;
    let code = compile_program(&core)
        .map_err(|diags| format!("p-vm compile failed for '{label}': {diags:?}"))?;
    verify_vm_invariants(&code, 0)?;

    let mut verdicts: Vec<(EngineKind, bool, Option<BugCategory>, usize)> =
        Vec::with_capacity(ALL_EXPLICIT_ENGINES.len());

    for eng in ALL_EXPLICIT_ENGINES {
        let out = run_explicit_engine(
            &core,
            Arc::clone(&code),
            0,
            eng,
            BufferKind::Queue,
            200,
            false,
        );
        if out.check.report.verdict == Verdict::Incomplete {
            return Err(format!(
                "generated protocol seed={seed} ({}) did not complete exhaustively under {} (states={}): {:?}",
                proto.family,
                eng.as_str(),
                out.stats.states_visited,
                out.check.report.limits
            ));
        }
        let cat = out.check.report.bug.as_ref().map(|b| b.category);
        verdicts.push((eng, out.check.report.ok, cat, out.stats.states_visited));
    }

    let (base_eng, base_ok, base_cat, baseline_states) = verdicts[0];
    let mut dpor_states = baseline_states;
    let mut scalarset_states = baseline_states;
    for &(eng, ok, cat, states) in &verdicts[1..] {
        if eng == EngineKind::PexDpor {
            dpor_states = states;
        }
        if eng == EngineKind::PexScalarset {
            scalarset_states = states;
        }
        if ok != base_ok || cat != base_cat {
            return Err(format!(
                "STRUCTURED DIFFERENTIAL PEx DIVERGENCE on seed={seed} ({}):\n  {} -> ok={base_ok}, bug={base_cat:?}\n  {} -> ok={ok}, bug={cat:?}\n--- SOURCE ---\n{}",
                proto.family,
                base_eng.as_str(),
                eng.as_str(),
                proto.source
            ));
        }
    }

    // Exercise `BufferKind::Bag` cross-engine differential verification on compact
    // protocols (`baseline_states <= 600`) so bag semantics & reductions stay fast and tested.
    let mut bag_verified = false;
    if baseline_states <= 600 && seed.is_multiple_of(3) {
        let mut bag_verdicts: Vec<(EngineKind, bool, Option<BugCategory>)> =
            Vec::with_capacity(BAG_EXPLICIT_ENGINES.len());
        for eng in BAG_EXPLICIT_ENGINES {
            let out = run_explicit_engine(
                &core,
                Arc::clone(&code),
                0,
                eng,
                BufferKind::Bag,
                200,
                false,
            );
            let cat = out.check.report.bug.as_ref().map(|b| b.category);
            bag_verdicts.push((eng, out.check.report.ok, cat));
        }
        let (b0_eng, b0_ok, b0_cat) = bag_verdicts[0];
        for &(eng, ok, cat) in &bag_verdicts[1..] {
            if ok != b0_ok || cat != b0_cat {
                return Err(format!(
                    "STRUCTURED DIFFERENTIAL DIVERGENCE with a bag on seed={seed} ({}):\n  {} -> ok={b0_ok}, bug={b0_cat:?}\n  {} -> ok={ok}, bug={cat:?}\n--- SOURCE ---\n{}",
                    proto.family,
                    b0_eng.as_str(),
                    eng.as_str(),
                    proto.source
                ));
            }
        }
        bag_verified = true;
    }

    Ok(MultiActorDiffResult {
        seed,
        family: proto.family,
        passed: base_ok,
        bug_category: base_cat,
        baseline_states,
        dpor_states,
        scalarset_states,
        bag_verified,
    })
}

/// Executes live `rustc --edition 2024 -D warnings` lockstep differential verification on one
/// generated deterministic protocol (alternating between deterministic machines and monitors).
pub fn run_rust_lockstep_differential_case(seed: u64) -> Result<RustLockstepDiffResult, String> {
    if seed.is_multiple_of(2) {
        let proto = generate_deterministic_machine(seed);
        let tag = format!("gen_mach_{seed}");
        verify_fmt_invariants(&tag, &proto.source)?;
        let rep = verify_machine_lockstep(&tag, &proto.source, &proto.machine_name, &proto.events)?;
        Ok(RustLockstepDiffResult {
            seed,
            kind: "deterministic_machine",
            steps_compared: rep.steps_compared,
            had_error: rep.ended_with_error.is_some(),
        })
    } else {
        let proto = generate_deterministic_monitor(seed);
        let tag = format!("gen_mon_{seed}");
        verify_fmt_invariants(&tag, &proto.source)?;
        let rep = verify_monitor_lockstep_with_args(
            &tag,
            &proto.source,
            &proto.monitor_name,
            &proto.args,
            &proto.lockstep_events,
        )?;
        let _obs = compare_observe(
            &format!("gen_obs_{seed}"),
            &proto.source,
            (!proto.args.is_empty()).then_some("tcSession"),
            std::slice::from_ref(&proto.monitor_name),
            &proto.partitioned_records,
        )?;
        Ok(RustLockstepDiffResult {
            seed,
            kind: "deterministic_monitor+observe",
            steps_compared: rep.steps_compared,
            had_error: rep.ended_with_error.is_some(),
        })
    }
}
