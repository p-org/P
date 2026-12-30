"""
PeasyAI MCP Server – CLI entry point.

This module is the console_scripts entry point installed by pip::

    peasyai-mcp          # start the MCP server (stdio transport)
"""

from __future__ import annotations

import argparse
import logging
import os
import sys
from pathlib import Path

logger = logging.getLogger(__name__)


# ---------------------------------------------------------------------------
# Helpers
# ---------------------------------------------------------------------------

def _ensure_src_on_path() -> None:
    """
    When running from a development checkout (not a pip-installed wheel),
    the ``src/`` directory might not be on ``sys.path``.  Add it so that
    bare imports like ``from core.services import …`` keep working.
    """
    # In an installed wheel the hatch build already places core/ and ui/
    # as top-level packages, so this is a no-op.
    src_dir = Path(__file__).resolve().parent.parent.parent  # …/src
    project_root = src_dir.parent                            # …/PeasyAI

    for p in (str(src_dir), str(project_root)):
        if p not in sys.path:
            sys.path.insert(0, p)


def _resolve_resources_dir() -> Path:
    """
    Return the path to the ``resources/`` directory.

    * **Development**: ``<project_root>/resources/``
    * **Installed wheel**: ``<site-packages>/peasyai_resources/``
      (force-included by pyproject.toml)
    """
    # Dev checkout — resources/ next to src/
    project_root = Path(__file__).resolve().parent.parent.parent.parent
    dev_resources = project_root / "resources"
    if dev_resources.is_dir():
        return dev_resources

    # Installed wheel — peasyai_resources/ lives next to core/ in site-packages.
    # Walk up from this file (ui/mcp/entry.py → site-packages/) and look there.
    import site
    for sp in (site.getsitepackages() if hasattr(site, "getsitepackages") else []):
        candidate = Path(sp) / "peasyai_resources"
        if candidate.is_dir():
            return candidate

    # Last resort: relative to this file's site-packages root
    site_resources = Path(__file__).resolve().parent.parent.parent.parent / "peasyai_resources"
    if site_resources.is_dir():
        return site_resources

    return dev_resources  # best effort


def _cmd_serve() -> int:
    """Start the PeasyAI MCP server."""
    _ensure_src_on_path()

    # Set PEASYAI_RESOURCES_DIR so ResourceLoader can find bundled resources
    os.environ.setdefault("PEASYAI_RESOURCES_DIR", str(_resolve_resources_dir()))

    from ui.mcp.server import mcp
    logger.info("Starting PeasyAI MCP Server …")
    mcp.run()
    return 0


# ---------------------------------------------------------------------------
# Main
# ---------------------------------------------------------------------------

def main() -> int:
    argparse.ArgumentParser(
        prog="peasyai-mcp",
        description="PeasyAI – MCP server for compiling and checking P programs",
    ).parse_args()
    logging.basicConfig(level=logging.INFO, format="[%(levelname)s] %(message)s")
    return _cmd_serve()


if __name__ == "__main__":
    raise SystemExit(main())
