# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## What this branch is

P is a state-machine modeling language for specifying and checking distributed systems. The `p4-rust` branch is **P 4.0**: a clean-room Rust rewrite (21-crate Cargo workspace at the repo root, Rust 1.88+, Edition 2024) that replaces the legacy .NET/Java toolchain (`PCompiler`, `PChecker`, `PEx`, `PObserve`, `PVerifier`). It ships as one binary, `p`.

- PRs target `p4-rust`, not `master`. `master` holds the legacy P 3.x code and is only a reference: read it with `git show origin/master:<path>` (e.g. `Src/PCompiler/CompilerCore/Parser/PParser.g4`) rather than switching branches.
- Clean-room means no code copied from other P implementations, and no .NET, Java, Maven or ANTLR dependencies.
- Design docs live in `Docs/p4-rust/`: `PHASE_STATUS.md` (current state, update it when closing a milestone), `MIGRATING.md` (old and new forms side by side), `IMPLEMENTATION_PLAN.md`, `ARCHITECTURAL_REEVALUATION.md`, `TEST_STRATEGY.md`, `ERROR_CODES.md`, `PROJECTS.md`.

## Commands

Required before every commit (this is also the PR gate in `.github/workflows/rust-ci.yml`):

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Running a subset:

```bash
cargo test -p p-sema                                   # one crate
cargo test -p p-driver --test regression_parity        # one integration-test file
cargo test -p p-driver --test regression_parity enforces_crate_dag   # one test by name substring
cargo test -p p-test-harness --test directive_suites suite_tst_ui -- --nocapture   # one directive suite, per-file PASS/FAIL
P4_FUZZ_CASES=200 cargo test -p p-test-harness --release --test structured_differential -- --nocapture   # nightly-size fuzz run
```

Running the CLI on a model:

```bash
cargo run -p p-cli -- compile --json Tutorial/1_ClientServer
cargo run -p p-cli -- compile -pf Tst/ui/<file>.p      # a loose .p file, no project needed
cargo run -p p-cli -- new /tmp/lock                    # a small project with a p.toml (Docs/p4-rust/PROJECTS.md)
cargo run -p p-cli -- check Tutorial/1_ClientServer --list-tests
cargo run -p p-cli -- check Tutorial/1_ClientServer -tc tcSingleClient -s 100
cargo run -p p-cli -- check --help                     # strategies, --mode pex, --dpor, --default-buffer bag, ...
cargo run -p p-cli -- fmt --check Tst/ui/contextual_forall_exists.p
cargo run -p p-cli -- migrate --check -pf Tst/ui/<file>.p    # would the forms of P 3 in it change?
```

Exit codes: `0` pass, `1` bug found or compile error, `2` CLI usage error, `3` inconclusive (`p check` did not explore enough to say, or `p observe` got a log that leaves the result open).

PeasyAI (Python MCP server over `p --json` in `Src/PeasyAI/`; it never calls a language model), needed only when touching that directory or the `--json` report shapes:

```bash
cargo build --bin p
PATH="$PWD/target/debug:$PATH" python3 -m pytest Src/PeasyAI/tests/test_p4_json_contracts.py \
  Src/PeasyAI/tests/test_error_parsers.py Src/PeasyAI/tests/test_mcp_contracts.py \
  Src/PeasyAI/tests/test_guides.py Src/PeasyAI/tests/test_examples.py -v
python3 Src/PeasyAI/scripts/copy_examples.py           # after changing a model in Tutorial/ or Tst/PortfolioTests/
(cd Src/PeasyAI && make test-unit)                     # full PeasyAI unit suite
```

PLean (Lean 4 deductive backend), needs a built checkout of `p-org/PLean` (`lake build` run inside it) plus `elan`/`lake`:

```bash
PLEAN_REQUIRED=1 cargo test -p p-backend-plean -- --nocapture
```

The PLean checkout is found via `PLEAN_ROOT`, else any ancestor directory of the cwd containing `PLean/lakefile.lean`. Without `PLEAN_REQUIRED=1` these tests pass when Lean or PLean is missing, printing only a `SKIPPED` line that `cargo test` hides by default, so a green local run does not mean they ran. CI runs them only on push, schedule and manual dispatch, not on pull requests.

Some tests shell out to `rustc` and `cargo` (generated-Rust conformance, the crate DAG guard, the foreign-code runner), so both must be on `PATH` at test time.

## Architecture

Everything flows through one pipeline with **Core P IR as the hourglass waist**. The frontend stages are in `p_driver::compile` (`crates/p-driver/src/compile.rs`):

```text
p-project   p.toml, .pproj and -pf file discovery    (depends only on p-span, p-diag, roxmltree, toml; never p-syntax)
p-syntax    lossless lexer + error-recovering parser -> AST; also the formatter (`format_p`)
p-sema      typed arena HIR + SemanticIndex; type, module-algebra and verification checks
p-ir        lower to CoreProgram: flattened per-test SystemPlans, the only thing backends see
p-lint      static model-quality rules over the IR
```

Stages are gated: semantic analysis runs only if there are no syntax errors, and IR lowering only if there are no semantic errors. A test file cannot expect diagnostics from two stages at once.

Backends all consume `CoreProgram`:

- **`p-vm`**: compiles IR to register bytecode and executes it without threads; owns the three buffer kinds (`queue`, `perSender`, `bag`; `buffer.rs`), declared per machine with `[buffer = bag]`, the actions of a state (`fair action retry when n > 0 { ... }`; a run may end where only plain actions are left, `may_end`), incremental state hashing, canonical state codec and replay.
- **`p-checker`**: every checking mode drives `p-vm`. `bugfinding/` is randomized scheduling (random, PCT, POS, ...), `explicit/` is exhaustive PEx search (DFS/BFS/IDDFS, DPOR, symmetry, liveness), `fest/` is scenario coverage, `quality/` is mutation testing and trace shrinking.
- **`p-observe-core`** (pure engine) and **`p-observe-io`** (JSONL/OTel/stdin/TCP ingestion): runtime log monitoring by running spec monitors on `p-vm`. The verdict is `pass` only if every line was understood and the log fixes the order of the events that each spec observes; otherwise it is `inconclusive` (exit code 3). Compiled monitors must decode and judge logs alike (`observe_vm_vs_compiled` in `p-test-harness`). `p-emit` is the small standalone crate services use to emit those logs.
- **`p-rust-emit`**: pure text emitter producing runtime-free Rust state machines and compiled monitors (`p export --rust`). Rust is the only codegen target; C, C# and Java codegen and foreign code are permanently dropped.
- **`p-plean-emit`** (pure) and **`p-backend-plean`** (runs `lake`): emit `Protocol.lean` and run Lean verification (`p export --lean`, `p verify`). Specs become PLean `ghost` state, updated and checked by `observe` items each time an observed event leaves its sender's outbox (`specs.rs`). The emitted file must never contain `#gen_module M`, so users' companion proof files are not clobbered. `choose(n)` on an integer includes `n`, in P 4 and in PLean (P 3 excluded it).
- **`p-migrate`** (`p migrate`): rewrites the forms of P 3 to those of P 4 as text edits, with the types from `p-sema`. It depends only on the frontend. `p-test-harness`'s `migrated_models` and `migrated_projects` tests migrate every model and every `.pproj` (`p_driver`'s `migrate_project.rs`), and compare what `p check` says before and after.
- **`p-lsp`**: language server built on `SemanticIndex`, `p-lint` and the formatter. `p-foreign-abi`: Rust-only foreign functions and the `--allow-foreign` runner.

`ghost` declarations stay in the IR flagged `is_ghost`: `p-plean-emit` lowers them, `p-vm` strips them.

### Driver and CLI split

`p-driver` holds all command logic and does no OS I/O: every file and console access goes through the `Host` trait (`host.rs`). Tests exercise whole commands in memory with `MemHost`. `p-cli` is a thin binary providing `NativeHost`; `main.rs` intercepts only the subcommands that need OS facilities (`verify`, `export --lean`, `observe`, `lsp`, stdin for `fmt`, `--allow-foreign` for `check`) and passes everything else to `p_driver::run_cli`. Put new command logic in `p-driver`, not `p-cli`.

### Invariants enforced by tests

`enforces_crate_dag_and_forbid_unsafe_invariants` in `crates/p-driver/tests/regression_parity.rs` checks, via `cargo metadata`:

- The workspace has exactly 21 crates. Adding or removing one means updating that test's count and its pure/OS crate lists.
- Pure crates (everything except `p-cli`, `p-backend-plean`, `p-observe-io`, `p-lsp`, `p-foreign-abi`, `p-test-harness`) never depend on the OS-facing ones, and lower layers never depend on higher ones.
- Each crate declares `#![forbid(unsafe_code)]` itself (per crate, not workspace-wide).

### Diagnostics and JSON contracts

- Diagnostic codes are stable and banded by owning crate. Add a code in `crates/p-diag/src/codes.rs` and mirror it in `Docs/p4-rust/ERROR_CODES.md`.
- Compilation collects all errors by default, using `PType::Error` to suppress cascades; `--strict-errors` / `-se` stops at the first.
- `--json` output is a versioned contract (`JSON_SCHEMA_VERSION` in `crates/p-driver/src/lib.rs` for compile reports, `VERIFY_SCHEMA_VERSION` there for verify reports, `CHECK_SCHEMA_VERSION` in `crates/p-checker/src/report.rs` for check reports) that PeasyAI parses. Changing a report's shape means updating `Src/PeasyAI` and its contract tests too.

## Tests

- **New tests are single self-describing `.p` files** in `Tst/ui/` (compiler, lint, formatter, LSP), `Tst/runtime/` (checker verdicts, replay, shrink) or `Tst/conformance/` (cross-engine agreement). `Tst/verify/` has its own small header (`verify:` and `check:` verdicts) and is run by `p-backend-plean`'s `verify_suite`. Header lines `//@ key: value` set the mode and expectations; `//~ ERROR E0201` style annotations pin a diagnostic to its line. Unannotated errors fail the test. The grammar is in `Docs/p4-rust/TEST_STRATEGY.md` and `crates/p-test-harness/src/directives.rs`; files are auto-discovered by `directive_suites`.
- **`Tst/RegressionTests/` is a frozen archive** of legacy cases. Do not add tests there. Expected verdicts come from the legacy .NET toolchain and are cached in `crates/p-driver/tests/golden_424.json`.
- `Tutorial/`, `Tst/PortfolioTests/` and `Tst/P4Tests/` are compiled and checked by `p-driver`'s `regression_parity` and `legacy_dynamic_parity` tests; `Tst/ObserveFixtures/` by `p-observe-core`.
- `std`, the library that comes with `p`, is P code in `crates/p-driver/std/`, built in by `library.rs`. Each of its files has to compile alone, without a warning, because a program only gets the files that it uses. Test what its machines do with `Tst/runtime/std_*.p`.
- Tests with several files or projects use `MemHost`, for example `crates/p-driver/tests/dependencies.rs`. `split_projects` in `p-test-harness` splits all models into two projects: a pass that compares or prints names must use the full name (`Program::full_name`), or it fails there.
- Cross-engine oracles in `p-test-harness` assert that engines agree on the same model: `p-vm` against `rustc`-compiled `p-rust-emit` output, VM monitors against compiled monitors, and all PEx reductions against each other. A semantics change in one engine usually has to land in the others.
- If you run the legacy .NET `p` as an oracle, always pass `-o <scratch_dir>` / `--outdir <scratch_dir>`; by default it writes `PGenerated/` and `PCheckerOutput/` into the repo. See `.agents/skills/p4-oracle/SKILL.md`.
