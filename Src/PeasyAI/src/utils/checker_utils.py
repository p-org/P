"""P 4.0 PChecker execution utilities.

Invokes the Rust ``p check --json`` CLI, parses versioned ``CheckReport``
JSON output directly without scraping legacy .NET trace logs, and persists
reports under ``<project_path>/.peasyai/last_check/<test>.report.json`` so the
latest full report can be read after a check.
"""

import json
import logging
import os
import re
import subprocess
import zlib
from datetime import datetime
from glob import glob
from pathlib import Path
from typing import Any, Dict, List, Optional, Tuple

from core.compilation.checker_error_parser import (
    check_reports,
    describe_inconclusive,
)
from core.compilation.environment import EnvironmentDetector
from utils import file_utils

logger = logging.getLogger(__name__)

LAST_CHECK_REL_DIR = os.path.join(".peasyai", "last_check")


def _decode_stream(stream: Any) -> str:
    if isinstance(stream, (bytes, bytearray)):
        return stream.decode("utf-8", errors="replace")
    return str(stream or "")


def _parse_json_check_output(stdout_text: str) -> List[Dict[str, Any]]:
    """The report of each checked test, or an empty list if the output is no check report."""
    try:
        return check_reports(json.loads(stdout_text))
    except json.JSONDecodeError:
        return []


def _safe_test_filename(test_name: str) -> str:
    safe = re.sub(r"[^A-Za-z0-9_.-]+", "_", (test_name or "").strip())
    return safe or "default"


def get_last_check_dir(project_path: str) -> Path:
    """Return ``<project_path>/.peasyai/last_check``."""
    return Path(project_path) / LAST_CHECK_REL_DIR


def clear_persisted_check_reports(project_path: str) -> None:
    """Remove stale persisted P 4.0 CheckReport JSON files before a fresh full run."""
    report_dir = get_last_check_dir(project_path)
    if not report_dir.is_dir():
        return
    for report_file in report_dir.glob("*.report.json"):
        try:
            report_file.unlink()
        except OSError:
            pass


def persist_check_report(
    project_path: str,
    test_name: str,
    report_dict: Dict[str, Any],
) -> Optional[Path]:
    """Persist a P 4.0 ``CheckReport`` dict under ``.peasyai/last_check/<tc>.report.json``."""
    try:
        report_dir = get_last_check_dir(project_path)
        report_dir.mkdir(parents=True, exist_ok=True)
        report_path = report_dir / f"{_safe_test_filename(test_name)}.report.json"
        report_path.write_text(json.dumps(report_dict, indent=2), encoding="utf-8")
        return report_path
    except OSError:
        return None


def _normalize_seed(seed: Any) -> int:
    """Convert a seed string/int into a deterministic non-negative integer."""
    if seed is None:
        seed = "default-seed"
    if isinstance(seed, int) and not isinstance(seed, bool):
        return seed if seed >= 0 else (seed & 0xFFFFFFFF)
    seed_str = str(seed).strip()
    try:
        val = int(seed_str)
        return val if val >= 0 else (val & 0xFFFFFFFF)
    except ValueError:
        return zlib.crc32(seed_str.encode("utf-8")) & 0xFFFFFFFF


def run_pchecker_test_case(
    test_name: Optional[str],
    project_path: str,
    schedules: int = 100,
    timeout_seconds: Optional[int] = 300,
    seed: str = "default-seed",
    max_steps: int = 10000,
    json_output: bool = True,
    invariants: bool = False,
    seconds_per_test: Optional[int] = None,
) -> Tuple[bool, Optional[subprocess.CompletedProcess]]:
    """Run a PChecker test case, or all of them if ``test_name`` is ``None``, via ``p check --json``.

    The name of a parametric test runs all its variants, and all of them must pass. After
    ``timeout_seconds`` the command is stopped and gives no report. After ``seconds_per_test`` the
    checker itself goes on to the next test, and reports what it found so far.
    """
    p_bin = EnvironmentDetector._find_p_compiler() or "p"
    cmd = [p_bin, "check"]
    if json_output:
        cmd.append("--json")
    if invariants:
        cmd.append("--invariants")
    if test_name is not None:
        cmd.extend(["-tc", test_name])
    if seconds_per_test is not None:
        cmd.extend(["--timeout", str(seconds_per_test)])
    cmd.extend(
        [
            "-s",
            str(schedules),
            "--max-steps",
            str(max_steps),
            "--seed",
            str(_normalize_seed(seed)),
        ]
    )
    # Not `print`: the MCP server talks to its client over stdout.
    logger.info(" ".join(cmd))
    env = EnvironmentDetector.get_environment_vars()
    try:
        result = subprocess.run(
            cmd,
            capture_output=True,
            cwd=project_path,
            env=env,
            timeout=timeout_seconds,
        )
        stdout_text = _decode_stream(result.stdout)
        reports = _parse_json_check_output(stdout_text)
        if reports:
            return all(report["ok"] for report in reports), result
        return result.returncode == 0, result
    except subprocess.TimeoutExpired:
        return False, None
    except Exception:
        return False, None


def starts_with_letter(s: str) -> bool:
    stripped = s.strip()
    return bool(stripped and (stripped[0].isalpha() or stripped[0] == "_"))


def discover_tests(project_path: str) -> List[str]:
    """Discover PChecker test cases in ``project_path``."""
    p_bin = EnvironmentDetector._find_p_compiler() or "p"
    env = EnvironmentDetector.get_environment_vars()
    cmd = [p_bin, "check", "--list-tests", "--json"]
    result = subprocess.run(cmd, capture_output=True, cwd=project_path, env=env)
    if result.returncode != 0:
        return []
    stdout_text = _decode_stream(result.stdout).strip()
    if not stdout_text:
        return []

    # Support structured JSON list/object output emitted by P 4.0
    if stdout_text.startswith(("[", "{")):
        try:
            payload = json.loads(stdout_text)
            if isinstance(payload, list):
                return [str(t).strip() for t in payload if str(t).strip()]
            if isinstance(payload, dict):
                tests = payload.get("tests") or payload.get("test_cases") or []
                return [str(t).strip() for t in tests if str(t).strip()]
        except json.JSONDecodeError:
            pass

    lines = [line.strip() for line in stdout_text.splitlines()]
    return [line for line in lines if starts_with_letter(line)]


def try_pchecker_with_reports(
    project_path: str,
    captured_streams_output_dir: Optional[str] = None,
    schedules: int = 100,
    timeout: Optional[int] = 300,
    seed: str = "default-seed",
    max_steps: int = 10000,
    test_name: Optional[str] = None,
    persist_reports: bool = True,
    invariants: bool = False,
) -> Tuple[Dict[str, bool], Dict[str, Dict[str, Any]], Dict[str, Any], Dict[str, str]]:
    """Run discovered (or a single named) PChecker test case(s) via ``p check --json``.

    With ``invariants``, also evaluate the ``invariant``, ``init-condition``, ``axiom`` and
    ``reachable`` declarations of the model.

    Returns:
        ``(results, reports, trace_dicts, trace_logs)`` where:
        - ``results`` maps every run test name to pass/fail ``bool``. A parametric test that was
          asked for by its name has an entry for each of its variants.
        - ``reports`` maps EVERY run test (passing AND failing) to its parsed
          P 4.0 ``CheckReport`` dict so callers always have coverage/lints.
        - ``trace_dicts`` maps failing tests to their report/trace dicts.
        - ``trace_logs`` maps failing tests to serialized JSON/text trace logs.

        A test whose check stopped at a limit or checked nothing is ``False`` in ``results``, but
        it has no entry in ``trace_dicts`` and ``trace_logs``: there is no bug to look at.
    """
    if not captured_streams_output_dir:
        timestamp = datetime.now().strftime("%Y-%m-%d-%H-%M-%S")
        captured_streams_output_dir = f"/tmp/checker-utils/{timestamp}"

    if test_name:
        tests = [test_name]
    else:
        tests = discover_tests(project_path)
        if persist_reports and tests:
            clear_persisted_check_reports(project_path)

    results: Dict[str, bool] = {}
    reports: Dict[str, Dict[str, Any]] = {}
    trace_dicts: Dict[str, Any] = {}
    trace_logs: Dict[str, str] = {}

    # Each run is one command, with the tests that it checks.
    runs: List[Tuple[Optional[str], List[str]]] = [(test, [test]) for test in tests]
    if invariants and not test_name and len(tests) > 1:
        # One test that gets to a `reachable` is enough, and only one command for all tests can
        # tell whether there is one.
        runs = [(None, tests)]

    for selected, checked_tests in runs:
        current_test = selected or "all_tests"
        together = selected is None
        is_pass, result_obj = run_pchecker_test_case(
            selected,
            project_path,
            schedules=schedules,
            # Shrinking a bug takes some time more.
            timeout_seconds=(timeout + 10) * len(tests) if together and timeout is not None else timeout,
            seconds_per_test=timeout if together else None,
            seed=seed,
            max_steps=max_steps,
            json_output=True,
            invariants=invariants,
        )
        out_dir = f"{captured_streams_output_dir}/{current_test}" if captured_streams_output_dir else None
        if out_dir:
            os.makedirs(out_dir, exist_ok=True)

        if result_obj is not None:
            file_utils.write_output_streams(result_obj, out_dir)

        if result_obj is None:
            for name in checked_tests:
                timeout_report = {
                    "schema_version": 3,
                    "ok": False,
                    "verdict": "incomplete",
                    "test_case": name,
                    "mode": "bugfinding",
                    "limits": [
                        {
                            "limit": "time",
                            "bound": None if timeout is None else int(timeout * 1000),
                            "detail": "`p check` gave no result in time",
                        }
                    ],
                    "exploration": {"exhaustive": False},
                    "bugs_found": 0,
                    "lints": [],
                    "bug": None,
                    "coverage": None,
                    "scenarios": None,
                }
                results[name] = False
                reports[name] = timeout_report
                if persist_reports:
                    persist_check_report(project_path, name, timeout_report)
                if out_dir:
                    report_file = f"{_safe_test_filename(name)}.report.json" if together else "report.json"
                    file_utils.write_file(f"{out_dir}/{report_file}", json.dumps(timeout_report, indent=2))
            continue

        stdout_text = _decode_stream(result_obj.stdout)
        report_dicts = _parse_json_check_output(stdout_text)

        for report_dict in report_dicts:
            # The variants of a parametric test have names of their own.
            name = current_test if len(report_dicts) == 1 else str(report_dict["test_case"])
            results[name] = bool(report_dict["ok"])
            reports[name] = report_dict
            if persist_reports:
                persist_check_report(project_path, name, report_dict)
            if out_dir:
                report_file = "report.json" if len(report_dicts) == 1 else f"{_safe_test_filename(name)}.report.json"
                file_utils.write_file(f"{out_dir}/{report_file}", json.dumps(report_dict, indent=2))
            if not report_dict["ok"] and describe_inconclusive(report_dict) is None:
                trace_dicts[name] = report_dict
                trace_logs[name] = json.dumps(report_dict, indent=2)
        if report_dicts:
            continue

        # Fallback only if the binary did not emit JSON CheckReport
        results.update((name, is_pass) for name in checked_tests)
        if not is_pass:
            bug_finding_dir = f"{project_path}/PCheckerOutput/BugFinding"
            trace_json_files = glob(f"{bug_finding_dir}/*.trace.json")
            trace_txt_files = glob(f"{bug_finding_dir}/*_0_0.txt")
            if trace_json_files:
                trace_dicts[current_test] = file_utils.read_json_file(trace_json_files[0])
                if out_dir:
                    file_utils.copy_file(trace_json_files[0], f"{out_dir}/trace.json")
            if trace_txt_files:
                trace_logs[current_test] = file_utils.read_file(trace_txt_files[0])
                if out_dir:
                    file_utils.copy_file(trace_txt_files[0], f"{out_dir}/trace.txt")
            elif stdout_text:
                trace_logs[current_test] = stdout_text

    return results, reports, trace_dicts, trace_logs


def try_pchecker(
    project_path: str,
    captured_streams_output_dir: Optional[str] = None,
    schedules: int = 100,
    timeout: Optional[int] = 300,
    seed: str = "default-seed",
    max_steps: int = 10000,
    test_name: Optional[str] = None,
    persist_reports: bool = True,
    invariants: bool = False,
):
    """Run all discovered (or a single named) PChecker test case(s) via ``p check --json``."""
    results, _, trace_dicts, trace_logs = try_pchecker_with_reports(
        project_path=project_path,
        captured_streams_output_dir=captured_streams_output_dir,
        schedules=schedules,
        timeout=timeout,
        seed=seed,
        max_steps=max_steps,
        test_name=test_name,
        persist_reports=persist_reports,
        invariants=invariants,
    )
    return results, trace_dicts, trace_logs
