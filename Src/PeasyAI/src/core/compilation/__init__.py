"""
P Compilation Module

Finds the `p` binary and parses its compile and check reports.
"""

from .error_parser import (
    PCompilerError,
    PCompilerErrorParser,
    ErrorType,
    ErrorCategory,
    CompilationResult,
    parse_compile_report,
    parse_compilation_output,
)

from .environment import (
    EnvironmentInfo,
    EnvironmentDetector,
    ensure_environment,
    get_compile_command,
    get_check_command,
)

from .checker_error_parser import (
    CheckerErrorCategory,
    CheckerError,
    CheckReport,
    CoverageSummary,
    TraceAnalysis,
    PCheckerErrorParser,
    MachineState,
    EventInfo,
    SenderInfo,
    CascadingImpact,
    check_reports,
    parse_check_report,
)

__all__ = [
    # Error parsing
    "PCompilerError",
    "PCompilerErrorParser",
    "ErrorType",
    "ErrorCategory",
    "CompilationResult",
    "parse_compile_report",
    "parse_compilation_output",
    # Environment
    "EnvironmentInfo",
    "EnvironmentDetector",
    "ensure_environment",
    "get_compile_command",
    "get_check_command",
    # Checker error handling
    "CheckerErrorCategory",
    "CheckerError",
    "CheckReport",
    "CoverageSummary",
    "TraceAnalysis",
    "PCheckerErrorParser",
    "MachineState",
    "EventInfo",
    "SenderInfo",
    "CascadingImpact",
    "check_reports",
    "parse_check_report",
]
