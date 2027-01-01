import sys
from pathlib import Path

import pytest

PROJECT_ROOT = Path(__file__).parent.parent.parent
sys.path.insert(0, str(PROJECT_ROOT / "src"))

from core.rag.declarations import declarations, header  # noqa: E402

FILE = """\
// A lock and its clients.
// The lock is fair.

/* What a client
 * asks for. */
type tAsk = (from: Client, id: int);
event eAsk: tAsk; event eGo;

// ======
// Gives the lock away; "}" and { in a comment do not count.
// ======
machine Lock(size: int) [buffer = queue] {
  start state S { on eAsk do (a) { print f"{a.id} }} ; "; send a.from, eGo; } }
}

// Far away from the next one.

machine Client { }
enum Color { Red, Green(level: int) }
fun Later(x: int): int;
fun Now(): (a: int) { return (a = 1); }
pure big(x: int): bool = x > 3;
invariant small: forall (c: Client) :: big(1) ==> c is S;
init forall (c: Client) :: true;
spec Once(most: int) observes eAsk { on eAsk do { } }
module All = { Lock, Client };
test tcOne(n: int in [1, 2]) where n > 1 { system All; main Lock(n); check Once(1); }
test tcOld [main=Lock]: assert Once in (union All, { Client });
"""


def test_splits_a_file():
    found = [(d.keyword, d.name) for d in declarations(FILE)]
    assert found == [
        ("type", "tAsk"),
        ("event", "eAsk"),
        ("event", "eGo"),
        ("machine", "Lock"),
        ("machine", "Client"),
        ("enum", "Color"),
        ("fun", "Later"),
        ("fun", "Now"),
        ("pure", "big"),
        ("invariant", "small"),
        ("init", ""),
        ("spec", "Once"),
        ("module", "All"),
        ("test", "tcOne"),
        ("test", "tcOld"),
    ]


def test_keeps_the_text_and_the_comment_above():
    found = {d.name: d for d in declarations(FILE)}
    assert found["tAsk"].comment == "What a client asks for."
    assert found["eGo"].comment == ""
    assert found["Lock"].comment == 'Gives the lock away; "}" and { in a comment do not count.'
    assert found["Lock"].code.startswith("machine Lock(size: int) [buffer = queue] {")
    assert found["Lock"].code.endswith("} }\n}")
    assert found["Client"].comment == ""
    assert found["Now"].code == "fun Now(): (a: int) { return (a = 1); }"
    assert found["tcOne"].code.endswith("check Once(1); }")


def test_header_is_the_first_comment():
    assert header(FILE) == "A lock and its clients. The lock is fair."
    assert header("event e; // no header") == ""


@pytest.mark.parametrize("text", ["", "// only a comment", "machine M { start state S {", "/* open", ";;"])
def test_leaves_out_what_never_ends(text):
    assert declarations(text) == []


def test_finds_everything_in_the_shipped_examples():
    """Whatever is left between the declarations is white space and comments."""
    import re

    for file in sorted((PROJECT_ROOT / "resources" / "rag_examples").rglob("*.p")):
        text = file.read_text(encoding="utf-8")
        found = declarations(text)
        for d in found:
            text = text.replace(d.code, "", 1)
        rest = re.sub(r"//[^\n]*|/\*.*?\*/|;", "", text, flags=re.S)
        assert found and not rest.strip(), file
