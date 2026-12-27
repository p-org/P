# P 4.0 (`p4-rust`) — Live Phase Status & Session Handoff

**Branch**: `p4-rust` (branched off `master` @ `05038c89`)
**Strategy**: Full clean-room Rust rewrite inside `p-org/P` · Rust-only foreign code · Priority order: **PLean -> PeasyAI -> LSP**
**Full Analysis**: [`ARCHITECTURAL_REEVALUATION.md`](./ARCHITECTURAL_REEVALUATION.md)
**Detailed Plan (v2)**: [`IMPLEMENTATION_PLAN.md`](./IMPLEMENTATION_PLAN.md)

---

## Current Status

| Phase | Status | Summary |
|---|---|---|
| **Phase 0: Foundations, Antigravity Setup & Repo Hygiene** | **COMPLETE** | Clean-slate branch (`67c3318`); root Cargo workspace & 7-crate DAG; `.agents/environment.json`, `.agents/rules/p4-rust.md`, `.agents/skills/p4-workflow/SKILL.md`, `/home/antigravity/env-setup.sh`; updated `CLAUDE.md` & Rust multi-stage `Dockerfile`; restored 9 pinned `MultiErrorAcceptanceTest` fixtures in `crates/p-sema/tests/multi_error_acceptance.rs`; `.github/workflows/rust-ci.yml`. |
| **Phase 1a: `p-syntax` Complete Parser & `PLean` Surface** | **COMPLETE** | Lossless `TriviaMap` lexer, `SmolStr`, multiline strings, Damerau-Levenshtein `suggest.rs`, error-recovering AST, `PLean` syntax (`paxiom`, `while`/`foreach` invariants + `done_with`/`decreasing`/`new_sends`, `≺`/`<~`, `received`, `stateOf`, `option[T]`, `ghost`), retired `refines`/`float(b,e)` (`E0090`), and full recursive-descent + Pratt `parser.rs` (`MAX_DEPTH = 128`). Verified on **436/436** `Tst/RegressionTests/` `.p` files + **83/83** `Tutorial/` & `Tutorial/Advanced/` `.p` files in <0.1s. |
| **Phase 1b: `p-project` + `p-sema` (+ `SemanticIndex`) + `p-ir` + `p compile`** | **NEXT UP** | Full `.pproj` discovery (ignoring `.*` dotfiles), arena HIR + `SemanticIndex`, multi-error `ErrorType` cascade suppression, module algebra, `param`/`twise`, `p-ir` Core P IR (module flattening + helper inlining + `Unhashed`), `p compile --json` -> **424/424** differential parity + **9/9** `MultiErrorAcceptanceTest` + **22/22** Tutorials. |
| **Phase 2A: Priority #1 — `p-backend-plean`** | **Pending Phase 1b** | Pure `p-plean-emit` (Core IR -> read-only `Protocol.lean` without `#gen_module M`, `choose(n)` `[0, n-1]` fix, auto-kind `MachineRef` invariants) + `p-backend-plean` (`--auto` + 3-layer companion proofs). Starts immediately after Phase 1b (parallel with 2B). |
| **Phase 2B: Register `p-vm` + BugFinding + Agent Gates + Priority #2 (`PeasyAI`)** | **Pending Phase 1b** | 3-address register VM (`Arc<Code>`, 16-byte `Value`, receiver-FIFO, $O(1)$ incremental `u128` hashing, zero hot logging), BugFinding, blocking `p-lint`, structural coverage, trace shrinking, canonical `CheckReport`/`ExecutionTrace` + `--json`/NDJSON; migrate `Src/PeasyAI` off `.NET` and 41.2 KB scrapers. |
| **Phase 3: Unified `PEx` + Actor DPOR + Fest + JSONL `p-observe` + Conformance** | **Pending Phase 2B** | 128-bit/`--exact-state` `Box<[u8]>`, Actor DPOR, `choose(n)` symmetry, Emerson-Lei fair-cycle liveness, `Auto` hybrid, Reduction Soundness Oracle, Fest 4 timelines, JSONL-first `p-observe` + `p-emit`, and `p-vm` <-> `PLean.step` CI conformance. |
| **Phase 4: Priority #3 — `p-lsp`, `p fmt`, Rust Foreign SDK** | **Pending Phase 3** | `tower-lsp` over `SemanticIndex`, comment-preserving `p fmt` over `TriviaMap`, Rust `ForeignType`/`ForeignRegistry` SDK + `--allow-foreign` CLI runner. |

---

## Exact Next Steps to Resume in a New Session (Sprint 2 — Phase 1b)

1. Implement full `.pproj` discovery in `crates/p-project/` (supporting `<PFile>` dirs & files, `<IncludeProject>` relative-first resolution with cycle detection, skipping hidden `.*` dotfiles, rejecting `.cs`/`.java` unless `--ignore-foreign-files`).
2. Implement `crates/p-sema/` (arena HIR, `SemanticIndex`, multi-error `DiagnosticBag` with `PType::Error` cascade suppression, Pass 1 collect -> Pass 2 type/control-flow/machine check -> Pass 3 module algebra & `param`/`twise` -> Pass 4 verification & `ghost` isolation).
3. Un-ignore and pass `crates/p-sema/tests/multi_error_acceptance.rs` (all 9 pinned strict/collecting error counts).
4. Add `crates/p-ir/` (desugared Core P IR with flattened per-test `SystemPlan`s, lifted anonymous handlers, optional helper inlining, and `Unhashed` dead-field slicing).
5. Wire `p compile [--strict-errors] [--json]` in `p-driver`/`p-cli` and pass the **424/424** differential parity test against `Tst/RegressionTests/` and all **22** `Tutorial/` projects.
