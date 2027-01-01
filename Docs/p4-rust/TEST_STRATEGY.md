# P 4.0 (`p4-rust`) — New-World Test, Differential Conformance & Verification Architecture

> **Core Principle**: In legacy P (2013–2016), `.NET` + directory-name booleans (`Correct/` / `StaticError/` / `DynamicError/`) were the oracle. In P 4.0, **all 6 engines share one semantic IR (`Core P IR`)**, so **self-describing directive tests + cross-engine differential oracles + structured protocol generation** continuously prove the entire platform mutually consistent.

---

## 1. Repository Test Layout

| Suite | Location | Driver | Purpose |
|---|---|---|---|
| **UI & Frontend Directive Suite** | `Tst/ui/` (**10** `.p` files) | `crates/p-test-harness` (`directive_suites`) | Inline `//@` / `//~` line-anchored `ERROR` / `WARN` / `HELP` checks (strict: unannotated errors fail!), multi-error vs `--strict-errors`, contextual `forall`/`exists`, `p-lint`, automatic `p fmt` round-trip, and in-memory `p-lsp` diagnostic parity. |
| **Runtime & Checker Directive Suite** | `Tst/runtime/` (**8** `.p` files) | `crates/p-test-harness` (`directive_suites`) | Pins exact `BugCategory`, failing machine/state, deterministic `ReplayDriver::replay`, `shrink_bug_trace` soundness, the three buffer kinds, and `Scalarset` symmetry. |
| **Cross-Engine Conformance Suite** | `Tst/conformance/` (**4** `.p` files) | `crates/p-test-harness` (`directive_suites`, `cross_engine_differential`) | "One Protocol, Many Engines": live `rustc --edition 2024 -D warnings` lockstep `p-vm` ↔ `p-rust-emit` (Oracle A), `PObserve(p-vm)` ↔ `PObserve(compiled Rust)` ↔ 1w/4w sharding (Oracle B), and 7-way `PEx` reduction equivalence (Oracle C). |
| **Verifier Suite** | `Tst/verify/` | `crates/p-backend-plean/tests/verify_suite.rs` | Runs `p verify` and `p check` on each file and compares both verdicts with its header. A model with a bug must never verify. |
| **Structured Differential Protocol Generator** | `crates/p-test-harness/src/generator.rs`, `machine_generator.rs` | `crates/p-test-harness` (`structured_differential`) | Deterministic SplitMix64 generator (`P4_FUZZ_CASES`, default `40` multi-actor + `6` deterministic Rust-emit/Observe, and `6` programs with random machines and `6` with a random spec that mix values of every type, calls with side effects, `raise`, `new`, casts and failing steps; nightly `P4_FUZZ_CASES=200` gives `200`, and `30` in place of each `6`) cross-checking `p fmt`, VM incremental hash + canonical codec, 7-way `PEx` reductions, replay/shrink, and live `p-vm` ↔ `p-rust-emit` lockstep. |
| **All models, arranged differently** | the models of the repository that compile | `crates/p-test-harness` (`declaration_order`, `split_projects`) | The order of declarations does not matter. A model that is split into two projects, where one uses the other, has the same `p check` reports and the same Rust and Lean exports, up to names such as `common.Timer`. |
| **`PLean` Formal & Lockstep Conformance** | `crates/p-backend-plean/tests/` | `p-backend-plean` (`PLEAN_REQUIRED=1` in CI) | Portable `discover_plean_root()` (zero hardcoded paths; panics when `PLEAN_REQUIRED=1` and Lean/`PLean` absent): live `lake env leanchecker` verification + **44 lockstep `p-vm` ↔ `PLean.step` (`NetSem.fifo`) transitions**. |
| **Real Distributed Protocols & Fest Evals** | `Tutorial/` (22 projects), `Tst/PortfolioTests/` (17 files and the project `TwoPhaseCommit`), `eval/fest-scenario-coverage/` (3 suites) | `p-driver` (`regression_parity`, `legacy_dynamic_parity`) | Compile, idempotent `p fmt`, the verdict of every test, with the place of its bug, and `FeedbackPctEngine` scenario coverage on real Paxos, Raft, 2PC, BenOr, ChangRoberts, Streamlet, German, HLC, VoldKV, ShardedKV, LockServer, and DistributedLock models. |
| **PObserve Runtime Monitoring Fixtures** | `Tst/ObserveFixtures/` (**279** files) | `p-observe-core` (`observe_fixtures`, `parallel_and_emit`), `p-observe-io` | 48/48 happy + 48/48 error logs matching 24/24 error messages, OTel/JSONL/TCP, and parallel sharding. Logs that are incomplete, unordered or wrong are in `p-observe-io/tests/log_problems.rs` and, for VM and compiled monitors alike, in `p-test-harness/tests/observe_vm_vs_compiled.rs`. |
| **Gap-Closing P 4.0 Fixtures** | `Tst/P4Tests/` (**14** dirs / **15** `.p` files) | `p-driver`, `p-project`, `p-syntax` | Module algebra, `PLean` verification & `ghost` isolation, `hot`/`cold` liveness, `.pproj` cycle/foreign rejection. |
| **Legacy Compatibility Archive (Frozen)** | `Tst/RegressionTests/` (**424** cases) | `p-driver` (`regression_parity`, `legacy_dynamic_parity`) | Quarantined read-only archive (dead 2014 `Prt_disabled`/`Pt_disabled`/`comingsoon.txt` removed): **424/424** static compile parity + **138/138 `DynamicError`** + **134/134 valid `Correct`** (+ 3 explicitly quarantined legacy-broken `Feature5ModuleSystem` cases, + `chooseExpr1`, which must fail because P 4 includes `n` in `choose(n)`). No new tests added here. |

---

## 2. Inline Directive Grammar (`//@` and `//~`)

Every new test in `Tst/ui/`, `Tst/runtime/`, or `Tst/conformance/` is a single self-describing `.p` file:

```p
//@ mode: compile-fail
//@ flags: --collecting
//@ verify-lsp: true
event ePing: int;
machine M {
    start state S {
        entry {
            var x: int;
            x = true;           //~ ERROR E0201
            send this, ePong;   //~ ERROR E0103
                                //~ HELP did you mean 'ePing'
        }
    }
}
```

Supported header directives: `mode` (`compile-pass | compile-fail | lint | check | conformance`), `flags` (`--strict-errors | --collecting | --ignore-foreign-files | --invariants`), `engines` (`bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact, rust-emit, observe`), `buffer` (`queue=<verdict>, perSender=<verdict>, bag=<verdict>`: the verdict for each default buffer to try), `expect` (`<verdict>`), `expect-machine`, `expect-state`, `expect-message`, `expect-note`, `expect-property`, `schedules`, `max-steps`, `max-depth`, `max-states`, `max-queue-size`, `liveness`, `verify-fmt`, `verify-lsp`, `verify-replay`, `verify-shrink`.

- A `<verdict>` is `pass`, `bug(<BugCategory>)`, `incomplete(<limit>)` (the check stopped at this limit: `depth`, `states`, `memory`, `time`, `queue`, `instructions` or `state_restore`) `discarded` (a false `assume` ended every run), `invariants-not-checked` or `not-reached` (no state satisfied some `reachable`, or some spec with `hot` states never got into one). For a test with `expect violation X;` it is `expected(<BugCategory>)` (X failed, so the test passes) or `expected-not-found`. An explicit engine that stops at a limit is never a `pass`: give the test a larger limit, or expect `incomplete`.
- `max-depth` (default: `max-steps`, at most 1000), `max-states` (default 100000) and `max-queue-size` bound the explicit engines. `liveness: false` is `--no-liveness`.
- `//~ BUG` marks the line where `p check` has to report the bug, in every engine. If a file with several tests marks several lines, each has to be found.
- `expect-note` is a part of one of the sentences that the text report prints below the verdict.
- `expect-property` is a part of one line of the report on invariants, such as `invariant Agree: held`. It can be repeated.
- `pex+ample` is `--dpor`. `pex+dpor` is `--dpor --no-liveness` (source sets), except for models with hot states, where it needs the cycle check and is `--dpor` too.

---

## 3. Cross-Engine Differential Oracles

1. **Oracle A (`p-vm` ↔ `p-rust-emit`)**: Executes identical event schedules on `p-vm` bytecode and live `rustc --edition 2024 -D warnings` compiled Sans-I/O state machines & monitors; asserts step-by-step equality of states, fields of every type but foreign ones, effects (with targets, ids and arguments of new machines, and also those before a failure), halted flags, and errors.
2. **Oracle B (`PObserve` VM ↔ Compiled Rust ↔ Multi-Core Shards)**: Feeds identical multi-partition JSONL streams through `VmMonitorFactory` (`workers=1` vs `workers=4`) and compiled native Rust monitors; asserts identical verdicts, partition/event violations, and end-of-stream liveness/scenario status.
3. **Oracle C (8-Way `PEx` Reduction Soundness)**: Asserts 100% verdict identity across `pex`, `pex+dpor`, `pex+ample`, `pex+symmetry`, `pex+scalarset`, `pex+bfs`, `pex+iddfs`, and `pex+exact`, plus `incremental_state_hash == hash_full` and `decode_canonical(encode_canonical(s)) == s`. No engine may stop at a limit.
   `buffer_kinds_oracle.rs` adds a second implementation of the buffer rules: random programs with a `queue`, `perSender` buffer or bag on each machine must have exactly the message orders that it lists, in the VM and in every search mode. It also runs random programs with actions, and compares where they can get stuck. `structured_differential.rs` starts the same actions in the VM and in generated Rust. `Docs/p4-rust/semantics-tests/scripts/reference_vs_check.py` compares `p check` with the reference interpreter of the rules; it is run by hand.
4. **Oracle D (`p-vm` ↔ `PLean.step`)**: Executes shared protocols on both Rust `p-vm` and Lean 4 `PLean.step` (`NetSem.fifo`), kernel-checked by `lake env leanchecker` with zero `sorry`.
5. **Oracle E (Frontend ↔ Formatter ↔ LSP)**: Enforces `fmt(fmt(x)) == fmt(x)`, lossless 1:1 `TriviaMap` comment preservation, span-agnostic AST equivalence, and exact `(line, severity, code)` parity between `p-lsp` and `p compile` + `p-lint`.
6. **Oracle F (invariants ↔ a simple evaluator)**: `invariants_vs_simple_evaluator` makes random models with random invariants. The models have all kinds of buffers, actions, parameters and several instances of each spec, and the invariants use methods, literals, constants, `if`, `with` and f-strings, too. A second evaluator, which shares no code with `p-vm`, tries all values of a window for each number and reads the messages off the trace. Both must give the same result in every state of random runs. For small models, the exhaustive searches must find exactly the invariants that are false in some run, and reach exactly the `reachable` conditions that are true in some state. `check_invariants` in `p-driver` runs `p check --invariants` on `Tst/verify/`: no invariant that is proved may be false.

---

## 4. Three-Tier CI Pipeline (`.github/workflows/rust-ci.yml`)

| Tier | Job | Trigger | Enforces |
|---|---|---|---|
| **Tier 1a** | `rust-pr-gate` | Every push / PR | `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, full 20-crate `cargo test --workspace` (directive suites, 276+424 legacy parity, `PortfolioTests`, 22 Tutorials, 279 `PObserve`, 502 `p fmt`, 40+6 structured differential, LSP, Foreign SDK, DAG + `#![forbid(unsafe_code)]`), unified `p` binary smoke checks. |
| **Tier 1b** | `peasyai-contract-gate` | Every push / PR | Builds live Rust `p` binary and runs `Src/PeasyAI` P 4.0 JSON contract, error parser, and MCP contract tests (`test_p4_json_contracts.py`, `test_error_parsers.py`, `test_mcp_contracts.py`) with zero `.NET` installed. |
| **Tier 2** | `plean-formal-gate` | Push / schedule / manual | Checks out a fixed commit of the private `p-org/PLean` with the read-only secret `PLEAN_READ_TOKEN` (nothing under `PLean/` may be cached, because this repository is public), builds its library, runs `PLEAN_REQUIRED=1 cargo test -p p-backend-plean` (zero silent skips: live `lake env leanchecker` + 44-transition `p-vm` ↔ `PLean.step` conformance). |
| **Tier 3** | `nightly-stress-and-perf` | Nightly cron / manual | `P4_FUZZ_CASES=200` release-mode structured differential stress test + release throughput benchmarks (`Tutorial/1_ClientServer` `s=500`, `Tutorial/6_Raft` `s=200`). |

## Verifier suite (`Tst/verify/`)

Each file states both verdicts:

```text
//@ verify: pass | fail | incomplete | unsupported
//@ check: pass | fail | skip [options of p check]
```

- `fail` needs a proof obligation that failed. A generated file that Lean rejects does not count.
- `incomplete`: every obligation holds, but the model states something that has none.
- `unsupported`: a V0101 error.
- `skip`: the model has no test, or the checker cannot run it.

`check: fail --invariants` runs `p check` with that option. A pair `verify: pass` and `check: fail` is rejected. Whatever the header says, no invariant of a model with `verify: pass` may fail under `p check --invariants`. The Lean half needs PLean (`PLEAN_REQUIRED=1`).

`Docs/p4-rust/semantics-tests/scripts/verify_vs_check.py` makes the same comparison on random models. `verify_formulas.py`, next to it, checks random nested formulas that are known to be true, to be false or to have no value because of a missing key; only the true ones may be proved. `verify_expressions.py` runs the generated Lean text of random expressions, with collections, queries and functions that can fail, and compares the values with those of `p check`. Run all three after any change to `p-plean-emit`.
