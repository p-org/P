"""Compilation-related MCP tools."""

from typing import Any, Dict, List, Optional
from pydantic import BaseModel, Field
import logging

from core.compilation.checker_error_parser import describe_missing_violation
from core.security import validate_project_path, PathSecurityError, sanitize_error

logger = logging.getLogger(__name__)

try:
    from core.compilation import parse_compilation_output
    HAS_NEW_COMPILATION = True
except ImportError:
    HAS_NEW_COMPILATION = False


class PCompileParams(BaseModel):
    """Parameters for compilation"""
    path: str = Field(
        ...,
        description="Absolute path to the P project directory (must contain a p.toml or .pproj file)"
    )


class PCheckParams(BaseModel):
    """Parameters for PChecker"""
    path: str = Field(..., description="Absolute path to the P project directory")
    schedules: int = Field(default=100, description="Number of schedules to explore")
    timeout: int = Field(default=60, description="Timeout in seconds")
    max_steps: int = Field(default=10000, description="Maximum steps per schedule before moving on")
    test_name: Optional[str] = Field(
        default=None,
        description="Optional specific test case name to check (runs all discovered tests if omitted)"
    )
    invariants: bool = Field(
        default=False,
        description="Also evaluate each `invariant` in every state in which no handler is running, each `init-condition` and `axiom` when the setup of a test ends, and look for a state that satisfies each `reachable`. The result for each one is in 'properties'."
    )


def _describe_failures(result) -> Dict[str, Any]:
    """Say, for each failed test, what went wrong and how to get there."""
    failures: Dict[str, Any] = {}
    for test in result.failed_tests:
        report = result.reports.get(test)
        if report is None:
            failures[test] = {"output": result.trace_logs.get(test, "")[-4000:]}
        elif report.get("bug"):
            failures[test] = {**report["bug"], "replay": report.get("replay")}
        elif describe_missing_violation(report):
            failures[test] = {
                "message": describe_missing_violation(report),
                "expected_violation": report.get("expected_violation"),
            }
        else:
            failures[test] = {"lints": report.get("lints", [])}
    return failures


def _results_of_properties(result) -> Dict[str, List[Dict[str, Any]]]:
    """The result for each invariant, init-condition, axiom and reachable, in each test."""
    return {
        test: [{k: v for k, v in p.items() if k != "span"} for p in report.get("properties") or []]
        for test, report in result.reports.items()
    }


def register_compilation_tools(mcp, get_services, with_metadata):
    """Register compilation tools."""

    @mcp.tool(
        name="peasy-ai-compile",
        description="Compile a P project and return compilation results. The project directory must contain a p.toml or .pproj file. On failure, the response includes ALL parsed errors with file, line, and message details."
    )
    def p_compile(params: PCompileParams) -> Dict[str, Any]:
        logger.info(f"[TOOL] peasy-ai-compile: {params.path}")

        try:
            validated = validate_project_path(params.path)
        except PathSecurityError as e:
            return with_metadata("peasy-ai-compile", {
                "success": False, "error": str(e), "return_code": -1,
            })

        services = get_services()
        result = services["compilation"].compile(str(validated))

        response = {
            "success": result.success,
            "stdout": result.stdout,
            "stderr": result.stderr,
            "return_code": result.return_code,
            "error": result.error
        }

        if not result.success and HAS_NEW_COMPILATION:
            try:
                parsed = parse_compilation_output(result.stdout or result.stderr or "")
                if parsed.errors:
                    response["parsed_errors"] = [
                        {
                            "file": e.file,
                            "line": e.line,
                            "column": e.column,
                            "code": e.code,
                            "category": e.category.value,
                            "message": e.message,
                            "suggestion": e.suggestion,
                        }
                        for e in parsed.errors
                    ]
                    response["error_summary"] = f"Found {len(parsed.errors)} error(s)"
                    first_error = parsed.errors[0]
                    response["first_error"] = {
                        "file": first_error.file,
                        "line": first_error.line,
                        "code": first_error.code,
                        "message": first_error.message,
                        "suggestion": first_error.suggestion,
                    }
                if parsed.lints:
                    response["lints"] = [l.to_dict() for l in parsed.lints]
            except Exception as e:
                logger.debug(f"Error parsing compilation output: {e}")

        return with_metadata("peasy-ai-compile", response)

    @mcp.tool(
        name="peasy-ai-check",
        description="Run PChecker on a compiled P project to verify correctness via model checking. The project must compile successfully first (use peasy-ai-compile). Explores random schedules to find concurrency bugs like deadlocks, assertion failures, and unhandled events. For each failed test, 'bugs' has the message, the place in the code, the steps that lead to the bug and a replay string. For each test, also a passed one, 'unchecked' names what the check says nothing about. Set 'invariants' for a model with `invariant`, `init-condition`, `axiom` or `reachable` declarations; without it they are ignored, except for a `reachable` inside a test. A test with `expect violation X;` passes if X fails. If a spec with a `hot` state gets into one in no test, the result is 'not_reached': nothing was ever pending, so the check says nothing about that spec."
    )
    def p_check(params: PCheckParams) -> Dict[str, Any]:
        logger.info(f"[TOOL] peasy-ai-check: {params.path}")

        try:
            validated = validate_project_path(params.path)
        except PathSecurityError as e:
            return with_metadata("peasy-ai-check", {
                "success": False, "error": str(e),
            })

        services = get_services()
        result = services["compilation"].run_checker(
            project_path=str(validated),
            schedules=params.schedules,
            timeout=params.timeout,
            test_name=params.test_name,
            max_steps=params.max_steps,
            invariants=params.invariants,
        )

        payload = {
            "success": result.success,
            "test_results": result.test_results,
            "passed_tests": result.passed_tests,
            "failed_tests": result.failed_tests,
            "bugs": _describe_failures(result),
            "inconclusive_tests": getattr(result, "inconclusive_tests", {}),
            "unchecked": getattr(result, "unchecked", {}),
            "error": result.error
        }
        coverage = getattr(result, "coverage", None)
        if coverage:
            payload["coverage"] = coverage
        # A test can also have a `reachable` of its own, which needs no option.
        properties = _results_of_properties(result)
        if params.invariants or any(properties.values()):
            payload["properties"] = properties
        return with_metadata("peasy-ai-check", payload)

    return {"p_compile": p_compile, "p_check": p_check}
