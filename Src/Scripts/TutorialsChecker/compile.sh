#!/usr/bin/env bash
# Compile all tutorial P projects using the P 4.0 Rust `p` CLI.
# Usage: ./compile.sh [tutorials_dir]

set -euo pipefail

TUTORIALS_DIR="${1:-Tutorial}"
P_BIN="${P_CLI_PATH:-p}"

if ! command -v "${P_BIN}" >/dev/null 2>&1 && [ ! -x "${P_BIN}" ]; then
  echo "Error: P 4.0 'p' binary not found on PATH (or set P_CLI_PATH)." >&2
  exit 1
fi

for folder in "${TUTORIALS_DIR}"/*/; do
  [ -d "${folder}" ] || continue
  shopt -s nullglob
  pproj_files=("${folder}"*.pproj)
  shopt -u nullglob

  if [ "${#pproj_files[@]}" -gt 0 ]; then
    pproj="${pproj_files[0]}"
    echo "------------------------------------------------------"
    echo "Compiling ${pproj}"
    echo "------------------------------------------------------"
    "${P_BIN}" compile --pproj "${pproj}" --ignore-foreign-files
  else
    echo "------------------------------------------------------"
    echo "Skipping ${folder} (no top-level .pproj file)"
    echo "------------------------------------------------------"
  fi
done