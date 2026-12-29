# Legacy P 1.0–3.x Compatibility Archive (`Tst/RegressionTests/`)

> **Frozen Compatibility Corpus — Do NOT add new P 4.0 tests here.**

This directory preserves the original 424 compiler and runtime regression fixtures from legacy P (`.NET` / `Prt` / Zing era) to guarantee backward compatibility of core P language syntax, type-checking, and runtime semantics.

- **Static & dynamic parity** is automatically exercised in CI via:
  - `crates/p-driver/tests/regression_parity.rs` (424/424 compile parity)
  - `crates/p-driver/tests/legacy_dynamic_parity.rs` (138/138 `DynamicError` + 135/135 valid `Correct` runtime parity; the 3 legacy-broken `Feature5ModuleSystem/Correct/{Elevator,ElevatorMod,OSR}` fixtures — previously commented out in legacy C# `TestCaseLoader.cs` — are explicitly quarantined and documented there).
- Decade-old dead artifacts (`Prt_disabled/`, `Pt_disabled/`, `comingsoon.txt`) have been removed.

## Where New P 4.0 Tests Live

All new tests use the **directive-driven (`//@` / `//~`) harness** (`crates/p-test-harness`):
- [`Tst/ui/`](../ui/) — Syntax recovery, type-checking, multi-error collection, `p-lint`, `p fmt`, and `p-lsp` diagnostic parity with line-anchored `//~ ERROR <CODE>` assertions.
- [`Tst/runtime/`](../runtime/) — VM, BugFinding, `PEx`, Liveness, `UnorderedBag`, and `Scalarset` tests pinning exact `BugCategory`, failing machine/state, replay determinism, and trace shrinking.
- [`Tst/conformance/`](../conformance/) — Cross-engine differential protocols (`p-vm` ↔ `p-rust-emit`, `PEx(NoReduction)` ↔ reductions, `PObserve` VM ↔ compiled Rust, `p-vm` ↔ `PLean.step`).
