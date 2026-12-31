P 4.0 (Clean-Room Rust Rewrite — `p4-rust`)

=== Single-Binary Rust Toolchain (20 Crates, Rust 1.88+, Zero .NET / Java / Maven) ===
- Replaced legacy `.NET`/Java `PCompiler`, `PChecker`, `PEx`, `PObserve`, and UCLID5 `PVerifier` with a clean-room 20-crate Rust workspace (`#![forbid(unsafe_code)]` across all crates, strict zero-I/O crate DAG verified by `cargo metadata` guard).
- Unified `p` CLI (`crates/p-cli`): `p compile`, `p check`, `p export` (`--lean` & `--rust`), `p verify`, `p observe`, `p fmt`, `p lsp`, and `p merge-scenario-coverage`.

=== Frontend, Multi-Error Diagnostics & Core P IR ===
- `p-span`, `p-diag`, `p-syntax`, `p-project`, `p-sema`, `p-ir`, `p-lint`: lossless `TriviaMap` lexer, error-recovering recursive-descent/Pratt parser (`MAX_DEPTH = 128`) with full `PLean` surface syntax, central error-code registry (`E0001`–`E0502`, `P0001`–`P0004`, `W0101`, `L0101`–`L0104`), `SemanticIndex`, multi-error `PType::Error` cascade suppression (plus `--strict-errors` / `-se`), and frozen Core P IR.
- Verified 424/424 static compiler parity against the legacy `.NET` oracle, 9/9 `MultiErrorAcceptanceTest` cases, 14/14 `Tst/P4Tests/` fixtures, and 22/22 `Tutorial/` projects.

=== Language Changes from P 3 ===
- `choose(n)` on an integer includes `n`: it is one of `0 .. n` (P 3: `0 .. n - 1`). Write `choose(sizeof(s) - 1)` to pick an index.

=== Deductive Verification (`PLean`) ===
- `p-plean-emit` + `p-backend-plean`: pure Core IR -> read-only `Protocol.lean` (without `#gen_module M`) supporting both `p verify --auto` and non-clobbering 3-layer companion proofs (`Spec.lean`, `Steps/*.lean`, `Verify.lean`), verified with `lake env leanchecker` and live `p-vm` <-> `PLean.step` lockstep conformance.

=== Unified Register Bytecode VM (`p-vm`), BugFinding, Explicit `PEx` & Fest ===
- `p-vm` + `p-checker`: threadless receiver-FIFO 3-address register VM with 16-byte `Value`, $O(1)$ incremental 128-bit state hashing, canonical `Box<[u8]>` codec, post-bug trace shrinking, and versioned `CheckReport` v2 JSON/NDJSON/Mermaid renderers.
- Unified explicit-state `PEx` (DFS/BFS/IDDFS, `--exact-state`, Receiver-FIFO Actor DPOR, `choose(n)` symmetry, opt-in `--scalarset` symmetry, a `queue`, `perSender` buffer or bag for each machine (`[buffer = bag]`, `--default-buffer`), actions that a state takes on its own (`fair action retry when n > 0 { ... }`), Emerson-Lei SCC fair-cycle liveness, `Auto` hybrid handoff, bytecode mutation testing) and Fest 4-timeline scenario coverage (`--sch-feedbackpct`, `p merge-scenario-coverage`).
- Verified 276/276 legacy dynamic checker parity (68×–134× faster than legacy `.NET`), 16+2 `Tst/PortfolioTests/` distributed protocols, and 3/3 Fest eval suites.

=== Sans-I/O Rust Codegen & Parallel Rust `PObserve` ===
- Permanently retired C, C#, and Java codegen and C#/Java foreign files.
- `p-rust-emit` (`p export --rust`): emits runtime-free `#![forbid(unsafe_code)]` Sans-I/O Rust state machines and compiled native Rust `spec`/`scenario` monitors.
- `p-observe-core` + `p-observe-io` + `p-emit` (`p observe`): massively parallel Rust runtime monitoring over JSONL/OTel/`--stdin`/TCP streams using compiled Rust or `p-vm` monitors; passes 279/279 `Tst/ObserveFixtures/`.

=== Editor Tooling, Rust Foreign SDK & Zero-`.NET` PeasyAI ===
- `p-lsp` (`p lsp`): clean-room JSON-RPC 2.0 LSP 3.17 server over `SemanticIndex`, `p-lint`, and `p-syntax::format_p`.
- `p fmt`: lossless, comment-preserving, idempotent canonical formatter verified on 502/502 corpus `.p` files.
- `p-foreign-abi`: Rust-only Foreign Code SDK (`ForeignType` / `ForeignRegistry`) and hardened `--allow-foreign` CLI runner.
- `Src/PeasyAI`: migrated to P 4.0 `p compile --json` / `p check --json` contracts with zero `.NET` dependency, persisted `.peasyai/last_check/*.report.json` reports, and P 4.0 diagnostic-code fixer dispatch.
- `p-test-harness`: inline `//@` / `//~` directive suites (`Tst/{ui,runtime,conformance}/`) and cross-engine differential fuzzing.

---

P 3.0 Changes

=== Multi-Error Type Checker (#957, #963, #965, #967, #970) ===
- `p compile` now reports ALL type errors in one pass by default, sorted by
  source location, instead of aborting on the first error.
- Cascade-suppression (ErrorType/ErrorExpr sentinels +
  `TypeCheckingUtils.CheckAssignable`) prevents one root-cause error from
  generating downstream "incompatible operand" noise.
- Pass-level tolerance in `Analyzer.cs` (`TolerantStep`) so one bad
  machine/function doesn't clobber diagnostics from its siblings (#967).
- Cross-machine `<state>` lookup in `x is <state>` test expressions now
  resolves against the instance's specific machine (#963).
- New CLI flag `--strict-errors` / `-se` opts back into legacy abort-on-
  first behavior for users / CI scripts that depend on it (#970).
- Exit codes unchanged: 0 on success, 1 on any error. The change is
  user-visible only in the number of diagnostics emitted per failed
  compile.

=== First PL ===
- branch: `dev_p3.0/cleanup_targets`
- Targets have been renamed to `PChecker`, `PObserve`, and `Stately`; `PVerifier` and `PExhaustive` to be added later.
- Removed `Symbolic` and other engines around it.
