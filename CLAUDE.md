# CLAUDE.md

This file provides guidance for AI coding agents working on the **P 4.0 clean-room Rust rewrite** (`p4-rust` branch).

## Project Overview

P is a state-machine-based formal modeling language for specifying and verifying distributed systems. On `p4-rust`, the legacy `.NET`/Java toolchain (`PCompiler`, `PChecker`, `PEx`, `PObserve`, UCLID5 `PVerifier`) has been replaced by a clean-room Rust workspace at the repository root (`Cargo.toml` + `crates/`).

- **Full Architectural Analysis**: [`Docs/p4-rust/ARCHITECTURAL_REEVALUATION.md`](Docs/p4-rust/ARCHITECTURAL_REEVALUATION.md)
- **Detailed Implementation Plan**: [`Docs/p4-rust/IMPLEMENTATION_PLAN.md`](Docs/p4-rust/IMPLEMENTATION_PLAN.md)
- **Live Phase Status & Next Steps**: [`Docs/p4-rust/PHASE_STATUS.md`](Docs/p4-rust/PHASE_STATUS.md)

## Workspace Structure

```text
Cargo.toml                  # Rust workspace root (Edition 2024, MSRV 1.85)
crates/
  p-span/                   # Zero-dependency FileId, Span, SourceFile, SourceMap
  p-diag/                   # Multi-label Diagnostic, DiagnosticBag (collecting + strict), JSON schema
  p-syntax/                 # Lossless TriviaMap lexer, error-recovering AST, recursive-descent/Pratt parser
  p-project/                # .pproj XML loader & source discovery (decoupled from p-syntax)
  p-sema/                   # Arena-indexed typed HIR, SemanticIndex (for p-lsp), multi-error type/module/verifier checker
  p-driver/                 # Host-abstracted command runner (NativeHost/MemHost/WASM) & versioned JSON
  p-cli/                    # Single static `p` binary (depends only on p-driver)
Docs/p4-rust/               # Architecture, plan, and handoff docs
Tst/RegressionTests/        # 424 upstream compiler & dynamic checker regression tests
Tst/CorrectLogs/            # Golden execution traces
Tst/PortfolioTests/         # Multi-bug search benchmark models
Tst/ObserveFixtures/        # Preserved PObserve specs & log fixtures (279 files)
Tutorial/                   # 22 P tutorial projects (incl. Tutorial/Advanced/ verification models)
Src/PeasyAI/                # AI-powered P code generation & MCP server (Python)
```

## Common Development Commands

```bash
# Format, lint (warnings as errors), and run all workspace tests
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# Run the `p` CLI
cargo run -p p-cli -- --version

# Inspect legacy .NET/Java baseline without leaving p4-rust
git show master:Src/PCompiler/CompilerCore/Parser/PParser.g4
git show master:Tst/UnitTests/TypeChecker/MultiErrorAcceptanceTest.cs
```

## Key Ratified Decisions

1. **Clean-room Rust rewrite**: All Rust crates are authored cleanly in-tree; no `.NET`, `Java`, `Maven`, or `ANTLR4` dependencies.
2. **Rust-only foreign code**: C#/Java code generation and foreign files are retired. Foreign types/functions use Rust traits (`ForeignType: Clone + Eq + Hash` + `ForeignRegistry`).
3. **Unified VM + External `PLean` Deductive Backend**: `PChecker`, `PEx`, and `PObserve` unify onto one threadless, receiver-FIFO Rust register bytecode VM (`p-vm`); unbounded Lean 4 proofs connect externally via `p-plean-emit` (`Protocol.lean` without `#gen_module M`) + `p-backend-plean`.
4. **Ecosystem priority order**: **PLean (Phase 2A)** -> **PeasyAI (Phase 2B)** -> **LSP (`p-lsp`) & `p fmt` (Phase 4)**.
5. **Multi-error diagnostics (P 3.0+)**: Collecting mode with `ErrorType` cascade suppression is default; `--strict-errors` (`-se`) aborts on the first error.