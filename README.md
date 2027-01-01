<div align="center">
  <img src="Icon/icon.png" width="20%">
  <h2>Formal Modeling and Analysis of Distributed Systems</h2>
</div>

[![P 4.0 Verification CI](https://github.com/p-org/P/actions/workflows/rust-ci.yml/badge.svg?branch=p4-rust)](https://github.com/p-org/P/actions/workflows/rust-ci.yml)
[![Docker image](https://img.shields.io/badge/ghcr.io-p--org%2Fp-blue?logo=docker)](https://github.com/p-org/P/pkgs/container/p)
[![GitHub license](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE.txt)

---

P is a state-machine-based programming language for formally modeling and specifying complex distributed systems. P allows programmers to model their system design as a collection of communicating state machines and provides automated reasoning backends to check that the system satisfies the desired correctness specifications.

**P 4.0** (`p4-rust`) is a clean-room, single-binary Rust toolchain (**Rust 1.88+**, Edition 2024, `#![forbid(unsafe_code)]` across all 21 crates) with zero `.NET`, Java, or Maven dependencies.

## Quick Start

### Build from Source (Rust 1.88+)

```bash
cargo build --release -p p-cli
./target/release/p --version
```

Or install `p` into `~/.cargo/bin`:

```bash
cargo install --path crates/p-cli
p --version
```

### Use the Single-Binary Docker Image

The official P 4.0 Docker image bundles only the native `p` Rust binary and `graphviz` (zero `.NET`, JDK, or Maven):

```bash
docker build -t p .
docker run --rm -it -v "$PWD":/workspace p
```

Or run a one-shot command against a P project:

```bash
docker run --rm -v "$PWD":/workspace p p compile
docker run --rm -v "$PWD":/workspace p p check -tc tcSingleClient -s 100
```

## Unified `p` CLI Subcommands

| Subcommand | Description |
|------------|-------------|
| `p compile` | Multi-error type-checking, module algebra elaboration, and Core P IR lowering (`--json`, `--strict-errors` / `-se`, `--ignore-foreign-files`). |
| `p check` | Unified Rust register bytecode VM (`p-vm`) model checker supporting BugFinding (`random`, `pct`, `fairpct`, `pos`, `probabilistic`), explicit-state `PEx` (`--mode pex`, `--bfs`, `--iddfs`, `--exact-state`, `--dpor`, `--symmetry`, `--scalarset`, `--default-buffer bag`), `Auto` hybrid handoff, Fest scenario coverage (`--sch-feedbackpct`), mutation testing, and Rust foreign code (`--allow-foreign`). |
| `p export` | Export read-only Lean 4 `Protocol.lean` (`--lean`, non-clobbering 3-layer companion workflow) or runtime-free Sans-I/O Rust state machines & compiled native monitors (`--rust`). |
| `p verify` | Deductive verification via external Lean 4 [`PLean`](https://github.com/p-org/PLean) (`--auto` or 3-layer companion `Verify.lean`, kernel-checked with `lake env leanchecker`). |
| `p observe` | Massively parallel Rust `PObserve` runtime monitoring over JSONL / OpenTelemetry / `--stdin` / TCP streams using compiled Rust or `p-vm` monitors. A log that is not fully understood, or that leaves the result open, is `INCONCLUSIVE` (exit code 3), never a pass. |
| `p fmt` | Lossless, comment-preserving, idempotent canonical P formatter (`--check` for CI, `--stdin` for pipes). |
| `p migrate` | Rewrite a P 3 model to the syntax of P 4, in place, and list what a person has to decide (`--check` for CI). See [`MIGRATING.md`](Docs/p4-rust/MIGRATING.md). |
| `p lsp` | Clean-room JSON-RPC 2.0 LSP 3.17 language server over stdio (live multi-error diagnostics, lint quick-fixes, hover, definition/references, workspace rename, formatting, completions). |
| `p merge-scenario-coverage` | Aggregate per-test-case `*_scenario_coverage.json` Fest artifacts into a unified report. |

## Impact

P enables developers to model system designs as communicating state machines—a natural fit for microservices and service-oriented architectures. Teams across AWS building flagship products—from storage (S3, EBS), to databases (DynamoDB, MemoryDB, Aurora), to compute (EC2, IoT)—use P to reason about the correctness of their designs. P has helped these teams eliminate several critical bugs early in the development process.

<div align="center">
      <a href="https://www.youtube.com/watch?v=FdXZXnkMDxs">
         <img src="https://img.youtube.com/vi/FdXZXnkMDxs/hqdefault.jpg" style="width:40%;">
      </a>
      <br/>
      <em><a href="https://youtu.be/FdXZXnkMDxs?si=iFqpl16ONKZuS4C0">(Re:Invent 2023) Gain confidence in system correctness & resilience with Formal Methods</a></em>
</div>

> 📄 [**Systems Correctness Practices at Amazon Web Services**](https://cacm.acm.org/practice/systems-correctness-practices-at-amazon-web-services/) — _Marc Brooker and Ankush Desai_, Communications of the ACM, 2025.

### Why Teams Choose P

| Benefit | Description |
|---------|-------------|
| **Thinking Tool** | Writing specifications forces rigorous design thinking—many bugs are caught before any code runs. |
| **Bug Finder** | Model checking uncovers corner-case bugs that stress testing and integration testing miss. |
| **Faster Iteration** | After initial modeling, changes can be validated quickly before implementation. |

## What's New in P 4.0

### Clean-Room Rust Toolchain & Unified Engine

- **68×–134× faster** model checking on a threadless, receiver-FIFO Rust register bytecode VM (`p-vm`) with $O(1)$ incremental 128-bit state hashing, Actor DPOR, symmetry reductions, and post-bug trace shrinking.
- **Deductive Verification (`PLean`)**: Export `.p` models directly to read-only `Protocol.lean` and run `#pverify` + `lake env leanchecker` without clobbering companion proof files.
- **Sans-I/O Rust Codegen (`p export --rust`)**: Lower deterministic `implementation` modules to runtime-free Rust state machines and `spec`/`scenario` monitors to compiled native Rust monitors.
- **Parallel Rust `PObserve` (`p observe`)**: Validate service logs from any backend (Rust, Go, Java, C++, Python) against P specifications with key-partitioned multi-core shards and windowed k-way sequencing.
- **Editor Tooling (`p lsp` & `p fmt`)**: Native LSP 3.17 server and lossless comment-preserving formatter built directly into the `p` binary.

### PeasyAI — P for Coding Agents

An MCP server that gives **Cursor** and **Claude Code** the P toolchain:

- **9** tools to create, compile and check P projects; a failed check returns the bug and its trace
- **14** language guides and a search over example programs
- No API keys: the agent writes the code, and PeasyAI never calls a language model

👉 [Get started with PeasyAI](Src/PeasyAI/README.md) | [PeasyAI Guide](Docs/docs/getstarted/peasyai.md)

### Multi-Error Compilation & Structured Diagnostics

`p compile` reports ALL type and semantic errors in one pass by default with stable error codes (`E0001`–`E0502`, `P0001`–`P0004`, `W0101`, `L0101`–`L0104`), cascade-suppression, and machine-readable `--json` output:

```bash
$ p compile --json            # versioned CompileReport v1 JSON (multi-error default)
$ p compile --strict-errors   # abort-on-first legacy behavior (-se)
```

## P 4.0 Architecture & Documentation

- [Architectural Re-Evaluation](Docs/p4-rust/ARCHITECTURAL_REEVALUATION.md)
- [Implementation Plan](Docs/p4-rust/IMPLEMENTATION_PLAN.md)
- [Phase Status & Verification Summary](Docs/p4-rust/PHASE_STATUS.md)
- [Test & Differential Conformance Strategy](Docs/p4-rust/TEST_STRATEGY.md)
- [Error Code Registry](Docs/p4-rust/ERROR_CODES.md)

## Learn More

Documentation site: **[https://p-org.github.io/P/](https://p-org.github.io/P/)**

[What is P?](https://p-org.github.io/P/whatisP/) | [Getting Started](Docs/docs/getstarted/install.md) | [PeasyAI](Docs/docs/getstarted/peasyai.md) | [Tutorials](Tutorial/) | [Case Studies](https://p-org.github.io/P/casestudies/) | [Publications](https://p-org.github.io/P/publications/)

If you have any questions, please feel free to create an [issue](https://github.com/p-org/P/issues), ask on [discussions](https://github.com/p-org/P/discussions), or [email us](mailto:ankushdesai@gmail.com).

> _P has always been a collaborative project between industry and academia (since 2013). The P team welcomes contributions and suggestions from all of you! See [CONTRIBUTING](CONTRIBUTING.md) for more information._
