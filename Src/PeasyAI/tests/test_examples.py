"""The bundled examples must compile, be true copies of the repository's models, or pass their tests."""

import json
import re
import subprocess
import sys
from pathlib import Path

import pytest

PEASYAI = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(Path(__file__).parent))
sys.path.insert(0, str(PEASYAI / "scripts"))
import copy_examples  # noqa: E402
from test_p4_json_contracts import _find_rust_p_binary  # noqa: E402

EXAMPLES = sorted(d for d in copy_examples.EXAMPLES.iterdir() if d.is_dir())
NAMES = [d.name for d in EXAMPLES]

needs_p = pytest.mark.skipif(
    _find_rust_p_binary() is None, reason="Compiled Rust `p` binary not present in target/{release,debug}/p"
)


def _p(command, example, *options):
    """Run `p` on an example: on the project if it is one, else on its files."""
    files = [] if (example / "p.toml").is_file() else ["-pf", "."]
    return subprocess.run(
        [str(_find_rust_p_binary()), command, *files, *options],
        cwd=example,
        capture_output=True,
        text=True,
    )


@pytest.mark.parametrize("name", sorted(copy_examples.COPIES))
def test_copy_is_up_to_date(name):
    target = copy_examples.EXAMPLES / name
    copied = {
        p.relative_to(target).as_posix(): p.read_text(encoding="utf-8")
        for p in target.rglob("*")
        if p.is_file()
    }
    assert copied == copy_examples.files_of(name), "run scripts/copy_examples.py"


@needs_p
@pytest.mark.parametrize("example", EXAMPLES, ids=NAMES)
def test_example_compiles(example):
    report = json.loads(_p("compile", example, "--json").stdout)
    assert [d for d in report["diagnostics"] if d["severity"] == "error"] == []


# The tests of the tutorials, some of which fail on purpose, are checked by the Rust tests.
@needs_p
@pytest.mark.parametrize("buffer", ["bag", "queue"])
@pytest.mark.parametrize("name", sorted(set(NAMES) - set(copy_examples.COPIES)))
def test_own_example_passes(name, buffer):
    options = ["--invariants", "--seed", "1", "--default-buffer", buffer]
    run = _p("check", copy_examples.EXAMPLES / name, *options)
    assert run.returncode == 0, run.stdout[-3000:] + run.stderr


@needs_p
@pytest.mark.parametrize(
    "name, file, line, fewer",
    [
        # Without these lines, the hand-written examples must fail: their checks check something.
        ("Paxos", "src/Paxos.p", "            last = vote;\n", ""),
        ("Paxos", "src/Paxos.p", "if (request.ballot > promised) {", "if (true) {"),
        ("TwoPhaseCommit", "src/TwoPhaseCommit.p", "            votes = {};\n", ""),
        ("TwoPhaseCommit", "src/TwoPhaseCommit.p", "        defer eRequest;\n\n", ""),
        ("BestPractices_MachineWiring", "src/Wiring.p", "        defer eToken;\n", ""),
    ],
)
def test_example_fails_with_a_bug(tmp_path, name, file, line, fewer):
    for relative in ["p.toml", file, "test/Tests.p"]:
        text = (copy_examples.EXAMPLES / name / relative).read_text(encoding="utf-8")
        if relative == file:
            assert text.count(line) == 1
            text = text.replace(line, fewer)
        (tmp_path / relative).parent.mkdir(exist_ok=True)
        (tmp_path / relative).write_text(text, encoding="utf-8")
    run = _p("check", tmp_path, "--invariants", "--seed", "1", "--default-buffer", "bag")
    assert run.returncode == 1 and "Bug (" in run.stdout, run.stdout[-3000:] + run.stderr


def test_examples_have_no_old_forms():
    old = re.compile(r"\bforeach\b|\bsizeof\(|\bformat\s*\(|\[\s*main\s*=|\+=\s*\(|\bnull\b|init-condition")
    for example in EXAMPLES:
        for file in example.rglob("*.p"):
            text = file.read_text(encoding="utf-8")
            code = re.sub(r'"(?:\\.|[^"\\])*"|//[^\n]*|/\*.*?\*/', "", text, flags=re.S)
            assert not old.search(code), f"{file}: {old.search(code)}"
