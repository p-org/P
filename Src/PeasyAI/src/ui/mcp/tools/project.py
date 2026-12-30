"""MCP tools that create a P project and save files in it."""

import logging
import re
from datetime import datetime
from pathlib import Path
from typing import Any, Dict, Optional

from pydantic import BaseModel, Field

from core.security import (
    MAX_CODE_BYTES,
    PathSecurityError,
    check_input_size,
    validate_file_write_path,
)

logger = logging.getLogger(__name__)

PPROJ_TEMPLATE = """<Project>
  <ProjectName>{name}</ProjectName>
  <InputFiles>
    <PFile>./PSrc/</PFile>
    <PFile>./PSpec/</PFile>
    <PFile>./PTst/</PFile>
  </InputFiles>
  <OutputDir>./PGenerated/</OutputDir>
</Project>
"""


class CreateProjectParams(BaseModel):
    """Parameters for creating a project"""
    output_dir: str = Field(..., description="Absolute path to the directory where the project should be created")
    project_name: str = Field(default="PProject", description="Name for the P project")


class SavePFileParams(BaseModel):
    """Parameters for saving a P file"""
    file_path: str = Field(..., description="Absolute path where to save the file")
    code: str = Field(..., description="The P code to save", max_length=200_000)


def _find_project_root(file_path: str) -> Optional[str]:
    """Return the closest directory above ``file_path`` that has a ``.pproj`` file."""
    for parent in list(Path(file_path).parents)[:10]:
        if any(parent.glob("*.pproj")):
            return str(parent)
    return None


def _compile_after_save(services: Dict[str, Any], file_path: str) -> Optional[Dict[str, Any]]:
    project_path = _find_project_root(file_path)
    if project_path is None:
        return None
    result = services["compilation"].compile(project_path)
    if result.success:
        return {"success": True, "errors": []}
    name = Path(file_path).name
    return {
        "success": False,
        "error": result.error,
        "file_errors": [d for d in result.diagnostics if Path(d.get("file") or "").name == name],
        "all_errors": result.diagnostics[:10],
    }


def register_project_tools(mcp, get_services, with_metadata):
    """Register project tools."""

    @mcp.tool(
        name="peasy-ai-create-project",
        description="Create a P project skeleton: PSrc, PSpec and PTst folders and a .pproj file.",
    )
    def create_project(params: CreateProjectParams) -> Dict[str, Any]:
        logger.info(f"[TOOL] peasy-ai-create-project: {params.project_name}")

        name = params.project_name
        if not re.fullmatch(r"[A-Za-z0-9_-]+", name):
            return with_metadata("peasy-ai-create-project", {
                "success": False,
                "error": "A project name may only have letters, digits, '_' and '-'.",
            })
        folder = f"{name}_{datetime.now().strftime('%Y_%m_%d_%H_%M_%S')}"
        root = Path(params.output_dir) / folder
        try:
            for sub in ("PSrc", "PSpec", "PTst"):
                (root / sub).mkdir(parents=True, exist_ok=True)
            (root / f"{name}.pproj").write_text(PPROJ_TEMPLATE.format(name=name), encoding="utf-8")
        except OSError as e:
            return with_metadata("peasy-ai-create-project", {
                "success": False, "error": f"Could not create the project: {e}",
            })
        return with_metadata("peasy-ai-create-project", {
            "success": True,
            "project_path": str(root),
            "project_name": folder,
            "error": None,
            "message": f"Created P project at {root}",
        })

    @mcp.tool(
        name="peasy-ai-save-file",
        description="Save P code to a file and compile its project. The errors are in 'compilation_check'.",
    )
    def save_p_file(params: SavePFileParams) -> Dict[str, Any]:
        logger.info(f"[TOOL] peasy-ai-save-file: {params.file_path}")

        path = Path(params.file_path)
        try:
            project_root = _find_project_root(params.file_path)
            if project_root:
                validate_file_write_path(params.file_path, project_root)
            elif path.resolve().suffix not in {".p", ".pproj"}:
                raise ValueError(f"Only .p files can be saved; got '{path.suffix}'")
            check_input_size(params.code, "code", MAX_CODE_BYTES)
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(params.code, encoding="utf-8")
        except (PathSecurityError, ValueError, OSError) as e:
            return with_metadata("peasy-ai-save-file", {"success": False, "error": str(e)})

        return with_metadata("peasy-ai-save-file", {
            "success": True,
            "filename": path.name,
            "file_path": params.file_path,
            "error": None,
            "compilation_check": _compile_after_save(get_services(), params.file_path),
            "message": f"Saved {path.name} to disk",
        })

    return {"create_project": create_project, "save_p_file": save_p_file}
