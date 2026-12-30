"""The real server registers exactly the tools that need no language model."""

import os
import subprocess
import sys
from pathlib import Path

import pytest

pytest.importorskip("fastmcp")
SRC = Path(__file__).parent.parent / "src"

LIST_TOOLS = """
import asyncio
from fastmcp import Client
from ui.mcp.server import mcp

async def main():
    async with Client(mcp) as client:
        print("TOOLS", *sorted(t.name for t in await client.list_tools()))
        guides = [str(r.uri) for r in await client.list_resources()]
        print("GUIDES", len(guides))
        about = await client.read_resource("p://about")
        print("ABOUT", len(about[0].text) > 100 and "Error loading" not in about[0].text)

asyncio.run(main())
"""


def test_server_lists_tools_and_guides_without_any_credentials(tmp_path):
    env = {"PATH": os.environ.get("PATH", ""), "HOME": str(tmp_path), "PYTHONPATH": str(SRC)}
    out = subprocess.run([sys.executable, "-c", LIST_TOOLS], env=env, capture_output=True, text=True, timeout=120)
    assert out.returncode == 0, out.stderr[-2000:]
    assert out.stdout.splitlines() == [
        "TOOLS peasy-ai-check peasy-ai-compile peasy-ai-create-project peasy-ai-get-context "
        "peasy-ai-index-examples peasy-ai-save-file peasy-ai-search-examples peasy-ai-syntax-help "
        "peasy-ai-validate-env",
        "GUIDES 14",
        "ABOUT True",
    ]


def test_example_search_uses_the_same_resources_as_the_guides(tmp_path):
    """An installed package has its resources elsewhere; the search used to find none there."""
    (tmp_path / "rag_examples").mkdir()
    env = {**os.environ, "PEASYAI_RESOURCES_DIR": str(tmp_path), "PYTHONPATH": str(SRC)}
    code = "from core.rag import p_corpus as c; print(c.RAG_EXAMPLES_DIR)"
    out = subprocess.check_output([sys.executable, "-c", code], env=env, text=True)
    assert out.strip() == str(tmp_path / "rag_examples")
