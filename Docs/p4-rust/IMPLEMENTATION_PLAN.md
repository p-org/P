# P 4.0 Clean-Room Rust Rewrite — Detailed Implementation Plan (v2)

> **Session Handoff Document** — Read this alongside [`ARCHITECTURAL_REEVALUATION.md`](./ARCHITECTURAL_REEVALUATION.md) and [`PHASE_STATUS.md`](./PHASE_STATUS.md) to resume work cleanly in any new session without rediscovering context.

---

## 1. Ratified Architecture Decisions (Do Not Re-Litigate)

These decisions were analyzed, adversarially reviewed, Victory-Audited, and ratified by the project owner:

1. **Build Strategy**: **Full clean-room Rust rewrite** inside `p-org/P` on branch `p4-rust` (branched off `master` @ `05038c89`), taking architectural lessons from SnapPea without copying third-party code.
2. **Legacy Code Disposition**: Legacy `.NET`/Java code (`Src/PCompiler`, `Src/PChecker`, `Src/PEx`, `Src/PObserve`, `P.sln`, `Directory.Build.props`, `Bld/`, `Tst/UnitTests`) is deleted on `p4-rust` (commit `67c3318`). All test corpora (`Tst/RegressionTests`, `Tst/CorrectLogs`, `Tst/PortfolioTests`, `Tst/ObserveFixtures`, `Tutorial/`, `eval/`, `Src/PeasyAI/`, `Docs/`) are preserved in-tree. `master` remains untouched as the `.NET` P 3.x baseline.
3. **Target Code Generation (Rust-Only Sans-I/O)**: **C, C#, and Java codegen are permanently retired.** Only **Rust-only Sans-I/O code generation (`p-rust-emit`)** is supported — lowering frozen `p-ir` into pure, runtime-free, `#![forbid(unsafe_code)]` Rust state machines (`fn step(&mut self, ev) -> Result<Vec<Effect>, StepFailure>`) for deterministic `implementation` modules and **compiled native Rust monitors** for `spec`/`scenario` machines. Conformance for all non-Rust backends (Go, Java, C++, Python, etc.) goes exclusively through the **massively parallel Rust `PObserve`** runtime monitoring framework (`p-observe-core` / `p-observe-io` / `p-emit`), where both the monitors (compiled Rust or `p-vm`) and the event-processing/sequencing/key-partitioning engine are 100% Rust.
4. **Foreign Code Policy**: **Drop C#/Java foreign code; support Rust foreign code only** (primary path: library embedding via `ForeignType: Clone + Eq + Hash` + `ForeignRegistry` traits; secondary path: hardened `--allow-foreign` CLI runner in Phase 4).
5. **Lean-Embedding vs. Rust-First**: **Rust-first core + external [`PLean`](../../../PLean) Lean 4 deductive backend** (`p-plean-emit` + `p-backend-plean`). Never port `PLean` into Rust, and never replace the Rust checker with Lean-embedding.
6. **Checker & Monitoring Unification**:
   - **Unify `PChecker` + `PEx`** onto **ONE** threadless, **receiver-FIFO** Rust register bytecode VM (`p-vm` + `p-checker`). Intentionally drop `PEx`'s legacy Java `SenderQueue` cross-receiver head-of-line blocking quirk.
   - **Parallel Rust `PObserve` (`p-observe-core` + `p-observe-io` + `p-emit`)**: Runs both interpreted (`p-vm`) and compiled native Rust (`p-rust-emit`) monitors over JSONL/OTel streams with parallel key-partitioned worker pools and windowed k-way sequencing — serving as the unified conformance engine for all non-Rust services as well as in-process Rust monitoring.
   - **Retire UCLID5 `PVerifier`** in favor of `p-backend-plean`.
7. **Dead P 2.0 Syntax Retirement**: Retire unused `refines` refinement tests (0 uses across all 424 regression tests and 22 tutorials) and `float(base, exp)` (0 uses), emitting crisp deprecation diagnostics (`E0090`) if encountered.
8. **Ecosystem Integration Priority Order**:
   1. **Priority #1 — `PLean`** (`Phase 2A`, starts immediately after `Phase 1b` `p-sema` + `p-ir` — zero VM dependency!)
   2. **Priority #2 — `PeasyAI`** (`Phase 2B`, parallel with `Phase 2A`, via versioned `--json`/NDJSON CLI + blocking lints + coverage + trace shrinking; PyO3 deferred indefinitely)
   3. **Phase 3 — Unified `PEx`/Actor DPOR + Sans-I/O Rust Codegen (`p-rust-emit`) + Parallel Rust `PObserve`**
   4. **Priority #3 — Language Server (`p-lsp`) & `p fmt`** (`Phase 4`, powered by `SemanticIndex` + `TriviaMap`)

---

## 2. Target Crate Dependency DAG

All core crates are **strictly zero-I/O and WASM-safe**, with `#![forbid(unsafe_code)]` applied per crate (not workspace-wide, so future FFI/ABI crates are never blocked).

```text
p-span (zero deps: FileId, Span, Location, SourceFile, SourceMap)
  └── p-diag (serde: Diagnostic, Label, Severity, DiagnosticBag, multi-label renderer, JSON schema)
        ├── p-syntax (smol_str: lossless TriviaMap lexer, error-recovering AST + PLean syntax,
        │             recursive-descent/Pratt parser, Damerau-Levenshtein suggest, lossless `p fmt`)
        │     └── p-sema (rustc-hash, smol_str: arena typed HIR, SemanticIndex [Span->Symbol/Type],
        │                 multi-error checker, module algebra, verifier/ghost HIR)
        │           └── p-ir (Core P IR: flattened per-test SystemPlans, lifted anonymous handlers,
        │                     optional machine-local fun inlining, shared Unhashed dead-field analysis)
        │                 ├── p-lint (pure static model-quality rules over AST + Core IR)
        │                 ├── p-plean-emit [Priority #1] (pure Core IR -> read-only Protocol.lean WITHOUT #gen_module)
        │                 ├── p-rust-emit (pure Core IR -> runtime-free Sans-I/O Rust state machines &
        │                 │                compiled native Rust spec/scenario monitors for in-process & PObserve)
        │                 └── p-vm (Arc<Code>, 3-address register bytecode, 16-byte Value [Rc<ForeignBox> + StrId],
        │                           receiver-FIFO + opt-in UnorderedBag Runtime, O(1) incremental per-machine u128 hashing,
        │                           canonical Box<[u8]> encoding, ForeignType/ForeignRegistry traits,
        │                           zero hot-path logging, replay-only canonical ExecutionTrace)
        │                       ├── p-checker (PChecker BugFinding + blocking lints/coverage/shrinking +
        │                       │              Fest 4 timelines/scenarios + PEx DFS/128-bit/Exact/
        │                       │              Actor DPOR/Symmetry/Scalarset/Emerson-Lei/capped BFS + Auto + Mutation;
        │                       │              single canonical CheckReport + ExecutionTrace IR)
        │                       └── p-observe-core (pure parallel Rust monitoring engine: key-partitioned
        │                                           sharded dispatch, k-way merge/windowed sequencer,
        │                                           supports both p-vm & compiled p-rust-emit monitors)
        ├── p-project (roxmltree: .pproj XML + Host-abstracted discovery — NO p-syntax dep!)
        └── p-driver (Host trait: NativeHost/MemHost/WASM, orchestration, versioned JSON/NDJSON + view renderers)
              ├── p-backend-plean [Priority #1] (OS lake runner, --auto AutoVerify.lean, 3-layer companion workflow)
              ├── p-observe-io (multi-threaded parallel JSONL/OTel ingestion, stdin, TCP/file streams)
              ├── p-emit (lightweight serde-only runtime event emitter)
              ├── p-foreign-abi (Rust-only Foreign Code SDK + hardened `--allow-foreign` CLI runner)
              ├── p-lsp [Priority #3] (clean-room JSON-RPC 2.0 LSP 3.17 server over SemanticIndex, p-lint & `p fmt`)
              ├── p-cli (`p` binary — depends ONLY on p-driver + OS I/O adapters)
              └── p-test-harness (directive-driven UI/runtime/conformance suites & cross-engine differential fuzzing)
```

---

## 3. Detailed Phase-by-Phase Execution Plan

### Phase 0: Foundations, Antigravity Setup & Repo Hygiene *(Complete in Sprint 1)*

- Root `Cargo.toml` workspace with clean crate DAG (`p-span`, `p-diag`, `p-syntax`, `p-project`, `p-sema`, `p-driver`, `p-cli`) and `rustfmt.toml`.
- Antigravity customizations: `.agents/environment.json`, `.agents/rules/p4-rust.md`, `.agents/skills/p4-workflow/SKILL.md`, `env-setup.sh`, updated `CLAUDE.md`, and multi-stage Rust `Dockerfile`.
- `p-span`: Zero-dep `FileId`, `Span`, `Location`, `SourceFile`, `SourceMap`.
- `p-diag`: Multi-label `Diagnostic`, `LabelStyle`, `Severity`, `DiagnosticBag` (`StrictAbort`), rustc-style multi-label snippet renderer, and `JsonDiagnostic`.
- Restored **9 pinned `MultiErrorAcceptanceTest`** cases from `master` into `crates/p-sema/tests/multi_error_acceptance.rs`.
- `.github/workflows/rust-ci.yml` (`cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`).

---

### Phase 1a: `p-syntax` Complete Parser & `PLean` Surface *(Complete in Sprint 1)*

- **Full `PLean`-native verification surface in `p-syntax`**:
  - Named axioms (`paxiom <name> : <prop>;`) alongside legacy unnamed `axiom <prop>;`.
  - Loop verification clauses: `while (c) invariant [N :] I ; [done_with D ;] [decreasing M ;]`, named `foreach` invariants, and `new_sends e => P`.
  - Spec operators & types: causal precedence (`≺` / ASCII `<~`), `received e`, `stateOf(m)`, `option[T]`, `ghost` events/vars/sends/announces, `init-holds` / `init-condition`.
  - Crisp deprecation diagnostics (`E0090`) on retired `refines` and `float(base, exp)` syntax.
- **Complete recursive-descent + Pratt parser (`crates/p-syntax/src/parser.rs`)**:
  - Covers 100% of `master:PParser.g4` + `PLean` extensions with exact precedence, nesting depth guard (`MAX_DEPTH = 128`), and multi-error recovery (`Error` AST nodes).
- **Exit Gate**: `crates/p-syntax/tests/parse_corpus.rs` parses all **436 `.p` files** in `Tst/RegressionTests/` and all `.p` files in `Tutorial/` (including `Tutorial/Advanced/`) cleanly with zero panics and zero false parse errors.

---

### Phase 1b: `p-project`, `p-sema` (+ `SemanticIndex`), `p-ir` (Core P IR) & `p compile`

1. **`p-project`**: Complete XML loader (`<ProjectName>`, `<InputFiles>` `<PFile>` dirs & files, `<IncludeProject>` with cycle detection, sorted deterministic `*.p` discovery, `.cs`/`.java` foreign-file rejection with `--ignore-foreign-files` escape hatch).
2. **`p-sema` (Arena HIR + `SemanticIndex` + Multi-Error Checker)**:
   - Arena-indexed typed HIR (`MachineId`, `StateId`, `EventId`, `FunId`, `VarId`, `TypeId`, `InvariantId`, ...).
   - **`SemanticIndex`**: Byte-offset-sorted `Span -> SymbolRef`, `SymbolId -> def_span`, `Span -> TypeId` recorded directly during Pass 2 (~150 LOC) so Phase 4 `p-lsp` requires zero `p-sema` rewrite.
   - P 3.0+ multi-error collecting mode by default (`PType::Error` symmetric cascade suppression, visit children before parent lookup, per-item tolerant passes) + `--strict-errors` (`-se`).
   - Full module algebra (`Primitive`, `Named`, `Compose`, `Union`, `HideEvents`, `HideInterfaces`, `Assert`, `Rename`, `Main`, `SafetyTest`, `Implementation`) + `param`/`twise` expansion.
   - Verification & `ghost` isolation checks (concrete code cannot read `ghost` variables; warn on order-dependent `foreach` in verifiable subset).
3. **`p-ir` (Desugared, Typed Core P IR)**:
   - Elaborates/flattens module expressions into concrete per-test `SystemPlan`s.
   - Lifts anonymous handlers; supports optional machine-local `fun` inlining (unlocking `PLean` verification of modular P programs with helpers!).
   - Runs shared static dataflow analyses once (including `Unhashed` write-only field slicing).
4. **`p-cli`**: Fast validate-only `p compile` (`--strict-errors`, `--json`, `--pproj`, `--pfiles`, `--ignore-foreign-files`).

**Phase 1b Exit Gate**:
- **424/424** regression cases in `Tst/RegressionTests/` match `.NET` `master` accept/reject verdicts.
- Restored **9/9** `MultiErrorAcceptanceTest` cases match exact strict (`1`) and collecting (`2..4`) error counts.
- All **22** `Tutorial/` and `Tutorial/Advanced/` `.pproj` projects parse, type-check, and lower to `p-ir` cleanly.

---

### Phase 2A (Priority #1): `p-backend-plean` (`p-plean-emit` + `p-backend-plean`)

> **Starts immediately after Phase 1b — ZERO dependency on `p-vm` or `p-checker`! Runs in parallel with Phase 2B.**
>
> **`p-org/PLean` Integration Architecture**: `p-org/PLean` remains intact as the external Lean 4 deductive verification framework (never ported into Rust). Frozen `p-ir` (`CoreProgram`) drives all three downstream paths from a single `.p` source:
> 1. `p compile` (instant multi-error check & `p-ir` lowering) ->
> 2. `p check` (fast Rust `p-vm` BugFinding / `PEx` + Actor DPOR; strips `ghost`) ->
> 3. `p verify` (deductive Lean 4 proof in `PLean` via `p-plean-emit` + `p-backend-plean`; lowers `ghost` to standard `PLean` `var`/`event`/`send`) ->
> 4. `p export --rust` / `p observe` (Sans-I/O Rust core & massively parallel Rust `PObserve` conformance monitors; strips `ghost`).

1. **`p-plean-emit` (Pure Core IR -> Lean 4 Emitter)**:
   - Consumes flattened Core P IR (`p-ir`) with optional machine-local helper inlining (preserving original `.p` spans) so modular P programs emit cleanly to `PLean` `pmodule`s.
   - Emits read-only **`Protocol.lean`** (`pmodule M ... end M`) **WITHOUT `#gen_module M`** so `PLean`'s extensible `EnvExtension` supports the native 3-layer companion proof layout (matching `PLean/Examples/Raft.lean` & `PLean/Examples/Raft/`):
     - **Layer 1 — `Protocol.lean` *(generated, read-only)***: machines, events, handlers, and invariants lowered from `.p`; re-running `p export --lean` touches *only* this file.
     - **Layer 2 — `Spec.lean` / `Lemmas.lean` *(user-owned, never clobbered)***: imports `Protocol`, re-opens `pmodule M` for auxiliary Lean invariants/lemmas, and invokes `#gen_module M`.
     - **Layer 3 — `Steps/*.lean` + `Verify.lean` *(user-owned, never clobbered)***: manual step lemmas for hard consensus obligations, ending with `#pverify M`.
   - Emits machines, states, handlers, and `receive` statements in strictly deterministic source-span order so `PLean`'s positional `receive` obligation names (`<M>.<S>.recv<k>_<ev>` in `PLean/Commands/Obligations.lean`) remain stable across re-exports.
   - Applies all **6 Semantic Fidelity Contract lowerings**:
     - `choose(n)` lowered to `choose n`. P 4 includes `n`, as `PLean` does (P 3 excluded it).
     - Auto-synthesizes `MachineRef` kind invariants (`is_<Machine>`) from typed Core IR (eliminating manual boilerplate like `grant_to_node` in `DistributedLock.lean`).
     - Lowers `is_ghost: true` declarations/sends to standard `PLean` `var`/`event`/`send` (dropping `.p`'s `ghost` keyword while `p-vm`/`p-rust-emit` strip them completely).
     - Lowers `init-condition` -> `init-holds`, machine/state `is` (`is_<Machine> m s` / `stateOf m s = some <Machine>.<State>_st`), `PLean` loop invariants (`done_with`/`decreasing`/`new_sends`), `≺`, `received`, `stateOf`, `option[T]`, named `paxiom`, and `-- @p-span file:line:col` markers.
2. **`p-backend-plean` (OS `lake` Orchestrator)**:
   - **`p export --lean`**: updates `Protocol.lean` only (non-clobbering 3-layer companion mode).
   - **`p verify --auto`**: generates `Protocol.lean`, `AutoVerify.lean` (`import Protocol`, `#gen_module M`, `#pwf M`, `#pverify M`), `lean-toolchain` (`leanprover/lean4:v4.36.0`), and standalone `lakefile.lean` (referencing `PLean`, enabling `experimental.intrinsic := true`, wiring `tstack`), pins `PLean/.lake/build/bin` (`z3`/`cvc5`) first on `PATH`, and runs bounded `PVERIFY_JOBS=1..2 lake build` + `lake env leanchecker`.
   - **`p verify` (companion mode)**: builds user-owned `Verify.lean` + `lake env leanchecker`.
   - Maps `.lake/pverify/<Mod>.txt` verdicts, z3 counterexamples, `crushSorry` counts, `.p` `-- @p-span` locations, and explicit $\mathbb{Z}$ / `any_order` assumptions into unified `--json`.

**Phase 2A Exit Gate**: Automatic `p verify --auto` passes `#pverify` + `lake env leanchecker` on supported inductive `Tutorial/Advanced/` models (`DistributedLock`, `TwoPhaseCommit`, `ShardedKV`, `LockServer`); 3-layer companion workflow verified on `Paxos` (zero clobbering of user-owned proof files).

---

### Phase 2B (Priority #2): Register `p-vm` + BugFinding + Agent-Quality Gates + `PeasyAI` *(Parallel with Phase 2A)*

1. **`p-vm` (High-Performance Register Bytecode VM)**:
   - Shared immutable `Arc<Code>` across all worker threads.
   - **3-address register bytecode** (`Add(dst, lhs, rhs)`, `MapGet(dst, map, key)`, etc.) — 30–50% fewer dispatched instructions than a stack VM with a smaller, cleaner ISA and zero ad-hoc stack-fusion opcodes.
   - **16-byte compact `Value`** (`assert_eq!(size_of::<Value>(), 16)` via thin-boxed `Rc<ForeignBox>` and interned `StrId(u32)`), CoW containers with `<= 8` linear scan, and default system allocator (`mimalloc` optional).
   - **Threadless receiver-FIFO cooperative runtime**: explicit `Stage` continuation + register frames; `ghost` stripped completely; **zero hot-path logging** (traces generated strictly via deterministic replay on bug).
   - **$O(1)$ incremental per-machine `u128` hashing** (cached per-machine/monitor hash with `dirty` bit, verified against full-state hash in tests) + canonical `Send` `Box<[u8]>` state codec.
2. **`p-checker` Core + Agent-Quality Gates + Canonical Report IR**:
   - Strategies: `Random`, `PCT`, `FairPCT`, `POS`, `Probabilistic`, `Replay`, multi-core `-j N`, fair temperature liveness, deadlock detection.
   - **Agent-quality gates shipped here (not deferred to Phase 3)**: blocking `p-lint` rules, statement/branch/handler structural coverage gaps, and **post-bug trace shrinking** (compact LLM-friendly counterexamples).
   - **Single canonical `CheckReport` + `ExecutionTrace` IR** rendered to text, versioned `--json`/NDJSON (`SIGTERM`-safe flush), Mermaid sequence diagrams, and `--legacy-output` `.trace.json`.
   - CI instruction-count performance benchmark on `Tutorial/6_Raft` and `Tutorial/1_ClientServer`.
3. **`Src/PeasyAI` Migration (Priority #2)**:
   - Update `Src/PeasyAI/src/core/compilation/environment.py` to remove the `.NET SDK` gate (`environment.py:83`).
   - Retire **41.2 KB** of regex scrapers (`error_parser.py` + `checker_error_parser.py`) in favor of `p compile --json` and `p check --json`.
   - Feed lints, structural coverage gaps, and shrunk traces into PeasyAI's 20 MCP tools.

**Phase 2B Exit Gate**: 100% BugFinding `Tst/RegressionTests` (incl. `Feature5ModuleSystem` & `Liveness`), `Tst/CorrectLogs`, and `Tutorial/` pass at ≥20× speedup over `.NET` P; all `Src/PeasyAI` unit & 20 MCP contract tests pass with **zero `.NET` dependency**.

---

### Phase 3: Unified `PEx` + Actor DPOR + Fest + Sans-I/O `p-rust-emit` + Parallel Rust `PObserve` + Conformance

1. **Unified Explicit-State Engine on `p-vm`**:
   - 128-bit incremental default + optional `--exact-state` (`Box<[u8]>` keys, memory ceiling guard), `Prefix::clone_from` snapshot reuse, lock-sharded parallel `Split` cache.
   - **Receiver-FIFO Actor DPOR** (Source Sets / Wakeup Trees exploiting cross-receiver send/dequeue commutativity) + `choose(n)` value-class symmetry + `Unhashed` dead-field projection.
   - **Emerson-Lei SCC fair-cycle liveness** (on-the-fly lasso + post-search SCC under weak scheduling & choice fairness).
   - Bounded IDDFS / post-bug shrinking + optional memory-capped safety-only `--bfs` + **`Auto` hybrid handoff** (exhaustive -> adaptive multi-arm portfolio) + mutation testing + `expect-bug` controls.
   - **Mandatory CI Reduction Soundness Oracle**: `exhaustive(no_reductions) == exhaustive(dpor + symmetry + unhashed)` + `hash_incremental(s) == hash_full(s)` + `decode(encode(s)) == s` fuzz tests.
2. **Fest Feedback & Scenario Coverage**: All 4 timeline representations (`Pairwise`, `KGram`, `Causal`, `Hybrid`), MinHash novelty corpus, `ScenarioComplianceObserver`, `ScenarioSteering`, `p merge-scenario-coverage`.
3. **Sans-I/O Rust Codegen (`p-rust-emit`, `p export --rust`)**:
   - Pure `#![forbid(unsafe_code)]` emitter over frozen `p-ir` (zero dependency on `p-vm` or `p-checker`; C/C#/Java codegen permanently retired).
   - **Deterministic `implementation` machines**: emits readable, runtime-free Sans-I/O Rust (`struct` per machine, `enum` per event/state, `fn step(&mut self, ev) -> Result<Vec<Effect>, StepFailure>`) with pluggable `Transport`/foreign traits ready for `tokio`, `turmoil`, or `no_std`.
   - **Compiled Native Rust Monitors (`spec` / `scenario`)**: emits zero-overhead native Rust monitors implementing a common `p_observe_core::Monitor` trait for both in-process Rust service/test monitoring and high-throughput `PObserve` pipelines.
4. **Massively Parallel Rust `PObserve` (`p-observe-core` + `p-observe-io` + `p-emit`)**:
   - 100% Rust runtime monitoring & event-processing engine serving as the unified conformance bridge for all non-Rust backends (Go, Java, C++, Python, etc.) as well as Rust services.
   - Supports **both** compiled native Rust monitors (`p-rust-emit`) and zero-compile interpreted monitors (`p-vm`) behind one `Monitor` trait.
   - Multi-core parallel pipeline: lock-free / sharded key-partitioned worker pools, parallel JSONL/OpenTelemetry ingestion & parsing, k-way merge/windowed out-of-order event sequencer, live `--stdin`, optional TCP socket, and thin `serde`-only `p-emit` crate; test-only Rust adapters validate all **279** files in `Tst/ObserveFixtures/`.
5. **`p-vm` <-> `PLean.step` CI Differential Conformance Suite**: Step-by-step execution equivalence over shared verifiable-subset protocols on every commit.

---

### Phase 4 (Priority #3): `p-lsp`, `p fmt`, Rust Foreign SDK & Research

1. **`p-lsp` (clean-room JSON-RPC 2.0 LSP 3.17 server)**: Zero-async-bloat `#![forbid(unsafe_code)]` server providing live multi-error diagnostics, `p-lint` quick-fixes, hover types, go-to-definition, find-references, documentSymbol, completion, formatting, and workspace rename powered directly by `p-sema::SemanticIndex` (no Salsa or `tower-lsp` bloat needed at ~1–5 ms full-project check times).
2. **`p fmt`**: Idempotent, comment-preserving canonical P formatter powered by `p-syntax::TriviaMap`.
3. **Rust Foreign Code SDK (`p-foreign-abi`)**: Primary `ForeignType: Clone + Eq + Hash` (+ canonical bytes) + `ForeignRegistry` traits for `cargo test` embedding; optional CLI `.rs` runner using isolated XDG cache + explicit `[workspace]` header + `--allow-foreign` security gate.
4. **Opt-in Extensions**: Safety-only `UnorderedBag` transport (matching `PLean .bag`) and scalarset-gated machine-ID symmetry research milestone.

---

## 4. Reference Commands

```bash
# Workspace checks (must stay green on every commit)
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# Inspect legacy .NET/Java baseline without switching branches
git show master:Src/PCompiler/CompilerCore/Parser/PParser.g4
git show master:Tst/UnitTests/TypeChecker/MultiErrorAcceptanceTest.cs
```
