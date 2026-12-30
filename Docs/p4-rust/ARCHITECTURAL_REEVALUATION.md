# Architectural Re-Evaluation: P 4.0 in Rust, Checker Placement (PChecker / PEx / PObserve / PLean), and Lean-Embedding vs. Rust-First

**Date**: 2026-12-11
**Revision**: v2 (incorporating independent 2-Reviewer factual verification & adversarial formal-methods/systems audit)
**Scope**: Comprehensive re-evaluation of `rust_p_migration_study.md`, `rust_p_implementation_plan.md`, the `p4-rust` branch (`67c3318`) & uncommitted Milestone 1 scaffold, legacy `P` (`master` @ `05038c89`), `PLean` (`/home/antigravity/p-org/PLean`), `PeasyAI` (`/home/antigravity/p-org/P/Src/PeasyAI`), and `SnapPea` (`scratch/snappea`).

---

## Executive Summary (Conclusions First)

1. **Lean-Embedding (`PLean`) vs. Rust-First: Rust-first is decisively the right primary architecture for P 4.0, with `PLean` integrated as an external deductive verification backend (`p-backend-plean`) — NOT as the primary P host language.**
   - Even granting the strongest formal-methods steel-man for Lean-embedding (single verified semantics, Lean 4 native C compilation + kernel-checked `@[csimp]`/`ExecWorld` container refinement), **Rust-first wins on systems-level checker engineering, full P language/ecosystem parity today, toolchain weight, and millisecond PeasyAI/LLM iteration loops.**
   - `PLean` (12,451 LOC Lean 4.36.0 library + `lean-crush` + z3 4.15.4 / cvc5 1.3.4) delivers Lean-kernel-checked **unbounded safety proofs** up to Raft and EPaxos\* — a guarantee concrete model checking can never replace — but lacks `.p`/`.pproj` parsing, `spec observes` execution (`World.commit` ignores `hs.obs`), liveness (`hot`/`cold`), the entire P module system (used in 80% of Tutorials), machine-local `fun`, `new M(x)` expressions, nested `receive`, and explicit-state BMC (Phase P6 unbuilt), while real consensus proofs require 104–264 invariants, 600–3,140 LOC of manual Lean lemmas, and 2–2.5 hours cold verification time.
   - `SnapPea` (58,024 LOC Rust, `MIT OR Apache-2.0`) empirically proves a Rust compiler + fused stack bytecode VM achieves full `.p`/`.pproj` parity (424/424 compiler tests, 249/249 checker tests, Fest feedback/scenarios, 192/192 PObserve runs) at **~105× the speed of `.NET` P** (1.8s vs. 189s on 6 tutorials) in a zero-dependency binary + ~1 MB WASM build.
   - Because Rust and Lean maintain two execution semantics (`p-vm` vs. `World.lean`), **a dedicated Semantic Fidelity Contract + CI differential conformance suite (`p-vm` ↔ `PLean.step`) is mandatory** to close the trust gap (catching real divergences already present today, such as `choose(n)` returning `[0, n]` inclusive in `PLean` vs. `[0, n-1]` exclusive in `P`).

2. **Where All the Checkers Go (Do NOT port `PChecker` and `PEx` as separate checkers; DO NOT port `PLean` into Rust):**
   - Legacy `P` (`master`) actually maintains **4 compiler backends**: **PChecker** (C#/.NET Coyote fork, 25.9K + 2.0K LOC), **PEx** (Java 17 explicit-state checker, 9.6K + 3.4K LOC), **PObserve** (Java 17 runtime/log monitor, 13.7K + 3.0K LOC), and **PVerifier** (C# → **UCLID5**, 2.2K LOC — *not* Boogie/Viper as the prior study claimed).
   - **Unify `PChecker` and `PEx`'s *search paradigms* onto ONE threadless, receiver-FIFO Rust bytecode VM (`p-vm` + `p-checker`)**: Legacy P only built Java `PEx` as a separate compiler/runtime because Coyote's C# `async Task` + OS-thread model cannot snapshot or hash machine stacks. A threadless Rust VM with explicit call/continuation frames supports BOTH stateless/guided strategies (PChecker + Fest) AND explicit stateful exhaustive search (PEx + POR + value symmetry + Emerson-Lei liveness) + `Auto` hybrid handoff over **100% of P** — while intentionally **dropping PEx's legacy Java `SenderQueue` head-of-line blocking quirk**.
   - **Run `PObserve` on the exact same `p-vm`** (`p-observe-core` + OS I/O adapters + `p-emit`): A P `spec` monitor is simply the synchronous deterministic subset of `p-vm` stepped over parsed event streams (offline files, live stdin, optional TCP socket mode, in-process Rust test SDK).
   - **Keep `PLean` external in Lean 4 and bridge cleanly via `p-backend-plean` (`p-plean-emit` + `lake` runner)**: Emit a read-only `Protocol.lean` (`pmodule M ... end M` — **WITHOUT `#gen_module M`**!) so `--auto` mode runs `AutoVerify.lean`, while complex consensus protocols use `PLean`'s native 3-layer `EnvExtension` split (`Protocol.lean` → user-owned `Spec.lean` adding Lean-only `Lemma`/`Theorem`/`Proof` + `#gen_module M` → `Steps/*.lean` `Obligation`s → `Verify.lean`).

3. **Critical Re-Evaluation of Prior Study, Plan, `p4-rust` Scaffold & Delivery Order:**
   - The prior study/plan contain material factual errors (`PVerifier` misidentified as Boogie/Viper; `PEx` & Fest mischaracterized; PeasyAI scrapers overstated as ~95 KB vs. actual 41.2 KB; naive 1:1 `PLean` auto-verify claim) and contradict the actual `p4-rust` branch (`67c3318`, which already deleted `.NET`/Java, `.github/workflows/`, and `Tst/UnitTests` including `MultiErrorAcceptanceTest.cs`).
   - The uncommitted `p4-rust` scaffold (1,787 non-compiling Rust LOC) has 7 frontend defects (lossy lexer dropping trivia, multiline-string bug, no `Error` AST nodes, pervasive `String` allocs, weaker `suggest.rs`, single-span rendering, leaky crate deps) that should be fixed in **Phase 0 (3–5 days)** before writing `parser.rs`/`p-sema`.
   - **Re-sequenced Roadmap honors your exact priority order (`PLean → PeasyAI → LSP`)**: Because `p-backend-plean` depends **only** on `p-syntax` + `p-sema` HIR (zero VM/checker dependency!), **Priority #1 (`p-backend-plean`) ships in Phase 2A immediately after Phase 1**, in parallel with **Phase 2B (`p-vm` + core BugFinding + `--json` + Priority #2 PeasyAI migration)** — without waiting months for full PEx/Fest/PObserve (Phase 3) or Priority #3 `p-lsp` (Phase 4).
   - We also present an honest **3-way Build Strategy comparison (Full Clean-Room vs. Hybrid Modular SnapPea Adoption vs. Direct Fork)** so you can weigh months-to-parity against clean-room purity transparently.

---

## 1. Forensic Audit of Prior Study, Implementation Plan & `p4-rust` Branch

Direct read-only verification against `master` (`05038c89`), `p4-rust` (`67c3318`), `PLean`, `PeasyAI`, and `SnapPea` surfaced **8 concrete discrepancies and blind spots** in `rust_p_migration_study.md` and `rust_p_implementation_plan.md`:

| # | Prior Claim (`study` / `plan`) | Verified Ground Truth | Impact on Architecture |
|---|---|---|---|
| **1** | Calls legacy `PVerifier` `"Boogie/Viper"` (`study:144`) | `master:Src/PCompiler/CompilerCore/Backend/PVerifier/Uclid5CodeGenerator.cs:106,127,1095` targets **UCLID5** (`uclid` CLI + `LiteDB` proof cache), used by all **10 `.pproj` projects** across 8 dirs in `Tutorial/Advanced/` (0 regression tests). | Clarifies what `p-backend-plean` retires: UCLID5 `PVerifier`. |
| **2** | Reduces `PEx` to `"Separate JVM runtime built because PChecker cannot snapshot stacks"` (`study:33`) | `master:Src/PEx` (9,639 Java LOC + 3,354 C# CPS emitter LOC) is a threadless explicit-state checker with `dfs`/`random`/task-priority `astar` (`SearchStrategyAStar.java:9-11`, prioritized by `currChoiceNumber` over 2,000-schedule DFS tasks), `Random`/`QL` choice selector, **6 state-caching modes** (`None`, `HashCode`, `SipHash24`, `Murmur3_128`, `Sha256`, **`Exact`** via full string keys), **3 backtracking modes**, multi-threaded disk-backed `SearchTask`s, and `SenderQueue` buffers. *(Stale `CLAUDE.md:21` also mislabels PEx as "symbolic execution" — zero SMT/POR/symmetry exists in `Src/PEx`.)* | Unifying PEx's *search paradigm* requires 128-bit default + optional `--exact-state` canonical bytes, minimal-trace search, and multi-core task splitting — while deliberately dropping PEx's problematic `SenderQueue` HoL-blocking quirk. |
| **3** | Omits `PChecker`'s Fest stack & misses its worst hot-path bug | `master:Src/PChecker` has 14 files in `Strategies/Feedback/` (`FeedbackGuidedStrategy`, 4 `TimelineRepresentations`: `pairwise`/`kgram`/`causal`/`hybrid`, `ScenarioComplianceObserver`, `ScenarioSteering`, `p merge-scenario-coverage`). Worse, `PCheckerCodeGenerator.cs:478` + `JsonWriter.cs:117-122,258-320` compute **two SHA-256 hashes + `vcMap.ToDictionary` deep copies on every single event of every passing schedule**, alongside OS-thread `Monitor.Wait`/`PulseAll` context switches per step and forced `InMemoryLogger`/coverage/timeline observers! | Rust `p-vm` must keep the exploration hot loop **100% logging-free** (generate vector-clock JSON / text traces strictly via deterministic replay on bug) and maintain full Fest scenario/timeline parity. |
| **4** | Promises 1:1 HIR → `PLean` auto-verification passing `#pverify` (0 trusted axioms) across `Tutorial/Advanced/` (`plan:80-95,117`) | Direct diff of `Tutorial/Advanced/6_DistributedLock/PSrc/System.p` (41 lines) vs. `PLean/Examples/DistributedLock.lean` (117 lines) shows non-1:1 semantics (`MachineRef` erasure required inventing `grant_to_node`; `decide(...)` required; `targets`/`prove default` dropped). Real protocols (`Paxos`, `MultiPaxos`, `Raft`, `EPaxos*`) need 4–846 hand-stated `Obligation`s and up to ~3,140 LOC of manual Lean (`PLean/docs/STATUS.md`), with 28 `Raft` obligations still trusting `crushSorry`. | Replace naive 1:1 push-button expectation with a **3-layer `Protocol.lean` + companion proof workflow**, `ghost` annotations in `.p`, and auto-synthesized `MachineRef` kind invariants. |
| **5** | Oversimplifies `PObserve` (`study:144`) | `master:Src/PObserve` (13,721 Java LOC across 4 modules) includes batch checking (`TEXT`/`JSON`/`SERIALIZEDEVENTS` + k-way merge/windowed sequencer + key-partitioned parallel streams), a **TCP socket server** (`PObserveSocketServer`), and JUnit/Log4j2 adapters. `Tst/ObserveFixtures` preserves 279 files, **but commit `67c3318` deleted the 6 Java `TestCase2Parser`..`TestCase7Parser` classes** referenced by `Tst/ObserveFixtures/logs/params/`. | `p-observe` needs a clean parser/sequencer/partitioner core (`p-observe-core`) decoupled from OS I/O, ported Rust parsers for `Tst/ObserveFixtures`, and a clear Rust CLI log-parser story (NDJSON + declarative pattern config / Rust `Parser` trait). |
| **6** | Contradiction between `plan` and `p4-rust` branch (`67c3318`) | `plan:7,16,21,114` assumes coexistence under `Src/PRust/` and gates M1 on `MultiErrorAcceptanceTest`. Commit `67c3318` already deleted `.NET`/Java, `.github/workflows/`, `Bld/`, and **`Tst/UnitTests` (41 files, incl. `MultiErrorAcceptanceTest.cs`, `ScenarioCoverageTest.cs`, `FeedbackGuidedStrategyTest.cs`)**, placing `Cargo.toml` + `crates/` at root with stale `.NET` `CLAUDE.md`/`Dockerfile`. | Phase 0 must restore pinned acceptance test fixtures from `master`, add Rust CI, refresh root docs, and pin a reproducible `.NET` P differential oracle (not an unmanaged local `~/.dotnet/tools/p`). |
| **7** | Overstates PeasyAI scrapers (`~95 KB`) & puts PyO3 (`p-py`) on the critical path (`plan:11,105`) | `P/Src/PeasyAI` (`p-org/Peasy-AI` contains only `LICENSE`) uses **only** `p compile` and `p check` (BugFinding mode — zero PEx/PObserve/PLean). Actual regex scrapers are **41.2 KB** (`error_parser.py` 11.3 KB + `checker_error_parser.py` 29.9 KB; the remaining 98.7 KB in `core/compilation/` is fixers/post-processors). `environment.py:83` hard-requires `dotnet`; 20 MCP tools exist. | A **versioned `--json` / NDJSON CLI contract** (plus fast validate-only `p compile`) removes `.NET` and all 41.2 KB of scrapers cleanly in Phase 2B, deferring PyO3 indefinitely (with `p serve` stdio JSON-RPC as a cleaner future escape hatch). |
| **8** | Incomplete Rust foreign-code CLI story & unanalyzed VM concurrency limits (`plan:70-75`) | Dropping C#/Java FFI breaks **0 of 424** `Tst/RegressionTests` (436 `.p` files; note the 2 extra depth-3 entries on disk are `Feature5ModuleSystem/{StaticError,DynamicError}/comingsoon.txt`) and **0 of 10** `PortfolioTests` families — only 2 of 22 `Tutorial` projects (`PriorityQueue` `.cs`, `2_TwoPhaseCommit` `.java`). However, Rust traits alone only work in library embedding (`cargo test`), leaving CLI `.rs` loading, security gating, and `PEx` deterministic hashing unaddressed. | Make Rust library embedding (`cargo test`) primary, harden optional CLI foreign runner with XDG cache / `[workspace]` / `--allow-foreign`, and require deterministic `ForeignType: Clone + Eq + Hash` (+ canonical bytes). |

---

## 2. Deep-Dive Re-Evaluation: Lean-Embedding (`PLean`) vs. Rust-First

Answering your follow-up question directly:
> *"Also, what is the right approach here; the lean-embeding of P as done in PLean or the rust approach shown here?"*

### 2.1 Steel-Manning Lean-Embedding (`PLean` as the Primary P Framework)

To make a rigorous decision, we first construct the **strongest possible case FOR Lean-embedding**:

1. **Single Verified Semantics (Zero Semantic Gap)**: With a Rust VM (`p-vm`) and a Lean semantics (`World.lean`), a proof in `PLean` certifies `World.lean`, not `p-vm`. Any divergence in lowering, integer width, `choose(n)` bounds, or scheduling points silently weakens the link between concrete checking and unbounded proofs. In Lean-embedding, the executable `step` *is* the transition relation inside `GReachable` — zero translator, zero semantic drift.
2. **Lean 4 Native C Compilation + Kernel-Verified Data Refinement**: Lean 4 does **not** force concrete execution to run on $O(h^2)$ `PSet`/`PMap` update histories forever. Lean 4 compiles to native C with Perceus in-place reference counting (`Std.HashMap`, `Array`) and supports both **`@[csimp]` computational replacements** and **kernel-checked bisimulation refinement** (`toWorld (execStep ew c) = step (toWorld ew) c`), allowing fast mutable-feeling execution while keeping inductive update-history containers untouched for `vcgen`/SMT.
3. **Single Maintenance Surface**: Maintaining one semantics in Lean 4 avoids building and syncing both a Rust `p-sema`/`p-vm` and a `p-backend-plean` emitter.
4. **LLM Formal-Proof Trajectory**: As LLM theorem proving improves (guided by Lean's kernel + z3 counterexamples), human proof-engineering effort will decline over time, whereas bounded model checking remains fundamentally capped by state-space explosion.
5. **External `.p` Frontend in Lean 4**: Lean 4 is a general-purpose programming language — one could write a `.p`/`.pproj` parser in Lean 4 feeding `PLean`'s `EnvExtension`, eliminating the macro-DSL syntax difference.

### 2.2 Why Rust-First + External `PLean` Backend Still Decisively Wins

Even granting all five steel-man arguments, **Lean-embedding is the wrong primary foundation for P 4.0** — for four unassailable systems-engineering and product reasons:

1. **Fast container lookup is only ~10% of a production P checker**: Even with `@[csimp]` or a proven `ExecWorld`, building a modern unified P checker requires lock-sharded concurrent 128-bit/exact visited tables, `Prefix::clone_from` zero-allocation snapshot reuse, multi-core work-stealing `Portfolio`, Fest timeline MinHash + scenario steering, POR + value symmetry, Emerson-Lei SCC fair-cycle liveness, `PObserve` streaming/socket/SDK, a ~1 MB `wasm32` playground, sub-50ms incremental `p-lsp`, and native Rust foreign code. Building all of that inside Lean 4 fights Lean's runtime limits (e.g., `PLean/docs/ISSUES_PROGRESS.md:86-97` documents exit-139 segfaults under parallel Lean runs requiring `-Ktstack=262144`, silent command skips on misspelled keywords, and 10.5-hour solver timeouts), lacks a 1 MB WASM or native Rust-FFI story, and forces every everyday P developer to install Lean 4.36.0 + `lean-crush` + z3 + cvc5.
2. **Massive Full-P & Ecosystem Parity Gap Today**: `PLean` currently has **zero** `spec observes` execution (`World.lean:120-128` ignores `hs.obs`), **zero** `hot`/`cold` liveness, **zero** P module system (`compose`/`union`/`hide`/`rename`/`test`/`param` — used in 80% of `Tutorial` dirs), **zero** machine-local `fun`, **zero** `new M(x)` expressions, **zero** nested `receive`, and **unbuilt** Phase P6 BMC (`docs/ROADMAP.md:16-32`). Rebuilding full P + proven `ExecWorld` refinement + full PChecker/PEx/PObserve in Lean 4 would delay P 4.0 by years, whereas `SnapPea` already proves Rust achieves 100% `.p`/`.pproj` parity at **~105× speedup** today.
3. **Workflow Bifurcation Remains Real Even with LLMs**: Even if LLMs synthesize every Lean lemma automatically, cold verification of `Raft` and `EPaxos*` still takes **2–2.5 hours** (`PLean/docs/STATUS.md:43-44`), with `Raft` still carrying 28 `crushSorry` trusted obligations. Everyday distributed-systems design and PeasyAI's edit-compile-check-fix loop require **millisecond** feedback with **zero invariant annotations**.
4. **Rust Alone Cannot Replace `PLean` Either**: Bounded explicit-state checking (even with POR, symmetry, and millions of states) can never certify Raft or EPaxos\* for arbitrary $N$ nodes or unbounded terms. `PLean`'s Lean-kernel TCB (`GReachable` → `AllInv ∧ error = none`) provides a qualitative guarantee Rust cannot replicate.

### 2.3 Side-by-Side Comparison Matrix

| Dimension | **Option 1: Lean-Embedding (`PLean` as Primary)** | **Option 2: Rust-Only (No `PLean`)** | **Option 3 (Recommended): Rust-First Core + External `PLean` Backend** |
|---|---|---|---|
| **Guarantees** | Unbounded kernel-checked safety proofs ($\forall N$). | Fast bug-finding + bounded exhaustive safety & liveness + runtime monitoring. | **Both**: sub-second bug-finding, bounded exhaustive safety+liveness, runtime monitoring, AND Lean-kernel unbounded proofs. |
| **`.p` / Test Parity Today** | 0/424 `.p` tests (custom Lean DSL; no spec execution, liveness, modules, machine `fun`, `new` expr, nested `receive`). | 424/424 compiler, 249/249 checker, Fest, tutorials, PObserve proven by SnapPea. | **424/424** full `.p`/`.pproj` parity + verifiable subset lowered cleanly to `PLean`. |
| **Checking Performance** | Unbuilt P6 BMC; requires separate proven `ExecWorld` + native C compilation; parallel Lean stack-crash hazards. | **~105×** faster than `.NET` P (1.8s vs. 189s), zero external compile step, ~1 MB WASM. | **~105×** faster for checking/monitoring; Lean/SMT invoked only on `p verify`. |
| **Semantic Trust Gap** | Zero (single semantics). | N/A (no unbounded proofs). | **Mitigated explicitly** via §4.1 Semantic Fidelity Contract + CI `p-vm` ↔ `PLean.step` differential conformance suite. |
| **PeasyAI / IDE Velocity** | Heavyweight toolchain; minutes–hours proof loop; slow Lean elaboration for non-proof edits. | Millisecond `--json` diagnostics, minimal counterexamples, lints, fast `p-lsp`. | Millisecond Rust inner loop + optional `p verify` formal proof escalation on the same `.p` source. |

**Verdict**: Adopt **Option 3 (Rust-First Core + External `PLean` Deductive Backend)**, and explicitly invest in the **Semantic Fidelity Contract (§4.1)** so the steel-man's one valid critique (dual-semantics drift) is systematically eliminated.

---

## 3. Where All the Checkers Go (PChecker, PEx, PObserve, PLean)

Answering your core question directly:
> *"where does all the checkers go in, would we port the PChecker, the PEx and PLean as different checkers?"*

### 3.1 Disposition of Every Checker & Backend

| Legacy System (`master` @ `05038c89`) | Actual Architecture & Scope | Port as Separate Checker? | P 4.0 Destination |
|---|---|---|---|
| **`PChecker`** (`Src/PChecker`, 25.9K C# LOC + 2.0K emitter) | Stateless systematic concurrency bug-finder (vendored Coyote fork): Random, PCT, FairPCT, POS, Probabilistic, Fest Feedback (`pairwise`/`kgram`/`causal`/`hybrid` timelines + `scenario` steering + `merge-scenario-coverage`), RL, Replay, fair temperature liveness. Slow from OS-thread `Monitor.Wait`/`PulseAll`, always-on double SHA-256 `JsonWriter`, forced `InMemoryLogger`/observers, and single-core execution. | **NO** — unify with PEx on `p-vm` | **`p-checker` (stateless & guided strategies)** on shared receiver-FIFO `p-vm` + multi-core adaptive `Portfolio` + lazy replay-only trace/JSON generation. |
| **`PEx`** (`Src/PEx`, 9.6K Java LOC + 3.4K CPS emitter) | Threadless explicit-state model checker: `dfs`/`random`/task-priority `astar`, `Random`/`QL` choice selector, 6 state-caching modes (`Murmur3_128`, `Exact`, ...), 3 backtracking modes, multi-threaded disk-backed `SearchTask`s, `SenderQueue` buffers. **Zero** SMT/POR/symmetry; hot-at-termination liveness only (`skipLiveness=true` when pruned); dropped module system, `receive` in loops, `null` events, scenarios. | **NO** — unify search paradigm with PChecker on `p-vm` | **`p-checker` (stateful explicit-state engine)** on the **exact same receiver-FIFO `p-vm`** over 100% of P: `DFS`/`RandomDFS`, post-bug trace shrinking/IDDFS + capped safety-only `--bfs`, **128-bit default + `--exact-state`**, POR + value symmetry, **Emerson-Lei fair-cycle liveness**, and **`Auto` hybrid handoff**. **Drop `SenderQueue` HoL-blocking quirk.** |
| **`PObserve`** (`Src/PObserve`, 13.7K Java LOC + 3.0K emitter) | Offline batch, TCP socket-streaming, and JUnit/Log4j2 runtime verification of logs against P `spec` monitors (parsers, k-way merge/windowed sequencers, partitioned parallel streams). | **Separate crate, SAME `p-vm`** | **`p-observe-core`** (pure deterministic `spec`-monitor VM runner + sequencer/partitioner) + OS I/O CLI/socket adapter + **`p-emit`** (lightweight Rust/NDJSON emitters), verified on `Tst/ObserveFixtures` (with ported Rust fixture parsers). |
| **`PVerifier`** (`Backend/PVerifier`, 2.2K C# LOC) | UCLID5 deductive verifier + LiteDB cache (`Tutorial/Advanced/`). | **RETIRE** | Replaced by **`p-backend-plean`**. |
| **`PLean`** (`p-org/PLean`, 12.5K Lean 4 LOC) | Lean 4.36.0 deductive verifier (`Std.WP`/`vcgen` + `lean-crush` + z3/cvc5) for unbounded safety proofs. | **YES — keep separate in Lean 4!** | External Lean 4 verifier integrated via **`p-plean-emit`** (pure HIR → `Protocol.lean`) + **`p-backend-plean`** (`lake` runner + JSON CEX parser). |

### 3.2 Why Unifying PChecker + PEx on One Receiver-FIFO VM Works (and What NOT to Carry Over)

1. **Historical Split Eliminated**: Legacy P only built Java `PEx` + a 3.3K LOC CPS compiler pass because C# Coyote's `async Task` call stacks cannot be snapshotted or hashed. A Rust bytecode VM with explicit call/continuation frames makes state cloning, canonical serialization, and hashing native across **100% of the P language** (including module system, `receive` in loops, `null` events, temperature liveness, and `scenario` monitors).
2. **One Canonical Transport Semantics — Receiver-FIFO**:
   - Adversarial review of `master:Src/PEx` (`PMachine.java:371-403`, `ExplicitSearchScheduler.java:206,551-569`) revealed that PEx's `SenderQueue` is **NOT** equivalent to P's receiver-FIFO mailbox: it creates cross-receiver Head-of-Line (HoL) blocking (a message to a halted receiver blocks unrelated receivers behind the same sender), sticky creator-queued `createMachine`, a separate `DeferQueue`, and unsound `skipLiveness = true` on cache hits.
   - Standardizing `p-vm` on **receiver-FIFO actor mailboxes** (matching PChecker, SnapPea, and `PLean`'s `.fifo`!) ensures that POR, value symmetry, PCT/POS, Fest, Emerson-Lei fair-cycle liveness, and **`Auto` hybrid handoff** (start exhaustive → prove if bounded, seamlessly fall back to multi-core portfolio if not) are all **mutually sound** over one semantics.
   - Optional **`UnorderedBag`** transport (for alignment with `PLean .bag` or lossy/reordering network studies) should be scoped strictly as an **opt-in safety-only transport** that disables receiver-FIFO-specific POR until independently proved sound.

### 3.3 Clean-Room Rust Workspace Architecture (Strictly Layered, WASM-Clean)

Fixing SnapPea's 51.9K-LOC monolithic `crates/snappea` crate — and enforcing strict zero-I/O boundaries so `p-lsp`, `p-plean-emit`, and `wasm32` stay lightweight and cleanly isolated:

```
                    ┌──────────────────────────────────────────┐
                    │         .p / .pproj Source Files         │
                    │  (Executable P + Verifier/Ghost Syntax)  │
                    └────────────────────┬─────────────────────┘
                                         │
                        ┌────────────────▼────────────────┐
                        │        p-span / p-diag          │ ← Zero-dep leaf: Span, SourceMap,
                        └────────────────┬────────────────┘   multi-label Diagnostic, JSON schema
                                         │
              ┌──────────────────────────┼──────────────────────────┐
              ▼                          ▼                          │
  ┌───────────────────────┐  ┌───────────────────────┐              │
  │       p-syntax        │  │       p-project       │              │
  │ Trivia side-table,    │  │ .pproj XML + Host-    │              │
  │ Error-recovering AST, │  │ abstracted discovery  │              │
  │ SmolStr, p fmt        │  │ (→ p-driver, not sema)│              │
  └───────────┬───────────┘  └───────────┬───────────┘              │
              ▼                          │                          │
  ┌───────────────────────┐              │                          │
  │     p-sema (HIR)      │ ← Zero I/O   │                          │
  │ Multi-error types,    │   (WASM-safe)│                          │
  │ modules, verifier &   │              │                          │
  │ ghost annotations     │              │                          │
  └───┬─────────┬───────┬─┘              │                          │
      │         │       │                │                          │
      ▼         ▼       └────────────────┼───────────────────────┐  │
 ┌────────┐ ┌───────┐                    │                       ▼  │
 │ p-lint │ │ p-vm  │ (Zero I/O,         │              ┌──────────────────┐
 │ (pure) │ │ Arc<  │  explicit frames,  │              │  p-plean-emit    │
 └────┬───┘ │ Code>,│  canonical bytes,  │              │  (pure HIR →     │
      │     │ replay│  zero hot logging) │              │   Protocol.lean) │
      │     └──┬──┬─┘                    │              └────────┬─────────┘
      │        │  │                      │                       │
      │   ┌────┘  └──────────┐           │                       │
      │   ▼                  ▼           │                       │
      │ ┌──────────────┐  ┌─────────────────┐                    │
      │ │  p-checker   │  │ p-observe-core  │                    │
      │ │ (Zero I/O)   │  │ (Zero I/O spec  │                    │
      │ │ • PChecker + │  │  VM, sequencer, │                    │
      │ │   Fest/Scen. │  │  partitioner)   │                    │
      │ │ • PEx (DFS,  │  └────────┬────────┘                    │
      │ │   128b/Exact,│           │                             │
      │ │   POR, Sym,  │           │                             │
      │ │   Emerson-Lei│           │                             │
      │ │ • Auto + Mut │           │                             │
      │ └──────┬───────┘           │                             │
      └────────┴────────┬──────────┴─────────────┬───────────────┘
                        ▼                        │
         ┌─────────────────────────────┐         │
         │  p-driver (Host-abstracted) │ ◄───────┘ (p-project feeds here)
         │  NativeHost / MemHost / WASM│
         └──────┬───────────────┬──────┘
                │               │
    ┌───────────▼──────────┐  ┌─▼──────────────────────────────────┐
    │  p-lsp (IDE Server)  │  │  OS I/O Adapters & Entrypoints     │
    │  (p-driver+p-project │  │  • p-backend-plean (lake runner)   │
    │   +p-syntax+p-lint)  │  │  • p-observe-io (files/stdin/TCP)  │
    └──────────────────────┘  │  • p-emit (lightweight monitors)   │
                              │  • p-cli (p + --json + compat)     │
                              │    (depends ONLY on p-driver + IO) │
                              └────────────────────────────────────┘
```

### 3.4 Baseline Parity vs. Genuine Architectural Upgrades Over SnapPea

To keep our engineering assessment 100% honest, we separate **capabilities SnapPea already achieves (baseline parity targets)** from **genuine architectural upgrades in P 4.0**:

- **Already in SnapPea (Baseline Parity Requirements — NOT new upgrades)**:
  - Full `.p`/`.pproj` parsing & module algebra (`424/424` compiler tests, `249/249` checker tests).
  - Fused stack bytecode VM + CoW `SlotSet`/`SlotMap` + `Prefix::clone_from` snapshot reuse + `mimalloc`.
  - **Fest feedback-guided steering, all 4 timeline representations (`Pairwise`/`KGram`/`Causal`/`Hybrid`), scenario coverage, and `merge-scenario-coverage`** (`timeline.rs:13-22`, `compat/mod.rs:36`, `docs/compatibility.md:36,80`).
  - `Unhashed` dead-state projection, local-step POR, `choose(n)` value-class symmetry, Emerson-Lei fair-cycle liveness, `Auto` hybrid handoff, mutation testing, `PObserve`, and `wasm32` playground.
- **Genuine Architectural Upgrades in P 4.0**:
  1. **Strict Crate Modularization + `p-span`/`p-diag`**: Splits SnapPea's 51.9K-LOC monolith so `p-lsp`, `p-lint`, `p-plean-emit`, and `wasm32` stay decoupled and compile fast.
  2. **Trivia-Preserving, Error-Recovering Frontend (`p fmt` + `p-lsp`)**: Lightweight byte-offset trivia side-table + `Error` AST recovery nodes + `SmolStr` + multi-span diagnostics from Day 1.
  3. **First-Class `PLean` Deductive Backend (`p-plean-emit` + `p-backend-plean`) + `ghost` Annotations**: SnapPea rejects verifier syntax in `sema`; P 4.0 unifies executable P and verifiable P in one typed HIR.
  4. **128-Bit Default + Optional `--exact-state` Visited Store + Canonical `Box<[u8]>` Encoding**: Eliminates SnapPea's 64-bit hash birthday-collision risk ($P_{\text{collision}} \approx 1.5 \times 10^{-25}$ at $10^7$ states for 128-bit `u128`). Defining a compact `Send` canonical byte representation (`Box<[u8]>`) cleanly solves cross-thread exact state keys, cross-thread task/prefix work-stealing, and optional disk spilling while keeping thread-local `Rc` fast in the inner VM loop (and `Arc<Code>` eliminates per-worker recompilation). *Caveat*: `--exact-state` uses 50×–200× more RAM than 128-bit hashes and must either disable `Unhashed` projection or explicitly report exact-modulo-projection.
  5. **Minimal Counterexample Mode (DFS + Post-Bug Shrinking / IDDFS + Capped Safety-Only `--bfs`)**: SnapPea is DFS-only (producing long bug traces). True step-level BFS explodes memory ($O(b^d)$ frontier: 500K states × 2–4 KB = 1–2 GB) and breaks lasso liveness; therefore P 4.0 should provide **post-bug trace shrinking / bounded iterative-deepening** by default (works for both safety & liveness, ideal for PeasyAI LLM context!) plus an optional **memory-capped, safety-only `--bfs`** over canonical byte states.
  6. **PeasyAI-First Versioned `--json` / NDJSON Contract + Fast `p compile` Compat**: SnapPea dropped `p compile`; P 4.0 keeps fast validate-only `p compile` + versioned `--json` schemas.
  7. **Future Research Milestone — Opt-In Machine-ID / Replica Symmetry**: Explicitly scoped as opt-in and gated on sound static scalarset/ID-obliviousness analysis (because arbitrary `seq[machine]` indexing or creation-order dependence makes blind replica canonicalization unsound).

---

## 4. Deep-Dive Engineering Decisions & Risk Mitigations

### 4.1 Semantic Fidelity & Conformance Contract (`p-vm` ↔ `PLean`)

To close the formal-methods trust gap identified in our Lean-embedding steel-man (§2.1), `p-backend-plean` and `p-vm` must adhere to an explicit **Semantic Fidelity Contract** addressing **6 verified divergences** present in `P` and `PLean` today:

| # | Semantic Area | `P` / Rust `p-vm` | `PLean` (`World.lean` / `Handler.lean`) | Required Mitigation |
|---|---|---|---|---|
| **1** | **`choose(n)` bounds** | `[0, n-1]` exclusive (`StateMachine.cs:196,326-332`; error if `n <= 0` or `> 10000`) | `[0, n]` **inclusive** (`Handler.lean:109-112`; error if `n < 0`) | **Settled 2026-12-30: P 4 includes `n`, as `PLean` does, so nothing is adjusted.** Earlier plan: lower `choose(n)` in `p-plean-emit` to `assert (n > 0); choose (n - 1)` OR align `PLean.H.chooseInt` upstream. |
| **2** | **Integer width** | 64-bit signed `i64` (`PInt.cs:8`) | Unbounded mathematical `Int` ($\mathbb{Z}$) | Explicitly document $\mathbb{Z}$ assumption in `p verify` output; offer optional `--check-i64-bounds` obligations for bounded-int models. |
| **3** | **Handler atomicity & rollback** | PChecker schedules mid-handler on `send`/`create` (`ControlledRuntime.cs:497,622`) and runs `goto` entries synchronously | Atomic `commit` at handler exit (rolls back `out`/`spawn` on error); `goto` entry deferred to separate `.control m` step (`World.lean:120-186`) | Document the atomicity boundary for the verifiable subset (pure/handler-atomic P models); verify equivalence on non-reentrant handlers via differential testing. |
| **4** | **Network buffer lattice** | Receiver-FIFO (`PerReceiverFifo`, canonical P 4.0) | `.fifo` (per-destination FIFO) and `.bag` (arbitrary reordering), with `fifo ⊆ bag` proved (`Theorems.lean:11`) | Standardizing `p-vm` on receiver-FIFO aligns directly with `PLean .fifo` (and `.bag` covers all transports). Dropping `PEx SenderQueue` eliminates the incomparable transport hazard (`PLean .fifo` does NOT imply `SenderQueue`). |
| **5** | **Initialization (`Main` vs `init-holds`)** | Concrete `Main` test driver spawns machines | Arbitrary initial world satisfying `init-holds` | In `p-vm`, optionally assert decidable `init-holds` predicates right after `Main` setup so concrete tests confirm the proof's initial-state assumption. |
| **6** | **`foreach` iteration order** | Rust insertion / deterministic slot order | `PSet.support` reverse-dedup history order (`Containers.lean:36-39`) | Lint/warn in `p-sema` verifiable subset when a `foreach` body is order-dependent. |

**CI Conformance Gate**: Add a **differential step-conformance test suite** (Phase 3) that executes shared verifiable-subset protocols step-by-step on both `p-vm` and compiled `PLean.step`, asserting identical state transitions and error outcomes on every commit.

### 4.2 `p-backend-plean` Companion-Proof Lifecycle & `.p` vs. `.lean` Boundary (Priority #1)

Independent inspection of `PLean/Examples/PingPong/Top.lean:8-19`, `Examples/Raft/Model.lean:47-50,313,390`, and `Commands/Obligations.lean:59-60,150` exposed a critical rule: **calling `#gen_module M` inside generated code finalizes `pmodule M` and prevents companion Lean files from adding `invariant`, `Lemma`, `Theorem`, `Proof`, `paxiom`, or `init-holds` fragments!**

**Correct 3-Layer Generation Architecture**:
1. **Layer 1 — Generated Read-Only `Protocol.lean`** (emitted by `p-plean-emit`): Contains **ONLY** `pmodule M ... end M` (types, events, machines, handlers, `ghost` events/fields, auto-synthesized `MachineRef` kind-safety invariants from `p-sema` types, and any `.p`-level safety invariants) — **NEVER emits `#gen_module M`!**
2. **Layer 2 — Verification Mode Choice**:
   - **`--auto` mode** (for automatic inductive models like `DistributedLock`, `TwoPhaseCommit`, `ClockBound`): Generates `AutoVerify.lean` (`import Protocol`, `#gen_module M`, `#pwf M`, `#pverify M`), invokes `lake env lean`, and maps Lean/z3 counterexamples back to `.p` spans in unified JSON.
   - **Companion-proof mode** (for hard consensus models like `Paxos`, `MultiPaxos`, `Raft`, `EPaxos*`): User/LLM owns `Spec.lean` (`import Protocol`, extends `pmodule M` with Lean-only `Lemma`/`Theorem`/`Proof`/`paxiom`/`init-holds`, then runs `#gen_module M`), `Lemmas.lean` + `Steps/*.lean` (manual `Obligation` proofs), and `Verify.lean` (`#pverify M`). Re-running `p export --lean` updates ONLY `Protocol.lean` and **never clobbers hand-written proofs**.
3. **Clear `.p` vs. `.lean` Boundary & Syntax Decision**:
   - **In `.p` (`p-syntax` + `p-sema`)**: Protocol state machines, typed machine refs (auto-lowered to `is_<Machine>` invariants, eliminating manual boilerplate like `DistributedLock.lean:90-91`'s `grant_to_node`), first-class **`ghost` declarations/sends/fields** (stripped by `p-vm` so concrete checking pays zero state bloat; emitted to `Protocol.lean` for Raft-style ghost history), and top-level safety invariants.
   - **In `.lean` (companion files)**: Deep inductive `Lemma` hierarchies, custom `Obligation` tactics, and Lean-only helper proofs.
   - **Verification syntax delta (`PVerifier` vs. `PLean`)**: Adopt a clean P 4.0 verification syntax aligned with `PLean` (`init-holds`, `invariant`, `ghost`, `axiom`/`paxiom`, `Theorem`/`Lemma`/`Proof`) while supporting legacy `Tutorial/Advanced/` keywords (`init-condition`, `targets`, `is`, `prove default`) via parser/lowering compatibility aliases in `p-plean-emit`.
   - **Known edit-stability hazard**: `PLean/Commands/Obligations.lean:60,150` currently names `receive` obligations positionally (`<M>.<S>.recv<k>_<ev>`), so inserting a `receive` shifts `<k>`. Recommend adding optional named `receive` labels upstream in `PLean`.

### 4.3 Build Strategy Decision: Full Clean-Room vs. Hybrid SnapPea Adoption vs. Direct Fork

Now that our audit confirmed SnapPea (`MIT OR Apache-2.0`, 58,024 LOC) **already achieves exact parity on Fest feedback, all 4 timeline reprs, `merge-scenario-coverage`, PEx exhaustive + POR + value symmetry + Emerson-Lei liveness, and PObserve**, you should see the honest 3-way engineering trade-off before committing months of implementation effort:

| Option | Description | Pros | Cons / Risks |
|---|---|---|---|
| **Option A: Full Clean-Room Rewrite** *(Your stated preference #1)* | Build every crate (`p-syntax` through `p-checker` & `p-observe`) from scratch in `p-org/P`, taking architectural lessons from SnapPea. | 100% clean-room IP/ownership; cleanest crate boundaries & `p-syntax` from Day 1; zero legacy SnapPea idioms. | **Highest schedule cost**: rewriting ~35–45K LOC of subtle P semantics (module algebra, value cloning/equality, defer/receive/goto/raise, Fest MinHash, POR, Emerson-Lei SCC, golden trace parity) takes months before reaching full Phase 3 parity (though Phase 2A `p-backend-plean` ships right after Phase 1!). |
| **Option B: Hybrid (Clean-Room Frontend/Ecosystem + Modularized SnapPea Engine)** | Build `p-span`, `p-syntax` (lossless trivia + error recovery), `p-project`, `p-sema` (with verifier & `ghost` HIR), `p-plean-emit`/`p-backend-plean`, `p-driver`, `p-cli` (`--json`), and `p-lsp` **100% clean-room**; adapt & modularize SnapPea's permissively licensed (`MIT OR Apache-2.0`) bytecode VM + checker + observe core into `p-vm`/`p-checker`/`p-observe-core` (with full upstream license attribution), then upgrade to 128-bit/exact + shrinking/BFS. | Delivers clean-room frontend, `PLean`, `PeasyAI`, and `LSP` **AND** full 424/424 + Fest + PEx + PObserve parity in a fraction of the calendar time; avoids re-debugging 50+ subtle P runtime edge cases. | Introduces third-party MIT/Apache-2.0 attributed code into `p-org/P` (requires adapter layer between clean-room `p-sema` HIR and SnapPea's bytecode IR). |
| **Option C: Direct Fork & Refactor of SnapPea** | Fork `snappea` directly into `p-org/P` and bolt on `p-backend-plean`, PeasyAI `--json`, and `p-lsp`. | Fastest to 100% checking parity (days). | Inherits SnapPea's 51.9K-LOC monolith and lossy lexer/no-recovery AST, requiring heavy frontend surgery before `p fmt` and `p-lsp`. |

**Recommendation**: Because **Option A (Full Clean-Room)** is your stated preference AND our re-sequenced roadmap (§5) delivers **Priority #1 (`p-backend-plean`) right after Phase 1** (without waiting for the full checker!), Option A is completely viable **provided** you accept the multi-month Phase 2B/3 runtime parity investment. If time-to-parity on full PChecker + PEx + PObserve becomes the bottleneck, **Option B (Hybrid)** is a strictly better fallback than Option C because it preserves a 100% clean-room frontend, `PLean` backend, and `p-lsp`.

### 4.4 Fixing the Uncommitted `p4-rust` Scaffold & Branch Hygiene (Phase 0)

The uncommitted Milestone 1 scaffold (1,787 Rust LOC, non-compiling — missing `lib.rs`, `parser.rs`, and all other crate `src/` dirs) has **7 concrete structural defects** that should be refactored **now** (estimated **3–5 days** of careful design & tests, before any downstream code depends on it):
1. **Trivia preservation**: Replace lossy `skip_ws_and_comments` (`lexer.rs:211-249`) with a lightweight **comment/trivia side-table indexed by byte offset** (Go `CommentMap` / Zig `Ast` style — 100% lossless for `p fmt` and LSP doc comments at ~1/5th the complexity of full `rowan` green/red CSTs).
2. **Multiline strings**: Fix `lexer.rs:299-301` to permit multiline strings matching `master:PLexer.g4:125-128`.
3. **Error-recovery AST**: Add `Error` variants (`Expr::Error`, `Stmt::Error`, `TypeExpr::Error`, `TopDecl::Error`) for multi-error semantic analysis & LSP resilience.
4. **String allocation**: Replace pervasive heap `String` in `Ident` with **`SmolStr`** (stack-inline up to 23 bytes, `Arc` beyond, `Send + Sync`, zero `&Interner` threading needed in `p-syntax` diagnostics/LSP; `p-sema` interns resolved `MachineId`/`EventId`/`VarId` indices).
5. **Typo suggestions**: Upgrade `suggest.rs` from case-sensitive plain Levenshtein to case-insensitive Damerau-Levenshtein with length-proportional threshold.
6. **Multi-span diagnostics**: Extract `p-span` / `p-diag` leaf crate supporting primary + secondary labels (needed for duplicate declarations and expected-vs-actual type mismatches).
7. **Crate hygiene**: Decouple `p-project` from `p-syntax`; make `p-cli` depend only on `p-driver` + I/O adapters; apply `unsafe_code = "forbid"` per crate rather than workspace-wide.

**Branch hygiene (`p4-rust` @ `67c3318`)**: Restore `MultiErrorAcceptanceTest` and `ScenarioCoverageTest`/`FeedbackGuidedStrategyTest` specs from `master:Tst/UnitTests` as Rust test fixtures, port the 6 deleted Java `TestCase*Parser`s from `master:Src/PObserve` for `Tst/ObserveFixtures`, add a Rust GitHub Actions workflow (`cargo test`, `clippy`, `fmt`), update stale `.NET` `CLAUDE.md`/`README.md`/`Dockerfile`, and pin a reproducible `.NET` P Docker/CI image from `master` as a differential oracle.

### 4.5 Rust Foreign Code & PeasyAI Contracts

- **Rust Foreign Code (0 of 424 RegressionTests, 0 of 10 PortfolioTests, 2 of 22 Tutorials)**:
  - **Primary path (Library Embedding / `cargo test`)**: Clean `ForeignType` + `ForeignRegistry` traits in `p-vm` (native Rust compile-time safety, zero subprocess/build overhead).
  - **Mandatory `PEx` Soundness Contract**: Every `ForeignType` MUST implement deterministic `Clone + Eq + Hash` (plus canonical byte encoding for `--exact-state`), otherwise foreign values silently corrupt PEx visited-state caching and deterministic replay.
  - **Optional CLI Runner (`p check` with `.rs` foreign files)**: Use an isolated XDG cache directory (never inside read-only project trees), emit an explicit `[workspace]` header to prevent parent Cargo workspace collisions, link a thin `p-foreign-abi` crate, and **gate behind an explicit `--allow-foreign` flag** so PeasyAI / untrusted LLM-generated `.pproj` projects cannot execute arbitrary Rust `build.rs` or foreign code by default.
- **PeasyAI Contract (`P/Src/PeasyAI`; `p-org/Peasy-AI` is LICENSE-only)**:
  - Keep a fast validate-only **`p compile`** command (parse + type-check + lint, exit 0 + `"Compilation succeeded"`, zero `.NET`/Java codegen) and **`p check --list-tests`** for zero-breakage transition.
  - Ship a **versioned `--json` / NDJSON schema**:
    - Stream progress/results as **NDJSON** with clean `SIGTERM`/timeout JSON summaries (never lose partial results when PeasyAI kills a slow check).
    - Keep stdout **bounded**: return a compact structured bug summary + bounded snippet inline, and write full multi-thousand-step traces to an artifact path (preserving optional `--legacy-output` for `PCheckerOutput/BugFinding/*.trace.json` during transition).
  - Update `Src/PeasyAI` to drop the `dotnet` gate (`environment.py:83`) and retire all **41.2 KB** of console/trace regex scrapers (`error_parser.py`, `checker_error_parser.py`).
  - **Defer PyO3 (`p-py`)**: Subprocess startup of a native Rust binary is <5ms; if PeasyAI ever needs step-level interactive steering later, a **`p serve` stdio JSON-RPC** mode is far cleaner than cross-platform Python wheels + `unsafe` FFI.

---

## 5. Re-Sequenced Execution Roadmap (Strictly Aligned with Priority Order: `PLean → PeasyAI → LSP`)

Unlike the draft v1 roadmap (which blocked Priority #1 and Priority #2 behind a monolithic PEx + Fest + PObserve phase), this roadmap exploits the crate graph so **PLean** and **PeasyAI** ship on their true minimal dependencies:

| Phase | Scope & Dependencies | Key Deliverables | Hard Exit Criteria |
|---|---|---|---|
| **Phase 0: Foundations & Repo Hygiene** *(3–5 days)* | `p4-rust` hygiene + `p-syntax` foundation | Restore `MultiErrorAcceptanceTest` & `ScenarioCoverageTest` specs from `master`; add Rust CI & update `CLAUDE.md`/`README.md`; create `p-span`/`p-diag` leaf crate; refactor `p-syntax` (byte-offset trivia side-table, `Error` AST nodes, `SmolStr`, multiline strings, Damerau-Levenshtein `suggest.rs`, clean crate deps). | `cargo check --workspace` & CI green; lexer/AST unit tests pass (incl. multiline strings & comment round-trip). |
| **Phase 1: Core Compiler Frontend** | `p-syntax`, `p-project`, `p-sema` (HIR), `p-lint`, `p-driver`, `p-cli` (`p compile`) | Full `.p`/`.pproj` parser, multi-error scope/type/module checker (`compose`/`union`/`hide`/`rename`/`test`/`param`), first-class verification & `ghost` AST/HIR nodes, static lints, fast validate-only `p compile --json`. | **424/424** `Tst/RegressionTests` compiler parity + restored `MultiErrorAcceptanceTest` + all 22 `Tutorial/` & `Tutorial/Advanced/` `.pproj`s parse & type-check cleanly. |
| **Phase 2A: Priority #1 — `p-backend-plean`** *(starts immediately after Phase 1; parallel with 2B!)* | Depends **ONLY** on Phase 1 `p-sema` HIR (zero VM/checker dependency!) | `p-plean-emit` (pure HIR → read-only `Protocol.lean` **without `#gen_module M`**, auto-kind `MachineRef` invariants, `choose(n)` `[0, n-1]` lowering, `ghost` emission, legacy `PVerifier` syntax aliases) + `p-backend-plean` (`lake` runner, `--auto` `AutoVerify.lean` + 3-layer companion-proof workflow, `p verify --json`); retire UCLID5 `PVerifier`. | Automatic `#pverify` passes on supported inductive `Tutorial/Advanced/` models (`DistributedLock`, `TwoPhaseCommit`, `ShardedKV`, `LockServer`); 3-layer companion-proof workflow (`Protocol.lean` + `Spec.lean` + `Steps/*.lean`) verified on `Paxos` without clobbering manual proofs. |
| **Phase 2B: Core VM + BugFinding + Priority #2 (`PeasyAI`)** *(parallel with 2A!)* | Depends on Phase 1 HIR; zero PEx/Fest/PObserve dependency | `p-vm` (`Arc<Code>`, receiver-FIFO, explicit continuation frames, zero hot-path logging, replay-only JSON/vector-clock traces) + core `p-checker` BugFinding (`Random`, `PCT`, `FairPCT`, `POS`, `Replay`, temperature liveness, multi-core) + **`p check --json`/NDJSON** + `Src/PeasyAI` migration (drop `dotnet` gate & 41.2 KB scrapers). | 100% BugFinding `Tst/RegressionTests` (incl. `Feature5ModuleSystem` & `Liveness` skipped by legacy CI!), `Tst/CorrectLogs`, and `Tutorial/` pass at >20× speedup; **all PeasyAI tests & 20 MCP tools pass with zero `.NET` dependency**. |
| **Phase 3: Unified PEx, Fest, PObserve & Conformance** | Extends Phase 2B `p-vm`/`p-checker` + validates Phase 2A | Stateful PEx engine on `p-vm` (`DFS`/`RandomDFS`, post-bug trace shrinking/IDDFS, capped safety-only `--bfs`, 128-bit default + `--exact-state` via canonical `Box<[u8]>`, `Unhashed`, local-step POR, `choose(n)` value symmetry, Emerson-Lei fair-cycle liveness, `Auto` hybrid); Fest feedback (4 timeline reprs + `scenario` steering + `merge-scenario-coverage`); `p-observe-core`/`p-observe-io`/`p-emit` (with ported Rust fixture parsers); **`p-vm` ↔ `PLean.step` CI differential conformance suite**. | `Tst/PortfolioTests`, `eval/fest-scenario-coverage`, `Tst/ObserveFixtures` (279 files), and `p-vm` ↔ `PLean.step` differential conformance suite all pass in CI. |
| **Phase 4: Priority #3 (`p-lsp`), `p fmt`, Rust Foreign SDK & Research** | Built cleanly on Phase 0–3 foundations | `p-lsp` (incremental diagnostics, hover, go-to-def, completion, quick-fixes); comment-preserving `p fmt`; Rust foreign-code library SDK + hardened `--allow-foreign` CLI runner (deterministic `Clone + Eq + Hash` contract); optional opt-in safety-only `UnorderedBag` transport; research milestone: opt-in scalarset-gated machine-ID symmetry. | LSP integration suite green; `p fmt` idempotent & comment-preserving; `PriorityQueue` & `2_TwoPhaseCommit` tutorials pass with Rust foreign code. |

---

## 6. Evidence & Verification Trail

All findings were independently gathered by 3 Explorers and cross-verified/stress-tested by 2 Reviewers directly against the repositories (strictly read-only; zero repo files modified):
- Explorer 1 (`teamwork_preview_explorer_r1_1/handoff.md`): Audit of `rust_p_migration_study.md`, `rust_p_implementation_plan.md`, `p4-rust` (`67c3318`) & uncommitted scaffold, and `PeasyAI`.
- Explorer 2 (`teamwork_preview_explorer_r1_2/handoff.md`): Inventory of `P` `master` (`05038c89`) `PChecker`, `PEx`, `PObserve`, `PVerifier`, CLI, and test suites.
- Explorer 3 (`teamwork_preview_explorer_r1_3/handoff.md`): Deep-dive of `PLean` (Lean 4.36.0) and `SnapPea` (`scratch/snappea`).
- Reviewer 1 (`teamwork_preview_reviewer_r1_1/handoff.md`): Factual verification (reconciled `424` vs `426`, caught SnapPea Fest parity, PEx `SenderQueue`/`astar`/`Exact`, crate DAG, BFS/symmetry/ObserveFixtures) & Clean-Room vs. Hybrid vs. Fork analysis.
- Reviewer 2 (`teamwork_preview_reviewer_r1_2/handoff.md`): Formal-methods & strategic audit (Lean-embedding steel-man + `@[csimp]` correction, 6 `p-vm` ↔ `PLean` semantic divergences incl. `choose(n)` off-by-one, `Protocol.lean` 3-layer lifecycle fix, roadmap re-sequencing to honor `PLean → PeasyAI → LSP`).
