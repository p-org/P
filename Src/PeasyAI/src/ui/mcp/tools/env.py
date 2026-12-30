"""Environment validation tool for MCP."""

from typing import Any, Dict

from pydantic import BaseModel

from core.compilation import ensure_environment


class ValidateEnvironmentParams(BaseModel):
    """Parameters for environment validation"""


def register_env_tools(mcp, with_metadata):
    """Register environment validation tools."""

    @mcp.tool(
        name="peasy-ai-validate-env",
        description="Check that the P 4.0 `p` binary can be found.",
    )
    def validate_environment(params: ValidateEnvironmentParams) -> Dict[str, Any]:
        env = ensure_environment()
        return with_metadata("peasy-ai-validate-env", {
            "success": env.is_valid,
            "issues": env.issues,
            "details": {"p_compiler_path": env.p_compiler_path, "p_version": env.p_version},
            "message": "Environment valid" if env.is_valid else "Environment issues detected",
        })

    return validate_environment
