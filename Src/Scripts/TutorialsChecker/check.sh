#!/usr/bin/env bash
# Run model-checking smoke tests across tutorial P projects using P 4.0 Rust `p`.
# Usage: ./check.sh [tutorials_dir] [default_schedules] [raft_schedules]

set -euo pipefail

TUTORIALS_DIR="${1:-Tutorial}"
DEFAULT_SCHEDULES="${2:-1000}"
RAFT_SCHEDULES="${3:-200}"
P_BIN="${P_CLI_PATH:-p}"

if ! command -v "${P_BIN}" >/dev/null 2>&1 && [ ! -x "${P_BIN}" ]; then
  echo "Error: P 4.0 'p' binary not found on PATH (or set P_CLI_PATH)." >&2
  exit 1
fi

passed_count=0
failed_count=0
failed_tests=()

for folder in "${TUTORIALS_DIR}"/*/; do
  [ -d "${folder}" ] || continue
  shopt -s nullglob
  pproj_files=("${folder}"*.pproj)
  shopt -u nullglob

  if [ "${#pproj_files[@]}" -eq 0 ]; then
    echo "------------------------------------------------------"
    echo "Skipping ${folder} (no top-level .pproj file)"
    echo "------------------------------------------------------"
    continue
  fi

  pproj="${pproj_files[0]}"
  folder_name="$(basename "${folder}")"

  if [ "${folder_name}" = "6_Raft" ]; then
    SCHEDULES="${RAFT_SCHEDULES}"
  else
    SCHEDULES="${DEFAULT_SCHEDULES}"
  fi

  echo "------------------------------------------------------"
  echo "Checking ${pproj} (${SCHEDULES} schedules per test)"
  echo "------------------------------------------------------"

  mapfile -t test_cases < <("${P_BIN}" check --pproj "${pproj}" --ignore-foreign-files --list-tests)

  if [ "${#test_cases[@]}" -eq 0 ]; then
    echo "Skipping ${folder_name}: no test cases discovered"
    continue
  fi

  for tc in "${test_cases[@]}"; do
    [ -n "${tc}" ] || continue
    # Skip parametric / foreign-only test cases that contain an underscore
    if [[ "${tc}" == *"_"* ]]; then
      echo "Skipping ${tc} (contains underscore)"
      continue
    fi

    echo "Checking ${folder_name} :: ${tc} (-s ${SCHEDULES})"
    if "${P_BIN}" check --pproj "${pproj}" --ignore-foreign-files -tc "${tc}" -s "${SCHEDULES}"; then
      passed_count=$((passed_count + 1))
    else
      failed_count=$((failed_count + 1))
      failed_tests+=("${folder_name}::${tc}")
    fi
  done
done

echo "======================================================"
echo "Tutorial check summary: passed=${passed_count}, failed=${failed_count}"
if [ "${#failed_tests[@]}" -gt 0 ]; then
  echo "Failing / intentional-bug tests: ${failed_tests[*]}"
fi
echo "======================================================"
