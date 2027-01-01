# PeasyAI

An MCP server for the [P programming language](https://p-org.github.io/P/).

PeasyAI is an MCP (Model Context Protocol) server that gives coding agents such as **Cursor** and **Claude Code** the P toolchain: **9 tools** and **14 resources** to compile and check P programs, read the language guides and search example programs. The agent writes the P code; PeasyAI never calls a language model itself, so it needs no API keys.

## Features

- **Compile and check** — runs the native `p` binary and returns its `CompileReport` v1 and `CheckReport` v2 results
- **Bugs with their traces** — a failed check comes back with the message, the place in the code and the shortened trace
- **Language guides and examples** — the P guides, and a search over example programs that runs on your machine
- **No credentials** — PeasyAI never calls a language model; your coding agent writes the P code

---

## Quick Start

> **Prerequisite:** Install Python ≥ 3.10 and the P 4.0 Rust `p` binary first (zero `.NET` or Java required).
> See the [P installation guide](../../Docs/docs/getstarted/install.md) for details.

```bash
# 1. Install PeasyAI from source
git clone -b p4-rust https://github.com/p-org/P.git
pip install ./P/Src/PeasyAI

# 2. Add to Cursor or Claude Code (pick one)
#    Cursor:  add the snippet below to ~/.cursor/mcp.json
#    Claude:  claude mcp add peasyai -- peasyai-mcp
```

---

## Installation

### Prerequisites

PeasyAI relies on the P 4.0 Rust `p` binary at runtime to compile and model-check your programs:

| Dependency | Why it's needed | Install |
|------------|-----------------|---------|
| **Python ≥ 3.10** | Runs the PeasyAI MCP server | [python.org/downloads](https://www.python.org/downloads/) |
| **P 4.0 Rust `p` binary** | Compiles (`p compile --json`) and model-checks (`p check --json`) P programs | `cargo install --path crates/p-cli` ([installation guide](../../Docs/docs/getstarted/install.md)) |

Verify your setup:

```bash
python3 --version          # ≥ 3.10
p --version                # P 4.0 Rust CLI on PATH (or set P_CLI_PATH)
```

### Install PeasyAI

Release 1.0.0 is the older version, which calls a language model and needs API keys. Until the next release, install from source:

```bash
git clone -b p4-rust https://github.com/p-org/P.git
pip install ./P/Src/PeasyAI
```

To change PeasyAI itself, use `pip install -e ".[dev]"` in `Src/PeasyAI`.

---

## Add to Cursor

Edit **`~/.cursor/mcp.json`** (create the file if it doesn't exist):

```json
{
  "mcpServers": {
    "peasyai": {
      "command": "peasyai-mcp",
      "args": []
    }
  }
}
```

Restart Cursor — the PeasyAI tools will appear in the MCP panel.

## Add to Claude Code

```bash
claude mcp add peasyai -- peasyai-mcp
```

---

## Configuration

Set `P_CLI_PATH` to use a `p` binary that is not on your `PATH`. There is nothing else to configure.

---

## MCP Tools (9)

| Category | Tool | Description |
|----------|------|-------------|
| **Project** | `peasy-ai-create-project` | Create an empty P project (`p.toml` and the folders `src`, `spec` and `test`) |
| | `peasy-ai-save-file` | Save P code to a file and compile the project |
| **Checking** | `peasy-ai-compile` | Compile a P project via `p compile --json` |
| | `peasy-ai-check` | Check a P project via `p check --json`. For each failed test it returns the bug, the steps that lead to it and a replay string, and for every test what the check says nothing about. The option `invariants` also evaluates each `invariant`, `init`, `axiom` and `reachable`. A `reachable` or `expect violation` inside a test needs no option |
| **Language help** | `peasy-ai-syntax-help` | P language syntax help by topic |
| | `peasy-ai-search-examples` | Search the example P programs |
| | `peasy-ai-get-context` | Get examples and hints for a machine, spec, test or type |
| | `peasy-ai-index-examples` | Add your own P files to the examples |
| **Environment** | `peasy-ai-validate-env` | Check that the `p` binary can be found |

## MCP Resources (14)

| Resource URI | Description |
|--------------|-------------|
| `p://guides/syntax` | The whole language: all guides about the syntax in one text |
| `p://guides/basics` | P language fundamentals |
| `p://guides/machines` | State machine patterns |
| `p://guides/types` | Type system guide |
| `p://guides/events` | Event handling guide |
| `p://guides/enums` | Enum types guide |
| `p://guides/statements` | Statements and expressions guide |
| `p://guides/specs` | Specification monitors guide |
| `p://guides/tests` | Test cases guide |
| `p://guides/modules` | Module system guide |
| `p://guides/compiler` | Compiler usage guide |
| `p://guides/common_errors` | Common compilation errors and fixes |
| `p://examples/program` | A complete P project |
| `p://about` | About the P language |

---

## Typical Workflow

1. **Create the project** — `peasy-ai-create-project(output_dir, project_name)`
2. **Read up** — `peasy-ai-syntax-help` and `peasy-ai-search-examples`
3. **Write the code** — the agent writes types, machines, specs and tests, and saves each file with `peasy-ai-save-file`, which also compiles
4. **Check** — `peasy-ai-check(path)`
5. **Fix** — the agent reads the bug and its trace, changes the code and checks again

---

## Troubleshooting

| Problem | Fix |
|---------|-----|
| `peasyai-mcp: command not found` | Make sure the pip install location is on your `PATH`. Try `python3 -m site --user-base` to find it, or use `pipx install` instead. |
| `p: command not found` | Build or install the P 4.0 Rust binary (`cargo install --path crates/p-cli`), ensure `~/.cargo/bin` is on your `PATH`, or set `P_CLI_PATH`. |
| MCP server not showing in Cursor | Restart Cursor after editing `~/.cursor/mcp.json`. Check the MCP panel for error messages. |

---

## Development

### Running the MCP Server Standalone

```bash
# Installed
peasyai-mcp

# Development (from source, repo-relative launcher)
./run_mcp.sh
```

### Running Tests

```bash
# From the P repo root (with built Rust `p` binary on PATH)
cargo build --bin p
PATH="$PWD/target/debug:$PATH" python3 -m pytest \
  Src/PeasyAI/tests/test_p4_json_contracts.py \
  Src/PeasyAI/tests/test_error_parsers.py \
  Src/PeasyAI/tests/test_mcp_contracts.py -v

# Or from Src/PeasyAI
cd Src/PeasyAI
make test-unit         # offline unit tests
make test-contracts    # MCP contract tests
```

### Releasing a New Version

Tag the commit and push — GitHub Actions will build the wheel and create a release:

```bash
git tag peasyai-v<VERSION>
git push origin peasyai-v<VERSION>
```
