# P 4.0 (`p4-rust`) — Live Phase Status & Session Handoff

**Branch**: `p4-rust` (branched off `master` @ `05038c89`)
**Strategy**: Full clean-room Rust rewrite inside `p-org/P` · Rust-only foreign code · Priority order: **PLean → PeasyAI → LSP**
**Full Analysis**: [`ARCHITECTURAL_REEVALUATION.md`](./ARCHITECTURAL_REEVALUATION.md)
**Detailed Plan**: [`IMPLEMENTATION_PLAN.md`](./IMPLEMENTATION_PLAN.md)

---

## Current Status

| Phase | Status | Summary |
|---|---|---|
| **Phase 0: Foundations & Repo Hygiene** | **~80% Complete** | Clean-slate branch created (`67c3318`); root Cargo workspace & 7-crate DAG compiling and passing `fmt`/`clippy`/`test`; `p-span`, `p-diag` (multi-label + JSON), `p-syntax` lossless `TriviaMap` lexer + `SmolStr` + error-recovery AST + multiline strings + Damerau-Levenshtein `suggest.rs`, `p-project` XML parser stub, `p-driver` `Host` trait, `p-cli`, and `.github/workflows/rust-ci.yml` committed. Remaining: restore `MultiErrorAcceptanceTest` / `ScenarioCoverageTest` specs from `master`, refresh root `CLAUDE.md`/`Dockerfile`. |
| **Phase 1: Core Compiler Frontend** | **Next Up** | Implement `crates/p-syntax/src/parser.rs`, full `p-project` discovery, `p-sema` arena HIR + multi-error type/module/verifier checker, `p-lint`, `p compile --json`, and 424/424 `Tst/RegressionTests` differential gate. |
| **Phase 2A: Priority #1 — `p-backend-plean`** | **Pending Phase 1** | Pure `p-plean-emit` (`Protocol.lean` without `#gen_module M`) + `p-backend-plean` (`lake` runner, `--auto` + 3-layer companion proofs). Starts immediately after Phase 1 (parallel with 2B). |
| **Phase 2B: Core `p-vm` + BugFinding + Priority #2 (`PeasyAI`)** | **Pending Phase 1** | Receiver-FIFO bytecode VM, stateless BugFinding, versioned `--json`/NDJSON CLI, migrate `Src/PeasyAI` off `.NET` and 41.2 KB regex scrapers. |
| **Phase 3: Unified `PEx`, Fest, `PObserve` & Conformance** | **Pending Phase 2B** | 128-bit/`--exact-state` DFS, POR, `choose(n)` symmetry, Emerson-Lei fair-cycle liveness, shrinking/IDDFS + capped `--bfs`, `Auto` hybrid, Fest 4 timelines, `p-observe-core`/`io`/`p-emit` on `Tst/ObserveFixtures`, and `p-vm` ↔ `PLean.step` CI differential conformance. |
| **Phase 4: Priority #3 — `p-lsp`, `p fmt`, Rust Foreign SDK** | **Pending Phase 3** | `tower-lsp` IDE server, comment-preserving `p fmt`, Rust foreign SDK + `--allow-foreign` CLI runner. |

---

## Exact Next Steps to Resume in a New Session

1. Read `Docs/p4-rust/IMPLEMENTATION_PLAN.md` (Section 1–3) and `Docs/p4-rust/ARCHITECTURAL_REEVALUATION.md`.
2. Finish the remaining Phase 0 hygiene items:
   - Restore the 9 pinned cases from `git show master:Tst/UnitTests/TypeChecker/MultiErrorAcceptanceTest.cs` as Rust test assertions in `crates/p-sema/tests/`.
   - Update `CLAUDE.md` and `Dockerfile` for the Rust workspace.
3. Begin **Phase 1.1**: Implement `crates/p-syntax/src/parser.rs` against `git show master:Src/PCompiler/CompilerCore/Parser/PParser.g4` and add a parse corpus test over all 436 `.p` files in `Tst/RegressionTests/` + all `Tutorial/` files.
4. Implement **Phase 1.2–1.3**: Complete `p-project` and `p-sema` (arena HIR, multi-error type/module/verifier checker) and drive the 424-test differential suite to 100% green.
