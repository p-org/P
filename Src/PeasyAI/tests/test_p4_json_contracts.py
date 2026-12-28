"""
Verification tests for P 4.0 JSON CLI contracts and zero-.NET environment detection.

Covers:
1. All 4 frozen v1 JSON fixtures (compile_ok, compile_err, check_bug, check_ok).
2. Zero-.NET EnvironmentDetector with a mock Rust `p` binary on a sanitized PATH
   (asserting `is_valid == True` and `dotnet_path is None` even when host dotnet exists).
3. CompilationService, compile_utils, and checker_utils consuming `--json` reports.
4. Live smoke test against the compiled Rust `p` binary when present.
"""

import json
import os
import stat
import subprocess
import sys
from pathlib import Path
from unittest.mock import patch

import pytest

PROJECT_ROOT = Path(__file__).parent.parent
FIXTURES_DIR = PROJECT_ROOT / "tests" / "fixtures"
P_REPO_ROOT = PROJECT_ROOT.parent.parent
sys.path.insert(0, str(PROJECT_ROOT / "src"))

from core.compilation.environment import (
    EnvironmentDetector,
    EnvironmentInfo,
    get_check_command,
    get_compile_command,
)
from core.compilation.error_parser import (
    ErrorCategory,
    ErrorType,
    PCompilerErrorParser,
    parse_compilation_output,
    parse_compile_report,
)
from core.compilation.checker_error_parser import (
    CheckReport,
    CheckerErrorCategory,
    PCheckerErrorParser,
    parse_check_report,
)
from core.services.compilation import CompilationService
from utils import checker_utils, compile_utils


# ═══════════════════════════════════════════════════════════════════════
# 1. Frozen v1 JSON Fixtures
# ═══════════════════════════════════════════════════════════════════════

class TestFrozenFixtures:

    def test_compile_ok_fixture(self):
        raw = (FIXTURES_DIR / "compile_ok.json").read_text(encoding="utf-8")
        result = parse_compilation_output(raw)
        assert result.schema_version == 1
        assert result.success is True
        assert result.errors == []
        assert result.warnings == []
        assert result.lints == []

        service = CompilationService()
        assert service.get_all_errors(raw) == []
        assert service.parse_error(raw) is None

    def test_compile_err_fixture(self):
        raw = (FIXTURES_DIR / "compile_err.json").read_text(encoding="utf-8")
        result = parse_compile_report(raw)
        assert result.schema_version == 1
        assert result.success is False
        assert len(result.errors) == 2

        e0, e1 = result.errors
        assert e0.code == "E0201"
        assert e0.file == "PSrc/Server.p"
        assert e0.line == 12
        assert e0.column == 9
        assert e0.end_line == 12
        assert e0.end_column == 18
        assert e0.error_type == ErrorType.TYPE
        assert e0.category == ErrorCategory.TYPE_MISMATCH
        assert "expected 'int', found 'bool'" in e0.message

        assert e1.code == "E0102"
        assert e1.file == "PSrc/Server.p"
        assert e1.line == 15
        assert e1.column == 13
        assert e1.error_type == ErrorType.SEMANTIC
        assert e1.category == ErrorCategory.UNDEFINED_VARIABLE
        assert "missingVar" in e1.message

        # Also verified through CompilationService.get_all_errors
        service = CompilationService()
        parsed_errors = service.get_all_errors(raw)
        assert len(parsed_errors) == 2
        assert parsed_errors[0].code == "E0201"
        assert parsed_errors[0].category == "type_mismatch"
        assert parsed_errors[1].code == "E0102"
        assert parsed_errors[1].category == "undefined_variable"

    def test_check_ok_fixture(self):
        raw = (FIXTURES_DIR / "check_ok.json").read_text(encoding="utf-8")
        report = parse_check_report(raw)
        assert isinstance(report, CheckReport)
        assert report.schema_version == 1
        assert report.ok is True
        assert report.test_case == "tcSingleClient"
        assert report.mode == "bugfinding"
        assert report.schedules_explored == 100
        assert report.bugs_found == 0
        assert report.bug is None
        assert report.analysis is None
        assert report.coverage is not None
        assert report.coverage.statements_pct == 100.0
        assert report.coverage.branches_pct == 100.0
        assert report.coverage.uncovered_handlers == []
        assert report.coverage.uncovered_states == []

    def test_check_bug_fixture(self):
        raw = (FIXTURES_DIR / "check_bug.json").read_text(encoding="utf-8")
        report = parse_check_report(raw)
        assert report.schema_version == 1
        assert report.ok is False
        assert report.test_case == "tcMultipleClients"
        assert report.schedules_explored == 42
        assert report.bugs_found == 1

        bug = report.bug
        assert bug is not None
        assert bug.category == CheckerErrorCategory.UNHANDLED_EVENT
        assert bug.machine_type == "Server"
        assert bug.machine_id == "1"
        assert bug.machine == "Server(1)"
        assert bug.machine_state == "Wait"
        assert bug.event_name == "eCancel"
        assert bug.sender_info is not None
        assert bug.sender_info.machine == "Client(2)"
        assert bug.span is not None
        assert bug.span["file"] == "PSrc/Server.p"
        assert bug.span["line"] == 44
        assert bug.shrunk_steps == 3
        assert bug.original_steps == 47
        assert bug.full_trace_path == "PCheckerOutput/BugFinding/tcMultipleClients_0_0.trace.json"

        analysis = report.analysis
        assert analysis is not None
        assert analysis.execution_steps == 3
        assert "Server" in analysis.machines_involved
        assert "Wait" in analysis.machines_involved["Server"]
        assert len(analysis.events_sent) == 2
        assert analysis.events_sent[0].event_name == "eCancel"
        assert analysis.events_sent[0].sender == "Client(2)"
        assert analysis.events_sent[0].receiver == "Server(1)"
        assert len(analysis.last_actions) == 3

        assert report.coverage is not None
        assert report.coverage.statements_pct == 84.2
        assert report.coverage.branches_pct == 71.0
        assert report.coverage.uncovered_handlers == ["Server::Timeout::eAbort"]
        assert report.coverage.uncovered_states == ["Server::Recovery"]


# ═══════════════════════════════════════════════════════════════════════
# 2. Zero-.NET Environment Detection
# ═══════════════════════════════════════════════════════════════════════

class TestZeroDotnetEnvironment:

    def test_dotnet_helpers_retired(self):
        assert not hasattr(EnvironmentDetector, "_find_dotnet")
        assert not hasattr(EnvironmentDetector, "DOTNET_SEARCH_PATHS")
        assert all(".dotnet" not in str(p) for p in EnvironmentDetector.P_SEARCH_PATHS)

    def test_detect_with_mock_rust_p_on_sanitized_path_zero_dotnet(self, tmp_path):
        mock_p = tmp_path / "p"
        mock_p.write_text(
            "#!/bin/sh\necho 'p 4.0.0-alpha.1 (Rust P 4.0 clean-room rewrite)'\n",
            encoding="utf-8",
        )
        mock_p.chmod(mock_p.stat().st_mode | stat.S_IEXEC)

        # Sanitized PATH containing ONLY our mock Rust p directory (no dotnet)
        with patch.dict(os.environ, {"PATH": str(tmp_path)}, clear=True):
            info = EnvironmentDetector.detect()

        assert isinstance(info, EnvironmentInfo)
        assert info.is_valid is True
        assert info.p_compiler_path == str(mock_p)
        assert info.dotnet_path is None
        assert info.dotnet_version is None
        assert "4.0.0" in (info.p_version or "")
        assert info.issues == []

    def test_detect_with_p_cli_path_override(self, tmp_path):
        custom_p = tmp_path / "custom-p"
        custom_p.write_text("#!/bin/sh\necho 'p 4.0.0-custom'\n", encoding="utf-8")
        custom_p.chmod(custom_p.stat().st_mode | stat.S_IEXEC)

        with patch.dict(os.environ, {"PATH": "", "P_CLI_PATH": str(custom_p)}, clear=True):
            info = EnvironmentDetector.detect()
            compile_cmd, _ = get_compile_command(str(tmp_path))
            check_cmd, _ = get_check_command(str(tmp_path), test_case="tcOne", schedules=50)

        assert info.is_valid is True
        assert info.p_compiler_path == str(custom_p)
        assert info.dotnet_path is None
        assert compile_cmd == [str(custom_p), "compile", "--json"]
        assert check_cmd == [str(custom_p), "check", "--json", "-s", "50", "-tc", "tcOne"]


# ═══════════════════════════════════════════════════════════════════════
# 3. End-to-end JSON CLI Wiring (Mocked `p` CLI)
# ═══════════════════════════════════════════════════════════════════════

class TestJsonCliWiring:

    def test_compilation_service_consumes_compile_err_json(self, tmp_path):
        err_json = (FIXTURES_DIR / "compile_err.json").read_text(encoding="utf-8")
        fake_proc = subprocess.CompletedProcess(
            args=["p", "compile", "--json"],
            returncode=1,
            stdout=err_json,
            stderr="",
        )
        service = CompilationService()
        with patch.object(EnvironmentDetector, "_find_p_compiler", return_value="/usr/local/bin/p"), \
             patch("core.services.compilation.subprocess.run", return_value=fake_proc) as mock_run:
            res = service.compile(str(tmp_path))

        assert mock_run.call_args[0][0] == ["/usr/local/bin/p", "compile", "--json"]
        assert res.success is False
        assert len(res.diagnostics) == 2
        assert res.diagnostics[0]["code"] == "E0201"

    def test_checker_utils_consumes_check_bug_and_check_ok_json(self, tmp_path):
        ok_json = (FIXTURES_DIR / "check_ok.json").read_text(encoding="utf-8").encode("utf-8")
        bug_json = (FIXTURES_DIR / "check_bug.json").read_text(encoding="utf-8").encode("utf-8")

        def fake_run(cmd, **kwargs):
            if "--list-tests" in cmd:
                return subprocess.CompletedProcess(cmd, 0, stdout=b"tcSingleClient\ntcMultipleClients\n", stderr=b"")
            assert "--json" in cmd
            if "tcSingleClient" in cmd:
                return subprocess.CompletedProcess(cmd, 0, stdout=ok_json, stderr=b"")
            return subprocess.CompletedProcess(cmd, 1, stdout=bug_json, stderr=b"")

        out_dir = tmp_path / "streams"
        with patch.object(EnvironmentDetector, "_find_p_compiler", return_value="/usr/local/bin/p"), \
             patch("utils.checker_utils.subprocess.run", side_effect=fake_run):
            results, trace_dicts, trace_logs = checker_utils.try_pchecker(
                str(tmp_path),
                captured_streams_output_dir=str(out_dir),
                schedules=50,
            )

        assert results == {"tcSingleClient": True, "tcMultipleClients": False}
        assert "tcSingleClient" not in trace_dicts
        assert trace_dicts["tcMultipleClients"]["schema_version"] == 1
        assert trace_dicts["tcMultipleClients"]["bug"]["category"] == "unhandled_event"
        parsed = PCheckerErrorParser().parse_report(trace_logs["tcMultipleClients"])
        assert parsed.ok is False
        assert parsed.bug is not None
        assert parsed.bug.event_name == "eCancel"

    def test_mcp_compile_tool_surfaces_json_diagnostics(self, tmp_path):
        from types import SimpleNamespace
        from ui.mcp.contracts import with_metadata
        from ui.mcp.tools.compilation import PCompileParams, register_compilation_tools

        class _DummyMCP:
            def tool(self, *args, **kwargs):
                return lambda fn: fn

        err_json = (FIXTURES_DIR / "compile_err.json").read_text(encoding="utf-8")
        compile_result = SimpleNamespace(
            success=False,
            stdout=err_json,
            stderr="",
            return_code=1,
            error=None,
        )
        services = {"compilation": SimpleNamespace(compile=lambda _: compile_result)}
        tools = register_compilation_tools(
            _DummyMCP(),
            lambda: services,
            lambda name, payload, **kw: with_metadata(tool_name=name, payload=payload),
        )
        with patch("ui.mcp.tools.compilation.validate_project_path", return_value=tmp_path):
            resp = tools["p_compile"](PCompileParams(path=str(tmp_path)))

        assert resp["success"] is False
        assert len(resp["parsed_errors"]) == 2
        assert resp["parsed_errors"][0]["code"] == "E0201"
        assert resp["parsed_errors"][0]["category"] == "type_mismatch"
        assert resp["first_error"]["code"] == "E0201"


# ═══════════════════════════════════════════════════════════════════════
# 4. Live Smoke Test Against Compiled Rust `p` Binary
# ═══════════════════════════════════════════════════════════════════════

def _find_rust_p_binary() -> Path | None:
    for candidate in (
        P_REPO_ROOT / "target" / "release" / "p",
        P_REPO_ROOT / "target" / "debug" / "p",
    ):
        if candidate.is_file():
            return candidate
    return None


class TestLiveRustPBinarySmoke:

    def test_live_rust_p_compile_json_ok_and_err(self, tmp_path):
        rust_p = _find_rust_p_binary()
        if rust_p is None:
            pytest.skip("Compiled Rust `p` binary not present in target/{release,debug}/p")

        ok_file = tmp_path / "Valid.p"
        ok_file.write_text("machine Main { start state Init { entry {} } }\n", encoding="utf-8")

        err_file = tmp_path / "Invalid.p"
        err_file.write_text(
            "machine Broken { start state Init { entry { var x: int; x = true; } } }\n",
            encoding="utf-8",
        )

        with patch.dict(os.environ, {"PATH": str(rust_p.parent), "P_CLI_PATH": str(rust_p)}, clear=True):
            env_info = EnvironmentDetector.detect()
            assert env_info.is_valid is True
            assert env_info.dotnet_path is None
            assert env_info.p_compiler_path == str(rust_p)

            ok_res = compile_utils.try_compile_json(str(ok_file))
            assert ok_res.schema_version == 1
            assert ok_res.success is True
            assert ok_res.errors == []

            err_res = compile_utils.try_compile_json(str(err_file))
            assert err_res.schema_version == 1
            assert err_res.success is False
            assert len(err_res.errors) >= 1
            assert err_res.errors[0].code == "E0201"
            assert err_res.errors[0].category == ErrorCategory.TYPE_MISMATCH
