"""
The P code in the guides and the bundled examples must be what `p compile` accepts.

The guides mark their code in three ways, and this test compiles all of it:
- `<..._example>` tags hold valid code, and `<..._incorrect_example>` tags hold wrong code.
- Fences with the info string `p` hold valid code, and those with `p incorrect` hold wrong code.
  Fences without an info string are not P, for example grammars.
- `CORRECT:` and `WRONG:` lines hold code up to a `//` comment.

Most of this code is a fragment that uses names of an imagined program. So an unknown name is no
error here, but every other error is.
"""

import functools
import json
import re
import subprocess
import sys
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).parent))
from test_p4_json_contracts import _find_rust_p_binary  # noqa: E402

RESOURCES = Path(__file__).parent.parent / "resources"
GUIDES = sorted((RESOURCES / "context_files").rglob("*.txt"))
EXAMPLES = sorted(d for d in (RESOURCES / "rag_examples").iterdir() if d.is_dir())

# Where a fragment can stand in a program.
PLACES = {
    "file": "{}",
    "machine with states": "machine M_ {{\n{}\n}}",
    "machine": "machine M_ {{ start state S_ {{}}\n{}\n}}",
    "state": "machine M_ {{ start state S_ {{\n{}\n}} }}",
    "function": "machine M_ {{ start state S_ {{}} fun f_() {{\n{}\n}} }}",
    "expression": "fun f_() {{ x_ =\n{}\n; }}",
}

UNKNOWN_NAME = {f"E010{i}" for i in range(2, 10)}

pytestmark = pytest.mark.skipif(
    _find_rust_p_binary() is None, reason="Compiled Rust `p` binary not present in target/{release,debug}/p"
)


def _compile_errors(*paths):
    run = subprocess.run(
        [str(_find_rust_p_binary()), "compile", "--json", "-pf", *map(str, paths)],
        capture_output=True,
        text=True,
    )
    return [d for d in json.loads(run.stdout)["diagnostics"] if d["severity"] == "error"]


@functools.lru_cache(maxsize=None)
def _errors_in_every_place(code, is_valid, tmp):
    """The errors of `code` for each place, or an empty dict if one place accepts it."""
    found = {}
    for place, program in PLACES.items():
        file = tmp / "snippet.p"
        file.write_text(program.format(code), encoding="utf-8")
        all_errors = _compile_errors(file)
        errors = [e["message"] for e in all_errors if e["code"] not in UNKNOWN_NAME]
        # Wrong code may be wrong because it does not declare a variable.
        if not is_valid and {e["code"] for e in all_errors} == {"E0102"}:
            errors = [e["message"] for e in all_errors]
        if not errors:
            return {}
        found[place] = errors[0]
    return found


def _snippets(text):
    """Yields `(line, is_valid, code)` for all marked code in a guide."""

    def line(match):
        return text.count("\n", 0, match.start()) + 1

    for m in re.finditer(r"^[ \t]*```p( incorrect)?\n(.*?)^[ \t]*```$", text, re.S | re.M):
        yield line(m), m[1] is None, m[2]
    for m in re.finditer(r"^<(\w+_example)>\n(.*?)^</\1>$", text, re.S | re.M):
        if "```" not in m[2]:
            yield line(m), "incorrect" not in m[1], m[2]
    for m in re.finditer(r"^[ \t]*(CORRECT|WRONG):(.*)$", text, re.M):
        yield line(m), m[1] == "CORRECT", m[2].split("//")[0]


@pytest.fixture(scope="module")
def tmp(tmp_path_factory):
    return tmp_path_factory.mktemp("guides")


@pytest.mark.parametrize("guide", GUIDES, ids=lambda p: p.name)
def test_the_code_in_a_guide_is_what_the_compiler_accepts(guide, tmp):
    wrong = []
    for line, is_valid, code in _snippets(guide.read_text(encoding="utf-8")):
        errors = _errors_in_every_place(code, is_valid, tmp)
        if is_valid and errors:
            wrong.append(f"{guide.name}:{line}: does not compile: {errors}")
        if not is_valid and not errors:
            wrong.append(f"{guide.name}:{line}: compiles, but the guide calls it wrong")
    assert not wrong, "\n".join(wrong)


@pytest.mark.parametrize("guide", GUIDES, ids=lambda p: p.name)
def test_every_example_in_a_guide_is_marked_correctly(guide):
    text = guide.read_text(encoding="utf-8")
    tags = re.findall(r"^<(/?)(\w*example\w*)>$", text, re.M)
    assert [t for _, t in tags[::2]] == [t for _, t in tags[1::2]]
    assert all(closing == ("/" if i % 2 else "") for i, (closing, _) in enumerate(tags))


@pytest.mark.parametrize("guide", GUIDES, ids=lambda p: p.name)
def test_the_programs_in_a_guide_compile(guide, tmp_path):
    text = guide.read_text(encoding="utf-8")
    for i, program in enumerate(re.findall(r"<P_project_code>(.*?)</P_project_code>", text, re.S)):
        project = tmp_path / str(i)
        project.mkdir()
        files = re.findall(r"<(\w+\.p)>\n(.*?)</\1>", program, re.S)
        assert files
        for name, code in files:
            (project / name).write_text(code, encoding="utf-8")
        assert _compile_errors(project) == []


@pytest.mark.parametrize("example", EXAMPLES, ids=lambda p: p.name)
def test_a_bundled_example_compiles(example):
    common = []
    if example.name in ("Tutorial_FailureDetector", "Tutorial_TwoPhaseCommit"):
        common = [example.parent / "Common_Timer", example.parent / "Common_FailureInjector"]
    assert _compile_errors(example, *common) == []
