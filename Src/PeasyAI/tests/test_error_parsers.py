"""
Tests for core/compilation/error_parser.py and checker_error_parser.py.

Covers P 4.0 CompileReport v1 and CheckReport v3 structured JSON parsing,
diagnostic-code classification, CompilationResult, PCheckerErrorParser,
MachineState, and EventInfo.
"""

import json
import sys
from pathlib import Path

import pytest

PROJECT_ROOT = Path(__file__).parent.parent
sys.path.insert(0, str(PROJECT_ROOT / "src"))

from core.compilation.error_parser import (
    PCompilerErrorParser,
    PCompilerError,
    ErrorType,
    ErrorCategory,
    CompilationResult,
    parse_compile_report,
    parse_compilation_output,
)
from core.compilation.checker_error_parser import (
    PCheckerErrorParser,
    CheckerErrorCategory,
    CheckerError,
    CheckReport,
    CoverageSummary,
    MachineState,
    EventInfo,
    parse_check_report,
)


def _compile_report(diagnostics, ok=None, lints=None):
    payload = {
        "schema_version": 1,
        "ok": (len(diagnostics) == 0) if ok is None else ok,
        "diagnostics": diagnostics,
    }
    if lints is not None:
        payload["lints"] = lints
    return json.dumps(payload)


def _check_report(bug=None, ok=None, test_case="tcDemo", coverage=None):
    payload = {
        "schema_version": 3,
        "ok": (bug is None) if ok is None else ok,
        "verdict": "pass" if bug is None else "bug",
        "test_case": test_case,
        "mode": "bugfinding",
        "schedules_explored": 10,
        "bugs_found": 0 if bug is None else 1,
        "lints": [],
        "bug": bug,
        "coverage": coverage,
        "scenarios": None,
    }
    return json.dumps(payload)


# ═══════════════════════════════════════════════════════════════════════
# PCompilerErrorParser (CompileReport v1)
# ═══════════════════════════════════════════════════════════════════════

class TestPCompilerErrorParser:

    def test_parse_parse_error(self):
        output = _compile_report([
            {
                "severity": "error",
                "code": "E0010",
                "message": "unexpected token 'var'",
                "span": {"file": "Client.p", "line": 15, "col": 8, "end_line": 15, "end_col": 11},
            }
        ])
        errors = PCompilerErrorParser.parse(output)
        assert len(errors) == 1
        e = errors[0]
        assert e.file == "Client.p"
        assert e.line == 15
        assert e.column == 8
        assert e.code == "E0010"
        assert e.error_type == ErrorType.PARSE
        assert e.category == ErrorCategory.SYNTAX_ERROR
        assert "unexpected token" in e.message

    def test_parse_undefined_event(self):
        output = _compile_report([
            {
                "severity": "error",
                "code": "E0103",
                "message": "undefined event 'eTest'",
                "span": {"file": "Server.p", "line": 42, "col": 10, "end_line": 42, "end_col": 15},
            }
        ])
        errors = PCompilerErrorParser.parse(output)
        assert len(errors) == 1
        assert errors[0].error_type == ErrorType.SEMANTIC
        assert errors[0].category == ErrorCategory.UNDEFINED_EVENT

    def test_parse_duplicate_declaration(self):
        output = _compile_report([
            {
                "severity": "error",
                "code": "E0101",
                "message": "duplicate declaration of 'tConfig'",
                "span": {"file": "Types.p", "line": 5, "col": 3, "end_line": 5, "end_col": 10},
            }
        ])
        errors = PCompilerErrorParser.parse(output)
        assert len(errors) == 1
        assert errors[0].error_type == ErrorType.SEMANTIC
        assert errors[0].category == ErrorCategory.DUPLICATE_DECLARATION

    def test_parse_multiple_errors(self):
        output = _compile_report([
            {
                "severity": "error",
                "code": "E0013",
                "message": "variable declaration must precede statements",
                "span": {"file": "Client.p", "line": 10, "col": 5},
            },
            {
                "severity": "error",
                "code": "E0104",
                "message": "undefined type 'tFoo'",
                "span": {"file": "Server.p", "line": 20, "col": 3},
            },
            {
                "severity": "error",
                "code": "E0101",
                "message": "duplicate declaration of 'tConfig'",
                "span": {"file": "Types.p", "line": 5, "col": 3},
            },
        ])
        errors = PCompilerErrorParser.parse(output)
        assert len(errors) == 3
        assert [e.category for e in errors] == [
            ErrorCategory.VAR_DECLARATION_ORDER,
            ErrorCategory.UNDEFINED_TYPE,
            ErrorCategory.DUPLICATE_DECLARATION,
        ]

    def test_deduplication(self):
        diag = {
            "severity": "error",
            "code": "E0010",
            "message": "some syntax error",
            "span": {"file": "Client.p", "line": 10, "col": 5},
        }
        output = _compile_report([diag, diag])
        errors = PCompilerErrorParser.parse(output)
        assert len(errors) == 1

    def test_no_errors(self):
        output = _compile_report([])
        errors = PCompilerErrorParser.parse(output)
        assert len(errors) == 0


class TestErrorCodeClassification:

    def test_var_declaration_order(self):
        etype, cat = PCompilerErrorParser.classify_code("E0013")
        assert etype == ErrorType.PARSE
        assert cat == ErrorCategory.VAR_DECLARATION_ORDER

    def test_undefined_event(self):
        etype, cat = PCompilerErrorParser.classify_code("E0103")
        assert etype == ErrorType.SEMANTIC
        assert cat == ErrorCategory.UNDEFINED_EVENT

    def test_undefined_type(self):
        etype, cat = PCompilerErrorParser.classify_code("E0104")
        assert etype == ErrorType.SEMANTIC
        assert cat == ErrorCategory.UNDEFINED_TYPE

    def test_duplicate_declaration(self):
        etype, cat = PCompilerErrorParser.classify_code("E0101")
        assert etype == ErrorType.SEMANTIC
        assert cat == ErrorCategory.DUPLICATE_DECLARATION

    def test_type_mismatch(self):
        etype, cat = PCompilerErrorParser.classify_code("E0201")
        assert etype == ErrorType.TYPE
        assert cat == ErrorCategory.TYPE_MISMATCH

    def test_missing_semicolon(self):
        etype, cat = PCompilerErrorParser.classify_code("E0011")
        assert etype == ErrorType.PARSE
        assert cat == ErrorCategory.MISSING_SEMICOLON

    def test_invalid_character(self):
        etype, cat = PCompilerErrorParser.classify_code("E0001")
        assert etype == ErrorType.PARSE
        assert cat == ErrorCategory.INVALID_CHARACTER

    def test_project_error(self):
        etype, cat = PCompilerErrorParser.classify_code("P0004")
        assert etype == ErrorType.SEMANTIC
        assert cat == ErrorCategory.PROJECT_ERROR

    def test_unknown_code(self):
        etype, cat = PCompilerErrorParser.classify_code(None)
        assert etype == ErrorType.UNKNOWN
        assert cat == ErrorCategory.UNKNOWN


class TestCompilationResult:

    def test_success_result(self):
        r = CompilationResult(success=True, errors=[], output="Build succeeded")
        assert r.success
        assert r.get_first_error() is None
        assert r.get_errors_by_file() == {}

    def test_failed_result(self):
        e1 = PCompilerError(
            file="a.p", line=1, column=1, error_type=ErrorType.PARSE,
            category=ErrorCategory.UNKNOWN, message="err1", raw_message="err1",
        )
        e2 = PCompilerError(
            file="a.p", line=5, column=1, error_type=ErrorType.TYPE,
            category=ErrorCategory.UNKNOWN, message="err2", raw_message="err2",
        )
        e3 = PCompilerError(
            file="b.p", line=1, column=1, error_type=ErrorType.PARSE,
            category=ErrorCategory.UNKNOWN, message="err3", raw_message="err3",
        )
        r = CompilationResult(success=False, errors=[e1, e2, e3])
        assert r.get_first_error() == e1
        by_file = r.get_errors_by_file()
        assert len(by_file["a.p"]) == 2
        assert len(by_file["b.p"]) == 1

    def test_to_dict(self):
        r = CompilationResult(success=True, errors=[], warnings=["w1"])
        d = r.to_dict()
        assert d["success"] is True
        assert d["error_count"] == 0
        assert d["warnings"] == ["w1"]


class TestParseCompilationOutput:

    def test_success_json_output(self):
        output = _compile_report([])
        r = parse_compilation_output(output)
        assert r.success
        assert r.schema_version == 1
        assert len(r.errors) == 0

    def test_failure_json_output(self):
        output = _compile_report([
            {
                "severity": "error",
                "code": "E0013",
                "message": "var declaration after statement",
                "span": {"file": "Client.p", "line": 10, "col": 5},
                "help": "Move var declarations to top of block.",
            }
        ])
        r = parse_compilation_output(output)
        assert not r.success
        assert len(r.errors) == 1
        assert r.errors[0].suggestion == "Move var declarations to top of block."

    def test_warnings_and_lints_extracted(self):
        output = _compile_report(
            [
                {
                    "severity": "warning",
                    "code": "W0101",
                    "message": "foreach order dependence",
                    "span": {"file": "Client.p", "line": 8, "col": 5},
                }
            ],
            ok=True,
            lints=[
                {
                    "severity": "warning",
                    "code": "L0101",
                    "message": "dead state 'Unused'",
                    "span": {"file": "Client.p", "line": 20, "col": 5},
                }
            ],
        )
        r = parse_compile_report(output)
        assert r.success
        assert len(r.errors) == 0
        assert len(r.warnings) == 2
        assert len(r.lints) == 1


class TestPCompilerErrorToDict:

    def test_to_dict(self):
        e = PCompilerError(
            file="test.p", line=10, column=5,
            error_type=ErrorType.PARSE, category=ErrorCategory.MISSING_SEMICOLON,
            message="expecting ';'", raw_message="raw",
            suggestion="Add semicolon", code="E0011",
        )
        d = e.to_dict()
        assert d["file"] == "test.p"
        assert d["line"] == 10
        assert d["error_type"] == "parse"
        assert d["category"] == "missing_semicolon"
        assert d["code"] == "E0011"
        assert d["suggestion"] == "Add semicolon"


# ═══════════════════════════════════════════════════════════════════════
# PCheckerErrorParser (CheckReport v3)
# ═══════════════════════════════════════════════════════════════════════

class TestPCheckerErrorParser:

    def test_parse_null_target(self):
        report = _check_report(
            bug={
                "category": "null_target",
                "message": "Machine Coordinator(1) sent eCommit to null target",
                "failing_machine": "Coordinator(1)",
                "state": "SendCommit",
                "event": "eCommit",
                "shrunk_trace_summary": [],
            }
        )
        parser = PCheckerErrorParser()
        error = parser.parse(report)
        assert error.category == CheckerErrorCategory.NULL_TARGET
        assert error.machine_type == "Coordinator"
        assert error.machine_id == "1"
        assert error.event_name == "eCommit"
        assert error.machine_state == "SendCommit"

    def test_parse_unhandled_event(self):
        report = _check_report(
            bug={
                "category": "unhandled_event",
                "message": "Server(2) received unhandled event eShutdown",
                "failing_machine": "Server(2)",
                "state": "Active",
                "event": "PImplementation.eShutdown",
                "shrunk_trace_summary": [],
            }
        )
        parser = PCheckerErrorParser()
        error = parser.parse(report)
        assert error.category == CheckerErrorCategory.UNHANDLED_EVENT
        assert error.machine_type == "Server"
        assert error.event_name == "eShutdown"

    @pytest.mark.parametrize(
        "cat_str,expected",
        [
            ("assertion_failure", CheckerErrorCategory.ASSERTION_FAILURE),
            ("deadlock", CheckerErrorCategory.DEADLOCK),
            ("liveness_violation", CheckerErrorCategory.LIVENESS_VIOLATION),
            ("queue_overflow", CheckerErrorCategory.QUEUE_OVERFLOW),
            ("invariant_violation", CheckerErrorCategory.INVARIANT_VIOLATION),
            ("init_condition_violation", CheckerErrorCategory.INIT_CONDITION_VIOLATION),
            ("axiom_violation", CheckerErrorCategory.AXIOM_VIOLATION),
        ],
    )
    def test_parse_bug_categories(self, cat_str, expected):
        report = _check_report(
            bug={
                "category": cat_str,
                "message": f"synthetic {cat_str}",
                "shrunk_trace_summary": [],
            }
        )
        error = PCheckerErrorParser().parse(report)
        assert error.category == expected
        assert error.root_cause and error.suggested_fixes

    def test_parse_unknown_or_empty(self):
        parser = PCheckerErrorParser()
        assert parser.parse("unrecognized plain output").category == CheckerErrorCategory.UNKNOWN
        assert parser.parse("").category == CheckerErrorCategory.UNKNOWN


class TestPCheckerAnalyze:

    def test_analyze_extracts_machines_and_summary(self):
        report = _check_report(
            bug={
                "category": "unhandled_event",
                "message": "Server(2) in state Listening received unhandled event eShutdown",
                "failing_machine": "Server(2)",
                "state": "Listening",
                "event": "eShutdown",
                "sender": "Client(1)",
                "shrunk_steps": 3,
                "original_steps": 20,
                "shrunk_trace_summary": [
                    {"step": 0, "kind": "create", "machine": "Client(1)", "state": "Init"},
                    {"step": 1, "kind": "send", "machine": "Client(1)", "event": "eShutdown", "target": "Server(2)"},
                    {"step": 2, "kind": "error", "machine": "Server(2)", "state": "Listening", "event": "eShutdown"},
                ],
            },
            coverage={
                "statements_pct": 80.0,
                "branches_pct": 65.0,
                "uncovered_handlers": ["Server::Listening::eShutdown"],
                "uncovered_states": [],
            },
        )
        parser = PCheckerErrorParser()
        analysis = parser.analyze(report)
        assert "Client" in analysis.machines_involved
        assert "Server" in analysis.machines_involved
        assert analysis.execution_steps == 3
        assert len(analysis.last_actions) == 3
        assert analysis.coverage is not None
        assert analysis.coverage.statements_pct == 80.0
        summary = analysis.get_summary()
        assert "PChecker Error Analysis" in summary
        assert "unhandled_event" in summary


class TestMachineStateAndEventInfo:

    def test_machine_state_from_step(self):
        ms = MachineState.from_step({"step": 0, "kind": "create", "machine": "Client(1)", "state": "Init"})
        assert ms is not None
        assert ms.machine_type == "Client"
        assert ms.machine_id == "1"
        assert ms.state == "Init"

    def test_machine_state_missing_fields(self):
        assert MachineState.from_step({"step": 0, "kind": "send"}) is None

    def test_event_info_from_send_step(self):
        ei = EventInfo.from_step(
            {"step": 1, "kind": "send", "machine": "Client(1)", "event": "eRequest", "target": "Server(2)", "payload": 42}
        )
        assert ei is not None
        assert ei.event_name == "eRequest"
        assert ei.sender == "Client(1)"
        assert ei.receiver == "Server(2)"
        assert ei.payload == "42"

    def test_event_info_from_error_step(self):
        ei = EventInfo.from_step(
            {"step": 2, "kind": "error", "machine": "Server(2)", "event": "eCancel"}
        )
        assert ei is not None
        assert ei.event_name == "eCancel"
        assert ei.receiver == "Server(2)"

    def test_event_info_no_event(self):
        assert EventInfo.from_step({"step": 0, "kind": "create", "machine": "Server(1)"}) is None


if __name__ == "__main__":
    pytest.main([__file__, "-v"])
