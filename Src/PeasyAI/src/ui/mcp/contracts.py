"""Shared response contract helpers for MCP tools."""

from typing import Dict, Any
import uuid
from datetime import datetime, timezone


def tool_metadata(tool_name: str) -> Dict[str, Any]:
    return {
        "tool": tool_name,
        "operation_id": str(uuid.uuid4()),
        "timestamp": datetime.now(timezone.utc).isoformat().replace("+00:00", "Z"),
    }


def with_metadata(tool_name: str, payload: Dict[str, Any]) -> Dict[str, Any]:
    # Standard MCP envelope fields used by Cursor/agents.
    payload.setdefault("api_version", "1.0")
    success = bool(payload.get("success", True))
    payload.setdefault("error_category", None if success else "internal")
    payload.setdefault("retryable", not success)
    payload.setdefault(
        "next_actions",
        [] if success else ["Retry the operation or inspect the error details."]
    )
    payload["metadata"] = tool_metadata(tool_name)
    return payload
