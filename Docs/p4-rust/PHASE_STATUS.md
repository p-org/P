# P 4.0 (`p4-rust`) — Live Phase Status & Session Handoff

**Branch**: `p4-rust` (branched off `master` @ `05038c89`)
**Strategy**: Full clean-room Rust rewrite inside `p-org/P` · Rust-only foreign code & Sans-I/O Rust codegen (`p-rust-emit`; C/C#/Java codegen permanently dropped) · Parallel Rust `PObserve` for cross-backend conformance · Priority order: **PLean -> PeasyAI -> PEx/Rust-Emit/PObserve -> LSP**
**Full Analysis**: [`ARCHITECTURAL_REEVALUATION.md`](./ARCHITECTURAL_REEVALUATION.md)
**Detailed Plan (v2)**: [`IMPLEMENTATION_PLAN.md`](./IMPLEMENTATION_PLAN.md)
**Multi-Agent Playbook**: [`MULTI_AGENT_PLAN.md`](./MULTI_AGENT_PLAN.md)
**Test Strategy**: [`TEST_STRATEGY.md`](./TEST_STRATEGY.md)

---

## Current Status

| Phase | Status | Summary |
|---|---|---|
| **Phase 0: Foundations, Antigravity Setup & Repo Hygiene** | **COMPLETE** | Clean-slate branch (`67c3318`); root Cargo workspace & pure DAG; `.agents/environment.json`, `.agents/rules/p4-rust.md`, `.agents/skills/{p4-workflow,p4-oracle}/SKILL.md`, `/home/antigravity/env-setup.sh`; updated `CLAUDE.md` & Rust multi-stage `Dockerfile`; restored 9 pinned `MultiErrorAcceptanceTest` fixtures; `.github/workflows/rust-ci.yml`. |
| **Phase 1a: `p-syntax` Complete Parser & `PLean` Surface** | **COMPLETE** | Lossless `TriviaMap` lexer, `SmolStr`, multiline strings, Damerau-Levenshtein `suggest.rs`, error-recovering AST, `PLean` syntax (`paxiom`, `while`/`foreach` invariants + `done_with`/`decreasing`/`new_sends`, `≺`/`<~`, `received`, `stateOf`, `option[T]`, `ghost`), retired `refines`/`float(b,e)` (`E0090`), split parser codes (`E0010–E0013`), and full recursive-descent + Pratt `parser.rs` (`MAX_DEPTH = 64`). Verified on **436/436** `Tst/RegressionTests/` + **83/83** `Tutorial/` + **15/15** `Tst/P4Tests/` `.p` files. |
| **Phase 1b (Wave 1): `p-project` + `p-sema` (+ `SemanticIndex`) + `p-ir` + `p compile`** | **COMPLETE** | Central error-code registry (`p-diag::codes` + `ERROR_CODES.md`); zero-I/O `p-project` (`ProjectFs`, `<PFile>`/`<InputFileName>`, `<IncludeProject>` cycle detection `P0003`, skipping hidden `.*` dotfiles, rejecting `.cs`/`.java` `P0004` unless `--ignore-foreign-files`); full 4-pass `p-sema` (arena HIR, `SemanticIndex`, multi-error `PType::Error` cascade suppression & `--strict-errors`, module algebra, `param`/`twise` covering arrays, verification & `ghost` isolation); frozen `p-ir` Core P IR (`SystemPlan` flattening, deterministic handler ordering, optional helper inlining, `ghost` retention, `UnhashedMask`); pure `Host`-abstracted `p-driver` & `p-cli` (`p compile [--strict-errors|-se] [--json]`). **Verified**: **424/424** `.NET` golden parity (`golden_424.json`, 0 mismatches in 0.37s), **9/9** `MultiErrorAcceptanceTest` (strict + collecting), **14/14** `Tst/P4Tests/` fixtures, **22/22** `Tutorial/` & `Tutorial/Advanced/` `.pproj`s, and automated `cargo metadata` DAG + `#![forbid(unsafe_code)]` guard. |
| **Phase 2A (Wave 2A): Priority #1 — `p-plean-emit` & `p-backend-plean`** | **NEXT UP** | Pure `p-plean-emit` (Core IR -> read-only `Protocol.lean` without `#gen_module M`, `choose(n)` `[0, n-1]` fix, auto-kind `MachineRef` invariants, deterministic `receive` order, `-- @p-span`) + `p-backend-plean` (`p export --lean`, `p verify --auto` & 3-layer companion proofs + `lake env leanchecker`). |
| **Phase 2B (Wave 2B, ∥ 2A): Register `p-vm` + BugFinding + `p-lint` + Priority #2 (`PeasyAI`)** | **NEXT UP** | 3-address register VM (`Arc<Code>`, 16-byte `Value`, receiver-FIFO, $O(1)$ incremental `u128` hashing, canonical `Box<[u8]>` codec, `TransitionMeta`, zero hot logging), BugFinding, blocking `p-lint` (`W0101`/`L0101+`), structural coverage, trace shrinking, canonical `CheckReport`/`ExecutionTrace` + `--json`/NDJSON; migrate `Src/PeasyAI` off `.NET` and 41.2 KB scrapers. |
| **Phase 3 (Wave 3): Unified `PEx` + Actor DPOR + Fest + Sans-I/O `p-rust-emit` + Parallel Rust `PObserve` + Conformance** | **Pending Wave 2B** | 128-bit/`--exact-state` `Box<[u8]>`, Actor DPOR, `choose(n)` symmetry, Emerson-Lei fair-cycle liveness, `Auto` hybrid, Reduction Soundness Oracle, Fest 4 timelines; **pure `p-rust-emit` (`p export --rust`)** for Sans-I/O Rust state machines & compiled native Rust monitors; **massively parallel Rust `PObserve`** (`p-observe-core` + `p-observe-io` + `p-emit`, 279 fixtures, sharded worker pools, compiled & `p-vm` monitors); and `p-vm` <-> `PLean.step` CI conformance. |
| **Phase 4 (Wave 4): Priority #3 — `p-lsp`, `p fmt`, Rust Foreign SDK** | **Pending Wave 3** | `tower-lsp` over `SemanticIndex`, comment-preserving `p fmt` over `TriviaMap`, Rust `ForeignType`/`ForeignRegistry` SDK + `--allow-foreign` CLI runner. |

---

## Exact Next Steps to Resume in a New Session (Wave 2 — Phase 2A [P1] ∥ Phase 2B [P2])

1. **Wave 2.0 Contract Freeze**: Register `p-plean-emit`, `p-backend-plean`, `p-lint`, `p-vm`, `p-checker` in root `Cargo.toml` and freeze Contracts 2–4 (`CheckReport`/`ExecutionTrace` v1 JSON, `Protocol.lean` 3-layer contract, 16-byte `Value` + `VmStepper` + `TransitionMeta`).
2. **Track 2A (Priority #1 — Ships First)**: Implement `p-plean-emit` & `p-backend-plean`, wire `p export --lean` & `p verify`, and pass `#pverify` + `lake env leanchecker` on `DistributedLock`, `TwoPhaseCommit`, `ShardedKV`, `LockServer` + 3-layer non-clobber check on `Paxos`.
3. **Track 2B (Priority #2)**: Implement `p-vm` (16B `Value`, incremental `u128` hash, canonical codec), `p-lint`, `p-checker` BugFinding + shrinking + coverage + `CheckReport` views, wire `p check`, pass 276/276 BugFinding regressions at ≥20× speedup, and migrate `Src/PeasyAI` off `.NET` and its 41.2 KB regex scrapers.
