# PeasyAI

AI-powered code generation, compilation, and formal verification for the [P programming language](https://p-org.github.io/P/).

PeasyAI exposes an MCP (Model Context Protocol) server that works with **Cursor** and **Claude Code**, giving you **20 tools** and **14 resources** for generating P state machines from design documents, compiling them via P 4.0 `p compile --json`, and verifying correctness via `p check --json` (zero `.NET` or Java dependency).

## Features

- **Design Doc → Verified P Code** — Generate types, state machines, safety specs, and test drivers from a plain-text design document
- **Native P 4.0 JSON Integration** — Consumes versioned `CompileReport` v1 and `CheckReport` v1 JSON directly from the single native Rust `p` binary
- **Multi-Provider LLM Support** — Snowflake Cortex, AWS Bedrock, Direct Anthropic
- **Ensemble Generation** — Best-of-N candidate selection with live compile scoring
- **Auto-Fix Pipeline** — Diagnostic-code-driven compilation error fixers and structured `CheckReport` bug diagnosis & repair
- **Human-in-the-Loop** — Falls back to user guidance when automated fixing fails
- **RAG-Enhanced** — 1,200+ indexed P code examples improve generation quality

---

## Quick Start

> **Prerequisite:** Install Python ≥ 3.10 and the P 4.0 Rust `p` binary first (zero `.NET` or Java required).
> See the [P installation guide](../../Docs/docs/getstarted/install.md) for details.

```bash
# 1. Install PeasyAI from the latest GitHub release
pip install https://github.com/p-org/P/releases/download/peasyai-v1.0.0/peasyai_mcp-1.0.0-py3-none-any.whl

# 2. Configure LLM credentials
peasyai-mcp init          # creates ~/.peasyai/settings.json — edit with your keys

# 3. Add to Cursor or Claude Code (pick one)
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

Install the latest release directly from GitHub — **no git clone required**:

```bash
pip install https://github.com/p-org/P/releases/download/peasyai-v1.0.0/peasyai_mcp-1.0.0-py3-none-any.whl
```

> Check the [Releases page](https://github.com/p-org/P/releases) for the latest version.

To upgrade to a newer release:

```bash
pip install --force-reinstall https://github.com/p-org/P/releases/download/peasyai-v<VERSION>/peasyai_mcp-<VERSION>-py3-none-any.whl
```

<details>
<summary><strong>Alternative: install from source (for development)</strong></summary>

```bash
git clone https://github.com/p-org/P.git
cd P/Src/PeasyAI
pip install -e ".[dev]"       # editable install — local changes take effect immediately
```

</details>

### Configure

```bash
peasyai-mcp init
```

This creates **`~/.peasyai/settings.json`** (similar to `~/.claude/settings.json`).
Open it and fill in the credentials for the LLM provider you want to use:

```json
{
  "llm": {
    "provider": "snowflake",
    "model": "claude-sonnet-4-5",
    "timeout": 600,
    "providers": {
      "snowflake": {
        "api_key": "your-snowflake-pat-token",
        "base_url": "https://your-account.snowflakecomputing.com/api/v2/cortex/openai"
      },
      "anthropic": {
        "api_key": "your-anthropic-key",
        "model": "claude-3-5-sonnet-20241022"
      },
      "bedrock": {
        "region": "us-west-2",
        "model_id": "anthropic.claude-3-5-sonnet-20241022-v2:0"
      }
    }
  },
  "generation": {
    "ensemble_size": 3,
    "output_dir": "./PGenerated"
  }
}
```

> **Only fill in the provider you use.** Set `"provider"` to `"snowflake"`, `"anthropic"`, or `"bedrock"`.

Verify everything is set up correctly:

```bash
peasyai-mcp config
```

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

## Configuration Reference

All configuration lives in **`~/.peasyai/settings.json`**.

| Key | Example | Description |
|-----|---------|-------------|
| `llm.provider` | `"snowflake"` | Active provider: `snowflake`, `anthropic`, or `bedrock` |
| `llm.model` | `"claude-sonnet-4-5"` | Model name (uses provider default if omitted) |
| `llm.timeout` | `600` | Request timeout in seconds |
| `llm.providers.snowflake.api_key` | | Snowflake Programmatic Access Token |
| `llm.providers.snowflake.base_url` | | Snowflake Cortex endpoint URL |
| `llm.providers.anthropic.api_key` | | Anthropic API key |
| `llm.providers.bedrock.region` | `"us-west-2"` | AWS region |
| `llm.providers.bedrock.model_id` | | Bedrock model ID |
| `generation.ensemble_size` | `3` | Best-of-N candidates per file |
| `generation.output_dir` | `"./PGenerated"` | Default output directory |

**Precedence:** Environment variables (`P_CLI_PATH`, LLM keys) > `~/.peasyai/settings.json` > built-in defaults.

---

## LLM Providers

### Snowflake Cortex

1. Log into your Snowflake account
2. Go to **Admin → Security → Programmatic Access Tokens**
3. Create a token with Cortex API permissions
4. Set `"provider": "snowflake"` and fill in `api_key` and `base_url`

### Anthropic (Direct API)

Set `"provider": "anthropic"` and fill in `api_key`.

### AWS Bedrock

Ensure `~/.aws/credentials` is configured, then set `"provider": "bedrock"`.

---

## MCP Tools (20)

| Category | Tool | Description |
|----------|------|-------------|
| **Generation** | `peasy-ai-create-project` | Create P project skeleton (`PSrc/`, `PSpec/`, `PTst/`, `.pproj`) |
| | `peasy-ai-gen-types-events` | Generate types, enums, and events file |
| | `peasy-ai-gen-machine` | Generate a single state machine (two-stage, ensemble) |
| | `peasy-ai-gen-spec` | Generate safety specification / monitor |
| | `peasy-ai-gen-test` | Generate test driver |
| | `peasy-ai-save-file` | Save generated code to disk with proactive compilation check |
| **Compilation** | `peasy-ai-compile` | Compile a P project via `p compile --json` |
| | `peasy-ai-check` | Run model-checking verification via `p check --json` |
| **Fixing** | `peasy-ai-fix-compile-error` | Fix a single compilation error |
| | `peasy-ai-fix-checker-error` | Fix a PChecker error from a `CheckReport` JSON or trace |
| | `peasy-ai-fix-all` | Iteratively fix all compilation errors |
| | `peasy-ai-fix-bug` | Auto-diagnose and fix PChecker failures from the latest `CheckReport` |
| **Workflows** | `peasy-ai-run-workflow` | Execute a multi-step workflow (`compile_and_fix`, `full_verification`, etc.) |
| | `peasy-ai-resume-workflow` | Resume a paused workflow with user guidance |
| | `peasy-ai-list-workflows` | List available and active workflows |
| **Query** | `peasy-ai-syntax-help` | P language syntax help by topic |
| **RAG** | `peasy-ai-search-examples` | Search the P program database |
| | `peasy-ai-get-context` | Get contextual examples and hints for P code generation |
| | `peasy-ai-index-examples` | Index your own P files into the corpus |
| **Environment** | `peasy-ai-validate-env` | Check P 4.0 `p` binary, LLM provider, and config |

## MCP Resources (14)

| Resource URI | Description |
|--------------|-------------|
| `p://guides/syntax` | Complete P syntax reference |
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
| `p://examples/program` | Complete P program example |
| `p://about` | About the P language |

---

## Typical Workflow

The recommended step-by-step workflow for generating verified P code:

1. **Create project** — `peasy-ai-create-project(design_doc, output_dir)`
2. **Generate types** — `peasy-ai-gen-types-events(design_doc, project_path)` → review → `peasy-ai-save-file`
3. **Generate machines** — `peasy-ai-gen-machine(name, design_doc, project_path)` for each → review → `peasy-ai-save-file`
4. **Generate spec** — `peasy-ai-gen-spec("Safety", design_doc, project_path)` → review → `peasy-ai-save-file`
5. **Generate test** — `peasy-ai-gen-test("TestDriver", design_doc, project_path)` → review → `peasy-ai-save-file`
6. **Compile** — `peasy-ai-compile(project_path)`
7. **Fix errors** — `peasy-ai-fix-all(project_path)` if compilation fails
8. **Verify** — `peasy-ai-check(project_path)` to run PChecker
9. **Fix bugs** — `peasy-ai-fix-bug(project_path)` if PChecker finds issues

Or use **`peasy-ai-run-workflow("full_verification", project_path)`** to automate steps 6–9.

---

## Human-in-the-Loop Error Fixing

The `peasy-ai-fix-compile-error` and `peasy-ai-fix-checker-error` tools try up to 3 automated fixes. If all fail, they return `needs_guidance: true` with diagnostic questions. Call the tool again with `user_guidance` containing the user's hint:

```
→ peasy-ai-fix-compile-error(...)             # attempt 1 — fails
→ peasy-ai-fix-compile-error(...)             # attempt 2 — fails
→ peasy-ai-fix-compile-error(...)             # attempt 3 — fails, returns needs_guidance=true
→ Ask user for guidance
→ peasy-ai-fix-compile-error(user_guidance="The type should be…")  # succeeds
```

---

## Troubleshooting

| Problem | Fix |
|---------|-----|
| `peasyai-mcp: command not found` | Make sure the pip install location is on your `PATH`. Try `python3 -m site --user-base` to find it, or use `pipx install` instead. |
| `p: command not found` | Build or install the P 4.0 Rust binary (`cargo install --path crates/p-cli`), ensure `~/.cargo/bin` is on your `PATH`, or set `P_CLI_PATH`. |
| MCP server not showing in Cursor | Restart Cursor after editing `~/.cursor/mcp.json`. Check the MCP panel for error messages. |
| LLM calls failing | Run `peasyai-mcp config` to verify your credentials are loaded correctly. |

---

## Development

### Running the MCP Server Standalone

```bash
# Installed
peasyai-mcp

# Development (from source, repo-relative launcher)
./run_mcp.sh
```

### Streamlit Web App

```bash
cd Src/PeasyAI
pip install ".[streamlit]"
streamlit run src/app.py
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
make regression        # full regression suite
```

### Releasing a New Version

Tag the commit and push — GitHub Actions will build the wheel and create a release:

```bash
git tag peasyai-v<VERSION>
git push origin peasyai-v<VERSION>
```
