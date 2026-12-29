# CLAUDE.md

This file provides guidance for AI coding agents working on the **P 4.0 clean-room Rust rewrite** (`p4-rust` branch).

## Project Overview

P is a state-machine-based formal modeling language for specifying and verifying distributed systems. On `p4-rust`, the legacy `.NET`/Java toolchain (`PCompiler`, `PChecker`, `PEx`, `PObserve`, UCLID5 `PVerifier`) has been replaced by a clean-room 20-crate Rust workspace at the repository root (`Cargo.toml` + `crates/`).

- **Full Architectural Analysis**: [`Docs/p4-rust/ARCHITECTURAL_REEVALUATION.md`](Docs/p4-rust/ARCHITECTURAL_REEVALUATION.md)
- **Detailed Implementation Plan**: [`Docs/p4-rust/IMPLEMENTATION_PLAN.md`](Docs/p4-rust/IMPLEMENTATION_PLAN.md)
- **Live Phase Status & Verification Summary**: [`Docs/p4-rust/PHASE_STATUS.md`](Docs/p4-rust/PHASE_STATUS.md)
- **Test & Differential Conformance Strategy**: [`Docs/p4-rust/TEST_STRATEGY.md`](Docs/p4-rust/TEST_STRATEGY.md)
- **Error Code Registry**: [`Docs/p4-rust/ERROR_CODES.md`](Docs/p4-rust/ERROR_CODES.md)

## Workspace Structure

```text
Cargo.toml                  # Rust workspace root (Edition 2024, MSRV 1.88, 20 crates)
crates/
  p-span/                   # Zero-dependency FileId, Span, Location, SourceFile, SourceMap
  p-diag/                   # Central error-code registry, Diagnostic, DiagnosticBag (collecting + strict), JSON schema
  p-syntax/                 # Lossless TriviaMap lexer, error-recovering AST + PLean surface, Pratt parser, lossless `p fmt`
  p-project/                # Zero-I/O .pproj XML loader & source discovery (decoupled from p-syntax)
  p-sema/                   # Arena-indexed typed HIR, SemanticIndex (for p-lsp), multi-error type/module/verifier checker
  p-ir/                     # Frozen Core P IR: flattened per-test SystemPlans, lifted handlers, UnhashedMask
  p-lint/                   # Pure static model-quality rules (W0101, L0101–L0104) over AST + Core IR
  p-plean-emit/             # Pure Core IR -> read-only Protocol.lean (without #gen_module M) + 6 semantic lowerings
  p-backend-plean/          # OS Lean 4 / Lake runner (p export --lean, p verify --auto & 3-layer companion, leanchecker)
  p-rust-emit/              # Pure Core IR -> runtime-free Sans-I/O Rust state machines & compiled native Rust monitors
  p-vm/                     # 3-address register bytecode VM, 16-byte Value, receiver-FIFO & opt-in UnorderedBag, incremental u128 hash
  p-checker/                # Unified BugFinding, explicit PEx (DPOR, symmetry, scalarset, Emerson-Lei), Auto, Fest, mutation, shrinking
  p-observe-core/           # Pure parallel Rust PObserve monitoring engine (key-partitioned shards, windowed k-way merge)
  p-observe-io/             # Multi-threaded JSONL / OTel / --stdin / TCP ingestion for PObserve
  p-emit/                   # Lightweight serde-only runtime event emitter for Rust services
  p-foreign-abi/            # Rust-only Foreign Code SDK (ForeignType/ForeignRegistry) & hardened --allow-foreign CLI runner
  p-lsp/                    # Clean-room JSON-RPC 2.0 LSP 3.17 language server over SemanticIndex, p-lint, and p-syntax::format_p
  p-driver/                 # Pure Host-abstracted command runner (NativeHost/MemHost/WASM) & versioned JSON/NDJSON/Mermaid renderers
  p-cli/                    # Single static `p` binary (depends ONLY on p-driver + OS I/O adapters)
  p-test-harness/           # Directive-driven UI/runtime/conformance test harness & cross-engine differential fuzz generator
Docs/p4-rust/               # Architecture, plan, test strategy, error codes, and status docs
Tst/ui/                     # Inline //@ / //~ compiler, lint, formatter, and LSP directive tests
Tst/runtime/                # Inline //@ / //~ BugFinding, PEx, replay, shrink, UnorderedBag, and scalarset directive tests
Tst/conformance/            # Cross-engine differential conformance models (p-vm <-> p-rust-emit <-> PObserve <-> PEx)
Tst/P4Tests/                # 14 gap-closing P 4.0 fixture directories (15 .p files): Liveness, ModuleSystem, Project, Verification
Tst/RegressionTests/        # 424 frozen upstream compiler & dynamic checker regression tests (424 static + 276 dynamic parity)
Tst/PortfolioTests/         # Real distributed protocol benchmark models (Paxos, Raft, BenOr, ChangRoberts, Streamlet, etc.)
Tst/ObserveFixtures/        # Preserved PObserve specs & log fixtures (279 files)
Tst/CorrectLogs/            # Golden execution traces
Tutorial/                   # 22 P tutorial projects (incl. Tutorial/Advanced/ verification models)
eval/fest-scenario-coverage/# Fest scenario-coverage examples & evaluation suites
Src/PeasyAI/                # AI-powered P code generation & 20-tool MCP server (Python, zero .NET)
```

## Common Development Commands

```bash
# Format, lint (warnings as errors), and run all workspace tests
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# Run the unified `p` CLI
cargo run -p p-cli -- --help
cargo run -p p-cli -- compile --json --pproj Tutorial/1_ClientServer/ClientServer.pproj
cargo run -p p-cli -- check --json --pproj Tutorial/1_ClientServer/ClientServer.pproj -tc tcSingleClient -s 100

# Run PeasyAI contract & parser tests against live Rust `p` binary (zero .NET)
PATH="$PWD/target/debug:$PATH" python3 -m pytest Src/PeasyAI/tests/test_p4_json_contracts.py Src/PeasyAI/tests/test_error_parsers.py Src/PeasyAI/tests/test_mcp_contracts.py -v

# Run live PLean verification & p-vm <-> PLean.step conformance (when sibling PLean repo is present)
PLEAN_REQUIRED=1 cargo test -p p-backend-plean -- --nocapture

# Inspect legacy .NET/Java baseline without leaving p4-rust
git show master:Src/PCompiler/CompilerCore/Parser/PParser.g4
git show master:Tst/UnitTests/TypeChecker/MultiErrorAcceptanceTest.cs
```

## Key Ratified Decisions

1. **Clean-room Rust rewrite**: All 20 Rust crates are authored cleanly in-tree with per-crate `#![forbid(unsafe_code)]`; no `.NET`, `Java`, `Maven`, or `ANTLR4` dependencies.
2. **Strict zero-I/O crate DAG**: Core crates (`p-span` → `p-diag` → `p-syntax` → `p-sema` → `p-ir` → `{p-lint, p-plean-emit, p-rust-emit, p-vm → p-checker, p-observe-core}`) and `p-driver` perform zero OS I/O; `p-project` depends only on `p-span`, `p-diag`, `roxmltree`; `p-cli` depends only on `p-driver` + OS I/O adapters (`p-backend-plean`, `p-observe-io`, `p-lsp`, `p-foreign-abi`). Enforced by an automated `cargo metadata` DAG guard test.
3. **Rust-only Sans-I/O codegen & foreign code**: C, C#, and Java codegen and foreign files are permanently retired (`p-project` rejects `.cs`/`.java` with `P0004` unless `--ignore-foreign-files`). Deterministic `implementation` modules and compiled monitors lower via `p-rust-emit`; non-Rust backend conformance runs exclusively through parallel Rust `PObserve` (`p-observe-core` / `p-observe-io` / `p-emit`); foreign code uses Rust traits (`ForeignType: Clone + Eq + Hash` + `ForeignRegistry`) and the hardened `--allow-foreign` CLI runner in `p-foreign-abi`.
4. **Unified VM + External `PLean` Deductive Backend**: `PChecker`, `PEx` (with Receiver-FIFO Actor DPOR, symmetry, scalarset, Emerson-Lei SCC liveness, opt-in `UnorderedBag`), Fest scenario coverage, and interpreted `PObserve` unify onto one threadless Rust register bytecode VM (`p-vm`); unbounded Lean 4 proofs connect externally via `p-plean-emit` (`Protocol.lean` without `#gen_module M`) + `p-backend-plean`.
5. **Clean-Room Editor Tooling**: `p-lsp` is a clean-room JSON-RPC 2.0 LSP 3.17 server powered directly by `p-sema::SemanticIndex`, `p-lint`, and `p-syntax::format_p` (zero heavy async framework bloat).
6. **Multi-error diagnostics (P 3.0+ / P 4.0)**: Collecting mode with `PType::Error` cascade suppression and stable codes (`E0001`–`E0502`, `P0001`–`P0004`, `W0101`, `L0101`–`L0104`) is default; `--strict-errors` (`-se`) aborts on the first error.