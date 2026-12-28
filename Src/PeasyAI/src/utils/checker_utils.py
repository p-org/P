"""P 4.0 PChecker execution utilities.

Invokes the Rust ``p check --json`` CLI and parses versioned ``CheckReport`` v1
JSON output directly without scraping legacy .NET trace logs.
"""

import json
import os
import subprocess
from datetime import datetime
from glob import glob
from typing import Any, Dict, List, Optional, Tuple

from core.compilation.checker_error_parser import (
    CheckReport,
    PCheckerErrorParser,
)
from core.compilation.environment import EnvironmentDetector
from utils import file_utils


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
        if isinstance(data, dict) and data.get("schema_version") == 1 and "ok" in data:
            return data
    except json.JSONDecodeError:
        return None
    return None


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
            str(hash(seed) & 0xFFFFFFFF),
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
) -> Optional[CheckReport]:
    """Run a single PChecker test case and return a parsed ``CheckReport`` v1."""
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
    return PCheckerErrorParser().parse_report(report_dict)


def starts_with_letter(s: str) -> bool:
    stripped = s.strip()
    return bool(stripped and stripped[0].isalpha())


def discover_tests(project_path: str) -> List[str]:
    """Discover PChecker test cases in ``project_path``."""
    p_bin = EnvironmentDetector._find_p_compiler() or "p"
    env = EnvironmentDetector.get_environment_vars()
    cmd = [p_bin, "check", "--list-tests"]
    result = subprocess.run(cmd, capture_output=True, cwd=project_path, env=env)
    stdout_text = _decode_stream(result.stdout).strip()
    if not stdout_text:
        return []

    # Support structured JSON list/object output if emitted by P 4.0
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


def try_pchecker(
    project_path: str,
    captured_streams_output_dir: Optional[str] = None,
    schedules: int = 100,
    timeout: Optional[int] = 300,
    seed: str = "default-seed",
    max_steps: int = 10000,
):
    """Run all discovered PChecker test cases using P 4.0 ``p check --json``."""
    if not captured_streams_output_dir:
        timestamp = datetime.now().strftime("%Y-%m-%d-%H-%M-%S")
        captured_streams_output_dir = f"/tmp/checker-utils/{timestamp}"

    tests = discover_tests(project_path)
    results: Dict[str, bool] = {}
    trace_dicts: Dict[str, Any] = {}
    trace_logs: Dict[str, str] = {}

    for test_name in tests:
        is_pass, result_obj = run_pchecker_test_case(
            test_name,
            project_path,
            schedules=schedules,
            timeout_seconds=timeout,
            seed=seed,
            max_steps=max_steps,
            json_output=True,
        )
        out_dir = f"{captured_streams_output_dir}/{test_name}" if captured_streams_output_dir else None
        if out_dir:
            os.makedirs(out_dir, exist_ok=True)

        if result_obj is not None:
            file_utils.write_output_streams(result_obj, out_dir)

        results[test_name] = is_pass

        if result_obj is None:
            timeout_report = {
                "schema_version": 1,
                "ok": False,
                "test_case": test_name,
                "mode": "bugfinding",
                "schedules_explored": 0,
                "bugs_found": 1,
                "lints": [],
                "bug": {
                    "category": "unknown",
                    "message": "PChecker timed out",
                    "shrunk_trace_summary": [],
                },
                "coverage": None,
                "scenarios": None,
            }
            trace_dicts[test_name] = timeout_report
            trace_logs[test_name] = json.dumps(timeout_report, indent=2)
            if out_dir:
                file_utils.write_file(f"{out_dir}/report.json", trace_logs[test_name])
            continue

        stdout_text = _decode_stream(result_obj.stdout)
        report_dict = _parse_json_check_output(stdout_text)

        if report_dict is not None:
            if out_dir:
                file_utils.write_file(f"{out_dir}/report.json", json.dumps(report_dict, indent=2))
            if not is_pass:
                trace_dicts[test_name] = report_dict
                trace_logs[test_name] = json.dumps(report_dict, indent=2)
            continue

        # Fallback only if the binary did not emit JSON CheckReport v1
        if not is_pass:
            bug_finding_dir = f"{project_path}/PCheckerOutput/BugFinding"
            trace_json_files = glob(f"{bug_finding_dir}/*.trace.json")
            trace_txt_files = glob(f"{bug_finding_dir}/*_0_0.txt")
            if trace_json_files:
                trace_dicts[test_name] = file_utils.read_json_file(trace_json_files[0])
                if out_dir:
                    file_utils.copy_file(trace_json_files[0], f"{out_dir}/trace.json")
            if trace_txt_files:
                trace_logs[test_name] = file_utils.read_file(trace_txt_files[0])
                if out_dir:
                    file_utils.copy_file(trace_txt_files[0], f"{out_dir}/trace.txt")
            elif stdout_text:
                trace_logs[test_name] = stdout_text

    return results, trace_dicts, trace_logs


def try_pchecker_on_dict(project_state):
    timestamp = datetime.now().strftime("%Y-%m-%d-%H-%M-%S")
    out_dir = f"/tmp/checker-utils/{timestamp}"
    file_utils.write_project_state(project_state, out_dir)
    return try_pchecker(out_dir)