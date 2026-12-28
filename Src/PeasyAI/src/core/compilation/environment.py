"""
Environment Detection for the P 4.0 Rust Compiler

Auto-detects the location of the Rust ``p`` CLI binary with zero .NET SDK
dependency.
"""

import logging
import os
import shutil
import subprocess
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Dict, List, Optional

logger = logging.getLogger(__name__)

# Repository root relative to Src/PeasyAI/src/core/compilation/environment.py
_P_REPO_ROOT = Path(__file__).resolve().parents[5]


@dataclass
class EnvironmentInfo:
    """Information about the P development environment."""

    p_compiler_path: Optional[str] = None
    dotnet_path: Optional[str] = None
    dotnet_version: Optional[str] = None
    p_version: Optional[str] = None
    is_valid: bool = False
    issues: list = None

    def __post_init__(self):
        if self.issues is None:
            self.issues = []

    def to_dict(self) -> Dict[str, Any]:
        return {
            "p_compiler_path": self.p_compiler_path,
            "dotnet_path": self.dotnet_path,
            "dotnet_version": self.dotnet_version,
            "p_version": self.p_version,
            "is_valid": self.is_valid,
            "issues": self.issues,
        }


class EnvironmentDetector:
    """Detects and validates the P 4.0 Rust development environment."""

    # Common non-.NET paths to search for the P 4.0 Rust compiler
    P_SEARCH_PATHS: List[Path] = [
        Path.home() / ".cargo" / "bin" / "p",
        Path("/usr/local/bin/p"),
        Path("/opt/homebrew/bin/p"),
        _P_REPO_ROOT / "target" / "release" / "p",
        _P_REPO_ROOT / "target" / "debug" / "p",
    ]

    @classmethod
    def detect(cls) -> EnvironmentInfo:
        """Detect the P 4.0 development environment (zero .NET dependency)."""
        info = EnvironmentInfo()

        # Find P compiler (Rust p CLI)
        info.p_compiler_path = cls._find_p_compiler()
        if not info.p_compiler_path:
            info.issues.append(
                "P 4.0 compiler not found. Install the Rust 'p' CLI "
                "(e.g., cargo install --path crates/p-cli) or set P_CLI_PATH."
            )

        # .NET SDK is permanently retired in P 4.0
        info.dotnet_path = None
        info.dotnet_version = None

        # Get P version if available
        if info.p_compiler_path:
            info.p_version = cls._get_p_version(info.p_compiler_path)

        # Valid iff the P 4.0 compiler is available (no .NET required)
        info.is_valid = info.p_compiler_path is not None

        return info

    @classmethod
    def _find_p_compiler(cls) -> Optional[str]:
        """Find the P 4.0 compiler binary.

        Resolution order:
        1. ``P_CLI_PATH`` environment variable (explicit override)
        2. ``p`` on ``PATH`` via ``shutil.which("p")``
        3. Common Rust install and build locations in ``P_SEARCH_PATHS``
        """
        # 1. Explicit override via P_CLI_PATH
        env_p = os.environ.get("P_CLI_PATH")
        if env_p:
            env_path = Path(env_p)
            if env_path.is_file():
                return str(env_path)

        # 2. PATH lookup
        p_path = shutil.which("p")
        if p_path:
            return p_path

        # 3. Common Rust install / workspace build paths
        for path in cls.P_SEARCH_PATHS:
            if path.is_file():
                return str(path)

        return None

    @classmethod
    def _get_p_version(cls, p_path: str) -> Optional[str]:
        """Get the P compiler version."""
        try:
            result = subprocess.run(
                [p_path, "--version"],
                capture_output=True,
                text=True,
                timeout=5,
            )
            if result.returncode == 0:
                version = result.stdout.strip()
                if version:
                    return version
            return "installed"
        except (subprocess.SubprocessError, FileNotFoundError, OSError):
            return "installed"

    @classmethod
    def get_environment_vars(cls) -> Dict[str, str]:
        """Get environment variables needed for P compilation."""
        p_path = cls._find_p_compiler()
        env = os.environ.copy()

        if p_path:
            p_dir = str(Path(p_path).parent)
            current_path = env.get("PATH", "")
            env["PATH"] = f"{p_dir}:{current_path}" if current_path else p_dir

        return env

    @classmethod
    def setup_environment(cls) -> bool:
        """
        Set up the environment for P compilation.
        Returns True if successful.
        """
        info = cls.detect()

        if not info.is_valid:
            logger.error(f"Invalid P environment: {info.issues}")
            return False

        if info.p_compiler_path:
            p_dir = str(Path(info.p_compiler_path).parent)
            current_path = os.environ.get("PATH", "")
            if p_dir not in current_path.split(os.pathsep):
                os.environ["PATH"] = f"{p_dir}:{current_path}" if current_path else p_dir

        logger.info(f"P 4.0 environment configured: P={info.p_compiler_path}")
        return True


def ensure_environment() -> EnvironmentInfo:
    """
    Ensure the P development environment is properly set up.
    Returns environment info with any issues.
    """
    info = EnvironmentDetector.detect()

    if info.is_valid:
        EnvironmentDetector.setup_environment()

    return info


def get_compile_command(project_path: str, json_output: bool = True) -> tuple:
    """
    Get the command and environment for compiling a P project.
    Returns (command_list, environment_dict).
    """
    info = EnvironmentDetector.detect()
    env = EnvironmentDetector.get_environment_vars()

    p_bin = info.p_compiler_path or "p"
    cmd = [p_bin, "compile"]
    if json_output:
        cmd.append("--json")

    return cmd, env


def get_check_command(
    project_path: str,
    test_case: str = None,
    schedules: int = 100,
    json_output: bool = True,
) -> tuple:
    """
    Get the command and environment for running PChecker.
    Returns (command_list, environment_dict).
    """
    info = EnvironmentDetector.detect()
    env = EnvironmentDetector.get_environment_vars()

    p_bin = info.p_compiler_path or "p"
    cmd = [p_bin, "check"]
    if json_output:
        cmd.append("--json")

    cmd.extend(["-s", str(schedules)])

    if test_case:
        cmd.extend(["-tc", test_case])

    return cmd, env
