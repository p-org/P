"""
Verification tests for P 4.0 JSON CLI contracts and zero-.NET environment detection.

Covers:
1. The frozen JSON fixtures: v1 of `p compile --json`, v3 of `p check --json`.
2. Zero-.NET EnvironmentDetector with a mock Rust `p` binary on a sanitized PATH
   (asserting `is_valid == True` and `dotnet_path is None` even when host dotnet exists).
3. CompilationService and checker_utils consuming `--json` reports.
4. Live smoke test against the compiled Rust `p` binary when present.
"""

import importlib.util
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
    describe_missing_violation,
    check_reports,
    parse_check_report,
)
from core.services.compilation import CompilationService
from utils import checker_utils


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
        assert report.schema_version == 3
        assert report.ok is True
        assert report.verdict == "pass"
        assert not report.inconclusive
        assert report.test_case == "tcSingleClient"
        assert report.mode == "bugfinding"
        assert report.default_buffer == "queue"
        with_bags = {**json.loads(raw)["reports"][0], "default_buffer": "bag"}
        assert parse_check_report(with_bags).to_dict()["default_buffer"] == "bag"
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
        assert report.unchecked == []
        payload = json.loads(raw)["reports"][0]
        payload["reductions_without_effect"] = [{"reduction": "dpor", "reason": "a bag has no order"}]
        assert parse_check_report(payload).unchecked == ["--dpor had no effect: a bag has no order."]
        reason = describe_inconclusive(json.loads(raw)["reports"][0])
        assert "depth (500)" in reason and "inconclusive" in reason

    def test_check_invariants_fixture_tells_what_was_evaluated(self):
        document = json.loads((FIXTURES_DIR / "check_invariants.json").read_text(encoding="utf-8"))
        raw = {r["test_case"]: r for r in check_reports(document)}
        bug, not_checked, not_reached = (parse_check_report(r) for r in raw.values())

        assert bug.verdict == "bug" and not bug.inconclusive
        assert bug.bug.category == CheckerErrorCategory.INVARIANT_VIOLATION
        assert "e = eGo(1) to Main(0)" in bug.bug.message
        assert [(p["name"], p["status"], p["evaluations"]) for p in bug.to_dict()["properties"]] == [
            ("quiet", "violated", 1),
            ("two", "not_reached", 1),
            ("total", "held", 1),
        ]

        assert not_checked.inconclusive and not not_checked.ok
        assert not_checked.unchecked == [
            "invariant waiting was not checked: it only speaks of `unsent` messages, and there are none "
            "when no handler is running; `p verify` checks it.",
            "axiom 1 was not checked: it uses `quorum`, which neither the test nor its driver defines.",
            "invariant small was left out in 3 state(s), because evaluating it there takes too long.",
        ]
        reason = describe_inconclusive(raw["tcNotChecked"])
        # An axiom that cannot be evaluated does not make the check inconclusive, and neither does an
        # invariant that another test checked.
        assert "[invariant waiting: it only" in reason and "axiom" not in reason and "total" not in reason

        assert not_reached.inconclusive and not not_reached.ok
        reason = describe_inconclusive(raw["tcNotReached"])
        assert "[reachable two: random testing does not see every state" in reason
        assert "reachable one" not in reason
        total = next(p for p in not_reached.to_dict()["properties"] if p["name"] == "total")
        assert (total["status"], total["checked_by"]) == ("not_checked", "tcBug")
        assert not_reached.unchecked == []

    @pytest.mark.parametrize("version", [1, 2])
    def test_old_check_reports_on_disk_are_still_read(self, version):
        payload = {
            "schema_version": version, "ok": True, "test_case": "tcOld", "mode": "bugfinding",
            "schedules_explored": 10, "bugs_found": 0, "lints": [], "bug": None,
            "coverage": None, "scenarios": None,
        }
        report = parse_check_report(payload)
        assert report.verdict == "pass"
        assert not report.inconclusive
        with pytest.raises(ValueError):
            parse_check_report({**payload, "schema_version": 4})

    def test_a_document_with_several_reports_is_split(self):
        ok, bug = (
            json.loads((FIXTURES_DIR / f).read_text(encoding="utf-8"))["reports"][0]
            for f in ("check_ok.json", "check_bug.json")
        )
        document = {"schema_version": 3, "ok": False, "reports": [ok, bug]}
        assert [r["test_case"] for r in check_reports(document)] == ["tcSingleClient", "tcMultipleClients"]
        # A caller that expects one report must not get only the first of them.
        with pytest.raises(ValueError):
            parse_check_report(document)

    def test_inconclusive_checks_are_reported_but_are_not_bugs(self, tmp_path, monkeypatch):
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

    def test_check_bug_fixture(self):
        raw = (FIXTURES_DIR / "check_bug.json").read_text(encoding="utf-8")
        report = parse_check_report(raw)
        assert report.schema_version == 3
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
        assert trace_dicts["tcMultipleClients"]["schema_version"] == 3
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

        def project(name, code):
            root = tmp_path / name
            root.mkdir()
            (root / f"{name}.pproj").write_text(
                f"<Project><ProjectName>{name}</ProjectName><InputFiles><PFile>./</PFile></InputFiles></Project>",
                encoding="utf-8",
            )
            (root / "Main.p").write_text(code, encoding="utf-8")
            return str(root)

        ok = project("Valid", "machine Main { start state Init { entry {} } }\n")
        err = project("Invalid", "machine Broken { start state Init { entry { var x: int; x = true; } } }\n")

        with patch.dict(os.environ, {"PATH": str(rust_p.parent), "P_CLI_PATH": str(rust_p)}, clear=True):
            env_info = EnvironmentDetector.detect()
            assert env_info.is_valid is True
            assert env_info.dotnet_path is None
            assert env_info.p_compiler_path == str(rust_p)

            service = CompilationService()
            ok_res = service.compile(ok)
            assert ok_res.success is True
            assert ok_res.diagnostics == []

            err_res = service.compile(err)
            assert err_res.success is False
            assert err_res.diagnostics[0]["code"] == "E0201"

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
        # Passing CheckReport v3 and coverage must be populated
        assert "tcPassA" in check_res.reports
        assert check_res.reports["tcPassA"]["schema_version"] == 3
        assert check_res.reports["tcPassA"]["ok"] is True
        assert "tcPassA" in check_res.coverage
        assert check_res.coverage["tcPassA"]["statements_pct"] > 0.0

        # Persisted CheckReport JSON must exist under .peasyai/last_check/
        persisted = proj / ".peasyai" / "last_check" / "tcPassA.report.json"
        assert persisted.is_file()
        persisted_data = json.loads(persisted.read_text(encoding="utf-8"))
        assert persisted_data["schema_version"] == 3
        assert persisted_data["ok"] is True
        assert persisted_data["test_case"] == "tcPassA"

    def test_live_rust_p_check_reports_every_variant_of_a_parametric_test(self, tmp_path):
        rust_p = _find_rust_p_binary()
        if rust_p is None:
            pytest.skip("Compiled Rust `p` binary not present in target/{release,debug}/p")

        proj = tmp_path / "Param"
        proj.mkdir()
        (proj / "Param.pproj").write_text(
            "<Project><ProjectName>Param</ProjectName><InputFiles><PFile>./</PFile></InputFiles></Project>",
            encoding="utf-8",
        )
        (proj / "Param.p").write_text(
            """param n: int;
machine Sized { start state S { entry { assert n < 2, "too large"; } } }
test param (n in [1, 2]) tcSized [main=Sized]: { Sized };
""",
            encoding="utf-8",
        )

        with patch.dict(os.environ, {"PATH": str(rust_p.parent), "P_CLI_PATH": str(rust_p)}, clear=True):
            res = CompilationService().run_checker(str(proj), schedules=5, test_name="tcSized")

        assert res.success is False
        assert res.test_results == {"tcSized_n_1": True, "tcSized_n_2": False}
        assert res.failed_tests == ["tcSized_n_2"]
        assert list(res.trace_logs) == ["tcSized_n_2"]
        last_check = proj / ".peasyai" / "last_check"
        assert {f.name for f in last_check.iterdir()} == {"tcSized_n_1.report.json", "tcSized_n_2.report.json"}

    def test_live_rust_p_works_on_a_project_with_a_p_toml(self, tmp_path):
        rust_p = _find_rust_p_binary()
        if rust_p is None:
            pytest.skip("Compiled Rust `p` binary not present in target/{release,debug}/p")

        subprocess.run([str(rust_p), "new", "lock"], cwd=tmp_path, check=True, capture_output=True)
        proj = tmp_path / "lock"
        with patch.dict(os.environ, {"PATH": str(rust_p.parent), "P_CLI_PATH": str(rust_p)}, clear=True):
            service = CompilationService()
            assert service.compile(str(proj)).success is True
            res = service.run_checker(str(proj), schedules=5)
            assert res.success is True
            assert res.passed_tests == ["oneClient", "threeClients"]
            assert {r["project"] for r in res.reports.values()} == {"lock"}

            with (proj / "p.toml").open("a", encoding="utf-8") as f:
                f.write("speed = 1\n")
            broken = service.compile(str(proj))
        assert broken.success is False
        assert [(d["code"], d["line"]) for d in broken.diagnostics] == [("P0005", 11)]

    def test_live_rust_p_check_of_a_model_without_tests_is_no_pass(self, tmp_path):
        rust_p = _find_rust_p_binary()
        if rust_p is None:
            pytest.skip("Compiled Rust `p` binary not present in target/{release,debug}/p")

        (tmp_path / "NoTests.pproj").write_text(
            "<Project><ProjectName>NoTests</ProjectName><InputFiles><PFile>./</PFile></InputFiles></Project>",
            encoding="utf-8",
        )
        (tmp_path / "NoTests.p").write_text("machine Worker { start state S { } }\n", encoding="utf-8")

        with patch.dict(os.environ, {"PATH": str(rust_p.parent), "P_CLI_PATH": str(rust_p)}, clear=True):
            res = CompilationService().run_checker(str(tmp_path), schedules=5)
        assert res.success is False
        assert res.test_results == {} and res.passed_tests == []
        assert "No test cases found" in res.error

        run = subprocess.run([str(rust_p), "check", "--json"], cwd=tmp_path, capture_output=True, text=True)
        assert run.returncode == 3
        report = parse_check_report(run.stdout)
        assert (report.ok, report.verdict, report.inconclusive) == (False, "no_tests", True)
        assert "no `test`" in describe_inconclusive(json.loads(run.stdout)["reports"][0])

    def test_live_rust_p_check_says_what_a_pass_does_not_cover(self, tmp_path):
        rust_p = _find_rust_p_binary()
        if rust_p is None:
            pytest.skip("Compiled Rust `p` binary not present in target/{release,debug}/p")

        (tmp_path / "Gaps.pproj").write_text(
            "<Project><ProjectName>Gaps</ProjectName><InputFiles><PFile>./</PFile></InputFiles></Project>",
            encoding="utf-8",
        )
        (tmp_path / "Gaps.p").write_text(
            """event eRead;
machine Main { var n: int; start state S { entry { n = 5; if (n < 5) { announce eRead; } } } }
spec Reads observes eRead { start state S { on eRead do { assert false; } } }
invariant wrong: forall (m: Main) :: m.n < 3;
test tc [main=Main]: assert Reads in { Main };
""",
            encoding="utf-8",
        )
        with patch.dict(os.environ, {"PATH": str(rust_p.parent), "P_CLI_PATH": str(rust_p)}, clear=True):
            res = CompilationService().run_checker(str(tmp_path), schedules=5)
        assert res.success is True and res.passed_tests == ["tc"]
        assert res.reports["tc"]["not_evaluated"] == {
            "invariants": 1, "init_conditions": 0, "axioms": 0, "reachables": 0,
        }
        assert res.reports["tc"]["specs_without_events"] == ["Reads"]
        assert res.unchecked == {
            "tc": [
                "No event reached spec Reads in any run, so the check says nothing about it.",
                "1 `invariant` declaration(s) were not evaluated; the option `invariants` (`p check --invariants`) does that.",
            ]
        }

    def test_live_rust_p_check_evaluates_invariants(self, tmp_path):
        rust_p = _find_rust_p_binary()
        if rust_p is None:
            pytest.skip("Compiled Rust `p` binary not present in target/{release,debug}/p")

        (tmp_path / "Inv.p").write_text(
            """event eGo;
machine Main { var n: int; start state S { entry { send this, eGo; } on eGo do { n = 1; } } }
invariant small: forall (m: Main) :: m.n < 2;
invariant waiting: forall (e: eGo) :: !unsent e;
test tcMain [main=Main]: { Main };
machine Late { var n: int; start state S { entry { send this, eGo; } on eGo do { n = 2; } } }
invariant late: forall (m: Late) :: m.n < 2;
reachable one: exists (m: Main) :: m.n == 1;
test tcLate [main=Late]: { Late };
""",
            encoding="utf-8",
        )

        def check(*args):
            cmd = [str(rust_p), "check", "--json", "--invariants", "-pf", "Inv.p", *args]
            run = subprocess.run(cmd, cwd=tmp_path, capture_output=True, text=True)
            return run.returncode, check_reports(json.loads(run.stdout))

        code, (report,) = check("-tc", "tcMain")
        assert (code, report["verdict"]) == (3, "invariants_not_checked")
        parsed = parse_check_report(report)
        results = {p["name"]: p for p in parsed.properties}
        assert set(results) == {"small", "waiting", "late", "one"}
        assert results["one"]["status"] == "reached"
        assert results["small"]["status"] == "held" and results["small"]["evaluations"] > 0
        assert results["waiting"]["status"] == "not_checked"
        assert "invariant waiting: it only speaks of `unsent`" in describe_inconclusive(report)

        code, (_, report) = check()
        assert (code, report["test_case"]) == (1, "tcLate")
        one = next(p for p in report["properties"] if p["name"] == "one")
        assert (one["status"], one["reached_by"]) == ("not_reached", "tcMain")
        parsed = parse_check_report(report)
        assert parsed.bug.category == CheckerErrorCategory.INVARIANT_VIOLATION
        assert report["bug"]["property"]["name"] == "late"
        assert parsed.bug.root_cause and parsed.analysis.last_actions

    def test_a_missing_violation_is_described(self):
        payload = json.loads((FIXTURES_DIR / "check_ok.json").read_text(encoding="utf-8"))["reports"][0]
        payload.update(
            ok=False, verdict="expected_bug_not_found", schedules_explored=7,
            expected_violation={
                "name": "small", "kind": "invariant",
                "other_bugs": [{"category": "deadlock", "message": "stuck"}],
            },
        )
        payload["exploration"] = {**payload["exploration"], "exhaustive": False}
        text = (
            "The test expects a violation of invariant `small`, but none of the 7 schedule(s) showed one. "
            "Other bugs on the way [stuck]."
        )
        assert describe_missing_violation(payload) == text
        report = parse_check_report(payload)
        # It is a failure, not an open question.
        assert not report.ok and not report.inconclusive and report.bug is None
        assert report.to_dict()["expected_violation"]["name"] == "small"
        assert PCheckerErrorParser().parse(payload).message == text

        payload["exploration"]["exhaustive"] = True
        del payload["expected_violation"]["other_bugs"]
        assert describe_missing_violation(payload) == (
            "The test expects a violation of invariant `small`, but no behaviour of the model shows one."
        )
        payload["verdict"] = "bug"
        assert describe_missing_violation(payload) is None
        assert describe_missing_violation({}) is None

    def test_live_rust_p_a_spec_that_is_never_hot(self, tmp_path):
        rust_p = _find_rust_p_binary()
        if rust_p is None:
            pytest.skip("Compiled Rust `p` binary not present in target/{release,debug}/p")

        src = tmp_path / "Hot.p"
        src.write_text(
            """event eAsk;
event eAnswer;
machine Main(asks: bool) {
  start state S { entry { if (asks) { send this, eAsk; } } on eAsk do { send this, eAnswer; } ignore eAnswer; }
}
spec Answered observes eAsk, eAnswer {
  start state Quiet { on eAsk goto Waits; ignore eAnswer; }
  hot state Waits { on eAnswer goto Quiet; ignore eAsk; }
}
test tcQuiet { system { Main }; main Main(false); check Answered; }
test tcAsks { system { Main }; main Main(true); check Answered; }
""",
            encoding="utf-8",
        )

        def check(*args):
            cmd = [str(rust_p), "check", "--json", "-pf", str(src), "--mode", "pex", *args]
            res = subprocess.run(cmd, capture_output=True, text=True, timeout=60)
            return res.returncode, json.loads(res.stdout)["reports"]

        # The other test makes it hot, so both are a pass.
        code, reports = check()
        assert code == 0 and [r["verdict"] for r in reports] == ["pass", "pass"]
        assert [r["liveness"]["specs"] for r in reports] == [
            [{"name": "Answered", "became_hot": 0, "hot_in": "tcAsks"}],
            [{"name": "Answered", "became_hot": 1}],
        ]

        code, (report,) = check("-tc", "tcQuiet")
        assert (code, report["verdict"]) == (1, "not_reached")
        text = (
            "No bug was found, but some spec never got into a `hot` state, so nothing was checked about liveness "
            "[Answered: every state was explored, so this test never gets there; 1 other test(s) were not run]."
        )
        assert describe_inconclusive(report) == text
        parsed = parse_check_report(report)
        assert parsed.inconclusive and not parsed.ok and parsed.bug is None

        # With a `reachable` that is missing too.
        report["properties"] = [{"name": "two", "kind": "reachable", "status": "not_reached", "reason": "never"}]
        assert describe_inconclusive(report) == (
            "No bug was found, but the check got to no state that satisfies some `reachable` declaration "
            "[reachable two: never], and some spec never got into a `hot` state, so nothing was checked about "
            "liveness [Answered: every state was explored, so this test never gets there; 1 other test(s) were not run]."
        )

    def test_live_rust_p_what_a_test_expects(self, tmp_path):
        from ui.mcp.contracts import with_metadata
        from ui.mcp.tools.compilation import PCheckParams, register_compilation_tools

        rust_p = _find_rust_p_binary()
        if rust_p is None:
            pytest.skip("Compiled Rust `p` binary not present in target/{release,debug}/p")

        proj = tmp_path / "Expect"
        proj.mkdir()
        (proj / "Expect.pproj").write_text(
            "<Project><ProjectName>Expect</ProjectName><InputFiles><PFile>./</PFile></InputFiles></Project>",
            encoding="utf-8",
        )
        (proj / "Expect.p").write_text(
            """event eGo;
machine Main(until: int) {
  var n: int = 0;
  start state S { entry { send this, eGo; } on eGo do { n += 1; if (n < until) { send this, eGo; } } }
}
invariant small: forall (m: Main) :: m.n < 3;
test tcFound { system { Main }; main Main(3); expect violation small; }
test tcMissing { system { Main }; main Main(2); expect violation small; }
test tcReached { system { Main }; main Main(2); reachable two: exists (m: Main) :: m.n == 2; }
test tcNotReached { system { Main }; main Main(1); reachable two: exists (m: Main) :: m.n == 2; }
""",
            encoding="utf-8",
        )

        class _DummyMCP:
            def tool(self, *args, **kwargs):
                return lambda fn: fn

        services = {"compilation": CompilationService()}
        meta = lambda name, payload, **kw: with_metadata(tool_name=name, payload=payload)
        tools = register_compilation_tools(_DummyMCP(), lambda: services, meta)
        with patch.dict(os.environ, {"PATH": str(rust_p.parent), "P_CLI_PATH": str(rust_p)}, clear=True), \
             patch("ui.mcp.tools.compilation.validate_project_path", return_value=proj):
            response = tools["p_check"](PCheckParams(path=str(proj), schedules=5))

        assert response["success"] is False
        assert response["test_results"] == {
            "tcFound": True, "tcMissing": False, "tcReached": True, "tcNotReached": False,
        }
        # A violation that a test expects is no bug to repair, and a missing one has no trace.
        assert set(response["bugs"]) == {"tcMissing"}
        assert response["bugs"]["tcMissing"]["message"] == (
            "The test expects a violation of invariant `small`, but none of the 5 schedule(s) showed one."
        )
        assert response["bugs"]["tcMissing"]["expected_violation"]["name"] == "small"
        assert set(response["inconclusive_tests"]) == {"tcNotReached"}
        assert "[reachable two:" in response["inconclusive_tests"]["tcNotReached"]
        # Both need no option.
        results = {t: {p["name"]: p["status"] for p in ps} for t, ps in response["properties"].items()}
        assert results["tcFound"] == {"small": "violated"}
        assert results["tcReached"] == {"two": "reached"}
        assert response["unchecked"]["tcFound"] == [
            "The test only looks for a violation of invariant `small`, and says nothing about the rest of the model."
        ]

    def test_live_rust_p_the_check_tool_has_an_option_for_invariants(self, tmp_path):
        from ui.mcp.contracts import with_metadata
        from ui.mcp.tools.compilation import PCheckParams, register_compilation_tools

        rust_p = _find_rust_p_binary()
        if rust_p is None:
            pytest.skip("Compiled Rust `p` binary not present in target/{release,debug}/p")

        proj = tmp_path / "Inv"
        proj.mkdir()
        (proj / "Inv.pproj").write_text(
            "<Project><ProjectName>Inv</ProjectName><InputFiles><PFile>./</PFile></InputFiles></Project>",
            encoding="utf-8",
        )
        (proj / "Inv.p").write_text(
            """event eGo;
machine Main(until: int) {
  var n: int = 0;
  start state S { entry { send this, eGo; } on eGo do { n += 1; if (n < until) { send this, eGo; } } }
}
spec Sum observes eGo { var total: int = 0; start state S { on eGo do { total += 1; } } }
invariant small: forall (m: Main) :: m.n < 3;
invariant counted: forall (m: Main) :: m.n <= Sum.total;
reachable two: exists (m: Main) :: m.n == 2;
test tcOne { system { Main }; main Main(1); }
test tcTwo { system { Main }; main Main(2); check Sum; }
test tcThree { system { Main }; main Main(3); }
""",
            encoding="utf-8",
        )

        class _DummyMCP:
            def tool(self, *args, **kwargs):
                return lambda fn: fn

        services = {"compilation": CompilationService()}
        meta = lambda name, payload, **kw: with_metadata(tool_name=name, payload=payload)
        tools = register_compilation_tools(_DummyMCP(), lambda: services, meta)

        def check(**params):
            return tools["p_check"](PCheckParams(path=str(proj), schedules=5, **params))

        with patch.dict(os.environ, {"PATH": str(rust_p.parent), "P_CLI_PATH": str(rust_p)}, clear=True), \
             patch("ui.mcp.tools.compilation.validate_project_path", return_value=proj):
            without = check()
            everything = check(invariants=True)
            only_one = check(invariants=True, test_name="tcOne")

        # Without the option nothing is evaluated, and the response says so.
        assert without["success"] is True and "properties" not in without
        assert "2 `invariant`, 1 `reachable` declaration(s) were not evaluated" in without["unchecked"]["tcOne"][0]

        # One test is enough for a `reachable`, so `tcOne` passes.
        assert everything["test_results"] == {"tcOne": True, "tcTwo": True, "tcThree": False}
        results = {
            test: {p["name"]: p["status"] for p in properties}
            for test, properties in everything["properties"].items()
        }
        assert results["tcOne"] == {"small": "held", "counted": "not_checked", "two": "not_reached"}
        assert results["tcTwo"] == {"small": "held", "counted": "held", "two": "reached"}
        assert results["tcThree"]["small"] == "violated"
        two = next(p for p in everything["properties"]["tcOne"] if p["name"] == "two")
        assert two["reached_by"] == "tcTwo"
        # `tcOne` does not check the spec that `counted` reads. `tcTwo` does.
        counted = next(p for p in everything["properties"]["tcOne"] if p["name"] == "counted")
        assert counted["checked_by"] == "tcTwo" and "tcOne" not in everything["unchecked"]
        bug = everything["bugs"]["tcThree"]
        assert bug["category"] == "invariant_violation"
        assert bug["property"]["name"] == "small"
        assert {"name": "m.n", "value": "3"} in bug["property"]["values"]
        last_check = proj / ".peasyai" / "last_check"
        assert {f.name for f in last_check.iterdir()} == {f"{t}.report.json" for t in ("tcOne", "tcTwo", "tcThree")}

        # Alone, this test gets to no such state. That is no bug, and no pass either.
        assert only_one["success"] is False and only_one["failed_tests"] == []
        assert "`reachable` declaration [reachable two:" in only_one["inconclusive_tests"]["tcOne"]

    def test_the_option_for_invariants_reaches_the_command(self, tmp_path, monkeypatch):
        from utils import checker_utils

        commands = []

        def fake_run(cmd, **kwargs):
            if "--list-tests" in cmd:
                return subprocess.CompletedProcess(cmd, 0, b"tcA\ntcB\n", b"")
            commands.append((cmd, kwargs["timeout"]))
            raise subprocess.TimeoutExpired(cmd, 1)

        monkeypatch.setattr(checker_utils.subprocess, "run", fake_run)

        def check(**options):
            commands.clear()
            result = CompilationService().run_checker(str(tmp_path), timeout=7, **options)
            # Without a report, each test is without a result.
            tests = [options["test_name"]] if "test_name" in options else ["tcA", "tcB"]
            assert list(result.inconclusive_tests) == tests
            return list(commands)

        plain = check()
        assert [cmd[cmd.index("-tc") + 1] for cmd, _ in plain] == ["tcA", "tcB"]
        assert all("--invariants" not in cmd and timeout == 7 for cmd, timeout in plain)

        # One command for all tests, in which each test has the same time as alone.
        ((cmd, timeout),) = check(invariants=True)
        assert "--invariants" in cmd and "-tc" not in cmd
        assert cmd[cmd.index("--timeout") + 1] == "7" and timeout >= 14

        ((cmd, timeout),) = check(invariants=True, test_name="tcB")
        assert "--invariants" in cmd and cmd[cmd.index("-tc") + 1] == "tcB" and timeout == 7

    def test_live_rust_p_check_of_a_broken_model_names_the_compile_error(self, tmp_path):
        rust_p = _find_rust_p_binary()
        if rust_p is None:
            pytest.skip("Compiled Rust `p` binary not present in target/{release,debug}/p")

        (tmp_path / "Broken.pproj").write_text(
            "<Project><ProjectName>Broken</ProjectName><InputFiles><PFile>./</PFile></InputFiles></Project>",
            encoding="utf-8",
        )
        (tmp_path / "Broken.p").write_text(
            "machine Main { start state S { entry { x = 1; } } }\ntest tc [main=Main]: { Main };\n",
            encoding="utf-8",
        )
        with patch.dict(os.environ, {"PATH": str(rust_p.parent), "P_CLI_PATH": str(rust_p)}, clear=True):
            res = CompilationService().run_checker(str(tmp_path), schedules=5)
        assert res.success is False
        assert res.error == "The model does not compile: undefined variable 'x'"

    def test_live_rust_p_check_failing_project_returns_the_bug(self, tmp_path):
        from ui.mcp.contracts import with_metadata
        from ui.mcp.tools.compilation import PCheckParams, register_compilation_tools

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
            var s: machine;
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

        with patch.dict(os.environ, {"PATH": str(rust_p.parent), "P_CLI_PATH": str(rust_p)}, clear=True), \
             patch("ui.mcp.tools.compilation.validate_project_path", return_value=proj):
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
            assert report_json["schema_version"] == 3
            assert report_json["ok"] is False
            assert report_json["bug"]["category"] == "unhandled_event"

            # Step 3: the response alone says what went wrong, where, and how to get there
            bug = check_resp["bugs"]["tcUnhandledCancel"]
            assert bug["category"] == "unhandled_event"
            assert bug["failing_machine"].startswith("Server")
            assert bug["event"] == "eCancel"
            assert bug["shrunk_trace_summary"]
            assert bug["replay"]


# ═══════════════════════════════════════════════════════════════════════
# 5. Report Parsing & Check Runner Regressions
# ═══════════════════════════════════════════════════════════════════════

class TestReportAndRunnerRegressions:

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

    def test_checker_utils_determinism_and_discover_tests(self, tmp_path):
        """FA6-18 & FA6-22: deterministic seed; discover_tests --json & _tcUnderscore."""
        import zlib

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
