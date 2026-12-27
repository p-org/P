---
trigger: always_on
description: Core architectural invariants and workflow rules for the P 4.0 clean-room Rust rewrite on branch p4-rust.
---
# P 4.0 (`p4-rust`) Engineering Rules

Read `Docs/p4-rust/PHASE_STATUS.md` and `Docs/p4-rust/IMPLEMENTATION_PLAN.md` before starting any new milestone.

## Non-Negotiable Architectural Invariants
1. **Full clean-room Rust rewrite**: Write all Rust code cleanly inside `crates/` with zero third-party code copied from SnapPea or other P reimplementations.
2. **Zero target codegen & Rust-only foreign code**: Never add C, C#, or Java code generators or C#/Java foreign-code support. Foreign types/functions are Rust-only (`ForeignType: Clone + Eq + Hash` + `ForeignRegistry`).
3. **Strict zero-I/O crate DAG**:
   - `p-span` (0 deps) -> `p-diag` -> `p-syntax` -> `p-sema` -> `p-ir` -> `{p-plean-emit, p-vm -> p-checker, p-observe-core}`
   - `p-project` depends ONLY on `p-span`, `p-diag`, `roxmltree` (never `p-syntax`).
   - `p-cli` depends ONLY on `p-driver` (+ OS I/O adapters).
   - Apply `#![forbid(unsafe_code)]` per pure crate (never workspace-wide).
4. **Priority order**: **PLean** (Phase 2A) -> **PeasyAI** (Phase 2B) -> **LSP (`p-lsp`) & `p fmt`** (Phase 4).
5. **Verifier & `PLean` contract**:
   - `p-plean-emit` generates read-only `Protocol.lean` (`pmodule M ... end M`) **without `#gen_module M`** so companion proof files (`Spec.lean`, `Steps/*.lean`, `Verify.lean`) are never clobbered.
   - Respect the `choose(n)` `[0, n-1]` exclusive vs. `PLean` `[0, n]` inclusive divergence.
6. **Required verification before every commit**:
   ```bash
   cargo fmt --all -- --check
   cargo clippy --workspace --all-targets -- -D warnings
   cargo test --workspace
   ```
7. **Legacy baseline**: `master` (`05038c89`) holds the legacy `.NET`/Java codebase; inspect it via `git show master:<path>` without switching branches.
