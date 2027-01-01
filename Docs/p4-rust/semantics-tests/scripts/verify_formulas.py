#!/usr/bin/env python3
"""Checks how `p verify` translates formulas, on random nested ones whose truth is known.

Each formula uses only integers, equality, lookups in a small map, connectives and quantifiers. Its
truth is computed here over its constants and a few other integers, which is enough: a formula with
`d` nested quantifiers cannot tell apart more than `d` integers that it does not name. A lookup of a
missing key has no value, and then neither has what needs it. Only a true formula may be proved, and
it must never have a counterexample.

  verify_formulas.py --p target/debug/p [--from 0] [--to 8] [--jobs 4]

Needs a built PLean (`PLEAN_ROOT`).
"""
import argparse
import concurrent.futures
import os
import random
import re
import subprocess
import tempfile

PER_FILE = 12
DOMAIN = range(0, 7)  # constants 1..3, and four others for at most three nested quantifiers
TABLE = {1: 2, 2: 3, 3: 3}
MAP = "{1: 2, 2: 3, 3: 3}"


class NoValue(Exception):
    """The formula needs the value of a key that is not in the map."""


def found(k):
    if k not in TABLE:
        raise NoValue
    return TABLE[k]


def each(over, holds, e, name):
    """Every value counts, also if an earlier one decides."""
    return over([holds({**e, name: v}) for v in DOMAIN])


def lookup(r, names):
    """A comparison with an entry of the map, most of the time behind a condition."""
    k, b = r.choice(names + [1]), r.choice(names + [2, 3])
    value = lambda e, x: x if isinstance(x, int) else e[x]
    has, entry = f"{k} in {MAP}", f"{MAP}[{k}] == {b}"
    is_in = lambda e: value(e, k) in TABLE
    equal = lambda e: found(value(e, k)) == value(e, b)
    return r.choice([
        (entry, equal),
        (f"!({entry})", lambda e: not equal(e)),
        (f"({has} ==> {entry})", lambda e: not is_in(e) or equal(e)),
        (f"({has} && {entry})", lambda e: is_in(e) and equal(e)),
        (f"(!({has}) || {entry})", lambda e: not is_in(e) or equal(e)),
        (f"({entry} && {has})", lambda e: equal(e) and is_in(e)),
        (f"(if ({has}) {entry} else {k} == {b})",
         lambda e: equal(e) if is_in(e) else value(e, k) == value(e, b))])


CONNECTIVES = [
    ("&&", lambda x, y: x() and y()), ("||", lambda x, y: x() or y()),
    ("==>", lambda x, y: not x() or y()), ("==>", lambda x, y: not x() or y()),
    ("==", lambda x, y: x() == y()), ("!=", lambda x, y: x() != y())]


def formula(r, names, depth, quantifiers=3):
    """Returns the P text of a formula and a function that gives its truth."""
    kind = r.random()
    if depth == 0 or (names and kind < 0.15):
        if not names:
            return r.choice([("true", lambda e: True), ("false", lambda e: False)])
        if r.random() < 0.4:
            return lookup(r, names)
        a, b, same = r.choice(names), r.choice(names + [1, 2, 3]), r.random() < 0.7
        value = lambda e, x: x if isinstance(x, int) else e[x]
        return (f"{a} {'==' if same else '!='} {b}",
                lambda e: (value(e, a) == value(e, b)) == same)
    if quantifiers and (not names or kind < 0.5):
        name = f"i{len(names)}"
        text, holds = formula(r, names + [name], depth - 1, quantifiers - 1)
        which, over = r.choice([("forall", all), ("exists", any)])
        return (f"({which} ({name}: int) :: {text})",
                lambda e: each(over, holds, e, name))
    if kind < 0.6:
        text, holds = formula(r, names, depth - 1, quantifiers)
        return f"!({text})", lambda e: not holds(e)
    (a, left), (b, right) = (formula(r, names, depth - 1, quantifiers) for _ in range(2))
    op, both = r.choice(CONNECTIVES)
    return f"(({a}) {op} ({b}))", lambda e: both(lambda: left(e), lambda: right(e))


def top(r):
    """A connective whose left side has a quantifier: that is where binders can go wrong."""
    a, left = formula(r, [], 3)
    b, right = formula(r, [], 2)
    op, both = r.choice(CONNECTIVES)
    try:
        truth = "true" if both(lambda: left({}), lambda: right({})) else "false"
    except NoValue:
        truth = "no value"
    return f"({a}) {op} ({b})", truth


def run(p, folder, seed):
    r = random.Random(seed)
    formulas = [top(r) for _ in range(PER_FILE)]
    text = "event eGo;\nmachine Main { ignore eGo; }\n"
    for i, (f, _) in enumerate(formulas):
        text += f"theorem T{i} {{ invariant f{i}: {f}; }}\n"
    text += "proof {\n" + "".join(f"  prove T{i};\n" for i in range(PER_FILE)) + "}\n"
    path = os.path.join(folder, f"f{seed}.p")
    with open(path, "w") as out:
        out.write(text + "test tc { system { Main }; main Main; }\n")
    report = subprocess.run(
        [p, "verify", "--auto", "-pf", path, "-j", "2", "-o", os.path.join(folder, f"v{seed}")],
        capture_output=True, text=True, timeout=600)
    out = report.stdout + report.stderr
    # No formula reads the state, so its step for the initial state proves the formula itself. The
    # verdict per invariant does not help: one that fails takes the others down with it.
    steps = {int(i): verdict for verdict, i in re.findall(
        r"\[(?:ok|x) ([^\]]+)\] base_T(\d+)\b", out)}
    if len(steps) != PER_FILE or "error[" in out:
        return seed, None, out
    return seed, [(f, truth, steps[i]) for i, (f, truth) in enumerate(formulas)], out


def main():
    a = argparse.ArgumentParser()
    a.add_argument("--p", required=True)
    a.add_argument("--from", dest="first", type=int, default=0)
    a.add_argument("--to", type=int, default=8)
    a.add_argument("--jobs", type=int, default=4)
    a = a.parse_args()
    folder = tempfile.mkdtemp(prefix="verify_formulas_")
    count, bad = {}, False
    with concurrent.futures.ThreadPoolExecutor(a.jobs) as pool:
        for seed, results, out in pool.map(
                lambda s: run(os.path.abspath(a.p), folder, s), range(a.first, a.to)):
            if results is None:
                bad = True
                print(f"seed {seed}: no result, see {folder}\n" + "\n".join(
                    x for x in out.splitlines() if "error" in x)[:800])
                continue
            for f, truth, verdict in results:
                count[truth, verdict] = count.get((truth, verdict), 0) + 1
                wrong = "counterexample" if truth == "true" else "proved"
                if verdict == wrong:
                    bad = True
                    print(f"{verdict.upper()} BUT {truth.upper()}, seed {seed}: {f}")
    for (truth, verdict), n in sorted(count.items()):
        print(f"{n:5}  {truth:8}  {verdict}")
    return bad


if __name__ == "__main__":
    raise SystemExit(main())
