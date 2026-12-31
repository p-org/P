"""
Compilation Service

Handles P project compilation and PChecker execution.
This service is UI-agnostic.
"""

import subprocess
import logging
import traceback
from pathlib import Path
from typing import Dict, Any, Optional, List, Tuple
from dataclasses import dataclass, field

from .base import BaseService, ServiceResult, EventCallback, ResourceLoader
from ..compilation.environment import EnvironmentDetector
from ..compilation.error_parser import PCompilerErrorParser, parse_compilation_output

logger = logging.getLogger(__name__)


@dataclass
class CompilationResult(ServiceResult):
    """Result of a compilation operation"""
    stdout: str = ""
    stderr: str = ""
    return_code: int = -1
    diagnostics: List[Dict[str, Any]] = field(default_factory=list)
    lints: List[Dict[str, Any]] = field(default_factory=list)


@dataclass
class CheckerResult(ServiceResult):
    """Result of a PChecker run"""
    test_results: Dict[str, bool] = field(default_factory=dict)
    passed_tests: List[str] = field(default_factory=list)
    failed_tests: List[str] = field(default_factory=list)
    # Tests that neither passed nor failed, with the reason: the check stopped at a limit, or every
    # run was discarded by a false `assume`.
    inconclusive_tests: Dict[str, str] = field(default_factory=dict)
    # What the check of a test says nothing about, even if it passed.
    unchecked: Dict[str, List[str]] = field(default_factory=dict)
    trace_logs: Dict[str, str] = field(default_factory=dict)
    reports: Dict[str, Any] = field(default_factory=dict)
    coverage: Dict[str, Any] = field(default_factory=dict)


@dataclass
class ParsedError:
    """A parsed compilation error"""
    file_path: str
    line_number: int
    column_number: int
    message: str
    error_type: str = "unknown"
    code: Optional[str] = None
    category: Optional[str] = None
    suggestion: Optional[str] = None


class CompilationService(BaseService):
    """
    Service for compiling P projects and running PChecker.
    
    Provides:
    - Project compilation via P 4.0 ``p compile --json``
    - Structured ``CompileReport`` v1 error parsing
    - PChecker execution via P 4.0 ``p check --json``
    - Result analysis
    """
    
    def compile(self, project_path: str) -> CompilationResult:
        """
        Compile a P project using P 4.0 ``p compile --json``.
        
        Args:
            project_path: Path to the P project directory
            
        Returns:
            CompilationResult with compilation output and structured diagnostics
        """
        self._status(f"Compiling P project at {project_path}...")
        
        try:
            # Verify project path exists
            if not Path(project_path).exists():
                return CompilationResult(
                    success=False,
                    error=f"Project path does not exist: {project_path}",
                    return_code=-1,
                )
            
            p_bin = EnvironmentDetector._find_p_compiler() or "p"
            env = EnvironmentDetector.get_environment_vars()

            # Run P 4.0 compiler with structured JSON output
            result = subprocess.run(
                [p_bin, "compile", "--json"],
                capture_output=True,
                cwd=project_path,
                env=env,
                text=True,
                timeout=300,  # 5 minute timeout
            )
            
            parsed = parse_compilation_output(result.stdout or "")
            if parsed.schema_version == 1:
                success = parsed.success and result.returncode == 0
                diagnostics = [e.to_dict() for e in parsed.errors]
                lints = [l.to_dict() for l in parsed.lints]
            else:
                success = result.returncode == 0
                diagnostics = []
                lints = []
            
            if success:
                self._status("Compilation succeeded")
            else:
                self._warning("Compilation failed")
            
            return CompilationResult(
                success=success,
                stdout=result.stdout,
                stderr=result.stderr,
                return_code=result.returncode,
                diagnostics=diagnostics,
                lints=lints,
            )
            
        except FileNotFoundError:
            return CompilationResult(
                success=False,
                error="P 4.0 compiler not found. Make sure 'p' is in your PATH or set P_CLI_PATH.",
                return_code=-1,
            )
        except subprocess.TimeoutExpired:
            return CompilationResult(
                success=False,
                error="Compilation timed out after 5 minutes",
                return_code=-1,
            )
        except Exception as e:
            err_msg = f"{type(e).__name__}: {e}"
            logger.error(f"Compilation error: {err_msg}\n{traceback.format_exc()}")
            return CompilationResult(
                success=False,
                error=err_msg,
                return_code=-1,
            )
    
    def parse_error(self, compilation_output: str) -> Optional[ParsedError]:
        """
        Parse the first error from compilation output.
        
        Args:
            compilation_output: The stdout/stderr (or JSON CompileReport v1) from compilation
            
        Returns:
            ParsedError if an error was found, None otherwise
        """
        errors = self.get_all_errors(compilation_output)
        return errors[0] if errors else None
    
    def get_all_errors(self, compilation_output: str) -> List[ParsedError]:
        """
        Parse all diagnostics from compilation output (preferring P 4.0
        ``CompileReport`` v1 JSON).
        
        Args:
            compilation_output: The stdout/stderr (or JSON CompileReport v1) from compilation
            
        Returns:
            List of ParsedError objects
        """
        # 1. Preferred: P 4.0 CompileReport v1 JSON
        json_report = PCompilerErrorParser._load_json_report(compilation_output)
        if json_report is not None:
            parsed = PCompilerErrorParser.parse_report(json_report)
            return [
                ParsedError(
                    file_path=err.file,
                    line_number=err.line,
                    column_number=err.column,
                    error_type=err.severity,
                    message=err.message,
                    code=err.code,
                    category=err.category.value,
                    suggestion=err.suggestion,
                )
                for err in parsed.errors
            ]

        # 2. Minimal text fallback for `file(line, col): error|warning: msg`
        import re

        errors: List[ParsedError] = []
        pattern = r'([^(\n]+)\((\d+),\s*(\d+)\):\s*(error|warning):\s*(.+?)(?=\n[^\s]|\Z)'
        for match in re.finditer(pattern, compilation_output, re.MULTILINE | re.DOTALL):
            errors.append(
                ParsedError(
                    file_path=match.group(1).strip(),
                    line_number=int(match.group(2)),
                    column_number=int(match.group(3)),
                    error_type=match.group(4),
                    message=match.group(5).strip(),
                )
            )
        return errors
    
    def run_checker(
        self,
        project_path: str,
        schedules: int = 100,
        timeout: Optional[int] = None,
        test_name: Optional[str] = None,
        max_steps: int = 10000,
        invariants: bool = False,
    ) -> CheckerResult:
        """
        Run PChecker on a P project.
        
        Args:
            project_path: Path to the P project
            schedules: Number of schedules to explore
            timeout: Timeout in seconds per test (None = no timeout, rely on schedule count)
            test_name: Optional specific test to run
            max_steps: Maximum steps per schedule before PChecker moves on
            invariants: Also evaluate the invariants, init conditions, axioms and `reachable`
                declarations of the model
            
        Returns:
            CheckerResult with test results
        """
        self._status(f"Running PChecker with {schedules} schedules...")
        
        try:
            # Import checker utils
            from core.compilation.checker_error_parser import (
                describe_inconclusive,
                describe_unchecked,
                is_check_report,
            )
            from utils import checker_utils
            
            results, all_reports, trace_dicts, trace_logs = checker_utils.try_pchecker_with_reports(
                project_path,
                schedules=schedules,
                timeout=timeout,
                max_steps=max_steps,
                test_name=test_name,
                invariants=invariants,
            )
            
            # Build results
            test_results = {}
            passed_tests = []
            failed_tests = []
            inconclusive_tests = {}
            
            for test, passed in results.items():
                test_results[test] = passed
                if passed:
                    passed_tests.append(test)
                    continue
                reason = describe_inconclusive(all_reports.get(test))
                if reason:
                    inconclusive_tests[test] = reason
                else:
                    failed_tests.append(test)
            
            compiled = None if results else self.compile(project_path)
            if compiled is not None and not compiled.success:
                # A model that does not compile has no tests to list either.
                messages = [d["message"] for d in compiled.diagnostics if d.get("message")]
                first = f": {messages[0]}" if messages else ""
                return CheckerResult(
                    success=False,
                    error=compiled.error or f"The model does not compile{first}",
                )

            if not results:
                # No test cases discovered – compilation succeeded but
                # the test driver is missing 'test' declarations.
                self._warning(
                    "No test cases found. Ensure the PTst file declares "
                    "tests, e.g.: test tcFoo [main=TestMachine]: "
                    "assert Safety in { ... };"
                )
                return CheckerResult(
                    success=False,
                    error="No test cases found. The test driver may be missing 'test' declarations.",
                    test_results=test_results,
                    passed_tests=passed_tests,
                    failed_tests=failed_tests,
                    trace_logs=trace_logs,
                )

            all_passed = all(results.values())
            reports = {
                t: d
                for t, d in all_reports.items()
                if is_check_report(d)
            }
            for t, d in trace_dicts.items():
                if t not in reports and is_check_report(d):
                    reports[t] = d
            coverage = {
                t: r["coverage"]
                for t, r in reports.items()
                if isinstance(r.get("coverage"), dict)
            }
            
            unchecked = {t: notes for t, r in reports.items() if (notes := describe_unchecked(r))}

            if all_passed:
                self._status(f"All {len(passed_tests)} tests passed")
            else:
                if failed_tests:
                    self._warning(f"{len(failed_tests)} test(s) failed")
                for test, reason in inconclusive_tests.items():
                    self._warning(f"{test}: {reason}")
            for test, notes in unchecked.items():
                for note in notes:
                    self._warning(f"{test}: {note}")
            
            return CheckerResult(
                success=all_passed,
                error="\n".join(f"{t}: {why}" for t, why in inconclusive_tests.items()) or None,
                inconclusive_tests=inconclusive_tests,
                unchecked=unchecked,
                test_results=test_results,
                passed_tests=passed_tests,
                failed_tests=failed_tests,
                trace_logs=trace_logs,
                reports=reports,
                coverage=coverage,
            )
            
        except Exception as e:
            err_msg = f"{type(e).__name__}: {e}"
            logger.error(f"PChecker error: {err_msg}\n{traceback.format_exc()}")
            return CheckerResult(
                success=False,
                error=err_msg,
            )
    
    def get_project_files(self, project_path: str) -> Dict[str, str]:
        """
        Get all P files in a project recursively (including nested
        subdirectories and root-level ``.p`` files).
        
        Args:
            project_path: Path to the P project
            
        Returns:
            Dictionary mapping POSIX relative file paths to contents
        """
        files: Dict[str, str] = {}
        project = Path(project_path)
        if not project.exists():
            return files

        ignored_dirs = {".git", ".peasyai", "PGenerated", "PCheckerOutput", "__pycache__"}

        for p_file in sorted(project.glob("**/*.p")):
            if not p_file.is_file():
                continue
            rel = p_file.relative_to(project)
            if any(part in ignored_dirs or part.startswith(".") for part in rel.parts[:-1]):
                continue
            rel_path = rel.as_posix()
            try:
                files[rel_path] = p_file.read_text(encoding="utf-8")
            except Exception as e:
                logger.warning(f"Could not read {rel_path}: {e}")
        
        return files
    
    def read_file(self, file_path: str) -> Optional[str]:
        """
        Read a single file's contents.
        
        Args:
            file_path: Path to the file
            
        Returns:
            File contents or None if file doesn't exist
        """
        try:
            return Path(file_path).read_text(encoding='utf-8')
        except Exception as e:
            logger.warning(f"Could not read {file_path}: {e}")
            return None
    
    def write_file(self, file_path: str, content: str) -> bool:
        """
        Write content to a file.
        
        Args:
            file_path: Path to the file
            content: Content to write
            
        Returns:
            True if successful, False otherwise
        """
        try:
            Path(file_path).parent.mkdir(parents=True, exist_ok=True)
            Path(file_path).write_text(content, encoding='utf-8')
            return True
        except Exception as e:
            logger.error(f"Could not write {file_path}: {e}")
            return False
