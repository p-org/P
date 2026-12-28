"""Compilation utilities for P 4.0 projects.

Invokes the Rust ``p compile --json`` CLI and parses versioned ``CompileReport``
v1 JSON output. For full compilation services including error fixing, use
:class:`core.services.compilation.CompilationService`.
"""

import logging
import os
import shutil
import subprocess
from datetime import datetime
from pathlib import Path
from typing import Optional

from core.compilation.environment import EnvironmentDetector
from core.compilation.error_parser import CompilationResult, parse_compilation_output
from utils import file_utils

logger = logging.getLogger(__name__)
logging.basicConfig(level=logging.INFO, format="%(levelname)s: %(message)s")


def _build_compile_command(ppath: str, json_output: bool = True):
    """Build the P 4.0 ``p compile`` command and working directory."""
    p = Path(ppath)
    p_bin = EnvironmentDetector._find_p_compiler() or "p"

    flags = []
    if json_output:
        flags.append("--json")

    cwd: Optional[str] = None
    if p.is_file():
        if p.suffix == ".pproj":
            flags.extend(["--pproj", str(p), "-o", str(p.parent)])
        else:
            flags.extend(["-pf", str(p), "-o", str(p.parent)])
    else:
        cwd = str(ppath)

    return [p_bin, "compile", *flags], cwd


def try_compile_json(ppath: str, captured_streams_output_dir: Optional[str] = None) -> CompilationResult:
    """Compile a P project with ``p compile --json`` and return a structured ``CompilationResult``."""
    p = Path(ppath)
    if p.is_dir():
        pgen_dir = p.resolve() / "PGenerated"
        if pgen_dir.is_dir():
            shutil.rmtree(str(pgen_dir))

    cmd, cwd = _build_compile_command(str(ppath), json_output=True)
    env = EnvironmentDetector.get_environment_vars()
    result = subprocess.run(cmd, capture_output=True, cwd=cwd, env=env)

    if captured_streams_output_dir:
        out_dir = f"{captured_streams_output_dir}/compile"
        os.makedirs(out_dir, exist_ok=True)
        file_utils.write_output_streams(result, out_dir)

    stdout_text = (
        result.stdout.decode("utf-8", errors="replace")
        if isinstance(result.stdout, (bytes, bytearray))
        else (result.stdout or "")
    )
    stderr_text = (
        result.stderr.decode("utf-8", errors="replace")
        if isinstance(result.stderr, (bytes, bytearray))
        else (result.stderr or "")
    )

    parsed = parse_compilation_output(stdout_text or stderr_text)
    if parsed.schema_version == 1:
        parsed.success = parsed.success and result.returncode == 0
        return parsed

    return CompilationResult(
        success=result.returncode == 0,
        errors=parsed.errors,
        warnings=parsed.warnings,
        output=stdout_text or stderr_text,
    )


def try_compile(ppath, captured_streams_output_dir):
    """Attempt to compile a P project using ``p compile --json``.

    Args:
        ppath: Path to the P project directory, .pproj file, or .p file.
        captured_streams_output_dir: Directory to save stdout/stderr output.

    Returns:
        True if compilation succeeded, False otherwise.
    """
    return try_compile_json(ppath, captured_streams_output_dir).success


def try_compile_project_state(project_state, captured_streams_output_dir=None):
    """Write project state to a temp directory and attempt compilation.

    Args:
        project_state: Dict mapping relative file paths to file contents.
        captured_streams_output_dir: Optional directory to save stdout/stderr.

    Returns:
        Tuple of (success: bool, project_dir: str, stdout: str).
    """
    timestamp = datetime.now().strftime("%Y-%m-%d-%H-%M-%S")
    tmp_project_dir = f"/tmp/compile-utils/{timestamp}"
    file_utils.write_project_state(project_state, tmp_project_dir)
    out_dir = captured_streams_output_dir or f"{tmp_project_dir}/std_streams"
    passed = try_compile(tmp_project_dir, out_dir)
    stdout = file_utils.read_file(f"{out_dir}/compile/stdout.txt")
    return passed, tmp_project_dir, stdout
