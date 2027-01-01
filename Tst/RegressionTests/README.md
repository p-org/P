# Legacy P 1.0–3.x Compatibility Archive (`Tst/RegressionTests/`)

> **Frozen Compatibility Corpus — Do NOT add new P 4.0 tests here.**

This directory has the 424 compiler and runtime regression fixtures of legacy P (`.NET` / `Prt` / Zing era), rewritten in the syntax of P 4 by `p migrate`. They check that type checking and runtime semantics give the same verdicts as P 3, unless P 4 differs on purpose. The originals are on `master`.

- The expected verdicts come from the `.NET` toolchain on the original files, in `crates/p-driver/tests/golden_424.json`. A `p4_reason` there says why P 4 gives another one.
- About 40 files still have an old form, mostly `null`. They change when P 4 drops these forms.

- **Static & dynamic parity** is automatically exercised in CI via:
  - `crates/p-driver/tests/regression_parity.rs` (424/424 compile parity)
  - `crates/p-driver/tests/legacy_dynamic_parity.rs` (129/129 `DynamicError` + 130/130 valid `Correct` runtime parity; the 3 legacy-broken `Feature5ModuleSystem/Correct/{Elevator,ElevatorMod,OSR}` fixtures — previously commented out in legacy C# `TestCaseLoader.cs` — are explicitly quarantined and documented there).
- Decade-old dead artifacts (`Prt_disabled/`, `Pt_disabled/`, `comingsoon.txt`) have been removed.

## Where New P 4.0 Tests Live

All new tests use the **directive-driven (`//@` / `//~`) harness** (`crates/p-test-harness`):
- [`Tst/ui/`](../ui/) — Syntax recovery, type-checking, multi-error collection, `p-lint`, `p fmt`, and `p-lsp` diagnostic parity with line-anchored `//~ ERROR <CODE>` assertions.
- [`Tst/runtime/`](../runtime/) — VM, BugFinding, `PEx`, Liveness, buffer kinds, and `Scalarset` tests pinning exact `BugCategory`, failing machine/state, replay determinism, and trace shrinking.
- [`Tst/conformance/`](../conformance/) — Cross-engine differential protocols (`p-vm` ↔ `p-rust-emit`, `PEx(NoReduction)` ↔ reductions, `PObserve` VM ↔ compiled Rust, `p-vm` ↔ `PLean.step`).
