# P 4.0 (`p4-rust`) Multi-Agent Execution Plan

> **Authoritative Execution Playbook** — Designed to be read alongside [`IMPLEMENTATION_PLAN.md`](./IMPLEMENTATION_PLAN.md) (v2), [`PHASE_STATUS.md`](./PHASE_STATUS.md), [`ARCHITECTURAL_REEVALUATION.md`](./ARCHITECTURAL_REEVALUATION.md), and [`.agents/rules/p4-rust.md`](../../.agents/rules/p4-rust.md).
>
> **Baseline Commit**: `p4-rust` @ `ffc6dff` (branched off `master` @ `05038c89`, clean-slate deletion at `67c3318`)
> **Strategy**: 100% clean-room Rust rewrite inside `p-org/P` (`crates/`) · Zero C/C#/Java codegen or foreign code · Rust-only foreign code · Priority order: **`PLean` (P1) → `PeasyAI` (P2) → `p-lsp` & `p fmt` (P3)**

---

## 1. Executive Summary & Ground-Truth Baseline (`p4-rust` @ `ffc6dff`)

Sprint 1 (**Phase 0 + Phase 1a**) is complete and verified on `p4-rust` @ `ffc6dff`. All remaining work spans **5 authoritative phases (Phases 1b, 2A, 2B, 3, and 4)** across **10 planned crates, 4 existing stub crates, and `Src/PeasyAI`**. (There is **no Phase 1c** and **no Phase 5** in the authoritative v2 plan.)

By freezing **4 narrow cross-track contracts** up front and enforcing **strict exclusive file ownership**, **git worktree + `CARGO_TARGET_DIR` isolation**, and a **serialized single-owner Integrator** for shared choke points, this plan compresses the remaining 5 sequential single-agent sprints (Sprints 2–6) into **4 Contract-Gated Multi-Agent Waves**:

- **Wave 1 (Phase 1b)**: Completes `p-project`, `p-sema` (with `SemanticIndex`), `p-ir`, and `p compile [--strict-errors] [--json]` to **424/424 + 9/9 + 22/22** parity — freezing the hourglass waist (`p-ir`) that unlocks the entire ecosystem.
- **Wave 2 (Phase 2A [Priority #1] ∥ Phase 2B [Priority #2])**: Runs **`PLean` (`p-plean-emit` + `p-backend-plean`)** and **`p-vm` + `p-lint` + `p-checker` BugFinding + `Src/PeasyAI`** concurrently with zero crate overlap, **merging and shipping Track 2A (Priority #1) first** while Track 2B completes.
- **Wave 3 (Phase 3)**: Fans out **4 independent vertical tracks** atop frozen `p-vm`: Unified `PEx` + Receiver-FIFO Actor DPOR + Emerson-Lei + Reduction Soundness Oracle, Fest 4-timeline scenario coverage, JSONL-first `PObserve` (`p-observe-core`/`p-observe-io`/`p-emit` over 279 fixtures), and `p-vm` ↔ `PLean.step` CI differential conformance.
- **Wave 4 (Phase 4 [Priority #3])**: Delivers **4 zero-overlap tracks** — `p-lsp` (`tower-lsp` over `SemanticIndex`), idempotent `p fmt` (over `TriviaMap`), Rust Foreign SDK + hardened `--allow-foreign` CLI runner, and research extensions (`UnorderedBag` + scalarset symmetry).

This plan also accounts explicitly for physical execution limits via **two hardware concurrency profiles**: **Profile A** for the current devbox (`2 vCPUs`, `7.8 GiB RAM`, no `sccache`/`mold`, capping active Rust compilers at `<= 2` with `CARGO_BUILD_JOBS=1` plus `1` heterogeneous Lean/Python worker) and **Profile B** for scaled cloud hosts (`8–16+ vCPUs`, `sccache` + `mold`, full 4–7 worker fan-out).

### 1.1 Verified Baseline State (`p4-rust` @ `ffc6dff`)

| Dimension | Verified Ground Truth |
|---|---|
| **Git State** | Branch `p4-rust` @ `ffc6dff` (`feat(p4-rust): Sprint 1 — Antigravity setup, Phase 0 complete, Phase 1a p-syntax parser`) atop `9e44b6f`, `67c3318`, `05038c8` (`master`). |
| **Rust Workspace** | Root `Cargo.toml` (`resolver = "3"`, `edition = "2024"`, `rust-version = "1.85"`, live `rustc 1.100.0` / `cargo 1.100.0`): **7 crates**, **14 `.rs` files**, **5,243 total Rust LOC**, **28 `Cargo.lock` packages**, **7/7** crates enforce `#![forbid(unsafe_code)]`. |
| **Implemented Crates (3)** | `p-span` (188 LOC, 0 deps), `p-diag` (379 LOC, `p-span`+`serde`), `p-syntax` (4,359 LOC incl. `tests/parse_corpus.rs`; lossless `TriviaMap` lexer, error-recovering AST, full `PLean` syntax, `E0090` deprecation on `refines`/`float(b,e)`, Pratt parser `MAX_DEPTH = 128`). |
| **Stub Crates (4)** | `p-project` (76 LOC, 1 unit test), `p-sema` (144 LOC incl. 113-LOC `tests/multi_error_acceptance.rs`), `p-driver` (90 LOC, 1 unit test), `p-cli` (7 LOC thin wrapper). |
| **Live Test Baseline** | **11 `#[test]`** total (**10 active passing, 1 `#[ignore]`** at `crates/p-sema/tests/multi_error_acceptance.rs:97`). `p-syntax` parses **83/83** valid `Tutorial/` `.p` files (+1 macOS AppleDouble dotfile `Tutorial/5_Paxos/PSpec/._spec.p` skipped) and all non-`StaticError` `Tst/RegressionTests/` `.p` files with zero errors, and all `/StaticError/` `.p` files (**436** total regression `.p` files) with zero panics and valid primary spans (`crates/p-syntax/tests/parse_corpus.rs:95-103`) in <0.1s. |
| **External Toolchains** | `PLean` (`/home/antigravity/p-org/PLean`): Lean `4.36.0`, Lake `5.0.0`, `.lake/build/bin/{z3 4.15.4, cvc5 1.3.4}` (`elan 4.5.0` has no global default). `PeasyAI` (`/home/antigravity/p-org/P/Src/PeasyAI`; `Peasy-AI` repo is LICENSE-only): Python `3.12.16`, `pytest 9.2.0`, 20 `@mcp.tool`s. Legacy `.NET` oracle: `/home/antigravity/.dotnet/tools/p` (`P version 1.0.0.0`). |

### 1.2 Remaining Authoritative Phase Scope

| Phase | Sprint Map | Priority | Status | Core Deliverables & Exit Gate |
|---|---|---|---|---|
| **Phase 0 & 1a** | Sprint 1 | Foundation | **COMPLETE** (`ffc6dff`) | 7-crate workspace, `p-span`, `p-diag`, `p-syntax` (436/436 + 83/83 `.p` parsed), 9 pinned `MultiErrorAcceptanceTest` fixtures, `.agents/` setup, `.github/workflows/rust-ci.yml`. |
| **Phase 1b** | Sprint 2 (**Wave 1**) | Critical Path | **NEXT UP** | Full `p-project`, `p-sema` (arena HIR + `SemanticIndex` + Passes 1–4), new crate **`p-ir`** (`SystemPlan`s, handler lifting, helper inlining, `Unhashed`), `p compile [--strict-errors] [--json]`. **Gate**: 424/424 parity, 9/9 multi-error, 22/22 tutorials. |
| **Phase 2A** | Sprint 3 (**Wave 2A**) | **Priority #1** | Pending 1b | New crates **`p-plean-emit`** (pure) + **`p-backend-plean`** (OS `lake` runner). Read-only `Protocol.lean` (no `#gen_module M`), 6 Semantic Fidelity lowerings, `p export --lean`, `p verify --auto` & 3-layer companion mode. **Gate**: `#pverify` + `leanchecker` on `DistributedLock`, `TwoPhaseCommit`, `ShardedKV`, `LockServer`; 3-layer non-clobber on `Paxos`. |
| **Phase 2B** | Sprint 4 (**Wave 2B**, ∥ 2A) | **Priority #2** | Pending 1b | New crates **`p-vm`** (3-addr register VM, 16B `Value`, CoW `<=8`, receiver-FIFO, `ghost` stripped, $O(1)$ incremental `u128` hash, canonical `Box<[u8]>` codec, `TransitionMeta`), **`p-lint`**, **`p-checker`** (BugFinding, coverage, shrinking, canonical `CheckReport`/`ExecutionTrace`), **`Src/PeasyAI`** migration off `.NET` & 41.2 KB scrapers. **Gate**: 100% BugFinding ≥20× speedup; 100% PeasyAI unit + 20 MCP tests with zero `.NET`. |
| **Phase 3** | Sprint 5 (**Wave 3**) | Unified Engine | Pending 2B | `p-checker` explicit `PEx` (128-bit `Split` + `--exact-state`, Receiver-FIFO Actor DPOR, `choose(n)` symmetry, Emerson-Lei fair-cycle liveness, `Auto`, mutation, **Reduction Soundness Oracle**); Fest (4 timelines, MinHash, `ScenarioSteering`, `merge-scenario-coverage`); new crates **`p-observe-core` + `p-observe-io` + `p-emit`** (279 `Tst/ObserveFixtures`); `p-vm` ↔ `PLean.step` CI conformance. |
| **Phase 4** | Sprint 6 (**Wave 4**) | **Priority #3** | Policy-gated after 2A/2B & 3 | New crate **`p-lsp`** (`tower-lsp` over `SemanticIndex` + `p-lint`), idempotent **`p fmt`** (over `TriviaMap`), Rust Foreign SDK + hardened `--allow-foreign` CLI runner (`PriorityQueue`, `2_TwoPhaseCommit`), research (`UnorderedBag`, scalarset symmetry). |

> **Explicit Scope Note**: There is **no Phase 1c** and **no Phase 5** in `Docs/p4-rust/IMPLEMENTATION_PLAN.md` (v2) or `Docs/p4-rust/PHASE_STATUS.md`.

### 1.3 Discrepancy & Plan-Drift Resolution Table

Cross-checking `IMPLEMENTATION_PLAN.md`, `PHASE_STATUS.md`, `ARCHITECTURAL_REEVALUATION.md`, the Sprint 1–6 roadmap, and the live codebase surfaced **7 verified discrepancies**. All agents MUST follow the authoritative resolutions below:

| # | Discrepancy Observed | Authoritative Multi-Agent Resolution |
|---|---|---|
| **1** | **`ARCHITECTURAL_REEVALUATION.md` (pre-v2) vs. `IMPLEMENTATION_PLAN.md` (v2)**: `ARCHITECTURAL_REEVALUATION.md:113-175` omits `p-ir`, places `p-lint` in Phase 1 instead of Phase 2B, and predates 3-addr bytecode, 16-byte `Value`, incremental `u128` hashing, Actor DPOR, `SemanticIndex`, and canonical `CheckReport`/`ExecutionTrace` IR. | **`IMPLEMENTATION_PLAN.md` (v2) + `.agents/rules/p4-rust.md` + `PHASE_STATUS.md`** are authoritative for crate DAG and phase placement. Retain `ARCHITECTURAL_REEVALUATION.md` strictly for forensic rationale, §4.1 Semantic Fidelity Contract, §4.2 3-layer `Protocol.lean` lifecycle, and §4.5 Foreign/PeasyAI details. |
| **2** | **Phase 1a/1b Split Drift**: The Sprint roadmap initially split Phase 1a (Core P + Verification) vs. 1b (Module Algebra + `param`/`twise`), whereas Sprint 1 actually completed **Phase 1a = `p-syntax` parser only** and placed all of `p-project` + `p-sema` + `p-ir` + `p compile` into **Phase 1b** (`PHASE_STATUS.md:15-16`). | Wave 1 executes the live **Phase 1b** scope in full (`p-project`, `p-sema` Passes 1–4 + `SemanticIndex`, `p-ir`, `p compile`) and exits on 424/424 + 9/9 + 22/22 parity. |
| **3** | **Sequential Sprints 3–4 vs. Parallel Phase 2A ∥ Phase 2B**: The single-agent Sprint roadmap serialized Sprint 3 (Phase 2A) before Sprint 4 (Phase 2B), while `IMPLEMENTATION_PLAN.md:113,130` and `PHASE_STATUS.md:17` explicitly mark Phase 2A and 2B **parallel after Phase 1b**. | **Reclaim full parallelism in Wave 2**: run Track 2A (`PLean`) and Track 2B (`p-vm` + `p-lint` + `p-checker` + `PeasyAI`) concurrently, while **merging and shipping Track 2A (Priority #1) first**. |
| **4** | **Incremental `u128` Hash & Canonical `Box<[u8]>` Codec Placement**: The Sprint roadmap placed these in Phase 3, whereas `IMPLEMENTATION_PLAN.md:44,137` and `PHASE_STATUS.md:18` place them in **Phase 2B (`p-vm`)**. | Implement per-machine `dirty`-bit incremental `u128` hashing, canonical `Box<[u8]>` encoding, and `TransitionMeta` hooks in **Wave 2B (`p-vm`)** so state mutation paths are written once and fuzz-tested early; implement the visited-state stores (`128-bit Split` table & `--exact-state`) in **Wave 3 (`p-checker`)**. |
| **5** | **Phase 4 (`p-lsp` / `p fmt`) "Pending Phase 3" vs. True Crate DAG**: `PHASE_STATUS.md:20` lists Phase 4 as "Pending Phase 3", yet `p fmt` depends **only on Phase 1a (`p-syntax::TriviaMap`)** and `p-lsp` depends **only on Phase 1b (`p-project`, `p-sema::SemanticIndex`) + `p-lint`**. | Treat "Pending Phase 3" as a **delivery-priority policy**, not a hard DAG dependency. Phase 4 never preempts Priority #1 (`PLean`) or Priority #2 (`PeasyAI`) review/merge slots; once Wave 2A & 2B close, idle capacity may optionally prototype `p fmt`/`p-lsp` alongside Wave 3 while gating merge behind Wave 3 CI stability. |
| **6** | **Unrestored `master` Fixtures (`ARCHITECTURAL_REEVALUATION.md:252`)**: Sprint 1 restored the 9 `MultiErrorAcceptanceTest` cases, but `ScenarioCoverageTest` / `FeedbackGuidedStrategyTest` (`master:Tst/UnitTests`) and `TestCase2..7Parser.java` (`master:Src/PObserve/PObserveRegressionTesting/src/main/java/pobserve/testing/parsers/`) are not yet ported. | Explicitly scheduled in **Wave 3.0** via read-only `git show master:<path>` (never switching branches) before fanning out Wave 3 Fest and PObserve implementers. |
| **7** | **Live On-Disk Stub Gaps in `p-project` & `p-driver`**: `crates/p-project/src/lib.rs:23-48,64` ignores `<PFile>` (used by all 22 `Tutorial/` `.pproj`s) and must tolerate unknown legacy tags (`<pobserve-package>`, `<OutputDir>`, `<Target>` — observed in `LockServerPObserve.pproj:7` & 10 `Tutorial/Advanced/` `.pproj`s). `crates/p-driver/src/lib.rs:14-18,58,64` lacks directory-listing/existence methods on `Host` and calls `println!` directly in `run_cli`, while `p-project` cannot depend on `p-driver` (would form a cycle). | Fixed in **Wave 1.0**: define zero-I/O `p_project::ProjectFs` trait inside `p-project` (zero `p-syntax`/`p-driver` dep), extend `p_driver::Host` with filesystem discovery + impl `ProjectFs` for `Host`, and route all `p-driver` stdout/stderr strictly through `Host`. |

---

## 2. Architectural Invariants, Full 17-Crate + `PeasyAI` DAG & Critical Path

### 2.1 Non-Negotiable Engineering Invariants & Automated Multi-Agent Enforcement

Every agent, review gate, and CI check enforces all 7 rules from `.agents/rules/p4-rust.md`:

| # | Ratified Invariant (`.agents/rules/p4-rust.md`) | Automated Multi-Agent Enforcement |
|---|---|---|
| **1** | **Full clean-room Rust rewrite** inside `crates/` with zero third-party code copied from SnapPea or other reimplementations. | Independent Verifier runs clean-room IP hygiene audit per wave (no SnapPea file headers, identifiers, or copied algorithms; architectural inspiration only). |
| **2** | **Zero target codegen (C/C#/Java) & Rust-only foreign code** (`ForeignType: Clone + Eq + Hash` + `ForeignRegistry`). | `p-project` rejects `.cs`/`.java` files by default (escape hatch `--ignore-foreign-files` only); no codegen crates permitted; Verifier rejects any non-Rust FFI. |
| **3** | **Strict zero-I/O crate DAG** (`p-span` → `p-diag` → `p-syntax` → `p-sema` → `p-ir` → `{p-plean-emit, p-vm → p-checker, p-observe-core}`; `p-project` depends ONLY on `p-span`, `p-diag`, `roxmltree`; `p-cli` depends ONLY on `p-driver` + OS I/O adapters) & per-crate `#![forbid(unsafe_code)]` (never workspace-wide). | Automated `cargo metadata --no-deps` DAG guard test + `grep` `#![forbid(unsafe_code)]` check + `cargo check --target wasm32-unknown-unknown` on all pure crates in CI (landed in Wave 1.0). |
| **4** | **Delivery priority order**: **`PLean` (Phase 2A) → `PeasyAI` (Phase 2B) → `p-lsp` & `p fmt` (Phase 4)**. | Wave 2 merges & gates Track 2A first; Track 2B ships next; Wave 4 never displaces P1/P2 Integrator or Verifier capacity. |
| **5** | **`PLean` contract**: `p-plean-emit` emits read-only `Protocol.lean` (`pmodule M ... end M`) **without `#gen_module M`**; `choose(n)` `[0, n-1]` exclusive lowers to `PLean` `[0, n]` inclusive safely (`assert (n > 0); let x ← choose (n - 1)`, which `PLean/Syntax/Stmt.lean:135-138` macro-expands to `PLean.H.passert (decide (n > 0)) 0`). | Mandatory negative unit test asserting `!emitted.contains("#gen_module")`, non-clobber companion test on `Paxos`, and Wave 3 `p-vm` ↔ `PLean.step` conformance suite. |
| **6** | **Pre-commit verification**: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`. | Executed by Integrator after **every single branch merge** into `p4-rust` and re-verified by Independent Verifier at Wave `X.3`. |
| **7** | **Legacy baseline inspection**: Inspect `master` (`05038c89`) exclusively via `git show master:<path>` without switching branches. | Enforced across all workers and `.agents/skills/p4-oracle/SKILL.md`. |

### 2.2 Complete 17-Crate + `Src/PeasyAI` Dependency Matrix

The full target workspace comprises **17 Rust crates** (7 existing + 10 planned; `p fmt` lives in `p-syntax::fmt` or an optional leaf `p-fmt` crate, and `p-foreign-abi` is an optional Phase 4 ABI leaf) plus the Python `Src/PeasyAI` subsystem:

| # | Crate / Component | Status | Hard Upstream Crate Deps | Pure (`#![forbid(unsafe_code)]` + WASM-Safe)? | Contract-Decouplable Early-Start Unlock |
|---:|---|---|---|---|---|
| 1 | `p-span` | Done (Ph 0) | *(none)* | **Yes** | Frozen foundation |
| 2 | `p-diag` | Done (Ph 0) | `p-span`, `serde` | **Yes** | Frozen foundation (+ Wave 1.0 error-code registry) |
| 3 | `p-syntax` | Done (Ph 1a) | `p-span`, `p-diag`, `smol_str` | **Yes** | Frozen foundation (`TriviaMap` already unblocks `p fmt`) |
| 4 | `p-project` | Stub → **W1** | `p-span`, `p-diag`, `roxmltree` (**NEVER `p-syntax`!**) | **Yes** | **0 dep on `p-sema`** — runs 100% parallel with `p-sema` after `ProjectFs` freeze |
| 5 | `p-sema` | Stub → **W1** | `p-span`, `p-diag`, `p-syntax`, `rustc-hash`, `smol_str` | **Yes** | Passes 3 (`module_algebra`/`param`) & 4 (`verif`) split from Passes 1–2 (`check`/`index`) once HIR IDs + `PType` freeze |
| 6 | `p-ir` *(NEW)* | **W1 (Ph 1b)** | `p-span`, `p-diag`, `p-sema`, `rustc-hash`, `smol_str` | **Yes** | Public IR structs frozen in Wave 1.0; lowering runs as `p-sema` passes land |
| 7 | `p-plean-emit` *(NEW)* | **W2A [P1]** | `p-span`, `p-diag`, `p-ir` | **Yes** | **0 dep on `p-vm`/`p-checker`** — starts immediately on `p-ir` freeze (templates preppable in W1) |
| 8 | `p-backend-plean` *(NEW)* | **W2A [P1]** | `p-plean-emit`, `p-driver` *(plus `[dev-dependencies]` `p-vm` added in Wave 3.0 for `vm_conformance`)* | OS I/O (`lake` / `leanchecker`) | Decouples from emitter internals once `Protocol.lean` + `-- @p-span` contract freezes |
| 9 | `p-lint` *(NEW)* | **W2B [P2]** | `p-span`, `p-diag`, `p-syntax`, `p-ir` | **Yes** | **0 dep on `p-vm`** — runs fully parallel with `p-vm` |
| 10 | `p-vm` *(NEW)* | **W2B [P2]** | `p-span`, `p-diag`, `p-ir`, `rustc-hash` | **Yes** | Compiler (`code`/`value`/`compile`) & Runtime (`runtime`/`hash`/`codec`/`replay`) parallelize once 3-addr ISA + 16B `Value` + `VmStepper` freeze |
| 11 | `p-checker` *(NEW)* | **W2B [P2] + W3** | `p-span`, `p-diag`, `p-ir`, `p-lint`, `p-vm`, `serde` | **Yes** | Wave 2B BugFinding/coverage/shrinking runs against frozen `VmStepper` trait; Wave 3 splits into 3 disjoint sub-tracks (`explicit/engine`, `explicit/reductions`, `fest`) |
| 12 | `p-observe-core` *(NEW)* | **W3 (Ph 3)** | `p-span`, `p-diag`, `p-ir`, `p-vm`, `serde` | **Yes** | **0 dep on `p-checker`** — runs 100% parallel with PEx/DPOR/Fest once `p-vm` freezes |
| 13 | `p-observe-io` *(NEW)* | **W3 (Ph 3)** | `p-observe-core`, `p-driver` | OS I/O (files/stdin/TCP) | Parallel with `p-observe-core` once `EventRecord` & sequencer traits freeze |
| 14 | `p-emit` *(NEW)* | **W3 (Ph 3)** | `serde`, `serde_json` *(minimal leaf)* | **Yes** | Parallel once JSONL `EventRecord` wire schema freezes |
| 15 | `p-lsp` *(NEW)* | **W4 [P3]** | `p-driver`, `p-project`, `p-syntax`, `p-sema`, `p-lint`, `tower-lsp` | OS I/O (async LSP) | **0 dep on `p-vm`/`p-checker`/W3**; sequenced after P1/P2 by priority policy |
| 16 | `p-driver` | Stub → **W1–W4** | Pure crates ONLY (`p-span`, `p-diag`, `p-syntax`, `p-project`, `p-sema`, `p-ir`, `p-lint`, `p-plean-emit`, `p-vm`, `p-checker`, `p-observe-core`), `serde`, `serde_json` | **Yes** | Report views (`text`, `json`, `mermaid`, `legacy`) parallelize once `CheckReport`/`ExecutionTrace` IR freezes; **purity guardrail**: `p-driver/src/{verify,observe}.rs` stay strictly zero-I/O (never importing `p-backend-plean`, `p-observe-io`, or `p-lsp`) |
| 17 | `p-cli` | Stub → **W1–W4** | **`p-driver` + OS adapters ONLY** (`p-backend-plean`, `p-observe-io`, `p-lsp`, opt. `p-foreign-abi`, opt. `mimalloc` global allocator gated `#[cfg(not(target_arch = "wasm32"))]`) | OS I/O (`p` bin) | Composition root — **Integrator-only** at wave-end integration |
| — | `Src/PeasyAI` *(Python)* | **W2B [P2]** | CLI JSON contracts (`p compile --json`, `p check --json`) | Python 3.12 | **0 Cargo contention!** Retires `.NET` gate & 41.2 KB scrapers against frozen v1 JSON fixtures in parallel with `p-vm` |
| — | `p fmt` *(mod/leaf)* & Foreign SDK | **W4 [P3]** | `p-syntax::TriviaMap`; `p-vm::ForeignType` (+ opt. `p-foreign-abi`) | `p fmt`: **Yes**; CLI runner: OS I/O | `p fmt` technically unblocked today; Foreign CLI runner gated behind `--allow-foreign` |

### 2.3 Visual Wave & Track Dependency DAG (Critical Path Highlighted)

```text
[DONE: Sprint 1 @ ffc6dff]
  p-span ──▶ p-diag ──▶ p-syntax (TriviaMap + full PLean surface)
               │              │
               │              ▼
═══ WAVE 1 (Phase 1b / Sprint 2) ═══════════════════════════════════════════════════════════
               │       ╔══════════════════════════════════════════════════════╗
               ├─▶ p-project  ║ CRITICAL PATH: p-sema (Passes 1-4 + SemanticIndex) ║
               │   (∥ p-sema) ║                    │                                ║
               │              ║                    ▼                                ║
               │              ║          p-ir (CoreProgram, SystemPlan,             ║
               │              ║                VerifMeta, UnhashedMask)             ║
               │              ╚════════════════════╤════════════════════════════════╝
               │                                   │  [GATE 1: 424/424 + 9/9 + 22/22 + p-ir FREEZE]
═══ WAVE 2 (Phase 2A [P1] ∥ Phase 2B [P2] — Compresses Sprints 3 & 4) ═════════════════════
               │                  ┌────────────────┼────────────────┬───────────────────────┐
               │                  ▼                ▼                ▼                       ▼
               │      [TRACK 2A — P1, SHIPS 1st]  p-lint       ╔═══════════╗       Src/PeasyAI (Python)
               │        p-plean-emit (pure)       (∥ p-vm)     ║   p-vm    ║       (against frozen v1
               │              │                                ║ (3-addr,  ║        CompileReport &
               │              ▼                                ║ 16B Val,  ║        CheckReport JSON)
               │        p-backend-plean                        ║ u128 hash,║                │
               │        (lake + leanchecker)                   ║ codec,    ║                │
               │              │                                ║ TransMeta)║                │
               │              ▼                                ╚═════╤═════╝                │
               │      [SHIP P1: V2A Gate]                            ▼                      │
               │                                               ╔═══════════════╗            │
               │                                               ║ p-checker 2B  ║◀───────────┘
               │                                               ║ (BugFinding + ║  [live Rust `p`
               │                                               ║  shrinking +  ║   zero-.NET gate]
               │                                               ║  CheckReport) ║
               │                                               ╚═══════╤═══════╝
               │                                   [GATE 2: P1+P2 Shipped, p-vm FROZEN]
═══ WAVE 3 (Phase 3 / Sprint 5 — 4 Parallel Vertical Tracks) ══════════════════════════════
               │              ┌────────────────────────┬───────────────┴──────┬───────────────────┐
               │              ▼                        ▼                      ▼                   ▼
               │   ╔═════════════════════╗      p-checker::fest       p-observe-core      p-vm ↔ PLean.step
               │   ║ p-checker::explicit ║      (4 timelines,         + p-observe-io      CI Differential
               │   ║ (PEx 128b/Exact +   ║       MinHash, Steering,   + p-emit            Conformance
               │   ║  Actor DPOR + Sym + ║       merge-scenario-cov)  (279 fixtures)      (NetSem.fifo)
               │   ║  Emerson-Lei + Auto ║
               │   ║  + Soundness Oracle)║
               │   ╚═════════════════════╝
               │                                   [GATE 3: Soundness + 279/279 + Conformance]
═══ WAVE 4 (Phase 4 [P3] / Sprint 6 — Policy-Gated Behind P1 & P2) ════════════════════════
               │        ┌─────────────────────┬──────────────────────┬───────────────────────┐
               │        ▼                     ▼                      ▼                       ▼
               │      p-lsp                 p fmt               Rust Foreign SDK         Research Exts
               │   (SemanticIndex        (TriviaMap —           (ForeignType +           (UnorderedBag +
               │    + p-lint)             0 dep on W1-3!)        --allow-foreign CLI)     Scalarset Sym)
```

```mermaid
graph LR
    S1["Sprint 1 (Done): p-span -> p-diag -> p-syntax"] --> W1P["W1: p-project"]
    S1 --> W1S["W1: p-sema + SemanticIndex (CP)"]
    W1S --> W1IR["W1: p-ir Freeze (CP)"]
    W1IR --> W2A["W2A [P1 - Ships 1st]: p-plean-emit -> p-backend-plean"]
    W1IR --> W2L["W2B: p-lint"]
    W1IR --> W2V["W2B: p-vm 3-addr/16B/u128 (CP)"]
    W2V --> W2C["W2B: p-checker BugFinding + CheckReport (CP)"]
    W2L --> W2C
    W2C --> W2PY["W2B [P2]: Src/PeasyAI Zero-.NET Gate"]
    W2V --> W3E["W3: p-checker PEx + Actor DPOR + Emerson-Lei (CP)"]
    W2C --> W3F["W3: p-checker Fest 4-Timelines"]
    W2V --> W3O["W3: p-observe-core + p-observe-io + p-emit"]
    W2A --> W3K["W3: p-vm <-> PLean.step Conformance"]
    W2V --> W3K
    W1S -. "Priority Policy (DAG-ready at W2)" .-> W4L["W4 [P3]: p-lsp"]
    S1 -. "Priority Policy (DAG-ready at S1)" .-> W4F["W4 [P3]: p fmt"]
    W2V -. "Priority Policy" .-> W4R["W4 [P3]: Rust Foreign SDK & Research"]
```

**True Critical Path (`CP`)**: `p-syntax [Done]` → **`p-sema`** → **`p-ir`** → **`p-vm`** → **`p-checker` (BugFinding)** → **`p-checker` (PEx / Actor DPOR / Emerson-Lei / Reduction Soundness Oracle)**. Every other deliverable branches cleanly off `CP`.

---

## 3. Multi-Agent Role Taxonomy & Exclusive Write-Ownership Matrix

### 3.1 Role Taxonomy

| Role | Multiplicity | Core Responsibilities | Prohibited Actions |
|---|---:|---|---|
| **Orchestrator / Lead Architect** | 1 | Runs Wave `X.0` Contract Freezes; resolves cross-track RFCs; schedules worker batches per Hardware Profile; updates `Docs/p4-rust/PHASE_STATUS.md` strictly on `X.3` Gate PASS. | Does not merge untested branches directly; does not waive failing Verifier gates. |
| **Integrator / Merge Captain** | **1 (Serialized Singleton)** | Sole owner of `p4-rust` primary checkout, root `Cargo.toml`, all `crates/*/Cargo.toml` manifests, `Cargo.lock`, split-crate root/aggregator files (`lib.rs`/`mod.rs`/`host.rs`), `crates/p-cli/`, `.github/workflows/rust-ci.yml`, and `.agents/`. Commits Wave `X.0` crate scaffolds; merges worker branches sequentially in topological order; runs full `fmt`/`clippy`/`test` after every merge. | Never merges two branches without an intervening green workspace gate. |
| **Specialist 1 — Frontend & IR** | 1–3 (W1/W2B) | Owns `p-project`, `p-sema` (split across Passes 1–2 vs. 3–4), `p-ir`, and `p-lint`. | Never touches any `Cargo.toml`, `p-driver/src/lib.rs`, or `p-cli/`. |
| **Specialist 2 — PLean / Lean 4** *(P1)* | 1–2 (W2A/W3) | Owns `p-plean-emit`, `p-backend-plean`, and `p-vm` ↔ `PLean.step` Lean-side harness; inspects `/home/antigravity/p-org/PLean` read-only (except bounded `lake build` of generated modules). | Never emits `#gen_module M` in `Protocol.lean`; never runs concurrent `lake build`s. |
| **Specialist 3 — VM & BugFinding** | 1–2 (W2B) | Owns `p-vm` (Compiler/Value vs. Runtime/Hash/Codec) and `p-checker` BugFinding/coverage/shrinking + `p-driver/src/{check.rs, report/**}` views. | Never violates the 16-byte `Value` invariant (`== 16` on 64-bit, `<= 16` on `wasm32`) or enables hot-path logging. |
| **Specialist 4 — PeasyAI Python & Eval** *(P2)* | 1 (W2B) | Owns `Src/PeasyAI/**`; retires `.NET` gate (`environment.py:83`) and 41.2 KB scrapers; wires `p compile --json` / `p check --json` across all 20 MCP tools. | Never edits Rust crates; never conflates offline unit/contract tests with API-keyed LLM evals. |
| **Specialist 5 — Explicit, DPOR & Fest** | 1–3 (W3) | Owns `p-checker/src/explicit/*` (PEx engine, Emerson-Lei, Actor DPOR, symmetry, `Unhashed`, Auto, mutation) and `p-checker/src/fest/*` (4 timelines, MinHash, steering, merge). | Treats `p-vm` as read-only post-Wave-2 (bugs escalated to VM owner/Integrator). |
| **Specialist 6 — PObserve Monitoring** | 1 (W3) | Owns `p-observe-core`, `p-observe-io`, `p-emit`, and test-only Rust ports of `TestCase2..7Parser` over 279 `Tst/ObserveFixtures/`. | Never touches `p-checker/`. |
| **Specialist 7 — LSP, Formatter & Foreign SDK** *(P3)* | 1–3 (W4) | Owns `p-lsp`, `p fmt`, Rust Foreign SDK / hardened `--allow-foreign` CLI runner, and Phase 4 research extensions. | Never mutates `p-sema` internals (reads `SemanticIndex` only); never bypasses `--allow-foreign`. |
| **Independent Verifier / Soundness Auditor** | 1 per track/wave | **Never writes the implementation under test.** Runs differential parity, `PLean` `lake env leanchecker`, PeasyAI zero-`.NET` tests, Reduction Soundness Oracle, hash/codec fuzzers, perf benchmarks, DAG/WASM/IP checks. | Never writes production fixes directly (files defects with minimal repros back to owning specialist). |

### 3.2 Exclusive File-Ownership Matrix

Every file in the repository has **exactly one** write owner at any point in a wave:

| Exclusive Path Pattern | Owning Role / Agent | Active Wave(s) |
|---|---|---|
| Root `Cargo.toml`, `Cargo.lock`, **all crate `crates/*/Cargo.toml` manifests**, `.github/workflows/**`, `.agents/**`, `Docs/p4-rust/PHASE_STATUS.md` | **Integrator / Orchestrator (Singleton)** | All Waves |
| `crates/p-span/**`, `crates/p-diag/**`, `crates/p-syntax/src/{lib,lexer,parser,ast,token,suggest}.rs` | **Frozen Foundations (Integrator-only patches)** *(Wave 1.0 surgical `parser.rs` patch splits `E0010`–`E0013` before freezing `p-syntax` for W1.1–W3; Wave 4.0 pre-declares `pub mod fmt;` in `p-syntax/src/lib.rs`)* | Done (Ph 0–1a) + W1.0/W4.0 Scaffolds |
| **Split-crate roots & module aggregators**: `crates/p-sema/src/lib.rs`, `crates/p-vm/src/lib.rs`, `crates/p-checker/src/{lib.rs, explicit/mod.rs, fest/mod.rs}`, `crates/p-driver/src/{lib.rs, host.rs}`, `crates/p-cli/**` | **Integrator (Singleton)** *(pre-declares `pub mod` items, frozen traits like `VmStepper`, and Wave 4.0 dispatch hooks during Wave `X.0`)* | All Waves |
| `crates/p-project/**` *(excl. `Cargo.toml`)* | Frontend Specialist (`W1-A`) | Wave 1 |
| `crates/p-sema/src/{hir,ty,env,check,index}.rs`, `crates/p-sema/tests/multi_error_acceptance.rs` | Frontend Specialist (`W1-B`) | Wave 1 |
| `crates/p-sema/src/{module_algebra,param,verif}.rs` | Frontend Specialist (`W1-C`) | Wave 1 |
| `crates/p-ir/**` *(excl. `Cargo.toml`)* | Frontend Specialist (`W1-E`) | Wave 1 (frozen W2+) |
| `crates/p-driver/src/compile.rs`, `crates/p-driver/tests/regression_parity.rs` | Frontend/Harness Specialist (`W1-D`) | Wave 1 |
| `crates/p-plean-emit/**` *(excl. `Cargo.toml`)* | PLean Specialist (`W2A-1`) | Wave 2A |
| `crates/p-backend-plean/**` *(excl. `Cargo.toml`; Wave 2A only)*, `crates/p-driver/src/verify.rs` *(pure/zero-I/O only)* | PLean Specialist (`W2A-2`) | Wave 2A |
| `crates/p-lint/**` *(excl. `Cargo.toml`)* | Frontend/Lint Specialist (`W2B-3`) | Wave 2B |
| `crates/p-vm/src/{code,value,compile,foreign}.rs` | VM Specialist (`W2B-1`) | Wave 2B (frozen W3+) |
| `crates/p-vm/src/{runtime,hash,codec,replay,meta}.rs` | VM Specialist (`W2B-2`) | Wave 2B (frozen W3+) |
| `crates/p-checker/src/{report.rs, bugfinding/**, quality/**}`, `crates/p-driver/src/{check.rs, report/**}` | VM/BugFinding Specialist (`W2B-4`) | Wave 2B |
| `Src/PeasyAI/**` | PeasyAI Specialist (`W2B-5`) | Wave 2B |
| `crates/p-checker/src/explicit/{engine,store,dfs,bfs,emerson_lei,auto,mutation}.rs` | Explicit Specialist (`W3-A1`) | Wave 3 |
| `crates/p-checker/src/explicit/{dpor,symmetry,unhashed}.rs` | Reductions Specialist (`W3-A2`) | Wave 3 |
| `crates/p-checker/src/fest/**` *(excl. `fest/mod.rs`)* | Fest Specialist (`W3-B`) | Wave 3 |
| `crates/p-observe-core/**`, `crates/p-observe-io/**`, `crates/p-emit/**` *(excl. `Cargo.toml`s)*, `crates/p-driver/src/observe.rs` *(pure/zero-I/O only)* | PObserve Specialist (`W3-C`) | Wave 3 |
| `crates/p-backend-plean/tests/vm_conformance.rs` *(+ Lean step runner script; exclusive Wave 3 scope after `W2A-2` closes Wave 2A)* | Conformance Specialist (`W3-D`) | Wave 3 |
| `crates/p-lsp/**` *(excl. `Cargo.toml`)* | LSP Specialist (`W4-A`) | Wave 4 |
| `crates/p-syntax/src/fmt.rs` *(or `crates/p-fmt/**` excl. `Cargo.toml`)* | Formatter Specialist (`W4-B`) | Wave 4 |
| `crates/p-foreign-abi/**` *(optional, excl. `Cargo.toml`)* & Foreign SDK docs/examples (`Tutorial/PriorityQueue`, `Tutorial/2_TwoPhaseCommit` Rust ports) | Foreign SDK Specialist (`W4-C`) | Wave 4 |
| `crates/p-vm/src/transport_bag.rs`, `crates/p-checker/src/explicit/scalarset.rs` | Research Specialist (`W4-D`) | Wave 4 |

### 3.3 Shared-File Serialization Rules (All 8 Choke Points)

Concurrent writes to any of these 8 choke points will cause merge conflicts or build deadlocks; every one is strictly serialized:

1. **Root `Cargo.toml`, all `crates/*/Cargo.toml` manifests & `Cargo.lock`**: **Integrator-only at Wave `X.0` Scaffold**. Before any worker branches off `p4-rust`, the Integrator registers every new crate member, adds anticipated workspace deps and test `[dev-dependencies]` (e.g., `proptest` in Wave 2.0 `p-vm`, `p-vm` in Wave 3.0 `p-backend-plean`), runs `cargo fetch --locked` / updates `Cargo.lock`, and verifies `cargo check --workspace`. Parallel workers NEVER edit any `Cargo.toml` or `Cargo.lock`; any unanticipated dependency is escalated to the Integrator via a brief RFC.
2. **`crates/p-driver/src/{lib.rs, host.rs}` & `Cargo.toml`**: Pre-split `crates/p-driver/src/` in Wave 1.0 into Integrator-owned `{lib.rs, host.rs}` plus per-track submodules (`compile.rs`, `verify.rs`, `check.rs`, `observe.rs`, `report/{mod,text,json,mermaid,legacy}.rs`). Workers implement inside their assigned submodule only (`verify.rs` and `observe.rs` stay strictly pure/zero-I/O, never importing OS adapters); **Integrator-only** edits `lib.rs`, `host.rs`, and `p-driver/Cargo.toml`.
3. **`crates/p-cli/src/main.rs` & `Cargo.toml`**: Remains an ultra-thin composition root; **Integrator-only** wires subcommands (`p compile`, `p export`, `p verify`, `p check`, `p observe`, `p merge-scenario-coverage`, `p fmt`, `p lsp`) during Sub-Wave `X.2`.
4. **`crates/p-sema/src/` & `crates/p-ir/src/`**: Wave 1.0 pre-declares `pub mod` items in Integrator-owned `crates/p-sema/src/lib.rs` and freezes `p-sema` `hir.rs`/`ty.rs`/`env.rs` and `p-ir` public structs before splitting `W1-B` (Passes 1–2 + `SemanticIndex`) vs. `W1-C` (Passes 3–4). Once Wave 1.3 passes, **`p-ir` is frozen**; any post-freeze change must be strictly additive and Integrator-approved.
5. **`crates/p-vm/src/`**: Wave 2.0 pre-declares `pub mod` items and frozen `VmStepper` in Integrator-owned `crates/p-vm/src/lib.rs`, and freezes `Code` ISA, 16-byte `Value`, `ForeignType`/`PForeignValue`, and `TransitionMeta` before splitting `W2B-1` (Compiler/Value) vs. `W2B-2` (Runtime/Hash/Codec). Once Wave 2.3 passes, **`p-vm` is frozen for Wave 3**; any bug fix found by Wave 3 agents routes sequentially through the Integrator/VM owner.
6. **`crates/p-checker/src/{lib.rs, explicit/mod.rs, fest/mod.rs}`**: Pre-split in Wave 2.0 / Wave 3.0 into disjoint module directories (`bugfinding/`, `quality/`, `explicit/`, `fest/`) with frozen trait boundaries (`StateStore`, `Reduction`, `TimelineRepr`, `FeedbackObserver`). Only the Integrator edits `lib.rs`, `explicit/mod.rs`, and `fest/mod.rs`.
7. **`Docs/p4-rust/PHASE_STATUS.md` & `.github/workflows/rust-ci.yml`**: **Orchestrator / Integrator-only** at Wave `X.3` closure. Workers report status solely inside `.agents/teamwork/<agent>/handoff.md`.
8. **Shared Working Tree & `target/debug/.cargo-lock`**: Every parallel Rust worker operates in its own **git worktree + task branch** with an isolated `CARGO_TARGET_DIR` (see §6.1). Only the Integrator builds in `/home/antigravity/p-org/P/target/`.

---

## 4. 4-Step Wave Execution Protocol & 4 Frozen Cross-Track Contracts

### 4.1 Deterministic 4-Step Wave Lifecycle

Every wave (`X ∈ {1, 2, 3, 4}`) executes the same four-stage state machine:

1. **Sub-Wave `X.0` — Contract Freeze & Scaffold (Orchestrator + Integrator)**:
   - Create empty crate stubs, register them in root `Cargo.toml`, update `Cargo.lock`, pre-split shared `p-driver`/`p-checker` submodule trees, commit frozen Rust traits/IR structs and versioned JSON schemas onto `p4-rust`, and verify `cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`.
   - Tag the scaffold commit (e.g. `w1-freeze`, `w2-freeze`) and spawn worker git worktrees from it.
2. **Sub-Wave `X.1` — Parallel Fan-Out (Specialist Implementers)**:
   - Each worker develops exclusively inside its owned paths and worktree, running crate-scoped `cargo fmt`, `cargo clippy -p <crate> --all-targets -- -D warnings`, and `cargo test -p <crate>` (or `pytest` / `lake build`), then writes a self-contained 5-component `handoff.md`.
3. **Sub-Wave `X.2` — Topological Integration (Integrator Singleton)**:
   - Merges completed branches into `p4-rust` strictly in topological dependency order, wires `p-driver`/`p-cli`/CI hooks, runs full workspace `fmt` + `clippy -D warnings` + `test` after **every** merge, and cleans up merged worktrees and temporary `CARGO_TARGET_DIR`s.
4. **Sub-Wave `X.3` — Independent Verification Gate & Closure (Independent Verifier → Orchestrator)**:
   - Verifier executes the wave's hard exit gates (oracles, soundness checks, perf/DAG/WASM/IP checks). Only on **100% PASS** does the Orchestrator update `Docs/p4-rust/PHASE_STATUS.md` and cut the milestone commit.

---

### 4.2 Contract 1 (Wave 1.0): `ProjectFs`, `p-sema` HIR/`SemanticIndex`, `p-ir` & Error-Code Registry

#### 1A. Zero-I/O `p-project::ProjectFs` & Extended `p-driver::Host`
Solves Discrepancy #7 without introducing a `p-project -> p-driver` or `p-project -> p-syntax` cycle:

```rust
// crates/p-project/src/fs.rs (ZERO dep on p-syntax or p-driver!)
pub trait ProjectFs {
    fn read_to_string(&self, path: &str) -> Result<String, String>;
    fn exists(&self, path: &str) -> bool;
    fn is_dir(&self, path: &str) -> bool;
    /// Returns deterministically sorted direct child paths (skips `.*` dotfiles at loader layer).
    fn read_dir(&self, dir: &str) -> Result<Vec<String>, String>;
    /// Lexical/canonical path normalization for `<IncludeProject>` cycle detection.
    fn canonicalize(&self, path: &str) -> Result<String, String>;
}
```

- `p-driver::Host` (`crates/p-driver/src/lib.rs:14-18`) gains `exists`, `is_dir`, `read_dir`, `canonicalize`, plus a blanket/adapter impl of `p_project::ProjectFs` for `&dyn Host`. `p-driver::run_cli` is refactored to take `&mut dyn Host` (zero direct `println!`).
- `p-project::parse_pproj` handles `<ProjectName>`, `<InputFiles>` containing both **`<PFile>`** (dirs & files) and `<InputFileName>`, `<IncludeProject>` (relative-first resolution + cycle detection), `<Target>` (e.g., `PVerifier`), `<OutputDir>`, and **silently tolerates unknown legacy tags** (e.g. `<pobserve-package>` in `LockServerPObserve.pproj:7`). Dotfiles (`basename.starts_with('.')`, e.g., `Tutorial/5_Paxos/PSpec/._spec.p`) are skipped deterministically; `.cs`/`.java` files emit `P0004` unless `--ignore-foreign-files` is set.

#### 1B. `p-sema` Arena HIR IDs & `SemanticIndex`
```rust
// crates/p-sema/src/hir.rs & index.rs
#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)] pub struct MachineId(pub u32);
#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)] pub struct StateId(pub u32);
#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)] pub struct EventId(pub u32);
#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)] pub struct FunId(pub u32);
#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)] pub struct VarId(pub u32);
#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)] pub struct TypeId(pub u32);
#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)] pub struct InvariantId(pub u32);

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PType {
    Null, Bool, Int, Float, String, Any, Event, Machine, Data,
    NamedMachine(MachineId), Interface(u32), Enum(u32), Foreign(u32),
    Option(Box<PType>), Seq(Box<PType>), Set(Box<PType>), Map(Box<PType>, Box<PType>),
    Tuple(Vec<PType>), NamedTuple(Vec<(SmolStr, PType)>),
    Error, // Symmetric cascade-suppression poison type (9/9 MultiErrorAcceptanceTest)
}

/// Populated directly during Pass 2 (~150 LOC); read-only query API for Wave 4 p-lsp.
pub struct SemanticIndex {
    // Sorted by (file_id, start, end) for O(log N) binary search
    pub span_to_symbol: Vec<(Span, SymbolRef)>,
    pub span_to_type: Vec<(Span, TypeId)>,
    pub def_spans: FxHashMap<SymbolRef, Span>,
    pub references: FxHashMap<SymbolRef, Vec<Span>>,
}
```

#### 1C. `p-ir` (Core P IR — The Hourglass Waist)
```rust
// crates/p-ir/src/lib.rs (FROZEN AT END OF WAVE 1)
pub struct CoreProgram {
    pub events: Vec<IrEvent>,          // retains `is_ghost: bool` & payload `IrType`
    pub machines: Vec<IrMachine>,      // concrete machines & `spec` monitors; retains `is_ghost` fields
    pub global_funs: Vec<IrFun>,       // optional machine-local fun inlining flag preserves `Span`s
    pub plans: Vec<SystemPlan>,        // flattened per-test-case module algebra + param/twise expansions
    pub verif: VerifMeta,              // PLean invariants, paxioms, init-holds, loop clauses, ghost metadata
    pub unhashed: UnhashedMask,        // per-machine write-only/dead-field bitsets (shared by PEx & PLean)
}
```
- **Invariants on `p-ir`**: (1) Every lowered `IrStmt`/`IrExpr`/`IrHandler` retains its original `.p` `Span` (even after helper inlining) so `p-plean-emit` (`-- @p-span`) and `p-vm` traces point back to `.p` source lines; (2) `ghost` declarations/fields/sends are **retained with `is_ghost: true`** in `p-ir` (emitted by `p-plean-emit`, stripped completely by `p-vm`); (3) Retired `refines` and `float(b, e)` syntax have **zero representation** in `p-ir`.

#### 1D. Central Error-Code Band Registry (`crates/p-diag/src/codes.rs` & `Docs/p4-rust/ERROR_CODES.md`)
Reserves disjoint diagnostic codes so parallel crates never collide and PeasyAI maps directly on `code` without regex scraping:

| Code Band | Owner Crate | Allocation & PeasyAI `ErrorCategory` Alignment |
|---|---|---|
| `E0001–E0099` | `p-syntax` | Lexer *(already live)*: **`E0001`** (`invalid_character` — unexpected char ONLY), `E0002` (unterminated block comment → `syntax_error`, NOT `invalid_character`), `E0003` (unterminated string literal → `syntax_error`, NOT `invalid_character`, avoiding misrouting into `_fix_invalid_characters`). Parser *(Wave 1.0 surgical Integrator patch to `crates/p-syntax/src/parser.rs` prior to freezing `p-syntax` for Waves 1.1–3)*: `E0010` generic `syntax_error`, `E0011` `missing_semicolon`, `E0012` `unbalanced_braces`, `E0013` `var_declaration_order` (emitted directly in `parse_stmt_inner` on `TokenKind::Var`). `E0090` deprecated `refines`/`float(b,e)` *(already live)*. |
| `P0001–P0099` | `p-project` | `P0001` invalid `.pproj` XML *(live)*, `P0002` missing path, `P0003` `<IncludeProject>` cycle, `P0004` unsupported `.cs`/`.java` foreign file. |
| `E0100–E0499` | `p-sema` | `E0100–E0149` name/dup (`E0101` `duplicate_declaration`, `E0102` `undefined_variable`, `E0103` `undefined_event`, `E0104` `undefined_type`; *note: `var_declaration_order` is owned by `p-syntax` as `E0013` since `parse_fun_body` parses `var` only at function head and mid-function `var` hits `parse_stmt_inner`*); `E0200–E0299` types/stmts (`E0201` `type_mismatch`, `E0210` `foreach_iterator`, `E0220` `null_target` static); `E0300–E0399` machines/specs (`E0301` `unhandled_event` static, `E0310` `spec` purity); `E0400–E0449` module algebra/`param`/`twise`; `E0450–E0499` verification/`ghost` isolation (records verifiable-subset `foreach` metadata in HIR/`VerifMeta` for `p-lint`; never emits `W0101`). |
| `E0500–E0599` | `p-ir` | Module flattening, uninlineable recursion in verifiable subset, `SystemPlan` errors. |
| `W0100–W0299` / `L0100–L0299` | `p-lint` *(exclusive)* | `W0100+` non-blocking warnings (**exclusively** owning `W0101` order-dependent `foreach` in verifiable subset); `L0100+` blocking model-quality lints (dead states, trivially cold `scenario` start states, unreachable handlers, uninitialized refs). |
| `V0100–V0199` | `p-plean-emit` / `p-backend-plean` | Unsupported construct in `PLean` subset, `lake` / `elan` toolchain errors, `#pverify` failure / counterexample / `crushSorry` reports. |

---

### 4.3 Contract 2 (Wave 2.0): `CompileReport`, Canonical `CheckReport` & `ExecutionTrace` IR (v1)

Grounded directly in existing `crates/p-diag/src/lib.rs:275-308` (`JsonSpan`, `JsonLabel`, `JsonDiagnostic`) and `crates/p-driver/src/lib.rs:10,20-25` (`JSON_SCHEMA_VERSION = 1`, `CompileReport`):

1. **`p compile` Contract**:
   - Compat CLI flags: `p compile [--strict-errors|-se] [--json] [--pproj <path>] [--pfiles|-pf <files...>] [-o <dir>] [--ignore-foreign-files]` (matching `-pf`/`-o` flag and exit-code-`0` compatibility in `Src/PeasyAI/src/utils/compile_utils.py:36-44`).
   - Compat text stdout prints `"Compilation succeeded"` on exit `0` (preserving `Src/PeasyAI/src/core/compilation/error_parser.py:304` & `Src/PeasyAI/src/core/services/compilation.py:98` during transition).
   - `CompileReport` (`schema_version: 1`) preserves `{ schema_version, ok, diagnostics: Vec<JsonDiagnostic> }` and adds optional `#[serde(skip_serializing_if = "Vec::is_empty")] pub lints: Vec<JsonDiagnostic>` so Phase 2B blocking lints flow cleanly without breaking v1 parsers.
2. **`p check` CLI Compatibility Flags** (matching `Src/PeasyAI/src/utils/checker_utils.py:7-26` & `eval/fest-scenario-coverage/README.md:49-57`):
   - `p check --list-tests [--json]`
   - `p check -tc <name> -s <schedules> [--max-steps <N>] [--seed <u64>] [-j <threads>] [--timeout <sec>] [--json | --ndjson] [--legacy-output] [--explore] [--sch-feedbackpct <N>]`
3. **Canonical `CheckReport` & `ExecutionTrace` IR** (single data model rendered by 4 pure views in `p-driver/src/report/`):
   - **Views**: (a) Human text, (b) `--json` / streaming `--ndjson` with **`SIGTERM` and `--timeout` signal-safe final summary flush**, (c) Mermaid sequence diagram, (d) `--legacy-output` writing `PCheckerOutput/BugFinding/*_0_0.txt` + `*.trace.json` matching `Tst/CorrectLogs/bugs2/bug2_0_0.{txt,trace.json}`.
   - **Frozen `CheckReport` JSON v1 payload**:
     ```json
     {
       "schema_version": 1,
       "ok": false,
       "test_case": "tcMultipleClients",
       "mode": "bugfinding",
       "schedules_explored": 42,
       "bugs_found": 1,
       "lints": [],
       "bug": {
         "category": "unhandled_event",
         "message": "Machine Server(1) in state Wait received unhandled event eCancel",
         "failing_machine": "Server(1)",
         "state": "Wait",
         "event": "eCancel",
         "sender": "Client(2)",
         "span": { "file": "PSrc/Server.p", "line": 44, "col": 5, "end_line": 44, "end_col": 18 },
         "shrunk_steps": 6,
         "original_steps": 47,
         "shrunk_trace_summary": [ /* bounded <= 50 compact ExecutionTrace steps for LLM context */ ],
         "full_trace_path": "PCheckerOutput/BugFinding/tcMultipleClients_0_0.trace.json"
       },
       "coverage": {
         "statements_pct": 84.2,
         "branches_pct": 71.0,
         "uncovered_handlers": ["Server::Timeout::eAbort"],
         "uncovered_states": ["Server::Recovery"]
       },
       "scenarios": null
     }
     ```
   - **Bug Categories Enum (exact PeasyAI alignment)**: `"null_target" | "unhandled_event" | "assertion_failure" | "deadlock" | "liveness_violation" | "queue_overflow"`.
   - **Scenarios Object (Wave 3 Fest alignment, `eval/fest-scenario-coverage/README.md:69-83`)**: `{ "version": 1, "testCase": "...", "scenarios": [{ "name", "satisfied", "satisfyingSchedules", "distinctSatisfyingTimelines", "maxStatesVisited", "monitorStates" }] }`.

---

### 4.4 Contract 3 (Wave 2.0): `p-plean-emit` 3-Layer `Protocol.lean` & `p-backend-plean`

Grounded directly in `/home/antigravity/p-org/PLean/PLean/{Syntax/Module.lean, Syntax/Stmt.lean, Syntax/Verify.lean, Semantics/Handler.lean, Semantics/World.lean, Verify/Outcome.lean}`:

1. **3-Layer Read-Only Emission Contract (`p-plean-emit`, pure zero-I/O)**:
   - Emits `Protocol.lean` containing `import PLean`, `open PLean Std.WP`, `pmodule <M> ... end <M>`, and **NEVER emits `#gen_module <M>`** (mandatory unit test: `assert!(!lean_src.contains("#gen_module"))`). Re-running `p export --lean` touches **ONLY** `Protocol.lean` — never clobbering user-owned `Spec.lean`, `Lemmas.lean`, `Steps/*.lean`, or `Verify.lean`.
   - **Deterministic `receive` Emission Order**: Because `PLean/Commands/Obligations.lean:13,60,150` names `receive` obligations positionally (`<M>.<S>.recv<k>_<ev>`), `p-plean-emit` MUST emit machines, states, handlers, and `receive` statements in strictly deterministic source-span order (never hash-map iteration order!) to avoid shifting `<k>` in companion proofs.
2. **All 6 Mandatory Semantic Fidelity Lowerings**:
   1. **`choose(n)` bounds fix (`Handler.lean:109-112`, `Stmt.lean:135-138`)**: P `choose(n)` is `[0, n-1]` exclusive (`n <= 0` errors), whereas `PLean.chooseInt` is `[0, n]` inclusive (`n < 0` errors). Lower integer `choose(n)` to `PLean`'s valid surface `assert` macro (which `PLean/Syntax/Stmt.lean:135-138` macro-expands to 2-arg `PLean.H.passert (decide (n > 0)) 0`, matching `IMPLEMENTATION_PLAN.md:119`; never emit bare 1-arg `passert`):
      ```lean
      assert (n > 0)
      let x ← choose (n - 1)
      ```
   2. **Auto-synthesized `MachineRef` kind invariants**: Emit `is_<Machine> e.<field> s` invariants automatically from typed `p-ir` event payloads and machine fields (eliminating manual boilerplate like `DistributedLock.lean:90-91`'s `grant_to_node`).
   3. **PLean surface syntax**: `module`→`pmodule`, `axiom`→`paxiom`, `instance`→`pinstance`, `pure`→`function`, `init`/`init-condition`→`init-holds` (`PLean/Syntax/Verify.lean:6,11` accepts `init-holds` only), `new M(x)`→`pnew M, x`, `on e (x : T)` (drop `do`), `==` for handler container equality (`=` reserved for specs), `∈` for membership, `decide (...)` in `if` guards, `set[T]`→`PSet T`, `map[K,V]`→`PMap K V`, `seq[T]`→`List T`, `option[T]`→`Option T`.
   4. **Verification, `ghost` lowering & legacy `Tutorial/Advanced/` acceptance**: Because `PLean` has **no `ghost` keyword** and **no `init-condition` keyword**, emit `is_ghost: true` fields/events/sends as **standard `PLean` `var`/`event`/`send` declarations** (dropping the `.p` `ghost` keyword, while `p-vm` strips `is_ghost: true` completely); emit `while`/`foreach` `invariant`/`done_with`/`decreasing`/`new_sends`, `≺`, `received`, `stateOf`, and named `paxiom`; **accept** legacy `Tutorial/Advanced/` syntax (`init-condition`, `targets`, `is`, `prove default`) from `p-ir`, lowering `init-condition` → `init-holds`, retaining native parenthesized `(e targets m)` and **event-kind** `e is <Event>` (`PLean/Semantics/Msg.lean:112-121`, `Examples/LockServer.lean:103`), lowering **machine-kind** `m is <Machine>` → `is_<Machine> m s` (`Examples/LockServer.lean:103`) and **state-kind** `m is <State>` → `stateOf m s = some <Machine>.<State>_st` (`Examples/RingLeader.lean:17,100`, `PLean/Commands/GenModule.lean:333` `Coe <Machine> PLean.MachineRef` handles both `MachineRef` receivers like `e.proposer` in `4_Paxos` and typed `m : <Machine>` binders; explicit `m.ref` as in `Examples/MultiPaxos.lean:298` is valid only on typed `m : <Machine>`), and omitting or warning on redundant `prove default` (`PLean/Commands/PVerify.lean:785`).
   5. **Source-span markers**: Emit `-- @p-span <file>:<line>:<col>` comments before declarations, handlers, and invariants so `p-backend-plean` maps `#pverify` failures and z3 counterexamples back to `.p` `JsonDiagnostic` spans.
   6. **Explicit $\mathbb{Z}$ disclosure**: Always include `"assumptions": { "integer_semantics": "unbounded_Z", "transport": "fifo" }` in `p verify --json` output.
3. **`p-backend-plean` OS Orchestrator Contract**:
   - **Toolchain Selection**: Because `elan 4.5.0` has **no global default toolchain**, `p-backend-plean` MUST either run inside a workspace containing `lean-toolchain` (`leanprover/lean4:v4.36.0`) or invoke `elan run leanprover/lean4:v4.36.0 lake ...`.
   - **Solver `PATH` Pinning**: Always prepend `<PLean>/.lake/build/bin` **first** on `PATH` so `lean-crush` uses bundled `z3 4.15.4` and `cvc5 1.3.4`.
   - **Bounded Solver Resources & Generated Standalone `lakefile.lean`**: Pass env var **`PVERIFY_JOBS=<N>`** (default `1..2` under Profile A) to `lake build`, reserving **`-Dweak.pverify.jobs=<N>`** strictly for direct `lake env lean` invocations (or `lakefile.lean` `leanOptions`) since `lake build` rejects `-D`. Because `PLean/lakefile.lean:14,119-127` wires `get_config? tstack` only for `lean_lib Examples`, `p-backend-plean`'s generated standalone `lakefile.lean` MUST set ``leanOptions := #[⟨`pp.unicode.fun, true⟩, ⟨`experimental.intrinsic, true⟩]`` (required for `while`/`foreach`) AND wire `get_config? tstack` → `weakLeanArgs := #[s!"--tstack={kb}"]` (or pass `--tstack=262144` via `lake env lean`) to avoid parallel `exit 139` stack segfaults on large consensus proofs (`PLean/CLAUDE.md:45-47`).
   - **Verification Modes & Kernel Check**: `--auto` writes `AutoVerify.lean` (`import Protocol`, `#gen_module M`, `#pwf M`, `#pverify M`); companion mode builds user's `Verify.lean`. Both parse `.lake/pverify/<Mod>.txt` & `Outcome.lean` verdicts (`proved`, `manual`, `failed(counterexample|reconstructFailed|unknown|error)`, `crushSorry` counts) into unified `--json` and finish with **`lake env leanchecker <Module>`**.

---

### 4.5 Contract 4 (Wave 2.0): `p-vm` Register ISA, 16-Byte `Value`, Hashing, Codec, DPOR & `VmStepper` Hooks

```rust
// crates/p-vm/src/{lib.rs, value.rs, foreign.rs, meta.rs, runtime.rs} (FROZEN AT WAVE 2.0 / SEALED AT WAVE 2.3)

/// Compile-time + test-time size invariant (`wasm32`-safe):
/// Achieved via thin-boxed `Rc<ForeignBox>` and interned `StrId(u32)` — NO inline String/Vec.
#[cfg(target_pointer_width = "64")]
const _: () = assert!(std::mem::size_of::<Value>() == 16);
const _: () = assert!(std::mem::size_of::<Value>() <= 16);

/// Ergonomic Rule #2 user trait (`#[derive(Clone, Eq, PartialEq, Hash, Debug)]`) with blanket impl for dyn `ForeignType`:
pub trait PForeignValue: Clone + Eq + PartialEq + Hash + Debug + Send + Sync + 'static {
    fn encode_canonical(&self, out: &mut Vec<u8>);
    fn type_name(&self) -> &'static str;
}

pub trait ForeignType: Any + Debug + Send + Sync {
    fn as_any(&self) -> &dyn Any;
    fn clone_box(&self) -> Box<dyn ForeignType>;
    fn eq_dyn(&self, other: &dyn ForeignType) -> bool;
    fn hash_dyn(&self, state: &mut dyn Hasher);
    fn encode_canonical(&self, out: &mut Vec<u8>);
    fn type_name(&self) -> &'static str;
}
impl<T: PForeignValue> ForeignType for T {
    fn as_any(&self) -> &dyn Any { self }
    fn clone_box(&self) -> Box<dyn ForeignType> { Box::new(self.clone()) }
    fn eq_dyn(&self, other: &dyn ForeignType) -> bool {
        other.as_any().downcast_ref::<T>().is_some_and(|rhs| self == rhs)
    }
    fn hash_dyn(&self, mut state: &mut dyn Hasher) { self.hash(&mut state); }
    fn encode_canonical(&self, out: &mut Vec<u8>) { PForeignValue::encode_canonical(self, out); }
    fn type_name(&self) -> &'static str { PForeignValue::type_name(self) }
}

/// Emitted by every VM step for Wave 3 Receiver-FIFO Actor DPOR (zero Wave-3 VM rewrite!).
#[derive(Clone, Debug)]
pub struct TransitionMeta {
    pub actor: MachineInstanceId,
    pub kind: ActionKind,              // Deliver { sender, receiver, event } | Control | Choose { bound, chosen } | Create { child }
    pub sends: Vec<SendTarget>,
    pub reads_shared_spec: bool,
}

/// Frozen in `crates/p-vm/src/lib.rs` (Wave 2.0) so `W2B-4` (`p-checker`) runs parallel unit/strategy/shrinking/view
/// tests against deterministic mock steppers under Profile B, while `p-vm::Runtime` implements `VmStepper` for live runs.
pub trait VmStepper {
    fn enabled_actions(&self) -> Vec<StepAction>;
    fn step(&mut self, action: StepAction) -> Result<TransitionMeta, VmError>;
    fn state_hash_u128(&mut self) -> u128;
    fn encode_canonical(&self) -> Box<[u8]>;
    fn is_accepting_or_hot(&self) -> TemperatureSummary;
}
```

- **ISA & Containers**: Immutable `Arc<Code>` shared across `-j N` worker threads; 3-address register instructions (`Add(dst, lhs, rhs)`, `MapGet(dst, map, key)`, `Send(target, ev, payload)`, `Create(dst, mach, payload)`, `Goto`, `Raise`, `Choose(dst, bound)`, explicit `Stage` continuation frames); CoW containers with `<= 8` linear scan; `ghost` declarations/sends **100% stripped** during `p-ir -> Code` lowering; **zero hot-path logging** (`ExecutionTrace` is recorded exclusively during deterministic seed replay upon finding a bug).
- **$O(1)$ Incremental Per-Machine `u128` Hash & Canonical `Box<[u8]>` Codec**: Every machine/monitor slot caches its `u128` hash with a `dirty: bool` bit set on any local mutation or queue push/pop; `state_hash_u128()` recomputes only dirty slots and combines via order-independent/canonical mixer, continuously fuzz-checked against `hash_full(state)`. `encode_canonical() -> Box<[u8]>` produces a `Send`-safe deterministic byte snapshot verified by `decode(encode(s)) == s`.

---

## 5. Detailed 4-Wave Execution Playbook (Waves 1–4)

### 5.1 Wave 1 — Phase 1b: `p-project`, `p-sema` (+ `SemanticIndex`), `p-ir` & `p compile` *(Sprint 2)*

#### Wave 1.0 — Contract Freeze & Scaffold (Orchestrator + Integrator)
- [ ] Add `crates/p-ir` stub (and any Wave 1 test `dev-dependencies`) to root `Cargo.toml` + update `Cargo.lock` for `--locked` worker builds.
- [ ] Apply the surgical Wave 1.0 Integrator patch to `crates/p-syntax/src/parser.rs` splitting `E0010` (generic `syntax_error`), `E0011` (`missing_semicolon`), `E0012` (`unbalanced_braces`), and `E0013` (`var_declaration_order` emitted directly in `parse_stmt_inner` on `TokenKind::Var`), then freeze `p-syntax` for Waves 1.1–3.
- [ ] Commit Contract 1: `crates/p-project/src/fs.rs` (`ProjectFs`), extended `p-driver::Host` in `crates/p-driver/src/{lib,host}.rs` (with `Host`-routed stdout/stderr, removing `println!`), `crates/p-diag/src/codes.rs` + `Docs/p4-rust/ERROR_CODES.md`, pre-declared `pub mod` items in `crates/p-sema/src/lib.rs` + `p-sema` HIR IDs/`PType`/`SemanticIndex` skeleton, and `p-ir` public structs.
- [ ] Land the 4 `.agents/` upgrades (§7.2): `ERROR_CODES.md`, `.agents/skills/p4-oracle/SKILL.md`, `.agents/skills/p4-worktree/SKILL.md`, and the CI `cargo metadata` DAG guard test.
- [ ] Inspect `git show master:Tst/UnitTests/Core/TestCaseLoader.cs` & `TestCaseFactory.cs` and generate the cached **424-case legacy `.NET` golden verdict manifest** once (using `-pf <sorted *.p files> -pn <test_name> -o <scratch_dir>`, since all 424 `Tst/RegressionTests/` directories contain `0` `.pproj` files).
- [ ] Verify `cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace` green; tag `w1-freeze`.

#### Wave 1.1 & 1.2 — Parallel Agent Dispatch Table

| Agent ID | Role | Branch / Worktree | Exclusive Owned Paths | Frozen Inputs | Local Exit Gate |
|---|---|---|---|---|---|
| **`W1-A`** | Frontend (Project) | `p4-rust/w1-p-project` (`wt-w1-a`) | `crates/p-project/**` | `p-span`, `p-diag`, `ProjectFs` | `cargo test -p p-project`; parses all 22 `Tutorial/` + 3 `PortfolioTests/` + 2 `ObserveFixtures/` `.pproj`s (`<PFile>`, `<IncludeProject>` cycles, skips `._spec.p`, rejects `.cs`/`.java` unless `--ignore-foreign-files`, tolerates `<pobserve-package>`). |
| **`W1-B`** | Frontend (Sema Core) | `p4-rust/w1-sema-core` (`wt-w1-b`) | `crates/p-sema/src/{hir,ty,env,check,index}.rs`, `crates/p-sema/tests/multi_error_acceptance.rs` | `p-syntax`, Contract 1 HIR/`PType`/`SemanticIndex` | `cargo test -p p-sema`; un-ignores & passes **9/9** `MultiErrorAcceptanceTest` (strict + collecting); `SemanticIndex` hover/def/ref tests green. |
| **`W1-C`** | Frontend (Sema Passes 3–4) | `p4-rust/w1-sema-modverif` (`wt-w1-c`) | `crates/p-sema/src/{module_algebra,param,verif}.rs` | Contract 1 HIR/`PType`/`Env` | `cargo test -p p-sema` (module algebra, `param`/`twise` expansion matching `ExpectedParametricTests.txt`, verifiable-subset semantic errors `E0450–E0499` & `ghost` isolation, plus recording verifiable-subset `foreach` metadata in HIR/`VerifMeta` for `p-lint`'s exclusive `W0101` — no `W0101` emitted in `p-sema`). |
| **`W1-D`** | Harness & Compile Driver | `p4-rust/w1-compile-harness` (`wt-w1-d`) | `crates/p-driver/src/compile.rs`, `crates/p-driver/tests/regression_parity.rs` | `ProjectFs`, cached 424-case golden manifest, `CompileReport` v1 | Automated 424-case differential runner + 22-project `Tutorial/` compile test compiles & exercises CLI flags. |
| **`W1-E`** *(Wave 1.2, starts once `W1-B`/`W1-C` HIR merges)* | Frontend (Core IR) | `p4-rust/w1-p-ir` (`wt-w1-e`) | `crates/p-ir/**` | Merged `p-sema` HIR | `cargo test -p p-ir`: flattens all `SystemPlan`s, lifts anonymous handlers, optional machine-local `fun` inlining preserving `Span`s, `ghost` retained, `UnhashedMask` computed. |
| *(Optional Pre-Work)* `W2A-Prep` / `W2B-PyPrep` | PLean / PeasyAI *(zero Cargo overlap!)* | Read-only / `Src/PeasyAI` spike | Golden `Protocol.lean` templates (design doc) / `Src/PeasyAI` fixture tests | Frozen `CompileReport` v1 | Zero Rust workspace edits; accelerates Wave 2 start. |

#### Wave 1.2 — Topological Merge Order (Integrator `I1`)
1. `W1-A` (`p-project`) → full workspace gate
2. `W1-B` (`p-sema` Passes 1–2 + `SemanticIndex`) → full workspace gate
3. `W1-C` (`p-sema` Passes 3–4) → full workspace gate
4. `W1-E` (`p-ir`) → full workspace gate
5. `W1-D` (`p-driver::compile` + parity harness) + Integrator wires `p-driver/src/lib.rs` & `p-cli` `p compile` → fix remaining parity edge cases → full workspace gate.

#### Wave 1.3 — Hard Exit Gates (Independent Verifier `V1`)
- **424/424** `Tst/RegressionTests/` (`148 StaticError`, `138 DynamicError`, `138 Correct`) match `.NET` `master` accept/reject verdicts.
- **9/9** `crates/p-sema/tests/multi_error_acceptance.rs` pass both `--strict-errors` (`1`) and default collecting counts (`2..4`) with zero `#[ignore]`.
- **22/22** `Tutorial/` & `Tutorial/Advanced/` `.pproj` projects parse, type-check, and lower cleanly to `p-ir` (with `--ignore-foreign-files` on the 2 `.cs`/`.java` tutorials, and hard-failing without it).
- `SemanticIndex` lookup tests pass; PLean domain reviewer signs off on `p-ir::VerifMeta` (`ghost` retention, loop clauses, `Span` preservation).
- `cargo metadata` DAG guard + `wasm32-unknown-unknown` pure-crate check + `fmt`/`clippy`/`test` 100% green → Orchestrator updates `PHASE_STATUS.md`.

---

### 5.2 Wave 2 — Phase 2A [Priority #1: `PLean`] ∥ Phase 2B [Priority #2: `p-vm` + BugFinding + `PeasyAI`] *(Compresses Sprints 3 & 4)*

> **Priority Delivery Rule**: Track 2A (**Priority #1 — `PLean`**) and Track 2B (**Priority #2 — `p-vm` + BugFinding + `PeasyAI`**) execute in parallel after Wave 2.0 Freeze, **but Integrator `I2` merges, verifies, and ships Track 2A FIRST** (updating `PHASE_STATUS.md` for Phase 2A COMPLETE immediately upon `V2A` PASS) without waiting for Track 2B!

#### Wave 2.0 — Contract Freeze & Scaffold (Orchestrator + Integrator)
- [ ] Register 5 new crates in root `Cargo.toml` + `Cargo.lock`: `p-plean-emit`, `p-backend-plean`, `p-lint`, `p-vm` (pre-registering `proptest` under `[dev-dependencies]` in `crates/p-vm/Cargo.toml` for `--locked` builds), `p-checker`.
- [ ] Pre-declare all `pub mod` items in `crates/p-vm/src/lib.rs` (including frozen `VmStepper` trait), `crates/p-driver/src/{verify.rs, check.rs, report/{mod,text,json,mermaid,legacy}.rs}`, and `crates/p-checker/src/{lib.rs, report.rs, bugfinding/, quality/}`.
- [ ] Commit **Contracts 2, 3, and 4** (§4.3–§4.5), including frozen `CompileReport` + `CheckReport`/`ExecutionTrace` v1 JSON fixture files for `Src/PeasyAI/tests/fixtures/`.
- [ ] Verify green workspace CI; tag `w2-freeze`.

#### Wave 2.1 — Parallel Agent Dispatch Table (Track 2A ∥ Track 2B)

| Track & Agent | Role | Branch / Worktree | Exclusive Owned Paths | Frozen Inputs | Local Exit Gate |
|---|---|---|---|---|---|
| **Track 2A [P1]: `W2A-1`** | PLean Emitter | `p4-rust/w2a-plean-emit` (`wt-w2a-1`) | `crates/p-plean-emit/**` | Frozen `p-ir`, Contract 3 | `cargo test -p p-plean-emit`: emits valid `Protocol.lean` for all 10 `Tutorial/Advanced/` models; asserts **zero `#gen_module`**; tests `choose(n)`→`assert (n > 0); let x ← choose (n - 1)`, `is_ghost: true` lowered to standard `PLean` `var`/`event`/`send`, `init-condition`→`init-holds`, machine/state `is` lowering (`is_<Machine> m s` / `stateOf m s = some <Machine>.<State>_st`), auto `is_<Machine>`, deterministic `receive` ordering, `-- @p-span`. |
| **Track 2A [P1]: `W2A-2`** | PLean Backend | `p4-rust/w2a-backend-plean` (`wt-w2a-2`) | `crates/p-backend-plean/**` *(Wave 2A)*, `crates/p-driver/src/verify.rs` *(pure/zero-I/O only)* | Contract 3 (`Protocol.lean` + `-- @p-span`), `/home/antigravity/p-org/PLean` | `cargo test -p p-backend-plean`: `p export --lean` touches `Protocol.lean` only; `--auto` generates `AutoVerify.lean` + standalone `lakefile.lean` (with `experimental.intrinsic := true` & `get_config? tstack` → `weakLeanArgs`), pins `lean-toolchain` + `.lake/build/bin` on `PATH`, runs bounded `PVERIFY_JOBS=1..2 lake build` + `lake env leanchecker`, parses `.lake/pverify/<Mod>.txt` into unified `--json` with $\mathbb{Z}$ disclosure. |
| **Track 2B [P2]: `W2B-1`** | VM Compiler & Value | `p4-rust/w2b-vm-compile` (`wt-w2b-1`) | `crates/p-vm/src/{code,value,compile,foreign}.rs` | Frozen `p-ir`, Contract 4 | `cargo test -p p-vm --lib`: `size_of::<Value>() == 16` (64-bit) / `<= 16` (`wasm32`), 3-addr `Arc<Code>` lowering, `ghost` stripped, CoW `<=8`, `ForeignType`/`PForeignValue`/`ForeignRegistry` traits. |
| **Track 2B [P2]: `W2B-2`** | VM Runtime, Hash & Codec | `p4-rust/w2b-vm-runtime` (`wt-w2b-2`) | `crates/p-vm/src/{runtime,hash,codec,replay,meta}.rs` | Contract 4 (`Code`, `Value`, `TransitionMeta`, `VmStepper`; merged `W2B-1` under Profile A) | `cargo test -p p-vm`: receiver-FIFO `Runtime` (`impl VmStepper`) + `Stage` frames, zero hot-path logging, replay-only `ExecutionTrace`, `hash_incremental == hash_full` & `decode(encode(s)) == s` property tests, `TransitionMeta` populated — tested against frozen `Code`/`Value` constructors (Profile B) or merged `W2B-1` (Profile A). |
| **Track 2B [P2]: `W2B-3`** | Static Linter | `p4-rust/w2b-p-lint` (`wt-w2b-3`) | `crates/p-lint/**` | `p-syntax`, frozen `p-ir`, `W0100`/`L0100` codes | `cargo test -p p-lint`: blocking model-quality rules (dead states, trivially cold `scenario` starts, unreachable handlers, uninitialized refs) + **exclusive `W0101`** (consuming `p-ir::VerifMeta`). *(0 dep on `p-vm`!)* |
| **Track 2B [P2]: `W2B-4`** | BugFinding & Report Views | `p4-rust/w2b-checker-bf` (`wt-w2b-4`) | `crates/p-checker/src/{report.rs, bugfinding/**, quality/**}`, `crates/p-driver/src/{check.rs, report/**}` | Contract 2 (`CheckReport` v1), Contract 4 (`VmStepper`; live merged `p-vm` under Profile A Batch 4) | `cargo test -p p-checker`: `Random`/`PCT`/`FairPCT`/`POS`/`Probabilistic`/`Replay`, `-j N`, fair temperature liveness, deadlock, statement/branch/handler coverage gaps, post-bug trace shrinking, text/`--json`/NDJSON (`SIGTERM`-safe)/Mermaid/`--legacy-output` views — tested against frozen `VmStepper` + deterministic mock stepper fixtures in parallel under Profile B (or live merged `p-vm` in Profile A Batch 4), with full live-`p-vm` BugFinding verified at Wave 2.2 Step 5 & Gate `V2B`. |
| **Track 2B [P2]: `W2B-5`** | PeasyAI Python *(zero Cargo lock!)* | `p4-rust/w2b-peasyai` (`wt-w2b-5`) | `Src/PeasyAI/**` | Contract 2 frozen JSON fixtures | In `Src/PeasyAI/`: drops `.NET` gate (`environment.py:83`), retires `_find_dotnet()` / `DOTNET_SEARCH_PATHS` (critical because `/usr/bin/dotnet` exists on this devbox) and removes/deprioritizes `~/.dotnet/tools/p` in `P_SEARCH_PATHS` so `EnvironmentDetector.detect()` (`environment.py:43,62`) reports `is_valid == True` and `dotnet_path is None`; retires `error_parser.py` + `checker_error_parser.py` (41.2 KB); wires `p compile --json` & `p check --json` into 20 MCP tools; `make deps-check && make test-unit && make test-contracts` green. |

#### Wave 2.2 — Staged Priority Merge Order (Integrator `I2`)
Every single branch merge below is followed immediately by a green full-workspace gate (`cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`), strictly upholding §3.1:
- **Stage 2A Merge (Ships Priority #1 FIRST)**:
  1. `W2A-1` (`p-plean-emit`) → full workspace gate
  2. `W2A-2` (`p-backend-plean`) + wire `p export --lean` & `p verify` in `p-cli` → full workspace gate → hand immediately to **Verifier `V2A`**.
- **Stage 2B Merge (Ships Priority #2)**:
  3. `W2B-3` (`p-lint`) → full workspace gate
  4a. `W2B-1` (`p-vm` compiler/value) → full workspace gate
  4b. `W2B-2` (`p-vm` runtime/hash/codec) → full workspace gate (**`p-vm` API freezes here**)
  5. `W2B-4` (`p-checker` BugFinding/shrinking/coverage + `p-driver` views; run live-`p-vm` BugFinding integration suite) + wire `p check` in `p-cli` → full workspace gate
  6. `W2B-5` (`Src/PeasyAI`) → end-to-end Rust `p` binary integration test → hand to **Verifier `V2B`**.

#### Wave 2.3 — Hard Exit Gates (Independent Verifiers `V2A` & `V2B`)
- **Gate 2A (`V2A` — Priority #1 `PLean`)**:
  - `p verify --auto` passes `#pverify` **and** `lake env leanchecker` on `DistributedLock`, `TwoPhaseCommit`, `ShardedKV`, and `LockServer` (`Tutorial/Advanced/`).
  - 3-layer companion proof workflow verified on `Paxos` (re-running `p export --lean` preserves `Spec.lean`/`Steps/*.lean`/`Verify.lean` byte-for-byte; `Protocol.lean` contains zero `#gen_module`).
  - `p-plean-emit` compiles to `wasm32-unknown-unknown` cleanly.
- **Gate 2B (`V2B` — Priority #2 `p-vm` + BugFinding + `PeasyAI`)**:
  - **100%** BugFinding parity on all **276** `Tst/RegressionTests/` (`138 DynamicError` + `138 Correct`, incl. `Feature5ModuleSystem` & `Liveness`), `Tst/CorrectLogs/bugs2/` (`--legacy-output` format check), and `Tutorial/` at **≥20× wall-clock speedup** over `/home/antigravity/.dotnet/tools/p check`.
  - CI deterministic instruction-count perf benchmark green on `Tutorial/6_Raft` and `Tutorial/1_ClientServer`.
  - `size_of::<Value>() == 16` (64-bit) / `<= 16` (`wasm32`), `hash_incremental(s) == hash_full(s)`, and `decode(encode(s)) == s` fuzz/proptests pass.
  - **100%** `Src/PeasyAI` offline tests (`make deps-check`, `make test-unit`, `make test-contracts`) + live Rust `p` E2E test over all **20 MCP tools** pass with **`dotnet` completely stripped from `PATH`** and `EnvironmentDetector.detect()` returning `is_valid == True` and `dotnet_path is None` even where `/usr/bin/dotnet` exists.

---

### 5.3 Wave 3 — Phase 3: Unified `PEx`, Actor DPOR, Fest, JSONL `PObserve` & Conformance *(Sprint 5)*

#### Wave 3.0 — Contract Freeze & Scaffold (Orchestrator + Integrator)
- [ ] Register 3 new crates in root `Cargo.toml` + `Cargo.lock`: `p-observe-core`, `p-observe-io`, `p-emit`; and pre-register `p-vm` under `[dev-dependencies]` in `crates/p-backend-plean/Cargo.toml` (updating `Cargo.lock`) for `--locked` `vm_conformance` tests.
- [ ] Pre-declare all `pub mod` items in `crates/p-checker/src/{lib.rs, explicit/mod.rs, fest/mod.rs}` and freeze traits: `StateStore`, `Reduction`, `TimelineRepr`, `FeedbackObserver`, and JSONL `EventRecord` wire schema.
- [ ] Restore legacy test specifications via read-only `git show master:...`:
  - `master:Tst/UnitTests/` Fest specs (`ScenarioCoverageTest`, `FeedbackGuidedStrategyTest`)
  - `master:Src/PObserve/PObserveRegressionTesting/src/main/java/pobserve/testing/parsers/TestCase{2..7}Parser.java` (as test-only Rust parser reference specs for `Tst/ObserveFixtures/`).
- [ ] Verify green workspace CI; tag `w3-freeze`.

#### Wave 3.1 — Parallel Agent Dispatch Table (4 Independent Vertical Tracks, 5 Workers)

| Agent ID | Role | Branch / Worktree | Exclusive Owned Paths | Frozen Inputs | Local Exit Gate |
|---|---|---|---|---|---|
| **`W3-A1`** | Explicit Engine & Liveness | `p4-rust/w3-pex-engine` (`wt-w3-a1`) | `crates/p-checker/src/explicit/{engine,store,dfs,bfs,emerson_lei,auto,mutation}.rs` | Frozen `p-vm` (`u128` hash, `Box<[u8]>`), `StateStore` | `DFS`/`RandomDFS`, bounded IDDFS, capped safety-only `--bfs`, 128-bit lock-sharded `Split` store + `--exact-state` (memory ceiling + explicit `Unhashed` report), `Prefix::clone_from`, **Emerson-Lei SCC fair-cycle liveness**, `Auto` hybrid handoff, mutation testing, `expect-bug`. |
| **`W3-A2`** | Actor DPOR & Reductions | `p4-rust/w3-dpor-sym` (`wt-w3-a2`) | `crates/p-checker/src/explicit/{dpor,symmetry,unhashed}.rs` | Frozen `p-vm::TransitionMeta`, `p-ir::UnhashedMask`, `Reduction` (merged `W3-A1` under Profile A) | **Receiver-FIFO Actor DPOR** (Source Sets / Wakeup Trees), `choose(n)` value-class symmetry, `Unhashed` dead-field projection; unit/property soundness tests on the frozen `Reduction` trait + synthetic state-graph fixtures pass locally (Profile B) or against merged `W3-A1` (Profile A), with full `PEx` engine + Reduction Soundness Oracle verified in Wave 3.2 / Gate `V3`. |
| **`W3-B`** | Fest Feedback & Scenarios | `p4-rust/w3-fest` (`wt-w3-b`) | `crates/p-checker/src/fest/**` | `p-checker` BugFinding + `TimelineRepr`/`FeedbackObserver`, `eval/fest-scenario-coverage/` | All 4 timelines (`Pairwise`, `KGram`, `Causal`, `Hybrid`), MinHash novelty corpus, `ScenarioComplianceObserver`, `ScenarioSteering` (`--sch-feedbackpct`), `p merge-scenario-coverage`, exact `*_scenario_coverage.json` v1 schema (`eval/fest-scenario-coverage/README.md:69-83`). |
| **`W3-C`** | PObserve Stack | `p4-rust/w3-pobserve` (`wt-w3-c`) | `crates/p-observe-core/**`, `crates/p-observe-io/**`, `crates/p-emit/**`, `crates/p-driver/src/observe.rs` *(pure/zero-I/O only)* | Frozen `p-vm` (spec monitor subset), `EventRecord` | Pure deterministic monitor VM runner, k-way merge/windowed sequencer (handles `*_unsorted.txt`), key-partitioned parallel streams, JSONL/OTel CLI + `--stdin` + optional TCP socket, thin `serde`-only `p-emit`; test-only Rust `TestCase2..7Parser` passes **279/279** `Tst/ObserveFixtures/` (`happy-logs`, `error-logs`, `error-messages`). |
| **`W3-D`** | `p-vm` ↔ `PLean.step` Conformance | `p4-rust/w3-conformance` (`wt-w3-d`) | `crates/p-backend-plean/tests/vm_conformance.rs` *(+ Lean step runner script; exclusive Wave 3 scope)* | Frozen `p-vm` (via Wave 3.0 `[dev-dependencies]`), `p-plean-emit`, `PLean/Semantics/World.lean` (`NetSem.fifo`) | Step-by-step execution equivalence between Rust `p-vm` and compiled `PLean.step` (`.fifo`) over shared verifiable-subset protocols (explicitly testing `choose(n)`, handler outcomes, queue FIFO order, and error states). |

#### Wave 3.2 — Topological Merge Order (Integrator `I3`)
1. `W3-A1` (`explicit` engine) → full workspace gate
2. `W3-B` (`fest`, independent of `W3-A2`) + wire `p merge-scenario-coverage` & `--sch-feedbackpct` → full workspace gate
3. `W3-A2` (`dpor`/`symmetry`/`unhashed`, integrated with `PEx` engine) → full workspace gate
4. `W3-C` (`p-observe-core`, `p-observe-io`, `p-emit`) + wire `p observe` → full workspace gate
5. `W3-D` (`p-vm` ↔ `PLean.step` conformance) + update `.github/workflows/rust-ci.yml` → full workspace gate.

#### Wave 3.3 — Hard Exit Gates (Independent Verifier `V3` — Soundness Gate)
- **Mandatory Reduction Soundness Oracle**: `exhaustive(no_reductions) == exhaustive(dpor + symmetry + unhashed)` on synthetic concurrency tests + `Tst/RegressionTests/Liveness` (21 dirs) + `Tst/PortfolioTests/` (10 distributed protocol families).
- `hash_incremental(s) == hash_full(s)` and `decode(encode(s)) == s` fuzz tests pass under `PEx` exploration.
- `eval/fest-scenario-coverage/` passes on `ClientServer`, `TwoPhaseCommit`, and `Paxos` with exact v1 JSON schema + `p merge-scenario-coverage` idempotency.
- **279/279** `Tst/ObserveFixtures/` pass (`test_case_{2..7}`, sorted & unsorted logs).
- `p-vm` ↔ `PLean.step` differential conformance suite passes in CI.
- `p-checker` & `p-observe-core` compile cleanly to `wasm32-unknown-unknown` → Orchestrator updates `PHASE_STATUS.md`.

---

### 5.4 Wave 4 — Phase 4 [Priority #3]: `p-lsp`, `p fmt`, Rust Foreign SDK & Research *(Sprint 6)*

> **DAG-Independence vs. Priority Policy**: `p fmt` depends **only** on Phase 1a (`p-syntax::TriviaMap`), and `p-lsp` depends **only** on Phase 1b (`p-project`, `p-sema::SemanticIndex`) + `p-lint`. Under Profile B (or during Wave 3 idle cycles after Wave 2A & 2B close), `W4-A`/`W4-B` may begin prototyping early on isolated branches, **but Wave 4 merges and reviews are strictly policy-gated behind Priority #1 (`PLean`) and Priority #2 (`PeasyAI`)**.

#### Wave 4.0 — Contract Freeze & Scaffold (Orchestrator + Integrator)
- [ ] Register `crates/p-lsp` (and optional `crates/p-foreign-abi` + any Wave 4 `dev-dependencies`) in root `Cargo.toml` + `Cargo.lock`.
- [ ] Pre-scaffold module declarations and dispatch hooks in Integrator-owned roots: `pub mod fmt;` in `crates/p-syntax/src/lib.rs` (if in-crate), `pub mod transport_bag;` in `crates/p-vm/src/lib.rs`, `pub mod scalarset;` in `crates/p-checker/src/explicit/mod.rs`, plus `TransportMode` / `ScalarsetReduction` dispatch hooks so `W4-B` and `W4-D` never edit Integrator-owned root files or frozen `runtime.rs`/`engine.rs`.
- [ ] Freeze LSP capability contract, `p fmt` canonical style spec (`max_width = 100`), and `--allow-foreign` XDG cache / `[workspace]` isolation security spec.
- [ ] Verify green workspace CI; tag `w4-freeze`.

#### Wave 4.1 — Parallel Agent Dispatch Table (4 Zero-Overlap Workers)

| Agent ID | Role | Branch / Worktree | Exclusive Owned Paths | Frozen Inputs | Local Exit Gate |
|---|---|---|---|---|---|
| **`W4-A`** | LSP Specialist [P3] | `p4-rust/w4-p-lsp` (`wt-w4-a`) | `crates/p-lsp/**` | `p-driver`, `p-project`, `p-syntax::TriviaMap`, `p-sema::SemanticIndex`, `p-lint` | `tower-lsp` JSON-RPC integration tests pass: live multi-error diagnostics, `p-lint` quick-fixes, hover types, go-to-def, find-refs, rename — **zero edits to `p-sema`**. |
| **`W4-B`** | Formatter Specialist [P3] | `p4-rust/w4-p-fmt` (`wt-w4-b`) | `crates/p-syntax/src/fmt.rs` *(or `crates/p-fmt/**`)* | `p-syntax::{Ast, TriviaMap}`, Wave 4.0 `pub mod fmt;` scaffold | Idempotency (`fmt(fmt(x)) == fmt(x)`), lossless comment preservation, and AST equivalence across all **436 + 83** `.p` files. |
| **`W4-C`** | Foreign SDK & CLI Runner | `p4-rust/w4-foreign-sdk` (`wt-w4-c`) | `crates/p-foreign-abi/**`, Rust foreign examples/ports for `Tutorial/PriorityQueue` & `Tutorial/2_TwoPhaseCommit` | `p-vm::{ForeignType, PForeignValue, ForeignRegistry}` | Library SDK `cargo test` embedding green; CLI `.rs` runner uses isolated XDG cache + explicit `[workspace]` header; **default-deny test** proves foreign `.rs` execution is rejected unless `--allow-foreign` is explicitly passed. |
| **`W4-D`** | Research Extensions | `p4-rust/w4-research` (`wt-w4-d`) | `crates/p-vm/src/transport_bag.rs`, `crates/p-checker/src/explicit/scalarset.rs` | Frozen `p-vm` & `p-checker` + Wave 4.0 `TransportMode`/`ScalarsetReduction` hooks | Opt-in safety-only `UnorderedBag` transport (disables receiver-FIFO POR, aligns with `PLean .bag`) + opt-in scalarset-gated machine-ID symmetry validated against Reduction Soundness Oracle. |

#### Wave 4.2 & 4.3 — Merge Order & Hard Exit Gates (Integrator `I4` + Verifier `V4`)
- Merge sequentially: `W4-B` (`p fmt`) → `W4-A` (`p-lsp`) → `W4-C` (Foreign SDK + `--allow-foreign`) → `W4-D` (research extensions), wiring `p fmt` and `p lsp` in `p-cli`.
- **Gate 4 (`V4`)**: LSP suite green; `p fmt` idempotency + AST equivalence on **519/519** `.p` files (`436 + 83`); `PriorityQueue` & `2_TwoPhaseCommit` Rust foreign ports green + `--allow-foreign` security gate verified; `UnorderedBag` ↔ `PLean .bag` soundness verified; full CI (`fmt`, `clippy -D warnings`, `test --workspace`, `wasm32`, DAG guard, clean-room IP check) green → Orchestrator closes P 4.0 release in `PHASE_STATUS.md`.

---

## 6. Workspace Isolation, Hardware Concurrency Profiles & Toolchain Hygiene

### 6.1 Git Worktree + Pre-Wave Scaffold Commit Protocol

To completely eliminate working-tree collisions and `target/debug/.cargo-lock` deadlocks:

1. **Primary Checkout Owned Exclusively by Integrator**: `/home/antigravity/p-org/P` stays checked out on `p4-rust` and retains the warm `target/` cache (`~302–331 MB` baseline depending on active `clippy`/`test` profiles) exclusively for Wave `X.0` freezes and Wave `X.2` sequential merges.
2. **Isolated Worker Worktrees & Target Dirs**:
   - Store all worker worktrees and isolated Cargo target dirs under `<appDataDir>/scratch/teamwork_tmp/` (e.g., `/home/antigravity/.gemini/jetski/scratch/teamwork_tmp/` — **NEVER under `/tmp` and NEVER inside `.agents/teamwork/`**).
   - Creation pattern (run by Orchestrator/Integrator after tagging `w<X>-freeze`):
     ```bash
     SCRATCH="/home/antigravity/.gemini/jetski/scratch/teamwork_tmp"
     git -C /home/antigravity/p-org/P worktree add -b p4-rust/w1-p-project "$SCRATCH/wt-w1-a" w1-freeze
     ```
   - Every worker executes Rust commands strictly scoped to its crate with its isolated `CARGO_TARGET_DIR`:
     ```bash
     CARGO_TARGET_DIR="$SCRATCH/target-w1-a" CARGO_BUILD_JOBS=1 \
       cargo test -p p-project
     ```
   - Cleanup immediately after Integrator merges the branch:
     ```bash
     git -C /home/antigravity/p-org/P worktree remove "$SCRATCH/wt-w1-a"
     git -C /home/antigravity/p-org/P branch -d p4-rust/w1-p-project
     rm -rf "$SCRATCH/target-w1-a"
     ```
3. **Pre-Wave Scaffold Commit Eliminates `Cargo.lock` Conflicts**: Because all new crates and workspace dependencies are committed in Wave `X.0`, workers run offline/locked builds (`cargo test --locked -p <crate>`) and never touch root `Cargo.toml` or `Cargo.lock`.

### 6.2 Two Explicit Hardware Concurrency Profiles

Logical DAG fan-out (4–7 parallel tasks) must be mapped cleanly onto physical host capacity:

| Parameter | **Profile A — Current Devbox** *(Verified Live)* | **Profile B — Scaled Cloud / Multi-Core Host** |
|---|---|---|
| **Hardware & Tooling** | **2 vCPUs** (`nproc = 2`), **7.8 GiB RAM** (`7.2 GiB` avail + `8 GiB` swap), **79 GiB** free disk; **`sccache`/`mold`/`lld`/`cargo-nextest` ABSENT**; baseline `target/` = `~302–331 MB` (depending on active `clippy`/`test` profiles). | **8–16+ vCPUs**, **>= 32 GiB RAM**, `sccache` + `mold` (or `lld`) + `cargo-nextest` installed. |
| **Max Active Rust Compilers** | **`<= 2` concurrent Rust workers**, each with `CARGO_BUILD_JOBS=1`, isolated `CARGO_TARGET_DIR`, and crate-scoped `cargo test -p <owned-crate>` (prevents 2-core thrashing & OOM/swap spikes). | **4–7 concurrent Rust workers** (full logical wave fan-out), `CARGO_BUILD_JOBS=2..4`, shared `RUSTC_WRAPPER=sccache`. |
| **Heterogeneous Non-Cargo Pairing** | **+1 non-Cargo worker** (either `PLean` `lake build` with `PVERIFY_JOBS=1..2` **OR** `Src/PeasyAI` `pytest`, **never both simultaneously**) runs concurrently with `<= 1..2` Rust workers for high utilization without Cargo lock contention. | `PLean` (`PVERIFY_JOBS=4`) and `PeasyAI` (`pytest -n auto`) run fully in parallel with all Rust workers. |
| **Full-Workspace Gate Owner** | **Integrator only** on primary `/home/antigravity/p-org/P/target/` (warm cache) while workers pause heavy compiles. | **Integrator** on primary `target/` (accelerated by `sccache`). |

#### Profile A (2-vCPU Devbox) Exact Per-Wave Batch Schedule (with Inter-Batch Merges)

Every Profile A batch strictly enforces **`rust <= 2`**, **`lake <= 1`**, and **`non_cargo <= 1`**, with an **explicit sequential single-branch Integrator merge** between dependent batches so every batch branches off freshly merged `p4-rust` prerequisites (and every single merge runs a green workspace gate per §3.1):

| Wave | Batch 1 → Inter-Batch Merge | Batch 2 → Inter-Batch Merge | Batch 3 → Inter-Batch Merge | Batch 4 & Final Gate |
|---|---|---|---|---|
| **Wave 1** | `W1-A` (`p-project`, Rust) + `W1-B` (`p-sema` P1–2, Rust) → **`I1` merge (`W1-A`, then `W1-B`)** | `W1-C` (`p-sema` P3–4, Rust) + `W1-D` (compile harness, Rust) → **`I1` merge (`W1-C`; `p-sema` HIR complete)** | `W1-E` (`p-ir`, Rust, off merged `p-sema`) + *opt. `W2A-Prep`* → **`I1` merge (`W1-E`, then `W1-D` + `p-cli`)** | `V1` Gate |
| **Wave 2** | **`W2A-1` (`p-plean-emit`, Rust) + `W2A-2` (`p-backend-plean`, Rust + Lean `PVERIFY_JOBS=1..2`)** → **`I2` Stage 2A merge (`W2A-1`, then `W2A-2`) + `V2A` Priority #1 Ship!** | `W2B-1` (`p-vm` compiler/value, Rust) + `W2B-3` (`p-lint`, Rust) + `W2B-5` (`Src/PeasyAI`, Python `pytest`) → **`I2` merge (`W2B-3`, then `W2B-1`)** | `W2B-2` (`p-vm` runtime/hash/codec, Rust, off merged `W2B-1`) → **`I2` merge (`W2B-2`; `p-vm` freezes)** | `W2B-4` (`p-checker` BugFinding + views, Rust, off live merged `p-vm` + `p-lint`) → **`I2` merge (`W2B-4` + `p-cli`, then `W2B-5` live-`p` E2E)** → `V2B` Gate |
| **Wave 3** | `W3-A1` (`explicit` engine, Rust) + `W3-B` (`fest`, Rust) → **`I3` merge (`W3-A1`, then `W3-B`)** | `W3-A2` (`dpor`/`sym`/`unhashed`, Rust, off merged `W3-A1`) + `W3-C` (`p-observe-*`/`p-emit`, Rust) → **`I3` merge (`W3-A2`, then `W3-C`)** | `W3-D` (`p-vm` ↔ `PLean.step`, Rust + Lean `PVERIFY_JOBS=1`) → **`I3` final merge (`W3-D` + CI)** | `V3` Soundness Gate |
| **Wave 4** | `W4-A` (`p-lsp`, Rust) + `W4-B` (`p fmt`, Rust) → **`I4` merge (`W4-B`, then `W4-A`)** | `W4-C` (Foreign SDK + `--allow-foreign`, Rust) + `W4-D` (Research, Rust) → **`I4` merge (`W4-C`, then `W4-D`)** | — | `V4` Final Gate |

*(Optional environment upgrade for Profile A: adding `sccache` and `mold` to `/home/antigravity/env-setup.sh` shrinks per-worktree cold compile time and disk overhead dramatically without changing any ownership rules.)*

### 6.3 Non-Rust Toolchain Isolation & Operational Hygiene

1. **Legacy `.NET` P Oracle (`/home/antigravity/.dotnet/tools/p`)**:
   - **NEVER run `.NET` `p compile` without `-o <scratch_dir>`** — by default it writes `PGenerated/` directly into `Tst/` or `Tutorial/`, dirtying the git tree and causing races between agents.
   - Generate a **single deterministic 424-case golden verdict JSON manifest** once during Wave 1.0 (recording `{ test_dir, files, expected_ok, exit_code, category }` by cross-referencing `master:Tst/UnitTests/Core/TestCaseLoader.cs` & `master:Tst/UnitTests/Core/TestCaseFactory.cs:35,77`). Because all 424 `Tst/RegressionTests/` directories contain **`0` `.pproj` files**, invoke `/home/antigravity/.dotnet/tools/p compile -pf <sorted *.p files> -pn <test_name> -o <scratch_dir>` and commit/cache the manifest so workers and GitHub Actions CI run all 424 parity tests in <2 seconds with zero `.NET` invocations per PR.
2. **`PLean` / `Lake` (`/home/antigravity/p-org/PLean`, Lean `4.36.0`)**:
   - **Never run two `lake build` processes concurrently** inside `/home/antigravity/p-org/PLean` (Lake shares `.lake/build` and `.lake/pverify` proof caches). Serialize `lake` invocations through the active PLean worker or Verifier.
   - **Always prepend `<PLean>/.lake/build/bin` first on `PATH`** so `lean-crush` invokes the pinned `z3 4.15.4` and `cvc5 1.3.4` binaries.
   - **Explicit `lean-toolchain` handling**: Because `elan 4.5.0` has no global default toolchain, invoking `lean`/`lake` outside `/home/antigravity/p-org/PLean` exits `1` (`error: no default toolchain configured`). Always write `lean-toolchain` (`leanprover/lean4:v4.36.0`) into generated verification projects or invoke `elan run leanprover/lean4:v4.36.0 lake ...`.
   - **Memory, stack & standalone `lakefile.lean` safety**: Set env var **`PVERIFY_JOBS=1` or `2`** for `lake build` on Profile A (never pass `-Dweak.pverify.jobs=<N>` to `lake build` — Lake rejects `-D` with `error: unknown short option '-D'`; reserve `-Dweak.pverify.jobs=<N>` strictly for direct `lake env lean` or `lakefile.lean` `leanOptions`). Because `PLean/lakefile.lean:14,119-127` wires `get_config? tstack` only for `lean_lib Examples`, `p-backend-plean`'s generated standalone `lakefile.lean` MUST set ``leanOptions := #[⟨`pp.unicode.fun, true⟩, ⟨`experimental.intrinsic, true⟩]`` (required for `while`/`foreach` loops) AND wire `get_config? tstack` → `weakLeanArgs := #[s!"--tstack={kb}"]` (or pass `--tstack=262144` via `lake env lean`) to prevent parallel `exit 139` segfaults on large consensus models like `Paxos`/`Raft` (`PLean/CLAUDE.md:45-47`).
3. **`PeasyAI` (`/home/antigravity/p-org/P/Src/PeasyAI`, Python `3.12.16`)**:
   - **Offline deterministic CI gates** (zero API keys required, run on every Wave 2B PR):
     - `make deps-check` (`python3 scripts/check_dependencies.py`)
     - `make test-unit` (`PYTHONPATH=src python3 -m pytest tests/ -v --ignore=tests/pipeline`)
     - `make test-contracts` (`bash scripts/run_contract_tests.sh`)
     - **Mandatory Zero-`.NET` Integration Gate**: Retire `_find_dotnet()` / `DOTNET_SEARCH_PATHS` (critical because `/usr/bin/dotnet` exists on this devbox!) and remove/deprioritize `~/.dotnet/tools/p` in `P_SEARCH_PATHS` (`Src/PeasyAI/src/core/compilation/environment.py:43-85,115-134`); construct a sanitized `PATH` containing the compiled Rust `p` binary and excluding `~/.dotnet/tools` and `dotnet`, assert **`EnvironmentDetector.detect()`** (`environment.py:43,62`) reports `is_valid == True` and `dotnet_path is None` (even on hosts where `/usr/bin/dotnet` is installed), and execute end-to-end compile/check/fix MCP tool calls.
   - **API-keyed LLM evaluation harnesses** (`scripts/regression_test.py` vs. `tests/regression_baseline.json` and `scripts/evaluate_peasyai.py`): Require live LLM credentials (`ANTHROPIC_API_KEY`/`OPENAI_API_KEY`/Bedrock) and are strictly separated as post-merge/release quality evaluations, never blocking deterministic offline CI.

---

## 7. Verification Oracles, Soundness Guardrails & `.agents/` Infrastructure Upgrades

### 7.1 Complete Verification Oracle & CI Guardrail Matrix

| Corpus / Guardrail | Verified Size / Scope | Exact Verification Command / Mechanism | Wave & Owner |
|---|---|---|---|
| **`Tst/RegressionTests/` (Compile)** | **424 dirs / 436 `.p`** (`148 StaticError`, `138 DynamicError`, `138 Correct`; 7 multi-file dirs; 2 `ExpectedParametricTests.txt`) | `cargo test -p p-driver --test regression_parity` against cached 424-case `.NET` golden verdict manifest (`424/424`) | W1 (`V1`) |
| **`MultiErrorAcceptanceTest`** | **9 pinned `.p` fixtures** (`crates/p-sema/tests/multi_error_acceptance.rs`) | `cargo test -p p-sema --test multi_error_acceptance` (0 `#[ignore]`; exact strict `1` & collecting `2..4` counts) | W1 (`V1`) |
| **`Tutorial/` Projects** | **22 `.pproj` / 83 valid `.p`** (+1 `._spec.p` skipped; 2 `<IncludeProject>`; 2 `.cs`/`.java` foreign) | `p compile` across all 22 `.pproj`s (with/without `--ignore-foreign-files`) + `p-ir` lowering | W1 (`V1`), W2B (`V2B`) |
| **`Tutorial/Advanced/` (`PLean`)** | **10 `PVerifier` `.pproj`s** (`DistributedLock`, `TwoPhaseCommit`, `ShardedKV`, `LockServer`, `Paxos`, etc.) | `PATH="$PLEAN/.lake/build/bin:$PATH"` `p verify --auto` (`#pverify` + `lake env leanchecker`) on 4 inductive models; 3-layer companion non-clobber check on `Paxos` | W2A (`V2A`) |
| **`Tst/CorrectLogs/bugs2/`** | **3 golden files** (`bug2_0_0.{trace.json,txt}`, `bug2.coverage.txt`) | `p check --legacy-output` schema & trace-event parity check | W2B (`V2B`) |
| **`Src/PeasyAI` MCP & Zero-`.NET`** | **20 `@mcp.tool`s**, 9 unit test modules + contract suite, 41.2 KB scrapers retired | `make deps-check && make test-unit && make test-contracts` + stripped-`PATH` (no `dotnet`) Rust `p` E2E test | W2B (`V2B`) |
| **`Tst/RegressionTests/` (BugFinding)** | **276 dirs** (`138 DynamicError` + `138 Correct`, incl. `Feature5ModuleSystem` & 21 `Liveness`) | `cargo test -p p-checker --test regression_bugfinding` + ≥20× wall-clock speedup vs `.NET` `p check` | W2B (`V2B`) |
| **`Tst/PortfolioTests/`** | **10 protocol families** (`56 files`, `28 .p`, `3 .pproj`: `2PC`, `Paxos`, `BenOr`, `ChangRob`, `DAO`, `German`, `HClock`, `Streamlet`, `TokenRing`, `VoldKV`) | Multi-core `-j N` BugFinding stress (W2B) & `PEx`/`Auto` portfolio benchmark (W3) | W2B (`V2B`), W3 (`V3`) |
| **`eval/fest-scenario-coverage/`** | **3 scenarios** (`ClientServer`, `TwoPhaseCommit`, `Paxos`) | `p check -tc <name> --sch-feedbackpct 10 -s 1000 --seed 1 --explore` + `p merge-scenario-coverage` + v1 JSON schema check | W3 (`V3`) |
| **`Tst/ObserveFixtures/`** | **279 files** (`test_case_{2..7}`, `happy-logs`, `error-logs`, `error-messages`, sorted & unsorted) | `cargo test -p p-observe-core -p p-observe-io` via ported Rust `TestCase2..7Parser` test adapters (`279/279`) | W3 (`V3`) |
| **CI Guardrail 1 — `Value` Size** | `crates/p-vm` | `#[cfg(target_pointer_width = "64")] const _: () = assert!(size_of::<Value>() == 16);` + unconditional `const _: () = assert!(size_of::<Value>() <= 16);` (`wasm32`-safe) | W2B+ (CI) |
| **CI Guardrail 2 — Hash & Codec Fuzz** | `crates/p-vm` | Proptest/fuzz: `hash_incremental(s) == hash_full(s)` & `decode(encode(s)) == s` | W2B+ (`V2B`/`V3`) |
| **CI Guardrail 3 — Reduction Soundness Oracle** | `crates/p-checker` | `exhaustive(none) == exhaustive(dpor + symmetry + unhashed)` on synthetic & protocol corpus | W3+ (`V3`) |
| **CI Guardrail 4 — `p-vm` ↔ `PLean.step`** | `p-vm` + `PLean` (`NetSem.fifo`) | Step-by-step differential conformance test suite over shared verifiable-subset protocols | W3+ (`V3`) |
| **CI Guardrail 5 — Perf Benchmark** | `Tutorial/6_Raft` & `Tutorial/1_ClientServer` | Deterministic VM instruction-count benchmark gate (regression-checked on every commit) | W2B+ (CI) |
| **CI Guardrail 6 — `wasm32` & DAG Guard** | All pure crates | `cargo check --target wasm32-unknown-unknown -p <pure-crates>` + `cargo metadata --no-deps` DAG & `#![forbid(unsafe_code)]` check | W1.0+ (CI) |
| **CI Guardrail 7 — Clean-Room IP & Format** | Entire workspace | `cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace` + clean-room IP review | Every Merge (`I*`/`V*`) |

### 7.2 Four Recommended `.agents/` Infrastructure Upgrades (Land in Wave 1.0)

Building directly on Sprint 1's `.agents/rules/p4-rust.md` and `.agents/skills/p4-workflow/SKILL.md`:

1. **Central Error-Code Registry (`Docs/p4-rust/ERROR_CODES.md` + `crates/p-diag/src/codes.rs`)**: Publishes the non-overlapping bands in §4.2 (1D) as typed constants (`pub const E_DUP_DECL: &str = "E0101";`) so parallel crates never collide and PeasyAI can rely on stable codes.
2. **Oracle Skill (`.agents/skills/p4-oracle/SKILL.md`)**: Documents exact commands for running `/home/antigravity/.dotnet/tools/p` strictly with `-o <scratch_dir>` (and `-pf <sorted *.p files> -pn <test_name> -o <scratch_dir>` for `.pproj`-less `Tst/RegressionTests/` directories), refreshing/reading the cached 424-case golden verdict JSON manifest, and running `PLean` with `PATH="$PLEAN/.lake/build/bin:$PATH"` and `PVERIFY_JOBS=1..2`.
3. **Worktree Skill (`.agents/skills/p4-worktree/SKILL.md`)**: Codifies creating/removing git worktrees under `<appDataDir>/scratch/teamwork_tmp/`, setting isolated `CARGO_TARGET_DIR` + `CARGO_BUILD_JOBS=1`, enforcing read-only boundaries on root `Cargo.toml`/`Cargo.lock`/`p-driver`/`p-cli`/`PHASE_STATUS.md`, and handing off cleanly to the Integrator.
4. **Automated DAG & Purity CI Guard (`.github/workflows/rust-ci.yml` + workspace integration test)**: Runs `cargo metadata --no-deps --format-version 1` and fails CI if: (a) `p-span` gains any dep, (b) `p-project` depends on `p-syntax` or `p-driver`, (c) `p-cli` depends on crates outside `p-driver` + its allowed OS adapters (`p-backend-plean`, `p-observe-io`, `p-lsp`, optional `p-foreign-abi`), (d) `p-driver` depends on OS-I/O crates (`p-backend-plean`, `p-observe-io`, `p-lsp`), (e) `p-plean-emit` depends on `p-vm` or `p-checker`, (f) any pure crate lacks `#![forbid(unsafe_code)]`, or (g) any pure crate fails `wasm32-unknown-unknown` compilation.

---

## 8. Risk Register, Escalation Protocol & Ready-to-Run Wave 1.0 Kickoff Runbook

### 8.1 High-Impact Multi-Agent Risk Register

| # | Risk | Likelihood / Impact | Early Detection Signal | Owner & Concrete Mitigation |
|---|---|---|---|---|
| **1** | **IR / Trait Churn Breaking Parallel Workers** | Med / High | Worker PRs fail to compile on merge or request breaking `p-ir`/`p-vm` changes mid-wave | Strict Wave `X.0` Contract Freeze reviewed by downstream consumers (`PLean` reviews `VerifMeta` in W1; `Explicit/DPOR` reviews `TransitionMeta` in W2.0); post-freeze edits must be strictly additive via Integrator RFC. |
| **2** | **Cargo Lock Contention & 2-vCPU OOM / Swap Thrash** | High / High | Builds stall on `.cargo-lock` or swap spikes past 1 GiB under Profile A | Mandatory per-worker git worktree + isolated `CARGO_TARGET_DIR` + `CARGO_BUILD_JOBS=1` + `<= 2` active Rust compilers under Profile A (§6.2); delete worker targets immediately post-merge. |
| **3** | **Lean Stack-139 Segfaults & `elan` No-Default Errors** | High / Med | `lake build` exits `1` (`no default toolchain`) or `139` (SIGSEGV) during `#pverify` | Always supply `lean-toolchain` (`v4.36.0`) or `elan run`; prepend `.lake/build/bin` on `PATH`; cap `PVERIFY_JOBS=1..2` for `lake build` (use `-Dweak.pverify.jobs=<N>` only on direct `lake env lean`); generate standalone `lakefile.lean` with `experimental.intrinsic := true` and `get_config? tstack` → `weakLeanArgs := #[s!"--tstack={kb}"]` (so `-R -Ktstack=262144` takes effect outside `PLean`'s `Examples` lib, or pass `--tstack=262144` via `lake env lean`); strictly `<= 1` active `lake build` in `PLean/`. |
| **4** | **Positional `recv<k>_<ev>` Breakage in Companion Proofs** | Med / High | `Paxos`/`Raft` companion `Steps/*.lean` proofs break after `p export --lean` | Enforce deterministic source-span emission order in `p-plean-emit` (zero `HashMap` iteration order); add regression golden test on `Protocol.lean` stability; track optional upstream named `receive` labels in `PLean`. |
| **5** | **PeasyAI Offline CI vs. LLM Eval Confusion** | Med / Med | CI fails due to missing `ANTHROPIC_API_KEY` or hidden `.NET` fallback | Separate offline deterministic gates (`make deps-check`, `make test-unit`, `make test-contracts`, stripped-`PATH` zero-`.NET` Rust `p` E2E test) from API-keyed `regression_test.py` / `evaluate_peasyai.py`. |
| **6** | **`.NET` Oracle Dirtying `Tst/` or `Tutorial/`** | Med / Med | `PGenerated/` untracked files appear in `git status` during parallel verification | Mandatory `-o <scratch_dir>` wrapper in `.agents/skills/p4-oracle/SKILL.md` + pre-generated cached 424-case golden verdict manifest. |
| **7** | **Clean-Room IP Contamination** | Low / Critical | Identifiers, comments, or code structures resembling SnapPea appear in diff | Zero SnapPea code copying (`.agents/rules/p4-rust.md` Rule #1); Independent Verifier audits every wave PR before `X.3` closure. |
| **8** | **Worker Oscillation / Dead-End Loops** | Med / Med | Same test failure persists across 2 consecutive fix attempts | Mandatory **2-cycle escalation rule** (§8.2): worker pauses, records minimal repro in `handoff.md`, and escalates to Orchestrator/Architect rather than guessing or weakening tests. |

### 8.2 Escalation & Conflict Resolution Protocol

- **Need a new external crate or workspace dep?** → Worker NEVER edits root `Cargo.toml`/`Cargo.lock`. Worker sends a concise RFC (`crate name`, `version`, `justification`, `WASM/no-unsafe impact`) to Orchestrator/Integrator, who evaluates, commits on `p4-rust`, and notifies workers to rebase.
- **Need an additive contract extension (`p-ir`, `p-vm`, JSON schema, error code)?** → Worker proposes the exact struct/code delta to Orchestrator; Integrator lands the additive change on `p4-rust` and notifies affected tracks. Breaking changes require explicit Orchestrator sign-off and a mini-sync.
- **Stuck after 2 fix attempts or Verifier gate failure?** → Worker stops, captures exact failing command, verbatim output, and minimal `.p` repro in `.agents/teamwork/<agent>/handoff.md`, and messages Orchestrator for re-scoping or pairing (never bypasses or ignores a failing oracle).

### 8.3 Ready-to-Run Wave 1.0 Kickoff Runbook (First 6 Actions to Launch Sprint 2)

Execute these 6 concrete steps sequentially on `/home/antigravity/p-org/P` (`p4-rust` @ `ffc6dff`) to launch Multi-Agent Wave 1 immediately:

1. **Action 1 — Confirm Clean Baseline**:
   ```bash
   git status --short
   cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
   ```
2. **Action 2 — Scaffold `p-ir`, Surgical `p-syntax` Error-Code Split & Freeze Contract 1 (Integrator)**:
   - Add `crates/p-ir` (and any Wave 1 test `dev-dependencies`) to root `Cargo.toml` + `Cargo.lock`.
   - Apply the surgical Wave 1.0 patch to `crates/p-syntax/src/parser.rs` splitting `E0010` (`syntax_error`), `E0011` (`missing_semicolon`), `E0012` (`unbalanced_braces`), and `E0013` (`var_declaration_order` in `parse_stmt_inner` on `TokenKind::Var`), then freeze `p-syntax` for Waves 1.1–3.
   - Land `crates/p-project/src/fs.rs` (`ProjectFs`), extend `crates/p-driver/src/lib.rs` & `host.rs` (`Host` + remove direct `println!`, split `compile.rs`), add `crates/p-diag/src/codes.rs`, pre-declare `crates/p-sema/src/lib.rs` `pub mod` items + freeze `crates/p-sema/src/{hir,ty,env,index}.rs` skeletons, and freeze `crates/p-ir/src/lib.rs` structs.
3. **Action 3 — Land `.agents/` Upgrades & DAG Guard (Integrator)**:
   - Commit `Docs/p4-rust/ERROR_CODES.md`, `.agents/skills/p4-oracle/SKILL.md`, `.agents/skills/p4-worktree/SKILL.md`, and the automated `cargo metadata` DAG + `#![forbid(unsafe_code)]` CI test in `.github/workflows/rust-ci.yml`.
4. **Action 4 — Generate Cached 424-Case `.NET` Golden Verdict Manifest (Verifier / Integrator)**:
   - Inspect `git show master:Tst/UnitTests/Core/TestCaseLoader.cs` and `TestCaseFactory.cs` to capture exact multi-file & parametric test discovery rules.
   - Because all 424 `Tst/RegressionTests/` directories contain `0` `.pproj` files (`master:Tst/UnitTests/Core/TestCaseFactory.cs:35,77`), invoke `/home/antigravity/.dotnet/tools/p compile -pf <sorted *.p files> -pn <test_name> -o <scratch_dir>` once across all 424 directories to produce the deterministic golden verdict manifest (`148 StaticError`, `138 DynamicError`, `138 Correct`), leaving `Tst/` 100% clean.
5. **Action 5 — Cut `w1-freeze` Commit & Create Profile A Batch 1 Worktrees**:
   ```bash
   cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
   git tag w1-freeze
   SCRATCH="/home/antigravity/.gemini/jetski/scratch/teamwork_tmp"
   mkdir -p "$SCRATCH"
   git worktree add -b p4-rust/w1-p-project "$SCRATCH/wt-w1-a" w1-freeze
   git worktree add -b p4-rust/w1-sema-core "$SCRATCH/wt-w1-b" w1-freeze
   ```
6. **Action 6 — Dispatch Wave 1.1 Batch 1 Workers (`W1-A` & `W1-B`)**:
   - Dispatch **`W1-A`** (`wt-w1-a`, `CARGO_TARGET_DIR=$SCRATCH/target-w1-a`, `CARGO_BUILD_JOBS=1`) on `crates/p-project/**` (verified against all 22 `Tutorial/` + 3 `PortfolioTests/` + 2 `ObserveFixtures/` `.pproj`s).
   - Dispatch **`W1-B`** (`wt-w1-b`, `CARGO_TARGET_DIR=$SCRATCH/target-w1-b`, `CARGO_BUILD_JOBS=1`) on `crates/p-sema/src/{hir,ty,env,check,index}.rs` + `multi_error_acceptance.rs` (un-ignoring & passing all 9/9 pinned cases).
   - *(Under Profile B with >=8 vCPUs + `sccache`, spawn `W1-C` and `W1-D` simultaneously in Action 6; under Profile A, Integrator `I1` sequentially merges `W1-A` and `W1-B` onto `p4-rust` with green workspace gates first, then branches Batch 2 `W1-C` and `W1-D` off the updated `p4-rust` HEAD per §6.2.)*
