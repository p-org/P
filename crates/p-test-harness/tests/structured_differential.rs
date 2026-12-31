#![forbid(unsafe_code)]
//! Structured grammar-aware random P protocol differential test suite.
//!
//! Defaults to `40` multi-actor protocols (7-way explicit `PEx` equivalence + `p fmt` + VM
//! hash/codec round-trip) and `6` deterministic `p-vm` <-> `p-rust-emit` / `PObserve` live
//! `rustc --edition 2024 -D warnings` lockstep protocols so PR `cargo test` finishes in < 12s.
//! Override via `P4_FUZZ_CASES=200` in nightly CI. `P4_FUZZ_FROM=112` starts the random machines
//! and specs at number 112.

use std::time::Instant;

use p_test_harness::diff_rust::{
    compile_p_to_core, verify_machine_lockstep_cases, verify_monitor_vm_and_rust,
};
use p_test_harness::generator::{
    first_random_program, fuzz_case_counts, run_multi_actor_differential_case,
    run_rust_lockstep_differential_case,
};
use p_test_harness::machine_generator::{generate_machines, generate_spec};

#[test]
fn structured_random_multi_actor_seven_way_pex_differential() {
    let (multi_cases, _) = fuzz_case_counts();
    let start = Instant::now();

    let mut passed_count = 0usize;
    let mut buggy_count = 0usize;
    let mut total_baseline_states = 0usize;
    let mut total_dpor_states = 0usize;
    let mut total_scalarset_states = 0usize;
    let mut bag_cases_verified = 0usize;

    for i in 0..multi_cases {
        let seed = 0x5034_0000_0001_u64.wrapping_add(i as u64);
        let res = run_multi_actor_differential_case(seed).unwrap_or_else(|e| {
            panic!("structured multi-actor differential failure on case {i} (seed={seed}):\n{e}")
        });
        if res.passed {
            passed_count += 1;
        } else {
            buggy_count += 1;
        }
        total_baseline_states += res.baseline_states;
        total_dpor_states += res.dpor_states;
        total_scalarset_states += res.scalarset_states;
        if res.bag_verified {
            bag_cases_verified += 1;
        }
    }

    println!(
        "Structured multi-actor differential: {multi_cases} protocols ({passed_count} pass, {buggy_count} bug, {bag_cases_verified} bag-verified) verified across 7 PEx configs + fmt + VM hash/codec in {:.2}s (states: base={total_baseline_states}, dpor={total_dpor_states}, scalarset={total_scalarset_states})",
        start.elapsed().as_secs_f64()
    );

    // Ensure the generator produces a healthy mix of both passing and bug-triggering protocols,
    // exercises searches with a bag, and achieves genuine state-space reduction.
    assert!(
        passed_count > 0 && buggy_count > 0,
        "expected both passing and buggy generated protocols, got pass={passed_count}, bug={buggy_count}"
    );
    assert!(
        bag_cases_verified > 0,
        "expected at least one model checked with a bag in both engines"
    );
    assert!(
        total_dpor_states < total_baseline_states,
        "expected non-vacuous DPOR reduction: dpor={total_dpor_states} vs baseline={total_baseline_states}"
    );
    assert!(
        total_scalarset_states < total_baseline_states,
        "expected non-vacuous scalarset symmetry reduction: scalarset={total_scalarset_states} vs baseline={total_baseline_states}"
    );
}

#[test]
fn structured_random_deterministic_rust_emit_and_observe_lockstep() {
    let (_, rust_cases) = fuzz_case_counts();
    let start = Instant::now();

    let mut total_steps = 0usize;
    let mut errors_seen = 0usize;

    for i in 0..rust_cases {
        let seed = 0x5034_A000_0000_u64.wrapping_add(i as u64);
        let res = run_rust_lockstep_differential_case(seed).unwrap_or_else(|e| {
            panic!("structured Rust-emit/PObserve lockstep failure on case {i} (seed={seed}):\n{e}")
        });
        total_steps += res.steps_compared;
        if res.had_error {
            errors_seen += 1;
        }
    }

    println!(
        "Structured deterministic Rust-emit + PObserve differential: {rust_cases} protocols ({total_steps} lockstep transitions, {errors_seen} error-terminating) verified via live rustc -D warnings in {:.2}s",
        start.elapsed().as_secs_f64()
    );
}

/// The programs of the next test, and many more, are what the compiler accepts. Compiling is much
/// faster than running, so a mistake in the generator shows here first.
#[test]
fn random_machines_and_specs_compile() {
    let (_, rust_cases) = fuzz_case_counts();
    let first = first_random_program();
    for i in first..first + 20 * rust_cases as u64 {
        let (program, spec) = (generate_machines(i, 4), generate_spec(i));
        for (kind, source) in [("program", program.source), ("spec", spec.source)] {
            if let Err(e) = compile_p_to_core(&format!("{kind}_{i}"), &source) {
                panic!("{kind} {i}:\n{source}\n{e}");
            }
        }
    }
}

/// Random machines and specs that use most of the language, each run in the VM and as generated
/// Rust.
#[test]
fn random_machines_and_specs_do_the_same_in_the_vm_and_in_generated_rust() {
    let (_, rust_cases) = fuzz_case_counts();
    let start = Instant::now();
    let mut steps = 0usize;
    let mut actions = 0usize;
    let mut failed_runs = 0usize;
    let mut runs = 0usize;
    let first = first_random_program();
    for i in first..first + rust_cases as u64 {
        let program = generate_machines(i, 4);
        let mut reports =
            verify_machine_lockstep_cases(&format!("random_{i}"), &program.source, &program.cases)
                .unwrap_or_else(|e| panic!("program {i}:\n{}\n{e}", program.source));
        let spec = generate_spec(i);
        reports.push(
            verify_monitor_vm_and_rust(
                &format!("random_spec_{i}"),
                &spec.source,
                &spec.name,
                &spec.events,
            )
            .unwrap_or_else(|e| panic!("spec {i}:\n{}\n{e}", spec.source)),
        );
        runs += reports.len();
        steps += reports.iter().map(|r| r.steps_compared).sum::<usize>();
        actions += reports.iter().map(|r| r.actions).sum::<usize>();
        failed_runs += reports
            .iter()
            .filter(|r| r.ended_with_error.is_some())
            .count();
    }
    println!(
        "Random machines and specs: {rust_cases} programs of each, {runs} runs, {steps} steps, {actions} of them actions, {failed_runs} runs ended with an error, {:.2}s",
        start.elapsed().as_secs_f64()
    );
    assert!(
        steps > runs * 2,
        "most runs should last for some steps: {steps} steps in {runs} runs"
    );
    assert!(actions * 10 > steps, "{actions} actions in {steps} steps");
}
