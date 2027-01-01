"""
Base classes for services.

Provides common functionality for all services including
resource loading and event callbacks.
"""

import os
import logging
from pathlib import Path
from typing import Optional, Dict, Any, Callable
from dataclasses import dataclass

logger = logging.getLogger(__name__)


@dataclass
class ServiceResult:
    """Base class for service operation results"""
    success: bool
    error: Optional[str] = None
    
    def to_dict(self) -> Dict[str, Any]:
        """Convert to dictionary"""
        return {
            "success": self.success,
            "error": self.error,
        }


class EventCallback:
    """
    Callback interface for service events.
    
    Any user interface can implement it.
    """
    
    def __init__(
        self,
        on_status: Optional[Callable[[str], None]] = None,
        on_progress: Optional[Callable[[str, int, int], None]] = None,
        on_error: Optional[Callable[[str], None]] = None,
        on_warning: Optional[Callable[[str], None]] = None,
    ):
        self._on_status = on_status or (lambda msg: logger.info(msg))
        self._on_progress = on_progress or (lambda step, current, total: logger.info(f"[{current}/{total}] {step}"))
        self._on_error = on_error or (lambda msg: logger.error(msg))
        self._on_warning = on_warning or (lambda msg: logger.warning(msg))
    
    def status(self, message: str):
        """Report a status update"""
        self._on_status(message)
    
    def progress(self, step: str, current: int, total: int):
        """Report progress on a multi-step operation"""
        self._on_progress(step, current, total)
    
    def error(self, message: str):
        """Report an error"""
        self._on_error(message)
    
    def warning(self, message: str):
        """Report a warning"""
        self._on_warning(message)


# The guides that describe the whole language, in the order in which to read them.
SYNTAX_GUIDES = (
    "p_basics",
    "p_types_guide",
    "p_enums_guide",
    "p_events_guide",
    "p_machines_guide",
    "p_statements_guide",
    "p_spec_monitors_guide",
    "p_module_system_guide",
    "p_test_cases_guide",
    "p_program_structure_guide",
)

# The folder of `rag_examples` that shows a complete project.
COMPLETE_EXAMPLE = "TwoPhaseCommit"


class ResourceLoader:
    """
    Loads resources from the resources directory.
    
    Provides access to:
    - Context files (P language guides)
    """
    
    def __init__(self, resources_path: Optional[Path] = None):
        if resources_path is None:
            # 1. Check PEASYAI_RESOURCES_DIR env var (set by pip-installed entry point)
            env_resources = os.environ.get("PEASYAI_RESOURCES_DIR")
            if env_resources and Path(env_resources).is_dir():
                resources_path = Path(env_resources)
            else:
                # 2. Fall back to resources/ relative to project root (dev checkout)
                project_root = Path(__file__).parent.parent.parent.parent
                resources_path = project_root / "resources"

            # 3. If still missing, try peasyai_resources/ in site-packages
            if not resources_path.is_dir():
                import site
                for sp in (site.getsitepackages() if hasattr(site, "getsitepackages") else []):
                    candidate = Path(sp) / "peasyai_resources"
                    if candidate.is_dir():
                        resources_path = candidate
                        break
        
        self.resources_path = resources_path
        self._cache: Dict[str, str] = {}
    
    def load(self, relative_path: str, use_cache: bool = True) -> str:
        """
        Load a resource file.
        
        Args:
            relative_path: Path relative to resources directory
            use_cache: Whether to use cached content
            
        Returns:
            File content as string
        """
        if use_cache and relative_path in self._cache:
            return self._cache[relative_path]
        
        full_path = self.resources_path / relative_path
        
        if not full_path.exists():
            raise FileNotFoundError(f"Resource not found: {relative_path}")
        
        content = full_path.read_text(encoding="utf-8")
        
        if use_cache:
            self._cache[relative_path] = content
        
        return content
    
    def load_guide(self, name: str) -> str:
        """Load a P guide: "syntax", "example", or a file name below context_files/."""
        if name == "syntax":
            return "\n\n".join(self.load_guide(f"modular/{n}.txt").strip() for n in SYNTAX_GUIDES)
        if name == "example":
            return self._load_example()
        return self.load(f"context_files/{name}")

    def _load_example(self) -> str:
        """A complete project, as one text."""
        root = self.resources_path / "rag_examples" / COMPLETE_EXAMPLE
        parts = [f"# A complete P project: {COMPLETE_EXAMPLE}"]
        for path in [root / "p.toml", *sorted(root.rglob("*.p"))]:
            language = "p" if path.suffix == ".p" else "toml"
            text = path.read_text(encoding="utf-8").strip()
            parts.append(f"{path.relative_to(root).as_posix()}:\n\n```{language}\n{text}\n```")
        return "\n\n".join(parts)
    
    def clear_cache(self):
        """Clear the resource cache"""
        self._cache.clear()


class BaseService:
    """
    Base class for all services.
    
    Provides:
    - Resource loading
    - Event callbacks
    """
    
    def __init__(
        self,
        resource_loader: Optional[ResourceLoader] = None,
        callbacks: Optional[EventCallback] = None,
    ):
        self._resource_loader = resource_loader or ResourceLoader()
        self._callbacks = callbacks or EventCallback()
    
    @property
    def resources(self) -> ResourceLoader:
        """Get the resource loader"""
        return self._resource_loader
    
    @property
    def callbacks(self) -> EventCallback:
        """Get the event callbacks"""
        return self._callbacks
    
    def _status(self, message: str):
        """Emit a status message"""
        self._callbacks.status(message)
    
    def _progress(self, step: str, current: int, total: int):
        """Emit a progress update"""
        self._callbacks.progress(step, current, total)
    
    def _error(self, message: str):
        """Emit an error message"""
        self._callbacks.error(message)
    
    def _warning(self, message: str):
        """Emit a warning message"""
        self._callbacks.warning(message)
