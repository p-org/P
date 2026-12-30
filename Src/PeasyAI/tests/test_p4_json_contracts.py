"""
Verification tests for P 4.0 JSON CLI contracts and zero-.NET environment detection.

Covers:
1. All 4 frozen v1 JSON fixtures (compile_ok, compile_err, check_bug, check_ok).
2. Zero-.NET EnvironmentDetector with a mock Rust `p` binary on a sanitized PATH
   (asserting `is_valid == True` and `dotnet_path is None` even when host dotnet exists).
3. CompilationService, compile_utils, and checker_utils consuming `--json` reports.
4. Live smoke test against the compiled Rust `p` binary when present.
"""

import importlib.util
import json
import os
import stat
import subprocess
import sys
from pathlib import Path
from unittest.mock import MagicMock, patch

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
    describe_inconclusive,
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
        assert report.schema_version == 2
        assert report.ok is True
        assert report.verdict == "pass"
        assert not report.inconclusive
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

    def test_check_incomplete_fixture_is_neither_pass_nor_bug(self):
        raw = (FIXTURES_DIR / "check_incomplete.json").read_text(encoding="utf-8")
        report = parse_check_report(raw)
        assert report.ok is False
        assert report.verdict == "incomplete"
        assert report.inconclusive
        assert report.bug is None
        assert report.limits == [{"limit": "depth", "bound": 500}]
        assert report.exploration["states"] == 501
        reason = describe_inconclusive(json.loads(raw))
        assert "depth (500)" in reason and "inconclusive" in reason

    def test_v1_check_reports_on_disk_are_still_read(self):
        payload = {
            "schema_version": 1, "ok": True, "test_case": "tcOld", "mode": "bugfinding",
            "schedules_explored": 10, "bugs_found": 0, "lints": [], "bug": None,
            "coverage": None, "scenarios": None,
        }
        report = parse_check_report(payload)
        assert report.verdict == "pass"
        assert not report.inconclusive
        with pytest.raises(ValueError):
            parse_check_report({**payload, "schema_version": 3})

    def test_inconclusive_checks_are_reported_but_not_sent_to_the_fixer(self, tmp_path, monkeypatch):
        from utils import checker_utils

        incomplete = json.loads((FIXTURES_DIR / "check_incomplete.json").read_text(encoding="utf-8"))
        bug = json.loads((FIXTURES_DIR / "check_bug.json").read_text(encoding="utf-8"))
        outputs = {
            "tcSingleClient": (json.dumps(incomplete), 3),
            "tcMultipleClients": (json.dumps(bug), 1),
        }

        def fake_run(cmd, **kwargs):
            if "--list-tests" in cmd:
                return subprocess.CompletedProcess(cmd, 0, "\n".join([*outputs, "tcSlow"]).encode(), b"")
            test = cmd[cmd.index("-tc") + 1]
            if test == "tcSlow":
                raise subprocess.TimeoutExpired(cmd, 1)
            out, code = outputs[test]
            return subprocess.CompletedProcess(cmd, code, out.encode(), b"")

        monkeypatch.setattr(checker_utils.subprocess, "run", fake_run)
        res = CompilationService().run_checker(str(tmp_path), timeout=1)
        assert res.success is False
        assert res.test_results == {"tcSingleClient": False, "tcMultipleClients": False, "tcSlow": False}
        assert res.failed_tests == ["tcMultipleClients"]
        assert set(res.inconclusive_tests) == {"tcSingleClient", "tcSlow"}
        assert "depth (500)" in res.inconclusive_tests["tcSingleClient"]
        assert "time (1000)" in res.inconclusive_tests["tcSlow"]
        assert "tcSingleClient" in res.error
        assert list(res.trace_logs) == ["tcMultipleClients"]

        failing = checker_utils.find_latest_check_reports(str(tmp_path), failing_only=True)
        assert [json.loads(text)["test_case"] for _, text in failing] == ["tcMultipleClients"]

    def test_check_bug_fixture(self):
        raw = (FIXTURES_DIR / "check_bug.json").read_text(encoding="utf-8")
        report = parse_check_report(raw)
        assert report.schema_version == 2
        assert report.ok is False
        assert report.verdict == "bug"
        assert report.replay == "replay:42:random"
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
        assert trace_dicts["tcMultipleClients"]["schema_version"] == 2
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

    def test_live_rust_p_check_list_tests_and_passing_project(self, tmp_path):
        rust_p = _find_rust_p_binary()
        if rust_p is None:
            pytest.skip("Compiled Rust `p` binary not present in target/{release,debug}/p")

        proj = tmp_path / "PassProj"
        (proj / "PSrc").mkdir(parents=True)
        (proj / "PTst").mkdir(parents=True)
        (proj / "PassProj.pproj").write_text(
            """<Project>
  <ProjectName>PassProj</ProjectName>
  <InputFiles>
    <PFile>./PSrc</PFile>
    <PFile>./PTst</PFile>
  </InputFiles>
</Project>
""",
            encoding="utf-8",
        )
        (proj / "PSrc" / "Worker.p").write_text(
            """event ePing: int;
machine Worker {
    start state Init {
        on ePing do (x: int) {
            assert x >= 0;
        }
    }
}
""",
            encoding="utf-8",
        )
        (proj / "PTst" / "Tests.p").write_text(
            """machine DriverA {
    start state Init {
        entry {
            var w: Worker;
            w = new Worker();
            send w, ePing, 1;
        }
    }
}
machine DriverB {
    start state Init {
        entry {
            var w: Worker;
            w = new Worker();
            send w, ePing, 2;
        }
    }
}
test tcPassA [main=DriverA]: union { Worker }, { DriverA };
test tcPassB [main=DriverB]: union { Worker }, { DriverB };
""",
            encoding="utf-8",
        )

        with patch.dict(os.environ, {"PATH": str(rust_p.parent), "P_CLI_PATH": str(rust_p)}, clear=True):
            discovered = checker_utils.discover_tests(str(proj))
            assert set(discovered) == {"tcPassA", "tcPassB"}

            service = CompilationService()
            check_res = service.run_checker(str(proj), schedules=5, test_name="tcPassA")

        assert check_res.success is True
        assert check_res.test_results == {"tcPassA": True}
        assert check_res.passed_tests == ["tcPassA"]
        assert check_res.failed_tests == []
        # Passing CheckReport v2 and coverage must be populated
        assert "tcPassA" in check_res.reports
        assert check_res.reports["tcPassA"]["schema_version"] == 2
        assert check_res.reports["tcPassA"]["ok"] is True
        assert "tcPassA" in check_res.coverage
        assert check_res.coverage["tcPassA"]["statements_pct"] > 0.0

        # Persisted CheckReport JSON must exist under .peasyai/last_check/
        persisted = proj / ".peasyai" / "last_check" / "tcPassA.report.json"
        assert persisted.is_file()
        persisted_data = json.loads(persisted.read_text(encoding="utf-8"))
        assert persisted_data["schema_version"] == 2
        assert persisted_data["ok"] is True
        assert persisted_data["test_case"] == "tcPassA"

    def test_live_rust_p_check_failing_project_and_fix_bug_round_trip(self, tmp_path):
        from ui.mcp.contracts import with_metadata
        from ui.mcp.tools.compilation import PCheckParams, register_compilation_tools
        from ui.mcp.tools.fixing import FixBuggyProgramParams, register_fixing_tools

        rust_p = _find_rust_p_binary()
        if rust_p is None:
            pytest.skip("Compiled Rust `p` binary not present in target/{release,debug}/p")

        proj = tmp_path / "BugProj"
        (proj / "PSrc").mkdir(parents=True)
        (proj / "PTst").mkdir(parents=True)
        (proj / "BugProj.pproj").write_text(
            """<Project>
  <ProjectName>BugProj</ProjectName>
  <InputFiles>
    <PFile>./PSrc</PFile>
    <PFile>./PTst</PFile>
  </InputFiles>
</Project>
""",
            encoding="utf-8",
        )
        (proj / "PSrc" / "Enums_Types_Events.p").write_text(
            "event eCancel;\n",
            encoding="utf-8",
        )
        (proj / "PSrc" / "Server.p").write_text(
            """machine Server {
    start state Wait {
        entry {}
    }
}
""",
            encoding="utf-8",
        )
        (proj / "PTst" / "TestDriver.p").write_text(
            """machine Client {
    start state Init {
        entry {
            var s: Server;
            s = new Server();
            send s, eCancel;
        }
    }
}
test tcUnhandledCancel [main=Client]: union { Server }, { Client };
""",
            encoding="utf-8",
        )

        class _DummyMCP:
            def tool(self, *args, **kwargs):
                return lambda fn: fn

        comp_service = CompilationService()
        services = {"compilation": comp_service}
        meta = lambda name, payload, **kw: with_metadata(tool_name=name, payload=payload)

        comp_tools = register_compilation_tools(_DummyMCP(), lambda: services, meta)
        fix_tools = register_fixing_tools(_DummyMCP(), lambda: services, meta)

        with patch.dict(os.environ, {"PATH": str(rust_p.parent), "P_CLI_PATH": str(rust_p)}, clear=True), \
             patch("ui.mcp.tools.compilation.validate_project_path", return_value=proj), \
             patch("ui.mcp.tools.fixing.validate_project_path", return_value=proj):
            # Step 1: Compile succeeds
            compile_res = comp_service.compile(str(proj))
            assert compile_res.success is True

            # Step 2: peasy-ai-check detects the real unhandled_event bug and persists CheckReport JSON
            check_resp = comp_tools["p_check"](
                PCheckParams(path=str(proj), schedules=10, test_name="tcUnhandledCancel")
            )
            assert check_resp["success"] is False
            assert check_resp["failed_tests"] == ["tcUnhandledCancel"]
            assert "tcUnhandledCancel" in check_resp.get("coverage", {})
            assert not (proj / "PCheckerOutput").exists()

            persisted = proj / ".peasyai" / "last_check" / "tcUnhandledCancel.report.json"
            assert persisted.is_file()
            report_json = json.loads(persisted.read_text(encoding="utf-8"))
            assert report_json["schema_version"] == 2
            assert report_json["ok"] is False
            assert report_json["bug"]["category"] == "unhandled_event"

            # Step 3: peasy-ai-fix-bug reads the persisted P 4.0 CheckReport JSON (no PCheckerOutput/*.txt!),
            # auto-fixes Server.p, recompiles, re-checks with live Rust `p`, and verifies fixed=True!
            fix_resp = fix_tools["fix_buggy_program"](
                FixBuggyProgramParams(project_path=str(proj), test_name="tcUnhandledCancel")
            )

        assert fix_resp["success"] is True
        assert fix_resp["trace_file"] == str(persisted)
        assert fix_resp["analysis"]["error_category"] == "unhandled_event"
        assert fix_resp["analysis"]["machine_type"] == "Server"
        assert fix_resp["analysis"]["event"] == "eCancel"
        assert fix_resp["fixed"] is True
        assert "ignore eCancel;" in (proj / "PSrc" / "Server.p").read_text(encoding="utf-8")


# ═══════════════════════════════════════════════════════════════════════
# 5. P 4.0 Check->Fix Pipeline, Workflow Steps & Code-Based Fixers
# ═══════════════════════════════════════════════════════════════════════

class TestP4CheckToFixAndCodeFixers:

    def test_fix_checker_errors_step_reads_persisted_json_without_legacy_txt(self, tmp_path):
        from core.workflow.p_steps import FixCheckerErrorsStep
        from core.workflow.steps import StepStatus
        from core.services.fixer import FixResult

        bug_json = json.loads((FIXTURES_DIR / "check_bug.json").read_text(encoding="utf-8"))
        persisted = checker_utils.persist_check_report(str(tmp_path), "tcMultipleClients", bug_json)
        assert persisted is not None and persisted.is_file()
        assert not (tmp_path / "PCheckerOutput").exists()

        captured = {}

        class _StubFixer:
            def fix_checker_error(self, project_path, trace_log, user_guidance=None):
                captured["trace_log"] = trace_log
                return FixResult(success=True, fixed=True, file_path=str(tmp_path / "PSrc/Server.p"))

        step = FixCheckerErrorsStep(_StubFixer())
        res = step.execute({"project_path": str(tmp_path), "checker_success": False})
        assert res.status == StepStatus.COMPLETED
        parsed = json.loads(captured["trace_log"])
        assert parsed["schema_version"] == 2
        assert parsed["bug"]["category"] == "unhandled_event"

    def test_pipelines_identify_error_category_handles_p4_json_without_index_error(self):
        from core.modes import pipelines

        bug_json = (FIXTURES_DIR / "check_bug.json").read_text(encoding="utf-8")
        assert pipelines.identify_error_category(bug_json) == pipelines.ErrorCategories.UNHANDLED_EVENT

        for cat_str, expected in (
            ("deadlock", pipelines.ErrorCategories.DEADLOCK),
            ("assertion_failure", pipelines.ErrorCategories.FAILED_ASSERTION),
            ("liveness_violation", pipelines.ErrorCategories.ENDED_IN_HOT_STATE),
            ("null_target", pipelines.ErrorCategories.EXCEPTION),
        ):
            payload = json.dumps({
                "schema_version": 2,
                "ok": False,
                "verdict": "bug",
                "test_case": "tcDemo",
                "bug": {"category": cat_str, "message": f"synthetic {cat_str}"},
            })
            assert pipelines.identify_error_category(payload) == expected

        # Non-JSON plain text without <ErrorLog> must NEVER raise IndexError
        assert pipelines.identify_error_category("plain output without tags") == pipelines.ErrorCategories.UNKNOWN
        assert pipelines.identify_error_category("") == pipelines.ErrorCategories.UNKNOWN
        # Legacy <ErrorLog> still works as fallback
        assert pipelines.identify_error_category("<ErrorLog> Deadlock detected.") == pipelines.ErrorCategories.DEADLOCK

    def test_error_fixers_and_spiral_dispatch_on_p4_diagnostic_codes(self):
        from core.compilation.error_fixers import PErrorFixer
        from core.compilation.error_parser import PCompilerError
        from core.services.fixer import FixerService

        fixer = PErrorFixer()

        # E0011: missing semicolon
        code_semi = "machine M {\n  start state S {\n    entry {\n      var x: int\n    }\n  }\n}\n"
        err_e0011 = PCompilerError(
            file="M.p", line=4, column=17, error_type=ErrorType.PARSE,
            category=ErrorCategory.SYNTAX_ERROR, message="expected ';'",
            raw_message="expected ';'", code="E0011",
        )
        assert fixer.can_fix(err_e0011) is True
        fix_semi = fixer.fix(err_e0011, code_semi)
        assert fix_semi is not None
        assert "var x: int;" in fix_semi.fixed_code

        # E0013: var declaration after statement
        code_var = "machine M {\n  start state S {\n    entry {\n      x = 1;\n      var x: int;\n    }\n  }\n}\n"
        err_e0013 = PCompilerError(
            file="M.p", line=5, column=7, error_type=ErrorType.PARSE,
            category=ErrorCategory.SYNTAX_ERROR, message="variable declaration must precede statements",
            raw_message="E0013", code="E0013",
        )
        fix_var = fixer.fix(err_e0013, code_var)
        assert fix_var is not None
        assert fix_var.fixed_code.index("var x: int;") < fix_var.fixed_code.index("x = 1;")

        # E0103: undefined event with P 4.0 'did you mean' suggestion
        code_ev = "event ePing;\nmachine M {\n  start state S {\n    entry { send this, ePong; }\n  }\n}\n"
        err_e0103 = PCompilerError(
            file="M.p", line=4, column=24, error_type=ErrorType.SEMANTIC,
            category=ErrorCategory.UNDEFINED_EVENT, message="undefined event 'ePong'",
            raw_message="E0103", code="E0103", suggestion="did you mean 'ePing'?",
        )
        fix_ev = fixer.fix(err_e0103, code_ev)
        assert fix_ev is not None
        assert "send this, ePing;" in fix_ev.fixed_code

        # E0104: undefined type (P 4.0 wording)
        code_ty = "machine M { var c: tMissing; start state S { entry {} } }\n"
        err_e0104 = PCompilerError(
            file="M.p", line=1, column=20, error_type=ErrorType.SEMANTIC,
            category=ErrorCategory.UNDEFINED_TYPE, message="undefined type 'tMissing'",
            raw_message="E0104", code="E0104",
        )
        fix_ty = fixer.fix(err_e0104, code_ty)
        assert fix_ty is not None
        assert "type tMissing =" in fix_ty.fixed_code

        # E0012: missing closing brace at EOF
        code_brace = "machine M {\n  start state S {\n    entry {}\n  }\n"
        err_e0012 = PCompilerError(
            file="M.p", line=4, column=3, error_type=ErrorType.PARSE,
            category=ErrorCategory.UNBALANCED_BRACES, message="unclosed '{'",
            raw_message="E0012", code="E0012",
        )
        fix_brace = fixer.fix(err_e0012, code_brace)
        assert fix_brace is not None
        assert fix_brace.fixed_code.count("{") == fix_brace.fixed_code.count("}")

        # FixerService spiral normalization on P 4.0 diagnostic codes
        assert FixerService._normalize_error_for_spiral("anything", code="E0013") == "VAR_ORDER"
        assert FixerService._normalize_error_for_spiral("anything", code="E0011") == "MISSING_SEMICOLON"
        assert FixerService._normalize_error_for_spiral("anything", code="E0103") == "UNDEFINED_REF:E0103"
        assert FixerService._normalize_error_for_spiral("anything", code="E0201") == "TYPE_MISMATCH"


# ═══════════════════════════════════════════════════════════════════════
# 6. DF-6b Deep Fix Regressions (FA6-18 through FA6-22)
# ═══════════════════════════════════════════════════════════════════════

class TestDF6bDeepFixRegressions:

    def test_add_ignore_to_all_states_three_state_machine_no_corruption(self, tmp_path):
        """FA6-20: Patching >= 2 states must not corrupt offsets across states."""
        from core.compilation.checker_fixers import PCheckerErrorFixer

        src = """event ePing;
event eOld;
event eCancel;

machine MultiState {
    start state Init {
        entry {}
    }

    state Running {
        on ePing do {}
    }

    state Stopping {
        ignore eOld;
    }
}
"""
        fixer = PCheckerErrorFixer(str(tmp_path), {"PSrc/MultiState.p": src})
        patched = fixer._add_ignore_to_all_states(src, "MultiState", "eCancel", None)

        # Braces remain balanced and every state header is intact
        assert patched.count("{") == patched.count("}")
        assert "start state Init {" in patched
        assert "state Running {" in patched
        assert "state Stopping {" in patched

        # All three states handle eCancel cleanly (Init & Running get new ignore, Stopping extends existing)
        init_block = patched.split("start state Init {")[1].split("state Running {")[0]
        running_block = patched.split("state Running {")[1].split("state Stopping {")[0]
        stopping_block = patched.split("state Stopping {")[1]

        assert "ignore eCancel;" in init_block
        assert "entry {}" in init_block
        assert "ignore eCancel;" in running_block
        assert "on ePing do {}" in running_block
        assert "ignore eOld, eCancel;" in stopping_block

        # Single-line state also patched cleanly inside braces
        one_line = "machine One { start state Idle {} state Busy { entry {} } }\n"
        patched_one = fixer._add_ignore_to_all_states(one_line, "One", "eCancel", None)
        assert patched_one.count("{") == patched_one.count("}")
        assert patched_one.count("ignore eCancel;") == 2

        # If Rust `p` binary is present, verify the patched 3-state machine compiles cleanly!
        rust_p = _find_rust_p_binary()
        if rust_p is not None:
            p_file = tmp_path / "MultiState.p"
            p_file.write_text(patched, encoding="utf-8")
            with patch.dict(os.environ, {"PATH": str(rust_p.parent), "P_CLI_PATH": str(rust_p)}, clear=True):
                res = compile_utils.try_compile_json(str(p_file))
            assert res.success is True, f"Patched 3-state machine failed to compile: {res.errors}"

    def test_fix_bug_handles_none_machine_and_event_without_attribute_error(self, tmp_path):
        """FA6-19: peasy-ai-fix-bug and _get_manual_fix_guidance must not crash on None machine/event."""
        from types import SimpleNamespace
        from ui.mcp.contracts import with_metadata
        from ui.mcp.tools.fixing import (
            FixBuggyProgramParams,
            _get_manual_fix_guidance,
            register_fixing_tools,
        )
        from core.compilation.checker_error_parser import CheckerError, TraceAnalysis
        from core.compilation.checker_fixers import PCheckerErrorFixer

        # Direct manual guidance test for both test-driver-bug and regular branches with None fields
        for is_driver in (False, True):
            err = CheckerError(
                category=CheckerErrorCategory.UNHANDLED_EVENT,
                message="unhandled event with missing metadata",
                machine_type=None,
                machine_state=None,
                event_name=None,
                is_test_driver_bug=is_driver,
            )
            guidance = _get_manual_fix_guidance(TraceAnalysis(err, 0, {}, [], []))
            assert guidance["category"] == "unhandled_event"
            assert isinstance(guidance["example_fix"], str) and len(guidance["example_fix"]) > 0
            assert "None" not in guidance["example_fix"]

        # Direct PCheckerErrorFixer test with None fields must return None cleanly
        cfixer = PCheckerErrorFixer(str(tmp_path), {"PSrc/M.p": "machine M { start state S {} }"})
        for cat in (CheckerErrorCategory.NULL_TARGET, CheckerErrorCategory.UNHANDLED_EVENT):
            err = CheckerError(category=cat, message="err", machine_type=None, event_name=None)
            assert cfixer.fix(TraceAnalysis(err, 0, {}, [], [])) is None

        # Full peasy-ai-fix-bug MCP tool call with failing_machine=None and event=None
        report_payload = {
            "schema_version": 1,
            "ok": False,
            "test_case": "tcNullMeta",
            "mode": "bugfinding",
            "schedules_explored": 5,
            "bugs_found": 1,
            "lints": [],
            "bug": {
                "category": "unhandled_event",
                "message": "Unhandled event with null machine and event metadata",
                "failing_machine": None,
                "state": None,
                "event": None,
                "sender": "TestDriver(0)",
                "shrunk_steps": 0,
                "original_steps": 1,
                "shrunk_trace_summary": [],
            },
            "coverage": None,
            "scenarios": None,
        }
        checker_utils.persist_check_report(str(tmp_path), "tcNullMeta", report_payload)

        class _DummyMCP:
            def tool(self, *args, **kwargs):
                return lambda fn: fn

        services = {"compilation": CompilationService()}
        tools = register_fixing_tools(
            _DummyMCP(),
            lambda: services,
            lambda name, payload, **kw: with_metadata(tool_name=name, payload=payload),
        )
        with patch("ui.mcp.tools.fixing.validate_project_path", return_value=tmp_path):
            resp = tools["fix_buggy_program"](
                FixBuggyProgramParams(project_path=str(tmp_path), test_name="tcNullMeta")
            )

        assert resp["success"] is True
        assert resp["fixed"] is False
        assert resp["requires_manual_fix"] is True
        assert "manual_fix_guidance" in resp
        assert "eSetupMachineComponents" in resp["manual_fix_guidance"]["example_fix"]

    def test_fixer_iteratively_parses_stdout_json_with_non_empty_stderr(self, tmp_path):
        """FA6-21: Non-empty stderr must not break CompileReport v1 JSON parsing in fix_iteratively."""
        from types import SimpleNamespace
        from core.services.compilation import CompilationResult as SvcCompileResult
        from core.services.fixer import FixerService, FixResult

        (tmp_path / "PSrc").mkdir(parents=True)
        (tmp_path / "PSrc" / "Server.p").write_text("machine Server { start state S {} }\n", encoding="utf-8")

        err_json = (FIXTURES_DIR / "compile_err.json").read_text(encoding="utf-8")
        compile_calls = [
            SvcCompileResult(
                success=False,
                stdout=err_json,
                stderr="warning: rust runtime telemetry enabled\n",
                return_code=1,
            ),
            SvcCompileResult(
                success=True,
                stdout=(FIXTURES_DIR / "compile_ok.json").read_text(encoding="utf-8"),
                stderr="",
                return_code=0,
            ),
        ]

        comp = CompilationService()
        fixer = FixerService(compilation_service=comp)
        captured_errors = []

        def fake_fix_compile(project_path, error, user_guidance=None):
            captured_errors.append(error)
            return FixResult(success=True, fixed=True)

        with patch.object(comp, "compile", side_effect=compile_calls), \
             patch.object(fixer, "fix_compilation_error", side_effect=fake_fix_compile):
            res = fixer.fix_iteratively(str(tmp_path), max_iterations=3)

        assert res["success"] is True
        assert len(captured_errors) == 1
        assert captured_errors[0].code == "E0201"
        assert "expected 'int', found 'bool'" in captured_errors[0].message

    def test_checker_error_parser_synthesizes_lint_error_and_handles_all_trace_steps(self):
        """FA6-21 & FA6-22: Blocking lints surface real diagnostics; announce/raise/monitor_transition parsed."""
        from core.compilation.checker_error_parser import EventInfo

        lint_report = {
            "schema_version": 1,
            "ok": False,
            "test_case": "tcLintBlocked",
            "mode": "bugfinding",
            "schedules_explored": 0,
            "bugs_found": 0,
            "lints": [
                {
                    "severity": "error",
                    "code": "L0101",
                    "message": "dead state 'Orphan' in machine 'Server'",
                    "span": {"file": "PSrc/Server.p", "line": 27, "col": 5, "end_line": 27, "end_col": 18},
                    "help": "Remove unreachable state 'Orphan' or add a transition to it.",
                }
            ],
            "bug": None,
            "coverage": None,
            "scenarios": None,
        }

        parser = PCheckerErrorParser()
        err = parser.parse(lint_report)
        assert err.message != "No bug reported in CheckReport"
        assert "L0101" in err.message
        assert "Orphan" in err.message
        assert "PSrc/Server.p" in err.message
        assert err.span is not None
        assert err.span["file"] == "PSrc/Server.p"
        assert err.span["line"] == 27
        assert any("Remove unreachable state" in s for s in err.suggested_fixes)

        analysis = parser.analyze(lint_report)
        assert analysis.error.message == err.message
        assert analysis.error.span == err.span

        # Trace steps without non-existent `sender` field: announce, raise, monitor_transition, receive
        ev_announce = EventInfo.from_step({
            "step": 1, "kind": "announce", "machine": "Node(1)", "event": "eCommit", "payload": "7"
        })
        assert ev_announce is not None
        assert ev_announce.event_name == "eCommit"
        assert ev_announce.sender == "Node(1)"
        assert ev_announce.receiver is None

        ev_raise = EventInfo.from_step({
            "step": 2, "kind": "raise", "machine": "Node(1)", "event": "eLocal"
        })
        assert ev_raise is not None
        assert ev_raise.event_name == "eLocal"
        assert ev_raise.sender == "Node(1)"
        assert ev_raise.receiver == "Node(1)"

        ev_mon = EventInfo.from_step({
            "step": 3, "kind": "monitor_transition", "machine": "Safety(0)",
            "state": "Checked", "event": "eCommit", "detail": "from Init"
        })
        assert ev_mon is not None
        assert ev_mon.event_name == "eCommit"
        assert ev_mon.receiver == "Safety(0)"
        assert ev_mon.sender is None

        ev_recv = EventInfo.from_step({
            "step": 4, "kind": "receive", "machine": "Server(2)",
            "event": "eReq", "detail": "from Client(1)"
        })
        assert ev_recv is not None
        assert ev_recv.sender == "Client(1)"
        assert ev_recv.receiver == "Server(2)"

    def test_pchecker_mode_passing_fix_and_empty_failed_tests_no_crash(self, monkeypatch):
        """FA6-18: Passing fix (no entry in trace_logs) and empty failed_tests must not raise KeyError/IndexError."""
        from contextlib import nullcontext

        # The module draws a web page. Its logic is tested here also where those optional packages
        # are not installed, as in the CI job for the JSON contracts.
        for name in ("streamlit", "st_diff_viewer", "streamlit_scrollable_textbox"):
            if importlib.util.find_spec(name) is None:
                monkeypatch.setitem(sys.modules, name, MagicMock())
        from core.modes import pchecker_mode

        mode = object.__new__(pchecker_mode.PCheckerMode)
        state = pchecker_mode.PCheckerState(
            results={"tcOnly": False},
            trace_dicts={"tcOnly": {"ok": False}},
            trace_logs={"tcOnly": '{"schema_version": 1, "ok": false, "bug": {"category": "deadlock", "message": "dl"}}'},
        )
        state.interactive_mode_active = True
        im_state = pchecker_mode.InteractiveModeState(
            current_stage=pchecker_mode.Stages.COMPILE_FIX_PASSED,
            current_test_name="tcOnly",
            tmp_project_dir="/tmp/fake_proj",
            new_project_state={"PSrc/M.p": "machine M {}"},
        )

        # After fix, tcOnly passes -> P 4.0 try_pchecker returns empty trace_dicts and empty trace_logs!
        with patch.object(pchecker_mode.checker_utils, "try_pchecker", return_value=({"tcOnly": True}, {}, {})), \
             patch.object(pchecker_mode.st, "spinner", return_value=nullcontext()), \
             patch.object(pchecker_mode.st, "rerun") as mock_rerun:
            mode.run_pchecker_on_fix(state, im_state)

        assert mock_rerun.called
        assert im_state.current_stage == pchecker_mode.Stages.PCHECKER_PASSED
        assert im_state.previous_test_name == "tcOnly"
        assert im_state.current_test_name == ""
        assert im_state.tests_to_fix == []
        assert state.interactive_mode_active is False

        # Calling initialize_interactive_mode with empty failed_tests also exits cleanly
        mode.initialize_interactive_mode(state, [], {})
        assert state.interactive_mode_active is False

    def test_pipelines_subprocess_and_checker_utils_determinism_and_discover_tests(self, tmp_path):
        """FA6-18 & FA6-22: pipelines.subprocess exists; deterministic seed; discover_tests --json & _tcUnderscore."""
        import zlib
        from core.modes import pipelines

        assert hasattr(pipelines, "subprocess")
        assert hasattr(pipelines, "shutil")

        # Deterministic seed: numeric string/int -> exact int; non-numeric -> crc32 across processes
        assert checker_utils._normalize_seed(42) == 42
        assert checker_utils._normalize_seed("12345") == 12345
        expected_crc = zlib.crc32(b"default-seed") & 0xFFFFFFFF
        assert checker_utils._normalize_seed("default-seed") == expected_crc

        # Verify across different PYTHONHASHSEED subprocesses
        env1 = {**os.environ, "PYTHONHASHSEED": "1", "PYTHONPATH": str(PROJECT_ROOT / "src")}
        env2 = {**os.environ, "PYTHONHASHSEED": "99999", "PYTHONPATH": str(PROJECT_ROOT / "src")}
        code_snippet = "from utils import checker_utils; print(checker_utils._normalize_seed('stable-seed'))"
        out1 = subprocess.check_output([sys.executable, "-c", code_snippet], env=env1, text=True).strip()
        out2 = subprocess.check_output([sys.executable, "-c", code_snippet], env=env2, text=True).strip()
        assert out1 == out2 == str(zlib.crc32(b"stable-seed") & 0xFFFFFFFF)

        # discover_tests passes --json, rejects non-zero exit, and supports _tcUnderscore in text fallback
        seen_cmds = []

        def fake_list_json(cmd, **kwargs):
            seen_cmds.append(cmd)
            return subprocess.CompletedProcess(
                cmd, 0, stdout=json.dumps({"schema_version": 1, "tests": ["_tcUnderscore", "tcAlpha"]}).encode(), stderr=b""
            )

        with patch.object(EnvironmentDetector, "_find_p_compiler", return_value="/usr/local/bin/p"), \
             patch("utils.checker_utils.subprocess.run", side_effect=fake_list_json):
            tests = checker_utils.discover_tests(str(tmp_path))
        assert seen_cmds[-1] == ["/usr/local/bin/p", "check", "--list-tests", "--json"]
        assert tests == ["_tcUnderscore", "tcAlpha"]

        # Non-zero exit must return [] even if stdout has words starting with letters
        with patch.object(EnvironmentDetector, "_find_p_compiler", return_value="/usr/local/bin/p"), \
             patch("utils.checker_utils.subprocess.run", return_value=subprocess.CompletedProcess([], 1, stdout=b"Error: compile failed\n", stderr=b"")):
            assert checker_utils.discover_tests(str(tmp_path)) == []

        # Text fallback accepts `_tcUnderscore`
        with patch.object(EnvironmentDetector, "_find_p_compiler", return_value="/usr/local/bin/p"), \
             patch("utils.checker_utils.subprocess.run", return_value=subprocess.CompletedProcess([], 0, stdout=b"_tcUnderscore\ntcRegular\n123ignored\n", stderr=b"")):
            assert checker_utils.discover_tests(str(tmp_path)) == ["_tcUnderscore", "tcRegular"]

    def test_error_fixers_undefined_type_tuple_syntax_and_test_decl_fix(self, tmp_path):
        """FA6-22: _fix_undefined_type emits valid P typedef, single-field tuple value gets trailing comma (not type), and _fix_test_declaration sets changed=True."""
        from core.compilation.error_fixers import PErrorFixer
        from core.compilation.error_parser import PCompilerError

        fixer = PErrorFixer()
        code_ty = "machine M { var c: tMissing; start state S { entry {} } }\n"
        err_ty = PCompilerError(
            file="M.p", line=1, column=20, error_type=ErrorType.SEMANTIC,
            category=ErrorCategory.UNDEFINED_TYPE, message="undefined type 'tMissing'",
            raw_message="E0104", code="E0104",
        )
        fix_ty = fixer.fix(err_ty, code_ty)
        assert fix_ty is not None
        assert "type tMissing = (placeholder: int);" in fix_ty.fixed_code

        # Single-field tuple VALUE gets trailing comma, whereas TYPE annotation is never corrupted
        code_val = (
            "type tWrap = (x: int);\n"
            "machine M {\n"
            "  start state S {\n"
            "    entry {\n"
            "      var v: tWrap;\n"
            "      v = (x = 1);\n"
            "    }\n"
            "  }\n"
            "}\n"
        )
        err_val = PCompilerError(
            file="M.p", line=6, column=11, error_type=ErrorType.PARSE,
            category=ErrorCategory.SYNTAX_ERROR, message="expected ','",
            raw_message="E0010", code="E0010",
        )
        fix_val = fixer.fix(err_val, code_val)
        assert fix_val is not None
        assert "v = (x = 1,);" in fix_val.fixed_code
        assert "type tWrap = (x: int);" in fix_val.fixed_code

        # Live Rust `p compile --json` accepts BOTH the generated typedef AND the fixed tuple value!
        rust_p = _find_rust_p_binary()
        if rust_p is not None:
            p_file = tmp_path / "M.p"
            p_file.write_text(fix_ty.fixed_code, encoding="utf-8")
            p_val_file = tmp_path / "MVal.p"
            p_val_file.write_text(fix_val.fixed_code, encoding="utf-8")
            with patch.dict(os.environ, {"PATH": str(rust_p.parent), "P_CLI_PATH": str(rust_p)}, clear=True):
                res_ty = compile_utils.try_compile_json(str(p_file))
                res_val = compile_utils.try_compile_json(str(p_val_file))
            assert res_ty.success is True, f"Generated placeholder typedef failed to compile: {res_ty.errors}"
            assert res_val.success is True, f"Fixed single-field tuple value failed to compile: {res_val.errors}"

        # _fix_test_declaration fixes single-operand `union {A, B}` and returns a CodeFix (changed=True)
        bad_test = "test tcOne [main=Driver]: assert Safety in (union { Server, Driver });\n"
        err_test = PCompilerError(
            file="Tests.p", line=1, column=1, error_type=ErrorType.PARSE,
            category=ErrorCategory.SYNTAX_ERROR, message="expected ','", raw_message="E0010", code="E0010",
        )
        fix_test = fixer._fix_test_declaration(err_test, bad_test)
        assert fix_test is not None
        assert "assert Safety in ({ Server, Driver });" in fix_test.fixed_code

        # Valid 2-operand union is NOT modified
        valid_test = "test tcTwo [main=Driver]: union { Server }, { Driver };\n"
        assert fixer._fix_test_declaration(err_test, valid_test) is None

    def test_compilation_non_json_returncode_and_recursive_get_project_files(self, tmp_path):
        """FA6-22: Non-JSON compile fallback requires returncode == 0; get_project_files globs **/*.p."""
        fake_fail = subprocess.CompletedProcess(
            args=["p", "compile", "--json"],
            returncode=1,
            stdout="step 1 succeeded, step 2 failed\n",
            stderr="fatal error",
        )
        svc = CompilationService()
        with patch.object(EnvironmentDetector, "_find_p_compiler", return_value="/usr/local/bin/p"), \
             patch("core.services.compilation.subprocess.run", return_value=fake_fail):
            res = svc.compile(str(tmp_path))
        assert res.success is False

        # Recursive glob covers root, standard folders, and nested subdirectories, skipping .peasyai/
        (tmp_path / "Root.p").write_text("event eRoot;\n", encoding="utf-8")
        (tmp_path / "PSrc" / "Sub").mkdir(parents=True)
        (tmp_path / "PSrc" / "Sub" / "Nested.p").write_text("machine Nested { start state S {} }\n", encoding="utf-8")
        (tmp_path / ".peasyai" / "cache").mkdir(parents=True)
        (tmp_path / ".peasyai" / "cache" / "Ignored.p").write_text("event eIgnored;\n", encoding="utf-8")

        files = svc.get_project_files(str(tmp_path))
        assert "Root.p" in files
        assert "PSrc/Sub/Nested.p" in files
        assert ".peasyai/cache/Ignored.p" not in files

    def test_fixer_attempt_history_structured_key_vacuous_announce_and_step_guidance(self, tmp_path):
        """FA6-22: Compile history key match, structured checker key, announce vacuous check, guidance problem."""
        from core.services.compilation import ParsedError
        from core.services.fixer import FixerService, FixResult
        from core.services.base import ResourceLoader
        from core.workflow.p_steps import FixCheckerErrorsStep
        from core.workflow.steps import StepStatus

        (tmp_path / "PSrc").mkdir(parents=True)
        (tmp_path / "PSpec").mkdir(parents=True)
        server_p = tmp_path / "PSrc" / "Server.p"
        server_p.write_text(
            "event eCommit;\nmachine Server { start state S { entry { announce eCommit; } } }\n",
            encoding="utf-8",
        )
        spec_p = tmp_path / "PSpec" / "Safety.p"
        spec_p.write_text(
            "spec Safety observes eCommit { start state Init { on eCommit do {} } }\n",
            encoding="utf-8",
        )

        comp = CompilationService()
        resources = ResourceLoader(PROJECT_ROOT / "resources")
        fixer = FixerService(compilation_service=comp, resource_loader=resources)

        # 1. Consistent compile error_key retrieves previous attempts even when error.file_path is relative
        err = ParsedError(file_path="PSrc/Server.p", line_number=1, column_number=1, message="type mismatch")
        resolved = fixer._resolve_error_file_path(str(tmp_path), err.file_path)
        key = fixer._compile_error_key(resolved, err)
        fixer.tracker.add_attempt(key, "Attempt 1: tried casting")

        msgs = fixer._build_compile_fix_messages(
            err, server_p.read_text(encoding="utf-8"), str(tmp_path), None, error_key=key
        )
        assert any("Attempt 1: tried casting" in m.content for m in msgs)
        # Also works when error_key is omitted (resolves consistently)
        msgs_default = fixer._build_compile_fix_messages(
            err, server_p.read_text(encoding="utf-8"), str(tmp_path), None
        )
        assert any("Attempt 1: tried casting" in m.content for m in msgs_default)

        # 2. Structured checker error key is invariant to schedules_explored / original_steps
        rep_a = json.dumps({
            "schema_version": 1, "ok": False, "test_case": "tc1", "schedules_explored": 12,
            "bug": {"category": "unhandled_event", "failing_machine": "Server(1)", "state": "Wait", "event": "eCancel", "message": "Unhandled eCancel"},
        })
        rep_b = json.dumps({
            "schema_version": 1, "ok": False, "test_case": "tc1", "schedules_explored": 999,
            "bug": {"category": "unhandled_event", "failing_machine": "Server(1)", "state": "Wait", "event": "eCancel", "message": "Unhandled eCancel"},
        })
        assert fixer._checker_error_key(str(tmp_path), rep_a) == fixer._checker_error_key(str(tmp_path), rep_b)

        # 3. Vacuous pass detector recognizes `announce eCommit` as a valid emitter (no false warning)
        proj_files = comp.get_project_files(str(tmp_path))
        assert fixer._check_vacuous_pass(str(tmp_path), proj_files) is None

        # 4. FixCheckerErrorsStep surfaces guidance_request['problem']
        class _GuidanceFixer:
            def fix_checker_error(self, project_path, trace_log, user_guidance=None):
                return FixResult(
                    success=False,
                    fixed=False,
                    needs_guidance=True,
                    guidance_request={"problem": "Specific deadlock root cause in Server"},
                )

        step = FixCheckerErrorsStep(_GuidanceFixer())
        step_res = step.execute({
            "project_path": str(tmp_path),
            "checker_success": False,
            "checker_trace_logs": {"tc1": rep_a},
        })
        assert step_res.status == StepStatus.WAITING_FOR_HUMAN
        assert step_res.needs_human is True
        assert step_res.human_prompt == "Specific deadlock root cause in Server"


