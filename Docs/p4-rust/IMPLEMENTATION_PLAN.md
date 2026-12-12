# P 4.0 Clean-Room Rust Rewrite — Detailed Implementation Plan

> **Session Handoff Document** — Read this alongside [`ARCHITECTURAL_REEVALUATION.md`](./ARCHITECTURAL_REEVALUATION.md) and [`PHASE_STATUS.md`](./PHASE_STATUS.md) to resume work cleanly in any new session without rediscovering context.

---

## 1. Ratified Architecture Decisions (Do Not Re-Litigate)

These decisions were analyzed, adversarially reviewed, Victory-Audited, and ratified by the project owner:

1. **Build Strategy**: **Full clean-room Rust rewrite** inside `p-org/P` on branch `p4-rust` (branched off `master` @ `05038c89`), taking architectural lessons from SnapPea without copying third-party code.
2. **Legacy Code Disposition**: Legacy `.NET`/Java code (`Src/PCompiler`, `Src/PChecker`, `Src/PEx`, `Src/PObserve`, `P.sln`, `Directory.Build.props`, `Bld/`, `Tst/UnitTests`) is deleted on `p4-rust` (commit `67c3318`). All test corpora (`Tst/RegressionTests`, `Tst/CorrectLogs`, `Tst/PortfolioTests`, `Tst/ObserveFixtures`, `Tutorial/`, `eval/`, `Src/PeasyAI/`, `Docs/`) are preserved in-tree. `master` remains untouched as the `.NET` P 3.x baseline.
3. **Target Code Generation**: **Retired.** P 4.0 does NOT generate C, C#, or Java source code.
4. **Foreign Code Policy**: **Drop C#/Java foreign code; support Rust foreign code only** (primary path: library embedding via `ForeignType` / `ForeignRegistry` traits; secondary path: hardened `--allow-foreign` CLI runner in Phase 4).
5. **Lean-Embedding vs. Rust-First**: **Rust-first core + external [`PLean`](../../../PLean) Lean 4 deductive backend** (`p-plean-emit` + `p-backend-plean`). Never port `PLean` into Rust, and never replace the Rust checker with Lean-embedding.
6. **Checker Unification**:
   - **Unify `PChecker` + `PEx`** onto **ONE** threadless, **receiver-FIFO** Rust bytecode VM (`p-vm` + `p-checker`). Intentionally drop `PEx`'s legacy Java `SenderQueue` cross-receiver head-of-line blocking quirk.
   - **Run `PObserve` on the same `p-vm`** (`p-observe-core` + `p-observe-io` + `p-emit`).
   - **Retire UCLID5 `PVerifier`** in favor of `p-backend-plean`.
7. **Ecosystem Integration Priority Order**:
   1. **Priority #1 — `PLean`** (`Phase 2A`, starts immediately after `Phase 1` `p-sema` HIR — zero VM dependency!)
   2. **Priority #2 — `PeasyAI`** (`Phase 2B`, parallel with `Phase 2A`, via versioned `--json`/NDJSON CLI; PyO3 deferred indefinitely)
   3. **Priority #3 — Language Server (`p-lsp`) & `p fmt`** (`Phase 4`)

---

## 2. Target Crate Dependency DAG

All core crates are **strictly zero-I/O and WASM-safe**, with `#![forbid(unsafe_code)]` applied per crate (not workspace-wide, so future FFI/ABI crates are never blocked).

```text
p-span (zero deps: FileId, Span, Location, SourceFile, SourceMap)
  └── p-diag (serde: Diagnostic, Label, Severity, DiagnosticBag, multi-label renderer, JSON schema)
        ├── p-syntax (smol_str: lossless TriviaMap lexer, error-recovering AST, parser, Damerau-Levenshtein suggest)
        │     └── p-sema (rustc-hash, smol_str: arena typed HIR, multi-error checker, module algebra, verifier/ghost HIR)
        │           ├── p-lint (pure static model-quality rules)
        │           ├── p-plean-emit [Priority #1] (pure HIR -> read-only Protocol.lean WITHOUT #gen_module)
        │           └── p-vm (Arc<Code>, stack bytecode + superinstructions, receiver-FIFO cooperative Runtime,
        │                     CoW Value, canonical Box<[u8]> encoding, ForeignType/ForeignRegistry traits,
        │                     zero hot-path logging, replay-only traces)
        │                 ├── p-checker (PChecker BugFinding + Fest 4 timelines/scenarios +
        │                 │              PEx DFS/128-bit/Exact/POR/Symmetry/Emerson-Lei/Shrinking/BFS + Auto + Mutation)
        │                 └── p-observe-core (pure spec-monitor VM runner, sequencer, partitioner)
        ├── p-project (roxmltree: .pproj XML + Host-abstracted discovery — NO p-syntax dep!)
        └── p-driver (Host trait: NativeHost/MemHost/WASM, orchestration, versioned JSON/NDJSON schemas)
              ├── p-backend-plean [Priority #1] (OS lake runner, --auto AutoVerify.lean, 3-layer companion workflow)
              ├── p-observe-io (files, stdin, TCP socket server)
              ├── p-emit (lightweight serde-only runtime event emitter)
              ├── p-cli (`p` binary — depends ONLY on p-driver + OS I/O adapters)
              └── p-lsp [Priority #3] (tower-lsp server + comment-preserving p fmt)
```

---

## 3. Detailed Phase-by-Phase Execution Plan

### Phase 0: Foundations & Repo Hygiene *(In Progress — see `PHASE_STATUS.md`)*

**Already Completed on `p4-rust`**:
- Root `Cargo.toml` workspace with clean crate DAG (`p-span`, `p-diag`, `p-syntax`, `p-project`, `p-sema`, `p-driver`, `p-cli`) and `rustfmt.toml`.
- `p-span`: Zero-dep `FileId`, `Span`, `Location`, `SourceFile`, `SourceMap`.
- `p-diag`: Multi-label `Diagnostic`, `LabelStyle`, `Severity`, `DiagnosticBag` (collecting + strict modes, stable `(file, line, col)` sort), rustc-style multi-label snippet renderer, and `JsonDiagnostic`.
- `p-syntax` foundation: `TriviaMap` byte-offset comment side-table, multiline string literals matching `master:PLexer.g4`, `SmolStr` identifiers, `Error` recovery variants (`TopDecl::Error`, `TypeExpr::Error`, `Stmt::Error`, `Expr::Error`, `ModExpr::Error`), `ghost`/`init-holds`/`paxiom` support, case-insensitive Damerau-Levenshtein `suggest.rs`, and unit tests.
- `.github/workflows/rust-ci.yml` (`cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`).

**Remaining Phase 0 Hygiene Tasks (do first in next session)**:
1. **Restore pinned acceptance specs from `master`**:
   - Extract `MultiErrorAcceptanceTest` pinned counts (9 `.p` cases in `Tst/RegressionTests/Feature3Exprs/StaticError/`) from `git show master:Tst/UnitTests/TypeChecker/MultiErrorAcceptanceTest.cs` into a declarative Rust test fixture (e.g., `crates/p-sema/tests/multi_error_acceptance.rs`).
   - Extract `ScenarioCoverageTest` & `FeedbackGuidedStrategyTest` expectations from `master:Tst/UnitTests/` into `Tst/` fixture notes for Phase 2B/3.
2. **Update stale `.NET` root docs**: Refresh `CLAUDE.md` and `Dockerfile` (multi-stage Rust `cargo build --release` single binary) so new contributors/agents see the Rust workspace accurately.
3. **Differential oracle setup**: Document and script running the `.NET` `master` baseline (`git worktree` or container built from `master` @ `05038c89`, or preinstalled `/home/antigravity/.dotnet/tools/p`) for automated parity comparison.

**Phase 0 Exit Gate**: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace` all green.

---

### Phase 1: Core Compiler Frontend (`p-syntax`, `p-project`, `p-sema`, `p-lint`, `p-driver`, `p-cli`)

**Goal**: 100% parse, project-loading, and multi-error semantic-analysis parity across all **424** tests in `Tst/RegressionTests` and all **22** projects in `Tutorial/` (including `Tutorial/Advanced/` verification models).

#### 1.1 `p-syntax/src/parser.rs`
- Implement complete recursive-descent + Pratt expression parser matching `master:Src/PCompiler/CompilerCore/Parser/PParser.g4`:
  - All top-level declarations: `type`, `enum` (plain & numbered), `event` (with optional `ghost`), `eventset`, `interface`, `machine` / `spec` / `scenario`, `fun` (P body, foreign `creates`, and verifier `return`/`requires`/`ensures`), `pure`, `module`, `test` (safety + `param`/`assume`/`pairwise`/`(k-wise)` + refinement `refines`), `implementation`, `param`, `invariant`, `Lemma`, `Theorem`, `axiom`/`paxiom`, `init-condition`/`init-holds`, `Proof`.
  - Exact expression precedence (highest to lowest): primary (`iden`, literals, float `1.5`/`.5`/`float(b, e)`, parens, 1-tuple `(e,)`, named tuple `(a = e,)`, `keys`/`values`/`sizeof`/`default`/`new`/`choose`/`format`) → postfix (`.field`, `.0`, `[i]`, `is kind`, `targets target`) → prefix (`inflight`, `sent`, `-`, `!`) → `* / %` → `+ -` → `as`/`to` → `< > <= >= in` → `== !=` → `&&` → `||` → `==>` → `<==>` → quantifiers (`forall`/`exists` with optional `new` diff modifier).
  - Statement disambiguation: `iden(...) ;` (`FunCall`) vs `lvalue (= | += (i, v) | += (v) | -= k) ;` (`Assign`/`Insert`/`Add`/`Remove`), `foreach (x in xs) (invariant e;)* stmt`, `receive { case evs: (p: T)? { ... } }`, optional `ghost` before `var`, `send`, `announce`.
  - Nesting depth guard (`MAX_DEPTH = 128`) preventing stack overflow on fuzz inputs.
  - Multi-error synchronization (recover to next `;`, `}`, or top-level keyword, emitting `Error` AST nodes so `p-sema` and `p-lsp` keep analyzing sibling declarations/statements).

#### 1.2 `p-project`
- Complete XML loader for `.pproj` (`<ProjectName>`, `<InputFiles>` with `<PFile>` directories and files, `<IncludeProject>` resolved relative to including `.pproj` first then CWD, cycle detection).
- Host-abstracted directory walk (`*.p` sorted deterministically).
- Foreign file policy: record `.cs` / `.java` files; reject by default with actionable migration diagnostic (allow bypass via `--ignore-foreign-files` when checking pure P slices).

#### 1.3 `p-sema` (Arena-Indexed Typed HIR + Multi-Error Analyzer)
- **Arena HIR (`hir.rs`)**: Dense `u32` IDs (`TypeDefId`, `EnumId`, `EventId`, `EventSetId`, `InterfaceId`, `MachineId`, `StateId`, `FunId`, `VarId`, `ModuleId`, `TestId`, `InvariantId`, `GroupId`, `ProofId`).
- **Multi-pass Analyzer** (carrying forward P 3.0+'s `IDiagnosticCollector` / `TolerantStep` / `ErrorType` cascade-suppression contract):
  - **Pass 1 (`collect.rs`)**: Register global declarations, resolve `typedef`s (cycle detection), enums (duplicate/numbered checks), events, eventsets, interfaces, machines/specs/scenarios, machine fields/states/functions, `param`, `pure`, `invariant`, `Lemma`/`Theorem`, `axiom`, `init-condition`, `Proof`.
  - **Pass 2 (`types.rs` + `check.rs`)**: Type-check function/handler bodies, expressions, statements, control flow (`return` paths, `break`/`continue` loop scoping, `receive`/`send`/`new`/`goto`/`raise` legality in specs/monitors/global functions), capability propagation (`can_change_state`, `can_raise`, `can_receive`, `can_send`, `can_create`, `is_nondet`, `creates`), `MachineChecker` (exactly one `start` state, duplicate event handlers, hot/cold temperature rules in specs vs. machines vs. scenarios).
  - **Pass 3 (`modules.rs`)**: Full P module algebra (`Primitive`, `Named`, `Compose`, `Union`, `HideEvents`, `HideInterfaces`, `Assert`, `Rename`, `Main`, `SafetyTest`, `RefinementTest`, `Implementation`), parametric `param` expansion (`SimpleExprEval` + `pairwise`/`k-wise` assignment).
  - **Pass 4 (`verify_check.rs`)**: Type-check `invariant`, `Lemma`, `Theorem`, `axiom`, `init-condition`, `pure`, `Proof`, `forall`/`exists`, `inflight`/`sent`/`targets`/`is`, and `ghost` isolation rules (concrete code cannot read `ghost` variables; `ghost` writes/sends allowed inside handlers).
- **Cascade-Suppression Contract**:
  - `PType::Error` is symmetrically compatible with every type in `is_same_type` / `check_assignable`.
  - Always visit child expressions/arguments before failing on parent lookup.
  - Default mode collects all independent errors; `--strict-errors` (`-se`) aborts on first error.

#### 1.4 `p-lint`, `p-driver`, `p-cli`
- `p-lint`: Initial pure static rules (`unselected-spec`, `unchecked-event`, `always-true-assert`, `dead-state`, `unused-var`).
- `p-cli`: Fast validate-only `p compile` (`--strict-errors`, `--json`, `--pproj`, `--pfiles`, `--ignore-foreign-files`) returning exit 0 + `"Compilation succeeded"` (or versioned JSON `schema_version: 1`) so PeasyAI and existing scripts work seamlessly.

**Phase 1 Exit Gate**:
- **424/424** regression cases in `Tst/RegressionTests/` match `.NET` `master` accept/reject verdicts (100% static-error & correct-compile parity).
- Restored **9/9** `MultiErrorAcceptanceTest` cases match exact strict (`1`) and collecting (`2..4`) error counts with zero spurious cascade diagnostics.
- All **22** `Tutorial/` and `Tutorial/Advanced/` `.pproj` projects parse and type-check cleanly.

---

### Phase 2A (Priority #1): `p-backend-plean` (`p-plean-emit` + `p-backend-plean`)

> **Starts immediately after Phase 1 — ZERO dependency on `p-vm` or `p-checker`! Runs in parallel with Phase 2B.**

#### 2A.1 `p-plean-emit` (Pure, Zero-I/O HIR → Lean 4 Emitter)
- Emits read-only **`Protocol.lean`** containing `pmodule M ... end M` — **NEVER emits `#gen_module M`!**
  - Why: `PLean`'s `EnvExtension` finalizes `pmodule M` at `#gen_module M`; keeping `#gen_module M` out of `Protocol.lean` enables `PLean`'s native 3-layer proof split (`Protocol.lean` → user-owned `Spec.lean` → `Steps/*.lean` → `Verify.lean`) so regenerating from `.p` never clobbers manual proofs on Paxos/MultiPaxos/Raft/EPaxos\*.
- **Mandatory Semantic Fidelity Lowerings** (fixing the 6 verified `P` ↔ `PLean` divergences):
  1. **`choose(n)` off-by-one**: Lower `choose(n)` to `assert (n > 0); let x ← choose (n - 1)` (because `PLean/Semantics/Handler.lean:109-112` returns `[0, n]` inclusive vs. P's `[0, n-1]` exclusive), or coordinate an upstream fix in `PLean`.
  2. **Auto-synthesized `MachineRef` kind invariants**: Because `PLean` erases typed machine references to `PLean.MachineRef`, automatically synthesize `is_<Machine>` routing/field invariants from `p-sema` types (eliminating manual boilerplate like `grant_to_node` in `DistributedLock.lean`).
  3. **`ghost` emission**: Emit `ghost` fields/events/sends directly into `Protocol.lean` (while `p-vm` strips them for zero concrete state bloat).
  4. **Type & expression lowering**: `int` → `Int` (explicitly noting $\mathbb{Z}$ assumption; optional `--check-i64-bounds`), `bool` → `Bool`, `set[T]` → `PSet T`, `map[K,V]` → `PMap K V`, `seq[T]` → `List T`, `this` → `this.ref`, `new M(x)` → `pnew M, x`, `decide (...)` insertion in `Bool` guards, named-tuple payload lifting (`type tEv = ...`), container `==` vs. spec `=`.
  5. **Legacy `Tutorial/Advanced/` syntax compatibility**: Lower `init-condition` → `init-holds`, `e targets n` → `e targets n`, `inflight e` → `inflight e s`, `sent e` → `sent e s`, `prove default` → supported `Proof` clauses.
  6. **Order-dependent `foreach` warning**: Warn in `p-sema` verifiable subset when a `foreach` over a `set` depends on iteration order (`PLean` iterates `PSet.support` reverse-dedup history order).
  7. **Source-span comments**: Emit `-- @p-span file:line:col` markers so Lean `#pverify` failures map back to exact `.p` source spans.

#### 2A.2 `p-backend-plean` (OS `lake` Orchestrator)
- Supports two workflows via `p export --lean` and `p verify`:
  - **`--auto` mode**: Writes `Protocol.lean` + `AutoVerify.lean` (`import Protocol`, `#gen_module M`, `#pwf M`, `#pverify M`), invokes `lake build` + `lake env leanchecker`, parses obligation verdicts and z3 counterexamples into unified `--json` diagnostics.
  - **Companion-proof mode**: Updates ONLY `Protocol.lean`, preserving user-owned `Spec.lean`, `Lemmas.lean`, `Steps/*.lean`, and `Verify.lean`.
- Explicitly flags `crushSorry` / trusted-solver counts and $\mathbb{Z}$ integer assumptions in `p verify --json`.

**Phase 2A Exit Gate**:
- Automatic `p verify --auto` passes `#pverify` (0 failed, kernel-checked via `lake env leanchecker`) on supported inductive `Tutorial/Advanced/` models (`DistributedLock`, `TwoPhaseCommit`, `ShardedKV`, `LockServer`).
- 3-layer companion-proof workflow (`Protocol.lean` + `Spec.lean` + `Steps/*.lean`) verified on `Paxos` without overwriting manual proofs on re-export.

---

### Phase 2B (Priority #2): Core `p-vm` + BugFinding + `PeasyAI` Migration *(Parallel with Phase 2A)*

#### 2B.1 `p-vm` (Zero-I/O Bytecode Compiler & Cooperative Actor Runtime)
- **Immutable shared `Arc<Code>`**: Compile typed HIR once into `Arc<Code>` so multi-core workers share bytecode with zero per-worker recompilation.
- **Compact Stack Bytecode + Fused Superinstructions**: Inline `receive` cases into enclosing frame; fuse hot ops (`IntBin`, `IntCmpJumpIfFalse`, `MapGetOf`, `KeysSizeof`, `KeyAt`, `LocalTupleGet`, `StoreLocalConsts`, `CallEmpty`, deferred `PrintFormat`). Strip `ghost` declarations/sends completely.
- **Threadless Receiver-FIFO Cooperative Runtime**:
  - Every machine is a plain struct (`fields`, `state`, `VecDeque<Event>` inbox, explicit `Stage` continuation + call frames). Zero OS threads per actor, zero locks/mutexes inside a worker, zero `ExecutionCanceledException` unwinding.
  - `Value` uses `Rc` copy-on-write containers (`Tuple`, `NamedTuple`, `Seq`, small-collection inline scan `<= 8` for `Set`/`Map`) + `mimalloc` in native binaries.
  - **Zero hot-path logging**: Never allocate strings, JSON, SHA-256, or vector-clock maps during normal exploration. Record only compact scheduling/choice decisions (`ScheduleTrace`), and synthesize `.txt`, `.trace.json` (with bounded vector-clock cap), and `.schedule` **strictly via deterministic replay when a bug is found**.
  - **Canonical `Send` byte encoding (`Box<[u8]>`)**: Deterministic state serializer (used in Phase 3 for `--exact-state`, cross-thread prefix work-stealing, and optional disk spilling) while keeping fast thread-local `Rc` inside each worker.

#### 2B.2 `p-checker` Core (Stateless BugFinding)
- Strategies: `Random`, `PCT`, `FairPCT`, `POS`, `Probabilistic`, `Replay`.
- Fair temperature liveness checking (`hot`/`cold` monitors), deadlock detection, assertion & runtime error reporting (with P-level spans + fix hints).
- Multi-core parallel workers (`-j N`, defaulting to available cores).
- **`p check --json` / NDJSON Contract**:
  - Versioned `schema_version: 1`.
  - Stream progress as NDJSON on stderr (`--progress json`) and handle `SIGTERM`/timeout cleanly by flushing a final JSON summary before exiting (never drop partial results when PeasyAI aborts a check).
  - Keep stdout bounded: emit compact bug summary + bounded trace excerpt inline, and write full traces to artifact files (`PCheckerOutput/<test>/bug.{txt,schedule,trace.json}`, with `--legacy-output` compatibility option).
  - Support `p check --list-tests`.

#### 2B.3 `Src/PeasyAI` Migration (Priority #2)
- Refactor `Src/PeasyAI/src/core/compilation/environment.py`: detect the single `p` binary and **remove the hard `.NET SDK` gate (`environment.py:83`)**.
- Retire **41.2 KB** of brittle console/trace regex scrapers (`error_parser.py` 11.3 KB + `checker_error_parser.py` 29.9 KB), replacing them with typed `p compile --json` and `p check --json` parsing.
- Feed structured diagnostics, `p-lint` findings, and bug summaries into PeasyAI's 20 MCP tools and auto-fix loop.
- *(PyO3 `p-py` remains deferred; native binary startup is <5ms, and `p serve` stdio JSON-RPC is preferred if interactive step-level steering is ever needed.)*

**Phase 2B Exit Gate**:
- 100% BugFinding `Tst/RegressionTests` (including `Feature5ModuleSystem` & `Liveness` skipped by legacy CI), `Tst/CorrectLogs`, and `Tutorial/` pass at ≥20× speedup over `.NET` P.
- All `Src/PeasyAI` unit tests and 20 MCP contract tests pass with **zero `.NET` dependency**.

---

### Phase 3: Unified `PEx`, Fest, `PObserve` & `p-vm` ↔ `PLean` Conformance

#### 3.1 Unified Explicit-State Engine (Subsuming `PEx` on `p-vm`)
- **State Hashing & Caching**:
  - **128-bit default** word-at-a-time deterministic state hash (`u128` via split wyhash/xxh3, collision prob $\approx 1.5 \times 10^{-25}$ at $10^7$ states) with static `Unhashed` write-only field projection.
  - Optional **`--exact-state`** mode storing canonical `Box<[u8]>` keys (explicitly disabling `Unhashed` projection or reporting exact-modulo-projection, with cgroup/RAM memory ceiling guard).
  - `Prefix::clone_from` buffer reuse for fast DFS snapshot/restore + multi-worker prefix splitting (`Split`) over a lock-sharded shared visited cache.
- **State-Space Reductions & Exact Liveness**:
  - Local-step partial-order reduction (POR) over receiver-FIFO mailboxes.
  - `choose(n)` value-class symmetry collapsing (threshold predicates & opaque equality-only IDs).
  - **Emerson-Lei SCC fair-cycle liveness**: on-the-fly lasso checks + post-exploration SCC analysis over non-cold states under weak scheduling + choice fairness (emitting replayable lasso schedules).
- **Minimal Counterexamples & Hybrid Search**:
  - **Post-bug trace shrinking / bounded IDDFS** by default (produces short, LLM-friendly counterexamples for both safety and liveness without BFS memory blowup).
  - Optional **memory-capped, safety-only `--bfs`** over canonical byte states.
  - **`Auto` hybrid scheduler**: starts exhaustive (proving small finite models), seamlessly hands off to adaptive multi-arm portfolio (guided feedback + deliberate delays + PCT + interleaved DFS) when frontiers stall.
  - Code coverage (statement, branch, atomic condition, transition pairs) + mutation testing + `expect-bug` negative controls.

#### 3.2 Fest Feedback & Scenario Coverage Parity
- All 4 timeline representations (`Pairwise`, `KGram`, `Causal`, `Hybrid`), MinHash/novelty corpus, `ScenarioComplianceObserver`, `ScenarioSteering`, and `p merge-scenario-coverage`.

#### 3.3 `PObserve` on `p-vm` (`p-observe-core` + `p-observe-io` + `p-emit`)
- `p-observe-core`: Pure deterministic `spec`-monitor execution on `p-vm`, k-way merge / windowed event sequencer, key-partitioned parallel streams.
- `p-observe-io`: Batch files (`TEXT`/`JSON`/`NDJSON`), live `--stdin`, optional TCP socket server, and declarative parser configs.
- `p-emit`: Lightweight zero-checker event emitter crate (`serde` + `serde_json` only) for application unit tests & production logs.
- Restore Rust ports of the 6 `TestCase2Parser`..`TestCase7Parser` harnesses (from `git show master:Src/PObserve/...`) to validate all **279** files in `Tst/ObserveFixtures/`.

#### 3.4 `p-vm` ↔ `PLean.step` CI Differential Conformance Suite
- Executes shared verifiable-subset protocols step-by-step on both Rust `p-vm` and compiled `PLean.step`, asserting identical state transitions and error outcomes on every commit to prevent dual-semantics drift.

**Phase 3 Exit Gate**: `Tst/PortfolioTests`, `eval/fest-scenario-coverage`, `Tst/ObserveFixtures`, and the `p-vm` ↔ `PLean.step` differential conformance suite all pass in CI.

---

### Phase 4 (Priority #3): `p-lsp`, `p fmt`, Rust Foreign SDK & Research

1. **`p-lsp` (`tower-lsp`)**: Incremental multi-error diagnostics, `p-lint` quick-fixes, hover types, go-to-definition, find-references, and symbol rename across `.pproj` workspaces (VS Code / Cursor / Neovim).
2. **`p fmt`**: Idempotent, comment-preserving canonical P formatter leveraging `p-syntax`'s `TriviaMap`.
3. **Rust Foreign Code SDK**:
   - Primary: `ForeignType: Clone + Eq + Hash` (+ canonical byte encoding) and `ForeignRegistry` traits for in-process `cargo test` embedding.
   - Optional CLI runner for `.rs` foreign files: isolated XDG cache dir, explicit `[workspace]` header, thin `p-foreign-abi` crate, **strictly gated behind `--allow-foreign`** for security against untrusted LLM-generated `.pproj` projects.
4. **Opt-in Extensions**: Safety-only `UnorderedBag` transport (matching `PLean .bag`, disabling FIFO-specific POR) and opt-in scalarset-gated machine-ID symmetry research milestone.

**Phase 4 Exit Gate**: LSP integration tests green; `p fmt` idempotent & comment-preserving across all tutorials; `Tutorial/PriorityQueue` and `Tutorial/2_TwoPhaseCommit` pass with Rust foreign code.

---

## 4. Reference Commands for Future Sessions

```bash
# Workspace checks (must stay green on every commit)
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# Inspect legacy .NET/Java files from master without switching branches
git show master:Src/PCompiler/CompilerCore/Parser/PParser.g4
git show master:Tst/UnitTests/TypeChecker/MultiErrorAcceptanceTest.cs
git show master:Src/PObserve/PObserveRegressionTesting/src/main/java/pobserve/testing/parsers/

# Run legacy .NET P oracle (if installed at ~/.dotnet/tools/p)
p compile --strict-errors
```
