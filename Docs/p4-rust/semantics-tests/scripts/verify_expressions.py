#!/usr/bin/env python3
"""Checks how `p verify` translates expressions, by running the generated Lean as a program.

Random expressions over numbers, sets, sequences, maps and queries have no variables of their own,
so each has one value, or stops with an error. Three programs have to agree on it: the evaluator
here, `p check`, and Lean, for the text that `p export --lean` writes for a handler and for a
`pure` function. An assertion that the export adds in front of an expression has to fail in Lean
exactly if `p check` stops with an error.

  verify_expressions.py --p target/debug/p [--from 0] [--to 8] [--count 60] [--jobs 4]

Needs a built PLean (`PLEAN_ROOT`).
"""
import argparse
import concurrent.futures
import os
import random
import re
import subprocess
import tempfile


class Fails(Exception):
    """The expression stops with an error."""


def text(v):
    if isinstance(v, frozenset):
        return "{" + ", ".join(map(str, sorted(v))) + "}" if v else "default(set[int])"
    if isinstance(v, tuple):
        return "[" + ", ".join(map(str, v)) + "]" if v else "default(seq[int])"
    pairs = ", ".join(f"{k}: {x}" for k, x in v.items())
    return "{" + pairs + "}" if v else "default(map[int, int])"


def quotient(x, y):
    if y == 0:
        raise Fails
    q = abs(x) // abs(y)
    return q if (x < 0) == (y < 0) else -q


def element(xs, i):
    if not 0 <= i < len(xs):
        raise Fails
    return xs[i]


def value_of(m, k):
    if k not in m:
        raise Fails
    return m[k]


def part(xs, i, j):
    if not 0 <= i <= j <= len(xs):
        raise Fails
    return xs[i:j]


def extreme(which):
    def of(xs):
        if not xs:
            raise Fails
        return which(xs)
    return of


# The template of each operation, the kinds of its operands, and what it computes.
NUMBER = [
    ("({} + {})", "nn", lambda a, b: a + b),
    ("({} - {})", "nn", lambda a, b: a - b),
    ("({} * {})", "nn", lambda a, b: a * b),
    ("({} / {})", "nn", quotient),
    ("({} % {})", "nn", lambda a, b: a - quotient(a, b) * b),
    ("abs({})", "n", abs),
    ("min({}, {})", "nn", min),
    ("max({}, {})", "nn", max),
    ("({}).size()", "s", len),
    ("({}).size()", "q", len),
    ("({}).sum()", "s", sum),
    ("({}).sum()", "q", sum),
    ("({}).min()", "s", extreme(min)),
    ("({}).max()", "q", extreme(max)),
    ("({})[{}]", "qn", element),
    ("({})[{}]", "mn", value_of),
    ("({}).get({}, {})", "mnn", lambda m, k, d: m.get(k, d)),
]
SET = [
    ("({}).union({})", "ss", lambda a, b: a | b),
    ("({}).intersect({})", "ss", lambda a, b: a & b),
    ("({}).difference({})", "ss", lambda a, b: a - b),
    ("({}).keys()", "m", frozenset),
]
SEQUENCE = [
    ("({} + {})", "qq", lambda a, b: a + b),
    ("({}).slice({}, {})", "qnn", part),
]
TRUTH = [
    ("({} < {})", "nn", lambda a, b: a < b),
    ("({} <= {})", "nn", lambda a, b: a <= b),
    ("({} == {})", "nn", lambda a, b: a == b),
    ("({} != {})", "nn", lambda a, b: a != b),
    ("({} == {})", "ss", lambda a, b: a == b),
    ("({} == {})", "qq", lambda a, b: a == b),
    ("({} in {})", "ns", lambda a, b: a in b),
    ("({} in {})", "nq", lambda a, b: a in b),
    ("({} in {})", "nm", lambda a, b: a in b),
    ("({}).isSubsetOf({})", "ss", lambda a, b: a <= b),
    ("!({})", "b", lambda a: not a),
]


class Generator:
    """Every method returns the P text and a function from the variables to the value."""

    def __init__(self, seed):
        self.r = random.Random(seed)
        self.names = 0

    def name(self):
        # Names that the export uses itself, or could.
        self.names += 1
        return self.r.choice(["x", "i", "k", "s", "w", "p", "elem", "votes"]) + str(self.names)

    def expression(self, kind, depth, names):
        return {"n": self.number, "s": self.set, "q": self.sequence, "m": self.map,
                "b": self.truth}[kind](depth, names)

    def operation(self, table, depth, names):
        template, kinds, compute = self.r.choice(table)
        parts = [self.expression(k, depth - 1, names) for k in kinds]
        return (template.format(*(t for t, _ in parts)),
                lambda env: compute(*[f(env) for _, f in parts]))

    def number(self, depth, names):
        roll = self.r.random()
        if names and roll < 0.35:
            name = self.r.choice(names)
            return name, lambda env: env[name]
        if depth <= 0 or roll < 0.55:
            n = self.r.randint(0, 4)
            return str(n), lambda env: n
        return self.operation(NUMBER, depth, names)

    def map(self, depth, names):
        m = {k: self.r.randint(0, 4) for k in self.r.sample(range(5), self.r.randint(0, 3))}
        return text(m), lambda env: m

    def set(self, depth, names):
        roll = self.r.random()
        if depth <= 0 or roll < 0.3:
            s = frozenset(self.r.sample(range(5), self.r.randint(0, 3)))
            return text(s), lambda env: s
        if roll < 0.55:
            return self.operation(SET, depth, names)
        t, f = self.build(depth, names, "smqrp")
        return "{" + t + "}", lambda env: frozenset(f(env))

    def sequence(self, depth, names):
        roll = self.r.random()
        if depth <= 0 or roll < 0.35:
            q = tuple(self.r.randint(0, 4) for _ in range(self.r.randint(0, 3)))
            return text(q), lambda env: q
        if roll < 0.55:
            return self.operation(SEQUENCE, depth, names)
        t, f = self.build(depth, names, "qr")
        return "[" + t + "]", lambda env: tuple(f(env))

    def over(self, depth, names, kinds):
        """What a query goes through: its text, the new names, and the values for them."""
        kind, name = self.r.choice(kinds), self.name()
        if kind == "r":
            (lo, low), (hi, high) = (self.number(depth - 1, names) for _ in range(2))
            return (f"{name} in {lo} ..< {hi}", [name],
                    lambda env: [(i,) for i in range(low(env), high(env))])
        if kind == "p":
            t, f = self.map(depth - 1, names)
            return f"{name}, {name}v in {t}", [name, name + "v"], lambda env: list(f(env).items())
        t, f = self.expression(kind, depth - 1, names)
        return f"{name} in {t}", [name], lambda env: [(x,) for x in f(env)]

    def build(self, depth, names, kinds):
        over, new, elements = self.over(depth, names, kinds)
        names = names + new
        body, value = ((new[0], lambda env: env[new[0]]) if self.r.random() < 0.4
                       else self.number(depth - 1, names))
        cond, holds = (self.truth(depth - 1, names) if self.r.random() < 0.6
                       else (None, lambda env: True))
        inner = lambda env, xs: {**env, **dict(zip(new, xs))}
        return (f"{body} for {over}" + (f" if {cond}" if cond else ""),
                lambda env: [value(inner(env, xs)) for xs in elements(env)
                             if holds(inner(env, xs))])

    def truth(self, depth, names):
        roll = self.r.random()
        if roll < 0.4 or depth <= 0:
            return self.operation(TRUTH, depth, names)
        if roll < 0.6:
            (a, left), (b, right) = (self.truth(depth - 1, names) for _ in range(2))
            return self.r.choice([
                (f"({a} && {b})", lambda env: left(env) and right(env)),
                (f"({a} || {b})", lambda env: left(env) or right(env)),
                (f"({a} ==> {b})", lambda env: not left(env) or right(env)),
            ])
        over, new, elements = self.over(depth, names, "smqrp")
        body, holds = self.truth(depth - 1, names + new)
        which, combine = self.r.choice([("forall", all), ("exists", any)])
        # Every element counts, even if the result is known earlier: one of them could fail.
        return (f"({which} ({over}) :: {body})",
                lambda env: combine([holds({**env, **dict(zip(new, xs))})
                                     for xs in elements(env)]))


def cases(seed, count):
    """`count` expressions and their values, or `None` for one that fails."""
    generator, found = Generator(seed), []
    while len(found) < count:
        t, f = generator.truth(generator.r.choice([2, 3, 3, 4]), [])
        if " in " not in t or len(t) > 400:
            continue
        try:
            found.append((t, f({})))
        except Fails:
            found.append((t, None))
    return found


def model(count, functions, entry, handlers):
    events = "".join(f"event eEv{i};\n" for i in range(count))
    fields = "".join(f"    var res{i}: bool;\n" for i in range(count))
    if not handlers:
        handlers = "    ignore " + ", ".join(f"eEv{i}" for i in range(count)) + ";\n"
    entry = f"    entry {{\n{entry}    }}\n" if entry else ""
    return (f"{events}{functions}machine Main {{\n{fields}{entry}{handlers}}}\n"
            "test tc { system { Main }; main Main; }\n")


def check(p, path, source):
    with open(path, "w") as out:
        out.write(source)
    done = subprocess.run([p, "check", "-pf", path, "-tc", "tc", "-s", "1"],
                          capture_output=True, text=True)
    return done.returncode, done.stdout + done.stderr


def in_function(t):
    """`min` and `max` of a collection may not be used in a `pure` function."""
    return ".min()" not in t and ".max()" not in t


def lean_program(exported, found):
    """Turns the generated code for every case into a definition that Lean can run."""
    header = re.search(r"^(?:set_option|instance) .*?(?=^pmodule)", exported, re.M | re.S)
    lines = ["import PLean", "open PLean Std.WP", header.group(0) if header else "",
             "namespace T"]
    runs = []
    for i, (t, value) in enumerate(found):
        if in_function(t):
            body = re.search(rf"^ *function fun{i} : Bool = (.*)$", exported, re.M).group(1)
            lines.append(f"def fun{i} : Bool := {body}")
            if value is not None:
                runs.append((f"fun{i}", str(value).lower()))
        indent, handler = re.search(rf"^( *)on eEv{i}\b[^\n]*\{{\n(.*?)^\1\}}", exported,
                                    re.M | re.S).groups()
        if re.search(r"[\w)]\[", handler):
            continue  # PLean gives `c[i]` in a handler a meaning of its own.
        lines.append(f"def handler{i} : Option Bool := do")
        for line in handler.splitlines():
            line = line[len(indent):]
            code = line.strip()
            if code.startswith("assert "):
                code = f"if !(decide {code[7:]}) then failure"
            elif code.startswith(f"res{i} = "):
                code = "return " + code.split(" = ", 1)[1]
            lines.append(line[:len(line) - len(line.lstrip())] + code)
        runs.append((f"handler{i}", "none" if value is None else f"some {str(value).lower()}"))
    lines.append("end T")
    lines += [f'#eval if T.{name} == {expected} then "same" else "DIFFERS {name}"'
              for name, expected in runs]
    return "\n".join(lines), len(runs)


def run(p, folder, seed, count):
    folder = os.path.join(folder, str(seed))
    os.makedirs(folder)
    found = cases(seed, count)
    functions = "".join(f"pure fun{i}(): bool = {t};\n" for i, (t, _) in enumerate(found)
                        if in_function(t))
    works = ""
    for i, (t, value) in enumerate(found):
        if value is not None:
            works += f"        assert ({t}) == {str(value).lower()};\n"
            if in_function(t):
                works += f"        assert fun{i}() == {str(value).lower()};\n"
    code, out = check(p, os.path.join(folder, "works.p"), model(count, functions, works, ""))
    if code != 0:
        return seed, 0, f"p check has another value:\n{out[:1500]}"
    for i in [i for i, (_, value) in enumerate(found) if value is None][:8]:
        entry = f"        res{i} = {found[i][0]};\n"
        code, out = check(p, os.path.join(folder, f"fails{i}.p"), model(count, "", entry, ""))
        if code != 1:
            return seed, 0, f"p check finds no error in {found[i][0]}\n{out[:1500]}"

    handlers = "".join(f"    on eEv{i} do {{ res{i} = {t}; }}\n" for i, (t, _) in enumerate(found))
    path = os.path.join(folder, "lean.p")
    with open(path, "w") as out:
        out.write(model(count, functions, "", handlers))
    done = subprocess.run([p, "export", "--lean", "-pf", path, "-o", os.path.join(folder, "out")],
                          capture_output=True, text=True)
    if done.returncode != 0:
        return seed, 0, (done.stdout + done.stderr)[:1500]
    program, runs = lean_program(open(os.path.join(folder, "out", "Protocol.lean")).read(), found)
    path = os.path.join(folder, "Run.lean")
    with open(path, "w") as out:
        out.write(program)
    out = subprocess.run(["lake", "env", "lean", path], cwd=os.environ["PLEAN_ROOT"],
                         capture_output=True, text=True).stdout
    same = out.count('"same"')
    if same == runs:
        return seed, same, None
    problems = re.findall(r'"DIFFERS (\w+)"', out) + [x for x in out.splitlines() if "error" in x]
    return seed, same, "\n".join(
        f"{x}: {found[int(re.sub(r'[^0-9]', '', x))]}" if x.isalnum() else x[:300]
        for x in problems[:8])


def main():
    a = argparse.ArgumentParser()
    a.add_argument("--p", required=True)
    a.add_argument("--from", dest="first", type=int, default=0)
    a.add_argument("--to", type=int, default=8)
    a.add_argument("--count", type=int, default=60)
    a.add_argument("--jobs", type=int, default=4)
    a = a.parse_args()
    folder = tempfile.mkdtemp(prefix="verify_expressions_")
    total, bad = 0, False
    with concurrent.futures.ThreadPoolExecutor(a.jobs) as pool:
        for seed, same, problem in pool.map(
                lambda s: run(os.path.abspath(a.p), folder, s, a.count), range(a.first, a.to)):
            total += same
            if problem:
                bad = True
                print(f"seed {seed}, see {folder}/{seed}:\n{problem}")
    print(f"{total} results are the same in Lean and in P")
    return bad


if __name__ == "__main__":
    raise SystemExit(main())
