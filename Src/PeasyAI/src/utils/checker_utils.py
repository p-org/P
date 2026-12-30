"""P 4.0 PChecker execution utilities.

Invokes the Rust ``p check --json`` CLI, parses versioned ``CheckReport``
JSON output directly without scraping legacy .NET trace logs, and persists
reports under ``<project_path>/.peasyai/last_check/<test>.report.json`` so
downstream fixers (``peasy-ai-fix-bug``, ``FixCheckerErrorsStep``) can always
locate the latest structured report.
"""

import json
import os
import re
import subprocess
import zlib
from datetime import datetime
from glob import glob
from pathlib import Path
from typing import Any, Dict, List, Optional, Tuple

from core.compilation.checker_error_parser import (
    CheckReport,
    PCheckerErrorParser,
    describe_inconclusive,
    is_check_report,
)
from core.compilation.environment import EnvironmentDetector
from utils import file_utils

LAST_CHECK_REL_DIR = os.path.join(".peasyai", "last_check")


def _decode_stream(stream: Any) -> str:
    if isinstance(stream, (bytes, bytearray)):
        return stream.decode("utf-8", errors="replace")
    return str(stream or "")


def _parse_json_check_output(stdout_text: str) -> Optional[Dict[str, Any]]:
    stripped = stdout_text.strip()
    if not stripped.startswith("{"):
        return None
    try:
        data = json.loads(stripped)
        if is_check_report(data):
            return data
    except json.JSONDecodeError:
        return None
    return None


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


def _report_matches_test_name(path: Path, content: str, test_name: Optional[str]) -> bool:
    if not test_name:
        return True
    parsed = _parse_json_check_output(content)
    if parsed is not None:
        tc = str(parsed.get("test_case", "")).strip()
        if tc:
            return tc == test_name
    safe = _safe_test_filename(test_name)
    name = path.name
    return (
        name == f"{safe}.report.json"
        or name == f"{safe}.check.json"
        or name.startswith(f"{safe}_")
        or path.stem == safe
    )


def find_latest_check_reports(
    project_path: str,
    test_name: Optional[str] = None,
    failing_only: bool = False,
) -> List[Tuple[Path, str]]:
    """Locate persisted P 4.0 ``CheckReport`` JSON files (preferring JSON over legacy ``.txt``).

    Search order:
      1. ``<project_path>/.peasyai/last_check/*.report.json`` (newest first)
      2. ``<project_path>/PCheckerOutput/BugFinding*/*.report.json`` and ``*.check.json``
      3. Legacy fallback: ``<project_path>/PCheckerOutput/BugFinding*/*_0_0.txt`` and ``*.txt``

    When ``failing_only=True``, valid P 4.0 ``CheckReport`` JSON reports with
    ``ok == True`` are excluded so fixers only inspect failing runs. So are reports of checks that
    stopped at a limit or checked nothing: they show no bug to fix.
    """
    project = Path(project_path)
    json_candidates: List[Path] = []
    txt_candidates: List[Path] = []

    # 1. Preferred: P 4.0 persisted reports under .peasyai/last_check/
    last_check_dir = get_last_check_dir(project_path)
    if last_check_dir.is_dir():
        json_candidates.extend(
            sorted(
                last_check_dir.glob("*.report.json"),
                key=lambda p: p.stat().st_mtime,
                reverse=True,
            )
        )

    # 2. Secondary: PCheckerOutput/BugFinding*/ (JSON first, legacy .txt last)
    checker_output = project / "PCheckerOutput"
    if checker_output.is_dir():
        bug_dirs = sorted(
            [d for d in checker_output.glob("BugFinding*") if d.is_dir()],
            key=lambda d: d.stat().st_mtime,
            reverse=True,
        )
        for bug_dir in bug_dirs:
            for pattern in ("*.report.json", "*.check.json"):
                json_candidates.extend(
                    sorted(
                        bug_dir.glob(pattern),
                        key=lambda p: p.stat().st_mtime,
                        reverse=True,
                    )
                )
            for pattern in ("*_0_0.txt", "*.txt"):
                txt_candidates.extend(
                    sorted(
                        bug_dir.glob(pattern),
                        key=lambda p: p.stat().st_mtime,
                        reverse=True,
                    )
                )

    results: List[Tuple[Path, str]] = []
    seen: set = set()

    for candidate in (*json_candidates, *txt_candidates):
        try:
            resolved = candidate.resolve()
        except OSError:
            resolved = candidate
        if resolved in seen:
            continue
        seen.add(resolved)
        try:
            content = candidate.read_text(encoding="utf-8", errors="replace")
        except OSError:
            continue

        if not _report_matches_test_name(candidate, content, test_name):
            continue

        if failing_only:
            parsed = _parse_json_check_output(content)
            if parsed is not None and (parsed.get("ok") or describe_inconclusive(parsed)):
                continue

        results.append((candidate, content))

    return results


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
    test_name: str,
    project_path: str,
    schedules: int = 100,
    timeout_seconds: Optional[int] = 300,
    seed: str = "default-seed",
    max_steps: int = 10000,
    json_output: bool = True,
) -> Tuple[bool, Optional[subprocess.CompletedProcess]]:
    """Run a single PChecker test case via ``p check --json``."""
    p_bin = EnvironmentDetector._find_p_compiler() or "p"
    cmd = [p_bin, "check"]
    if json_output:
        cmd.append("--json")
    cmd.extend(
        [
            "-tc",
            test_name,
            "-s",
            str(schedules),
            "--max-steps",
            str(max_steps),
            "--seed",
            str(_normalize_seed(seed)),
        ]
    )
    print(" ".join(cmd))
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
        report = _parse_json_check_output(stdout_text)
        if report is not None:
            return bool(report["ok"]), result
        return result.returncode == 0, result
    except subprocess.TimeoutExpired:
        return False, None
    except Exception:
        return False, None


def run_pchecker_json(
    test_name: str,
    project_path: str,
    schedules: int = 100,
    timeout_seconds: Optional[int] = 300,
    seed: str = "default-seed",
    max_steps: int = 10000,
    persist_report: bool = True,
) -> Optional[CheckReport]:
    """Run a single PChecker test case and return a parsed ``CheckReport``."""
    _, result = run_pchecker_test_case(
        test_name=test_name,
        project_path=project_path,
        schedules=schedules,
        timeout_seconds=timeout_seconds,
        seed=seed,
        max_steps=max_steps,
        json_output=True,
    )
    if result is None:
        return None
    stdout_text = _decode_stream(result.stdout)
    report_dict = _parse_json_check_output(stdout_text)
    if report_dict is None:
        return None
    if persist_report:
        persist_check_report(project_path, test_name, report_dict)
    return PCheckerErrorParser().parse_report(report_dict)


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
) -> Tuple[Dict[str, bool], Dict[str, Dict[str, Any]], Dict[str, Any], Dict[str, str]]:
    """Run discovered (or a single named) PChecker test case(s) via ``p check --json``.

    Returns:
        ``(results, reports, trace_dicts, trace_logs)`` where:
        - ``results`` maps every run test name to pass/fail ``bool``.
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

    for current_test in tests:
        is_pass, result_obj = run_pchecker_test_case(
            current_test,
            project_path,
            schedules=schedules,
            timeout_seconds=timeout,
            seed=seed,
            max_steps=max_steps,
            json_output=True,
        )
        out_dir = f"{captured_streams_output_dir}/{current_test}" if captured_streams_output_dir else None
        if out_dir:
            os.makedirs(out_dir, exist_ok=True)

        if result_obj is not None:
            file_utils.write_output_streams(result_obj, out_dir)

        results[current_test] = is_pass

        if result_obj is None:
            timeout_report = {
                "schema_version": 2,
                "ok": False,
                "verdict": "incomplete",
                "test_case": current_test,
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
            reports[current_test] = timeout_report
            if persist_reports:
                persist_check_report(project_path, current_test, timeout_report)
            if out_dir:
                file_utils.write_file(f"{out_dir}/report.json", json.dumps(timeout_report, indent=2))
            continue

        stdout_text = _decode_stream(result_obj.stdout)
        report_dict = _parse_json_check_output(stdout_text)

        if report_dict is not None:
            reports[current_test] = report_dict
            if persist_reports:
                persist_check_report(project_path, current_test, report_dict)
            if out_dir:
                file_utils.write_file(f"{out_dir}/report.json", json.dumps(report_dict, indent=2))
            if not is_pass and describe_inconclusive(report_dict) is None:
                trace_dicts[current_test] = report_dict
                trace_logs[current_test] = json.dumps(report_dict, indent=2)
            continue

        # Fallback only if the binary did not emit JSON CheckReport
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
    )
    return results, trace_dicts, trace_logs


def try_pchecker_on_dict(project_state):
    timestamp = datetime.now().strftime("%Y-%m-%d-%H-%M-%S")
    out_dir = f"/tmp/checker-utils/{timestamp}"
    file_utils.write_project_state(project_state, out_dir)
    return try_pchecker(out_dir)