#![forbid(unsafe_code)]
//! Structured grammar-aware random P protocol differential test suite.
//!
//! Defaults to `40` multi-actor protocols (7-way explicit `PEx` equivalence + `p fmt` + VM
//! hash/codec round-trip) and `6` deterministic `p-vm` <-> `p-rust-emit` / `PObserve` live
//! `rustc --edition 2024 -D warnings` lockstep protocols so PR `cargo test` finishes in < 12s.
//! Override via `P4_FUZZ_CASES=200` in nightly CI.

use std::time::Instant;

use p_test_harness::generator::{
    fuzz_case_counts, run_multi_actor_differential_case, run_rust_lockstep_differential_case,
};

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
    // exercises UnorderedBag differential checking, and achieves genuine state-space reduction.
    assert!(
        passed_count > 0 && buggy_count > 0,
        "expected both passing and buggy generated protocols, got pass={passed_count}, bug={buggy_count}"
    );
    assert!(
        bag_cases_verified > 0,
        "expected at least one UnorderedBag cross-engine differential verification"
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
