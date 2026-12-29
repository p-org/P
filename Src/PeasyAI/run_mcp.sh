#!/usr/bin/env bash
# PeasyAI MCP Server launcher (P 4.0 Rust — zero .NET dependency).
# Configuration is loaded from ~/.peasyai/settings.json
# Run  peasyai-mcp init  to create the config file.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"

cd "${SCRIPT_DIR}"

# Prefer locally built or Cargo-installed P 4.0 Rust `p` binary on PATH
export PATH="${HOME}/.cargo/bin:${REPO_ROOT}/target/release:${REPO_ROOT}/target/debug:${PATH}"

if [ -x "${SCRIPT_DIR}/.venv/bin/peasyai-mcp" ]; then
  exec "${SCRIPT_DIR}/.venv/bin/peasyai-mcp" "$@"
elif command -v peasyai-mcp >/dev/null 2>&1; then
  exec peasyai-mcp "$@"
else
  exec env PYTHONPATH="${SCRIPT_DIR}/src${PYTHONPATH:+:${PYTHONPATH}}" python3 -m ui.mcp.entry "$@"
fi
