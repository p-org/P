import sys
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch


PROJECT_ROOT = Path(__file__).parent.parent
SRC_ROOT = PROJECT_ROOT / "src"
sys.path.insert(0, str(SRC_ROOT))
sys.path.insert(0, str(PROJECT_ROOT))

from core.services.base import ResourceLoader
from ui.mcp.contracts import with_metadata
from ui.mcp.resources import register_resources
from ui.mcp.tools.compilation import register_compilation_tools, PCheckParams, PCompileParams
from ui.mcp.tools.query import SyntaxHelperParams, register_query_tools
from ui.mcp.tools.project import CreateProjectParams, SavePFileParams, register_project_tools


class DummyMCP:
    def tool(self, *args, **kwargs):
        def decorator(fn):
            return fn
        return decorator


class TestMCPContracts(unittest.TestCase):
    def test_with_metadata_success_defaults(self):
        payload = {"success": True, "message": "ok"}
        response = with_metadata("demo_tool", payload)

        self.assertEqual(response["api_version"], "1.0")
        self.assertIsNone(response["error_category"])
        self.assertFalse(response["retryable"])
        self.assertEqual(response["next_actions"], [])
        self.assertIn("metadata", response)
        self.assertEqual(response["metadata"]["tool"], "demo_tool")

    def test_with_metadata_failure_defaults(self):
        payload = {"success": False, "error": "boom"}
        response = with_metadata("demo_tool", payload)

        self.assertEqual(response["api_version"], "1.0")
        self.assertEqual(response["error_category"], "internal")
        self.assertTrue(response["retryable"])
        self.assertGreater(len(response["next_actions"]), 0)
        self.assertEqual(response["metadata"]["tool"], "demo_tool")

    def test_create_project_and_save_file(self):
        diagnostics = [{"file": "src/A.p", "code": "E0201"}, {"file": "src/B.p", "code": "E0102"}]
        compiled = SimpleNamespace(success=False, error=None, diagnostics=diagnostics)
        services = {"compilation": SimpleNamespace(compile=lambda _: compiled)}
        tools = register_project_tools(DummyMCP(), lambda: services, with_metadata)

        with tempfile.TemporaryDirectory() as tmp:
            created = tools["create_project"](CreateProjectParams(output_dir=tmp, project_name="Demo"))
            self.assertTrue(created["success"])
            root = Path(created["project_path"])
            self.assertEqual((root / "p.toml").read_text(), '[project]\nname = "Demo"\n')
            self.assertEqual(sorted(d.name for d in root.iterdir() if d.is_dir()), ["spec", "src", "test"])

            path = root / "src" / "A.p"
            saved = tools["save_p_file"](SavePFileParams(file_path=str(path), code="event e;\n"))
            self.assertTrue(saved["success"])
            self.assertEqual(path.read_text(), "event e;\n")
            self.assertEqual(saved["compilation_check"]["file_errors"], diagnostics[:1])
            self.assertEqual(saved["compilation_check"]["all_errors"], diagnostics)

            escape = tools["create_project"](CreateProjectParams(output_dir=tmp, project_name="../x"))
            self.assertFalse(escape["success"])

    def test_save_file_finds_the_project_of_a_p_toml(self):
        compiled_paths = []
        ok = SimpleNamespace(success=True, error=None, diagnostics=[])
        compilation = SimpleNamespace(compile=lambda path: compiled_paths.append(path) or ok)
        tools = register_project_tools(DummyMCP(), lambda: {"compilation": compilation}, with_metadata)
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "lock"
            (root / "src").mkdir(parents=True)
            (root / "p.toml").write_text('[project]\nname = "lock"')
            saved = tools["save_p_file"](
                SavePFileParams(file_path=str(root / "src" / "A.p"), code="event e;\n")
            )
            self.assertTrue(saved["success"], saved)
            self.assertEqual(compiled_paths, [str(root)])
            self.assertEqual(saved["compilation_check"], {"success": True, "errors": []})

    @patch("ui.mcp.tools.compilation.validate_project_path")
    def test_check_tool_returns_what_failed(self, mock_validate):
        mock_validate.return_value = Path("/tmp/Project")
        bug = {"category": "deadlock", "message": "stuck"}
        lint = {"severity": "error", "code": "L0101"}
        result = SimpleNamespace(
            success=False, error=None, passed_tests=[], inconclusive_tests={}, coverage={},
            test_results={"tcBug": False, "tcLint": False, "tcText": False},
            failed_tests=["tcBug", "tcLint", "tcText"],
            reports={"tcBug": {"bug": bug, "replay": "replay:1"}, "tcLint": {"bug": None, "lints": [lint]}},
            trace_logs={"tcText": "panic"},
        )
        services = {"compilation": SimpleNamespace(run_checker=lambda **_: result)}
        tools = register_compilation_tools(DummyMCP(), lambda: services, with_metadata)
        response = tools["p_check"](PCheckParams(path="/tmp/Project"))
        self.assertEqual(response["bugs"], {
            "tcBug": {**bug, "replay": "replay:1"},
            "tcLint": {"lints": [lint]},
            "tcText": {"output": "panic"},
        })

    @patch("ui.mcp.tools.compilation.validate_project_path")
    def test_compilation_tool_contract_shape(self, mock_validate):
        # Mock path validation to return the path as-is
        mock_validate.return_value = Path("/tmp/Project")

        mcp = DummyMCP()
        compile_result = SimpleNamespace(
            success=True,
            stdout="Build succeeded",
            stderr="",
            return_code=0,
            error=None,
        )
        compilation = SimpleNamespace(compile=lambda _: compile_result)

        get_services = lambda: {"compilation": compilation}
        tools = register_compilation_tools(mcp, get_services, with_metadata)

        response = tools["p_compile"](PCompileParams(path="/tmp/Project"))

        self.assertTrue(response["success"])
        self.assertEqual(response["api_version"], "1.0")
        self.assertFalse(response["retryable"])
        self.assertEqual(response["metadata"]["tool"], "peasy-ai-compile")


class FakeMCP(DummyMCP):
    def resource(self, *args, **kwargs):
        return self.tool()


class TestGuides(unittest.TestCase):
    def setUp(self):
        self.services = {"resources": ResourceLoader(PROJECT_ROOT / "resources")}

    def test_every_resource_loads(self):
        resources = register_resources(FakeMCP(), lambda: self.services)
        self.assertEqual(len(resources), 14)
        for name, load in resources.items():
            text = load()
            self.assertGreater(len(text), 500, name)
            self.assertNotIn("Error loading resource", text, name)

    def test_every_topic_has_a_guide(self):
        help_ = register_query_tools(FakeMCP(), lambda: self.services, with_metadata)["syntax_help"]
        topics = {
            "state machines": "# P machines", "events": "# P events", "types": "# P types",
            "enums": "# P enums and constants", "statements": "# P statements", "specs": "# P spec",
            "tests": "# P tests", "invariants": "## Invariants", "modules": "# P modules",
            "syntax": "# P basics", "example": "# A complete P project", "compiler": "# The `p` command",
            "errors": "# Frequent compile errors in P", "projects": "p.toml", "patterns": "<pattern_quorum>",
            "buffers": "perSender", "something else": "# P basics",
        }
        for topic, text in topics.items():
            result = help_(SyntaxHelperParams(topic=topic))
            self.assertIn(text, result["content"], topic)


if __name__ == "__main__":
    unittest.main()
