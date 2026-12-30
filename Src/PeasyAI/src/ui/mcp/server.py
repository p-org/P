"""
PeasyAI MCP server.

Wraps the native `p` binary (compile, check) and serves the P language guides and an index of
example programs. It never calls a language model: the client that uses it writes the P code.
"""

import logging
import sys
from pathlib import Path
from typing import Any, Dict

from fastmcp import FastMCP

SRC_ROOT = Path(__file__).parent.parent.parent
if str(SRC_ROOT) not in sys.path:
    sys.path.insert(0, str(SRC_ROOT))

from core.compilation import ensure_environment
from core.services import CompilationService, ResourceLoader
from ui.mcp.contracts import with_metadata
from ui.mcp.resources import register_resources
from ui.mcp.tools.compilation import register_compilation_tools
from ui.mcp.tools.env import register_env_tools
from ui.mcp.tools.project import register_project_tools
from ui.mcp.tools.query import register_query_tools
from ui.mcp.tools.rag_tools import register_rag_tools

mcp = FastMCP("peasy-ai")

logging.basicConfig(level=logging.INFO, format="[%(levelname)s] %(message)s")
logger = logging.getLogger(__name__)

_services: Dict[str, Any] = {}


def get_services() -> Dict[str, Any]:
    """Get or create service instances."""
    if not _services:
        env_info = ensure_environment()
        if env_info.is_valid:
            logger.info(f"P 4.0 environment: P={env_info.p_compiler_path}")
        else:
            logger.warning(f"P environment issues: {env_info.issues}")
        _services["compilation"] = CompilationService()
        _services["resources"] = ResourceLoader()
    return _services


register_env_tools(mcp, with_metadata)
register_project_tools(mcp, get_services, with_metadata)
register_compilation_tools(mcp, get_services, with_metadata)
register_query_tools(mcp, get_services, with_metadata)
register_rag_tools(mcp, with_metadata)
register_resources(mcp, get_services)


if __name__ == "__main__":
    mcp.run()
