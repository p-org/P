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

