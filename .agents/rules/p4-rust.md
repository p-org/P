---
trigger: always_on
description: Core architectural invariants and workflow rules for the P 4.0 clean-room Rust rewrite on branch p4-rust.
---
# P 4.0 (`p4-rust`) Engineering Rules

Read `Docs/p4-rust/PHASE_STATUS.md` and `Docs/p4-rust/IMPLEMENTATION_PLAN.md` before starting any new milestone.

## Non-Negotiable Architectural Invariants
1. **Full clean-room Rust rewrite**: Write all Rust code cleanly inside `crates/` with zero third-party code copied from SnapPea or other P reimplementations.
2. **Rust-only codegen & foreign code (zero C/C#/Java)**: Permanently drop C, C#, and Java code generators and C#/Java foreign-code support. Only **Rust-only Sans-I/O codegen (`p-rust-emit`)** is permitted (generating runtime-free Rust state machines for deterministic `implementation` modules and compiled native Rust `spec`/`scenario` monitors). Non-Rust backend conformance runs exclusively through the **parallel Rust `PObserve`** runtime monitoring framework (`p-observe-core` / `p-observe-io` / `p-emit`). Foreign types/functions are Rust-only (`ForeignType: Clone + Eq + Hash` + `ForeignRegistry`).
3. **Strict zero-I/O crate DAG**:
   - `p-span` (0 deps) -> `p-diag` -> `p-syntax` -> `p-sema` -> `p-ir` -> `{p-plean-emit, p-rust-emit, p-vm -> p-checker, p-observe-core}`
   - `p-project` depends ONLY on `p-span`, `p-diag`, `roxmltree` (never `p-syntax`).
   - `p-cli` depends ONLY on `p-driver` (+ OS I/O adapters).
   - Apply `#![forbid(unsafe_code)]` per pure crate (never workspace-wide).
4. **Priority order**: **PLean** (Phase 2A) -> **PeasyAI + `p-vm`/BugFinding** (Phase 2B) -> **Unified `PEx` + `p-rust-emit` (Sans-I/O Rust & Compiled Monitors) + Parallel Rust `PObserve`** (Phase 3) -> **LSP (`p-lsp`) & `p fmt`** (Phase 4).
5. **Verifier & `PLean` contract**:
   - `p-plean-emit` generates read-only `Protocol.lean` (`pmodule M ... end M`) **without `#gen_module M`** so companion proof files (`Spec.lean`, `Steps/*.lean`, `Verify.lean`) are never clobbered.
   - `choose(n)` on an integer is one of `0 .. n`, including `n`, in P 4 and in PLean. P 3 excluded `n`.
6. **Required verification before every commit**:
   ```bash
   cargo fmt --all -- --check
   cargo clippy --workspace --all-targets -- -D warnings
   cargo test --workspace
   ```
7. **Legacy baseline**: `master` (`05038c89`) holds the legacy `.NET`/Java codebase; inspect it via `git show master:<path>` without switching branches.
