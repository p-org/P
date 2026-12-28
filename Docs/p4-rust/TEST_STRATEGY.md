# P 4.0 (`p4-rust`) — Test, Regression & Soundness Verification Strategy

> **Purpose**: The entire clean-room Rust rewrite rests on fast, exhaustive, automated tests. This document defines the **4-tier verification pyramid**, inventories every upstream corpus, and closes the **8 empirical coverage gaps** found in the legacy `.NET` regression suite.

---

## 1. Existing Upstream Corpora (Baseline Parity)

| Corpus | Location | Size | Notes |
|---|---|---:|---|
| **Compiler & Dynamic Regressions** | `Tst/RegressionTests/` | **424** cases (**436** `.p` files) | 8 suites: `Combined` (32), `Feature1SMLevelDecls` (70), `Feature2Stmts` (84), `Feature3Exprs` (48), `Feature4DataTypes` (87), `Feature5ModuleSystem` (5), `Integration` (77), `Liveness` (21). **Note**: Legacy `.NET` CI commented out `Feature5ModuleSystem` and omitted `Liveness/` completely — P 4.0 runs **all 8**. |
| **Tutorials & Advanced Models** | `Tutorial/` | **22** `.pproj`s (**83** `.p` files) | Includes 10 `Tutorial/Advanced/` verification models (`DistributedLock`, `Paxos`, `TwoPhaseCommit`, `ShardedKV`, `LockServer`, `RingLeader`, `Consensus`, `ChainReplication`). |
| **Portfolio Search Benchmarks** | `Tst/PortfolioTests/` | **28** `.p` files, **3** `.pproj`s | Multi-bug search effectiveness & throughput. |
| **PObserve Fixtures** | `Tst/ObserveFixtures/` | **279** files (**7** `.p` specs, **2** `.pproj`s, **270** logs/params) | Requires Rust ports of the 6 `TestCase2Parser`..`TestCase7Parser` harnesses from `master:Src/PObserve/`. |
| **Scenario Eval & Golden Logs** | `eval/fest-scenario-coverage/`, `Tst/CorrectLogs/` | 3 `.p` + 3 golden logs | Fest scenario coverage & trace format parity. |
| **PeasyAI Suite** | `Src/PeasyAI/tests/` | 222 unit + MCP contract tests | Gates Priority #2 cutover (zero `.NET` dependency). |

### Legacy `master:Tst/UnitTests/` Specs to Port into Rust
`MultiErrorAcceptanceTest.cs` is already restored in `crates/p-sema/tests/multi_error_acceptance.rs`. The remaining behavioral specs on `master` (`git show master:Tst/UnitTests/...`) are ported per wave:
- **Wave 1 (Phase 1b)**: `DiagnosticCollectorTest.cs`, `Phase1DormancyTest.cs`, `ParamAssignmentTest.cs`, `SimpleExprEvalTest.cs`, `TypeCheckingUtilsTest.cs`, `CompilerModeTests.cs`.
- **Wave 2 (Phase 2B)**: `PCheckerLogGeneratorTests.cs`.
- **Wave 3 (Phase 3)**: `ScenarioCoverageTest.cs`, `ScenarioWarningsTest.cs`, `FeedbackGuidedStrategyTest.cs`, `TimelineRepresentationTest.cs`.

---

## 2. Eight Empirical Coverage Gaps & How `Tst/P4Tests/` Closes Them

An automated scan of all 424 `Tst/RegressionTests` cases + 83 `Tutorial` `.p` files revealed 8 critical blind spots:

| # | Blind Spot | Upstream Count | Gap-Closing Suite (`Tst/P4Tests/` + Oracles) | Target Wave |
|---|---|---:|---|---|
| **1** | **Module Algebra (`hidee`, `hidei`, `rename`, `compose`, `union`)** | `hidee`=0, `hidei`=0, `rename`=0, `Feature5ModuleSystem` `StaticError`=0 & `DynamicError`=0 | `Tst/P4Tests/ModuleSystem/{Correct,StaticError,DynamicError}/` | Wave 1 (1b) & Wave 2 (2B) |
| **2** | **Verification & `PLean` Syntax (`Theorem`, `Lemma`, `paxiom`, `init-holds`, `ghost`, `while`/`foreach` invs, `≺`/`<~`, `received`, `stateOf`, `option[T]`)** | **0** in `Tst/RegressionTests` (only 10 positive `Tutorial/Advanced/` files; **0** static-error or `ghost`-isolation tests) | `Tst/P4Tests/Verification/{Correct,StaticError}/` | Wave 1 (1b) & Wave 2 (2A) |
| **3** | **`scenario` Monitors & Fest Steering** | **1** `Correct` in `Tst/RegressionTests`, **0** in `Tutorial/` | Ported `ScenarioCoverageTest` / `ScenarioWarningsTest` / `FeedbackGuidedStrategyTest` / `TimelineRepresentationTest` + `eval/fest-scenario-coverage/` | Wave 3 (3) |
| **4** | **Liveness (`hot`/`cold`) & Multi-Loop Fair Cycles** | **0** `StaticError` tests for `hot`/`cold` misuse; **0** multi-loop fair-cycle tests; `Liveness/` omitted by legacy CI | `Tst/P4Tests/Liveness/{Correct,StaticError,DynamicError}/` + all 21 upstream `Liveness/` tests enabled in CI | Wave 1 (1b), Wave 2 (2B), Wave 3 (3) |
| **5** | **Parametric Tests (`param`/`assume`/`twise`) & `.pproj` Edge Cases** | `global_param`=4, `twise`=2, `.pproj` error/cycle/foreign-rejection=**0** | `Tst/P4Tests/Project/` (include cycles, relative-first resolution, hidden dotfiles, `.cs`/`.java` rejection + `--ignore-foreign-files`) + ported `ParamAssignmentTest`/`SimpleExprEvalTest` | Wave 1 (1b) |
| **6** | **`p-vm` / `p-checker` Soundness & Reduction Oracles** | **0** | Automated **Reduction Soundness Oracle** (`exhaustive(no_reductions) == exhaustive(dpor + symmetry + unhashed)`), **`hash_incremental == hash_full`**, and **`decode(encode(s)) == s`** property tests | Wave 2 (2B) & Wave 3 (3) |
| **7** | **`p-syntax` Trivia (`p fmt`), Error Recovery, `MAX_DEPTH` & Fuzzing** | **0** | Dedicated `p-syntax` unit tests (nesting depth > 128, sibling recovery after syntax errors, lossless comment spans) + `cargo-fuzz` targets | Wave 1 (1a/1b) & Wave 3 |
| **8** | **Rust Foreign Code & `p-observe` Harnesses** | `foreign`=1 `StaticError`; **0** Rust `ForeignType` determinism tests | Rust `ForeignType` `Eq`/`Hash`/canonical-bytes conformance tests + Rust ports of the 6 `ObserveFixtures` parsers | Wave 3 (3) & Wave 4 (4) |

---

## 3. Four-Tier Verification Pyramid

### Tier 1 — Fast Unit & Corpus Gate (Every Commit, `< 5s`)
- `cargo fmt --all -- --check`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo test --workspace` (unit tests, 436-file + 83-file + `Tst/P4Tests/` parse corpus, `MultiErrorAcceptanceTest` 9/9 pinned counts, `p-project` XML/cycle/foreign tests, `p-sema` 424/424 parity).

### Tier 2 — Clean-Room Gap-Closing Suites (`Tst/P4Tests/`)
- Organized by feature area (`ModuleSystem/`, `Verification/`, `Project/`, `Liveness/`) with `Correct/`, `StaticError/`, and `DynamicError/` subdirectories mirroring `Tst/RegressionTests/` conventions so a single Rust test runner drives both corpora uniformly.

### Tier 3 — Formal Soundness & Differential Oracles (CI Gate per Wave)
1. **Frontend Differential Oracle (Wave 1 / Phase 1b)**: Compare Rust `p compile` accept/reject + error counts against the `.NET` `master` oracle across all 424 `Tst/RegressionTests` cases.
2. **`PLean` Kernel Verification Gate (Wave 2 / Phase 2A)**: Run `p verify --auto` + `lake env leanchecker` on supported `Tutorial/Advanced/` models (`DistributedLock`, `TwoPhaseCommit`, `ShardedKV`, `LockServer`) and 3-layer companion-proof non-clobber test on `Paxos`.
3. **Reduction Soundness Oracle (Wave 3 / Phase 3)**: On a curated suite of small racy models (including `choose(n)` thresholds, opaque IDs, write-only counters, and cross-receiver races), assert that `exhaustive(no_reductions)` finds the **exact same bug/liveness verdicts** as `exhaustive(dpor + symmetry + unhashed)`.
4. **State-Hash & Canonical Codec Property Tests (Wave 2B / Wave 3)**: Assert `hash_incremental(state) == hash_full(state)` after every transition and `decode(encode(state)) == state` across randomized schedules.
5. **`p-vm` <-> `PLean.step` Differential Conformance (Wave 3 / Phase 3)**: Execute shared verifiable-subset protocols step-by-step on both Rust `p-vm` and compiled `PLean.step`, asserting identical state transitions and error outcomes (specifically guarding `choose(n)` `[0, n-1]` bounds, container ops, and handler semantics).

### Tier 4 — Fuzzing & Deterministic Performance Gates (CI Nightly / Release)
- **`cargo-fuzz` targets**: `fuzz_parse`, `fuzz_sema`, `fuzz_vm`, `fuzz_observe` (zero panics, zero stack overflows, zero OOMs).
- **Instruction-count perf benchmark**: Deterministic instruction-count tracking on `Tutorial/1_ClientServer` and `Tutorial/6_Raft` from Day 1 of Phase 2B (flagging regressions >5%).
