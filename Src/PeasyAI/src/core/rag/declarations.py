"""Split the text of a P file into its declarations."""

import re
from dataclasses import dataclass
from typing import List

# These end with the '}' of their block. All others, and functions without a body, end with a ';'.
BLOCKS = {"machine", "spec", "test", "enum", "fun", "theorem", "lemma", "proof"}

_TOKEN = re.compile(r'//[^\n]*|/\*.*?(?:\*/|\Z)|"(?:\\.|[^"\\])*"|\w+|\S', re.S)


@dataclass(frozen=True)
class Declaration:
    """One declaration at the top level of a file."""

    keyword: str
    name: str
    code: str
    # The comment right above it, without the comment signs.
    comment: str


def _plain(comments: List[re.Match]) -> str:
    lines = [line.strip().strip("/*").strip() for c in comments for line in c[0].splitlines()]
    # Lines such as `// =======` only decorate.
    return " ".join(line for line in lines if re.search(r"\w", line))


def _blank_line_between(text: str, start: int, end: int) -> bool:
    return text.count("\n", start, end) > 1


def declarations(text: str) -> List[Declaration]:
    """The declarations of a file, in their order. One that never ends is left out."""
    found: List[Declaration] = []
    comments: List[re.Match] = []
    words: List[str] = []
    start, depth = -1, 0
    for match in _TOKEN.finditer(text):
        token = match[0]
        if token.startswith(("//", "/*")):
            if start < 0:
                if comments and _blank_line_between(text, comments[-1].end(), match.start()):
                    comments = []
                comments.append(match)
            continue
        is_word = re.match(r"\w", token) is not None
        if start < 0:
            if not is_word:
                continue
            start, words = match.start(), []
            if comments and _blank_line_between(text, comments[-1].end(), start):
                comments = []
        if is_word:
            words.append(token)
        elif token in ("(", "[", "{"):
            depth += 1
        elif token in (")", "]", "}"):
            depth = max(0, depth - 1)
        if depth == 0 and (token == ";" or (token == "}" and words[0].lower() in BLOCKS)):
            code = text[start : match.end()]
            name = words[1] if len(words) > 1 and words[0] != "init" else ""
            found.append(Declaration(words[0], name, code, _plain(comments)))
            start, comments = -1, []
    return found


def header(text: str) -> str:
    """The comment at the beginning of a file, without the comment signs."""
    comments: List[re.Match] = []
    for match in _TOKEN.finditer(text):
        if not match[0].startswith(("//", "/*")):
            break
        if comments and _blank_line_between(text, comments[-1].end(), match.start()):
            break
        comments.append(match)
    return _plain(comments)
