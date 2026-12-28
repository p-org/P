"""
P 4.0 Compiler Error Parser

Parses P 4.0 ``p compile --json`` (``CompileReport`` v1) output into structured
error objects via stable diagnostic codes (zero regex scraping).
"""

import json
import logging
from dataclasses import dataclass, field
from enum import Enum
from typing import Any, Dict, List, Optional, Tuple, Union

logger = logging.getLogger(__name__)


class ErrorType(Enum):
    """Types of P compiler errors."""

    PARSE = "parse"
    TYPE = "type"
    SEMANTIC = "semantic"
    INTERNAL = "internal"
    UNKNOWN = "unknown"


class ErrorCategory(Enum):
    """Structured error categories mapped from P 4.0 diagnostic codes."""

    VAR_DECLARATION_ORDER = "var_declaration_order"
    MISSING_SEMICOLON = "missing_semicolon"
    SYNTAX_ERROR = "syntax_error"
    UNDEFINED_EVENT = "undefined_event"
    UNDEFINED_TYPE = "undefined_type"
    UNDEFINED_VARIABLE = "undefined_variable"
    MISSING_DECLARATION = "missing_declaration"
    FOREACH_ITERATOR = "foreach_iterator"
    TYPE_MISMATCH = "type_mismatch"
    DUPLICATE_DECLARATION = "duplicate_declaration"
    UNHANDLED_EVENT = "unhandled_event"
    NULL_TARGET = "null_target"
    INVALID_CHARACTER = "invalid_character"
    UNBALANCED_BRACES = "unbalanced_braces"
    PROJECT_ERROR = "project_error"
    SEMANTIC_ERROR = "semantic_error"
    UNKNOWN = "unknown"


# Exact overrides for P 4.0 diagnostic codes (crates/p-diag/src/codes.rs);
# remaining codes in each band are classified by prefix in `classify_code`.
CODE_CLASSIFICATION: Dict[str, Tuple[ErrorType, ErrorCategory]] = {
    "E0001": (ErrorType.PARSE, ErrorCategory.INVALID_CHARACTER),
    "E0011": (ErrorType.PARSE, ErrorCategory.MISSING_SEMICOLON),
    "E0012": (ErrorType.PARSE, ErrorCategory.UNBALANCED_BRACES),
    "E0013": (ErrorType.PARSE, ErrorCategory.VAR_DECLARATION_ORDER),
    "E0101": (ErrorType.SEMANTIC, ErrorCategory.DUPLICATE_DECLARATION),
    "E0102": (ErrorType.SEMANTIC, ErrorCategory.UNDEFINED_VARIABLE),
    "E0103": (ErrorType.SEMANTIC, ErrorCategory.UNDEFINED_EVENT),
    "E0104": (ErrorType.SEMANTIC, ErrorCategory.UNDEFINED_TYPE),
    "E0110": (ErrorType.SEMANTIC, ErrorCategory.SEMANTIC_ERROR),
    "E0111": (ErrorType.SEMANTIC, ErrorCategory.DUPLICATE_DECLARATION),
    "E0201": (ErrorType.TYPE, ErrorCategory.TYPE_MISMATCH),
    "E0202": (ErrorType.TYPE, ErrorCategory.TYPE_MISMATCH),
    "E0203": (ErrorType.TYPE, ErrorCategory.TYPE_MISMATCH),
    "E0210": (ErrorType.TYPE, ErrorCategory.FOREACH_ITERATOR),
    "E0220": (ErrorType.TYPE, ErrorCategory.NULL_TARGET),
    "E0301": (ErrorType.SEMANTIC, ErrorCategory.UNHANDLED_EVENT),
    "E0304": (ErrorType.SEMANTIC, ErrorCategory.DUPLICATE_DECLARATION),
    "E0402": (ErrorType.SEMANTIC, ErrorCategory.DUPLICATE_DECLARATION),
    "E0405": (ErrorType.SEMANTIC, ErrorCategory.MISSING_DECLARATION),
}


@dataclass
class PCompilerError:
    """Structured representation of a P 4.0 compiler diagnostic."""

    file: str
    line: int
    column: int
    error_type: ErrorType
    category: ErrorCategory
    message: str
    raw_message: str
    suggestion: Optional[str] = None
    context_lines: List[str] = field(default_factory=list)
    code: Optional[str] = None
    severity: str = "error"
    end_line: Optional[int] = None
    end_column: Optional[int] = None

    def to_dict(self) -> Dict[str, Any]:
        return {
            "file": self.file,
            "line": self.line,
            "column": self.column,
            "error_type": self.error_type.value,
            "category": self.category.value,
            "code": self.code,
            "severity": self.severity,
            "message": self.message,
            "suggestion": self.suggestion,
        }


@dataclass
class CompilationResult:
    """Result of a P 4.0 compilation attempt."""

    success: bool
    errors: List[PCompilerError] = field(default_factory=list)
    warnings: List[str] = field(default_factory=list)
    output: str = ""
    lints: List[PCompilerError] = field(default_factory=list)
    schema_version: Optional[int] = None

    def get_first_error(self) -> Optional[PCompilerError]:
        return self.errors[0] if self.errors else None

    def get_errors_by_file(self) -> Dict[str, List[PCompilerError]]:
        by_file: Dict[str, List[PCompilerError]] = {}
        for error in self.errors:
            by_file.setdefault(error.file, []).append(error)
        return by_file

    def to_dict(self) -> Dict[str, Any]:
        return {
            "success": self.success,
            "error_count": len(self.errors),
            "errors": [e.to_dict() for e in self.errors],
            "warnings": self.warnings,
            "lints": [l.to_dict() for l in self.lints],
        }


class PCompilerErrorParser:
    """Parses P 4.0 ``CompileReport`` v1 JSON diagnostics into structured errors."""

    SUGGESTIONS: Dict[ErrorCategory, str] = {
        ErrorCategory.VAR_DECLARATION_ORDER: "Move variable declarations to the start of the function/block, before any statements.",
        ErrorCategory.FOREACH_ITERATOR: "Declare the foreach iterator variable before the loop: 'var iterName: Type;'",
        ErrorCategory.TYPE_MISMATCH: "Check that the types match. You may need to cast or convert the value.",
        ErrorCategory.UNDEFINED_EVENT: "Ensure the event is declared in the types/events file with 'event eEventName: PayloadType;'",
        ErrorCategory.UNDEFINED_TYPE: "Ensure the type is declared with 'type TypeName = ...;'",
        ErrorCategory.UNDEFINED_VARIABLE: "Declare the variable before using it with 'var varName: Type;'",
        ErrorCategory.MISSING_DECLARATION: "Ensure the referenced function, state, machine, interface, or module is declared.",
        ErrorCategory.DUPLICATE_DECLARATION: "Remove the duplicate declaration or rename one of them.",
        ErrorCategory.UNHANDLED_EVENT: "Add a handler for the event with 'on eEvent do Handler;' or 'ignore eEvent;'",
        ErrorCategory.NULL_TARGET: "Ensure the target machine is initialized before sending.",
        ErrorCategory.INVALID_CHARACTER: "Remove invalid characters (like markdown code fences ```) from the file.",
        ErrorCategory.MISSING_SEMICOLON: "Add a semicolon at the end of the statement.",
        ErrorCategory.UNBALANCED_BRACES: "Check for missing or extra braces. Each '{' needs a matching '}'.",
        ErrorCategory.SYNTAX_ERROR: "Check the P syntax near the reported line and column.",
        ErrorCategory.PROJECT_ERROR: "Check the .pproj manifest paths and ensure no legacy C#/Java foreign files are included.",
    }

    @classmethod
    def classify_code(cls, code: Optional[str]) -> Tuple[ErrorType, ErrorCategory]:
        """Map a P 4.0 diagnostic code to ``(ErrorType, ErrorCategory)``."""
        if not code:
            return ErrorType.UNKNOWN, ErrorCategory.UNKNOWN
        norm = code.strip().upper()
        if norm in CODE_CLASSIFICATION:
            return CODE_CLASSIFICATION[norm]
        if norm.startswith("E00"):
            return ErrorType.PARSE, ErrorCategory.SYNTAX_ERROR
        if norm.startswith("P0"):
            return ErrorType.SEMANTIC, ErrorCategory.PROJECT_ERROR
        if norm.startswith("E01"):
            return ErrorType.SEMANTIC, ErrorCategory.MISSING_DECLARATION
        if norm.startswith("E02"):
            return ErrorType.TYPE, ErrorCategory.SEMANTIC_ERROR
        if norm.startswith(("E03", "E04")):
            return ErrorType.SEMANTIC, ErrorCategory.SEMANTIC_ERROR
        if norm.startswith("E05"):
            return ErrorType.INTERNAL, ErrorCategory.UNKNOWN
        return ErrorType.UNKNOWN, ErrorCategory.UNKNOWN

    @classmethod
    def _categorize_error(cls, message: str, code: Optional[str] = None) -> ErrorCategory:
        """Categorize an error using its P 4.0 diagnostic code."""
        return cls.classify_code(code)[1] if code else ErrorCategory.UNKNOWN

    @classmethod
    def _diagnostic_from_dict(cls, diag: Dict[str, Any]) -> PCompilerError:
        code = diag.get("code")
        severity = str(diag.get("severity", "error")).lower()
        message = str(diag.get("message", "")).strip()
        span = diag.get("span")
        if not isinstance(span, dict):
            labels = [lbl for lbl in (diag.get("labels") or []) if isinstance(lbl, dict)]
            span = next((l for l in labels if l.get("style") == "primary"), labels[0] if labels else {})

        file_name = str(span.get("file", ""))
        line, column = int(span.get("line", 0) or 0), int(span.get("col", 0) or 0)
        end_line, end_column = span.get("end_line"), span.get("end_col")
        error_type, category = cls.classify_code(code)
        raw = f"[{code}] {file_name}:{line}:{column}: {message}" if code else message

        return PCompilerError(
            file=file_name,
            line=line,
            column=column,
            error_type=error_type,
            category=category,
            message=message,
            raw_message=raw,
            suggestion=diag.get("help") or cls.SUGGESTIONS.get(category),
            code=code,
            severity=severity,
            end_line=int(end_line) if end_line is not None else None,
            end_column=int(end_column) if end_column is not None else None,
        )

    @classmethod
    def _load_json_report(cls, payload: Union[str, Dict[str, Any]]) -> Optional[Dict[str, Any]]:
        if isinstance(payload, dict):
            data = payload
        elif isinstance(payload, str) and payload.strip().startswith("{"):
            try:
                data = json.loads(payload)
            except json.JSONDecodeError:
                return None
        else:
            return None
        if isinstance(data, dict) and data.get("schema_version") == 1 and "diagnostics" in data:
            return data
        return None

    @classmethod
    def parse_report(cls, report: Union[str, Dict[str, Any]]) -> CompilationResult:
        """Parse a P 4.0 ``CompileReport`` v1 JSON string or dict into ``CompilationResult``."""
        raw_output = report if isinstance(report, str) else json.dumps(report)
        data = cls._load_json_report(report)
        if data is None:
            raise ValueError("Input is not a valid P 4.0 CompileReport v1 JSON document")

        errors: List[PCompilerError] = []
        warnings: List[str] = []
        seen = set()
        for diag in data.get("diagnostics") or []:
            if not isinstance(diag, dict):
                continue
            item = cls._diagnostic_from_dict(diag)
            if item.severity == "error":
                key = (item.file, item.line, item.column, item.code, item.message)
                if key not in seen:
                    seen.add(key)
                    errors.append(item)
            else:
                warnings.append(item.raw_message)

        lints: List[PCompilerError] = []
        for lint in data.get("lints") or []:
            if not isinstance(lint, dict):
                continue
            item = cls._diagnostic_from_dict(lint)
            lints.append(item)
            if item.severity != "error":
                warnings.append(item.raw_message)

        return CompilationResult(
            success=bool(data.get("ok", False)) and len(errors) == 0,
            errors=errors,
            warnings=warnings,
            output=raw_output,
            lints=lints,
            schema_version=int(data["schema_version"]),
        )

    @classmethod
    def parse(cls, compiler_output: Union[str, Dict[str, Any]]) -> List[PCompilerError]:
        """Parse P 4.0 ``CompileReport`` v1 output into structured compiler errors."""
        data = cls._load_json_report(compiler_output)
        return cls.parse_report(data).errors if data is not None else []


def parse_compile_report(report: Union[str, Dict[str, Any]]) -> CompilationResult:
    """Parse a P 4.0 ``CompileReport`` v1 JSON string or dict into ``CompilationResult``."""
    return PCompilerErrorParser.parse_report(report)


def parse_compilation_output(output: Union[str, Dict[str, Any]]) -> CompilationResult:
    """Parse compilation output (preferring P 4.0 ``CompileReport`` v1 JSON)."""
    data = PCompilerErrorParser._load_json_report(output)
    if data is not None:
        return PCompilerErrorParser.parse_report(data)
    raw = output if isinstance(output, str) else ""
    success = "Compilation succeeded" in raw or "Build succeeded" in raw
    warnings = [l.strip() for l in raw.splitlines() if "warning" in l.lower() and "error" not in l.lower()]
    return CompilationResult(success=success, errors=[], warnings=warnings, output=raw)
