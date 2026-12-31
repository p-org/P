//@ mode: conformance
//@ expect: pass
//@ engines: bugfinding, pex, pex+dpor, rust-emit, observe

// 'x += e' reads 'x', evaluates 'e', and writes. An index on the left is evaluated once.

type tCell = (hits: int, parts: (float, string), rows: seq[int]);

event eRun: machine;
event eNext: int;
event eDone;

machine Worker {
    var n: int;
    var calls: int;
    var f: float;
    var s: string;
    var a: seq[int];
    var m: map[int, int];
    var cells: map[string, seq[tCell]];
    var out: machine;

    start state Ready {
        on eRun do (back: machine) {
            out = back;
            n = 10;
            n += 5;
            assert n == 15;
            n -= 3;
            assert n == 12;
            n *= 4;
            assert n == 48;
            n /= -5;
            assert n == -9, format("rounds toward zero: {0}", n);
            n %= 4;
            assert n == -1;
            n += (7);
            assert n == 6;
            n -= (2 + 1);
            assert n == 3;
            n += (n + 1) * 2;
            assert n == 11;
            n *= 1 + 1;
            assert n == 22;
            n -= n - 1;
            assert n == 1;

            f = 1.5;
            f += 0.5;
            f *= 3.0;
            f -= 1.0;
            f /= 2.0;
            assert f == 2.5, format("{0}", f);

            s = "a";
            s += "b";
            s += (s);
            s += format("{0}", n) + "c";
            assert s == "abab1c", s;

            // The variable is read before the call changes it.
            n = 1;
            n += SetN(100);
            assert n == 101, format("{0}", n);

            // The index is evaluated once, before the value.
            a += (0, 0);
            a += (1, 10);
            a += (2, 20);
            a += (3, 30);
            calls = 0;
            a[Next()] += Next();
            assert a[1] == 12 && calls == 2, format("{0}", a);
            a[Next() - 1] *= a[2];
            assert a[2] == 400 && calls == 3;

            // The value changes the variable in the index, but the index is already known.
            n = 0;
            a[n] += SetN(3) + 1;
            assert a[0] == 101 && a[3] == 30 && n == 3, format("{0}", a);
            a[n] -= 30;
            assert a[3] == 0;

            // Also when a later index does it.
            n = 0;
            cells["x"] = default(seq[tCell]);
            cells["x"] += (0, (hits = 1, parts = (0.5, "p"), rows = a));
            cells["x"] += (1, (hits = 2, parts = (1.5, "q"), rows = a));
            cells["x"][n].rows[SetN(1) - 99] += 7;
            assert cells["x"][0].rows[1] == 19, format("{0}", cells);
            assert cells["x"][1].rows[1] == 12, format("{0}", cells);
            assert n == 1;
            cells["x"][n].hits += 1;
            cells["x"][n].parts.0 /= 2.0;
            cells["x"][n].parts.1 += cells["x"][0].parts.1;
            assert cells["x"][1].hits == 3 && cells["x"][0].hits == 1;
            assert cells["x"][1].parts.0 == 0.75 && cells["x"][1].parts.1 == "qp";

            m[5] = 1;
            m[5] += m[5];
            m[5] += m[5];
            assert m[5] == 4 && sizeof(m) == 1;

            // Collections keep the meaning of '+=' and '-='.
            a -= (0);
            assert sizeof(a) == 3 && a[0] == 12;

            announce eNext, n;
            send out, eDone;
        }
    }

    fun SetN(v: int): int {
        n = v;
        return 100;
    }

    fun Next(): int {
        calls += 1;
        return calls;
    }
}

machine Main {
    start state S {
        entry {
            send new Worker(), eRun, this;
        }
        ignore eDone;
    }
}

spec Sum observes eNext {
    var total: int = 1;
    var seen: map[int, int];
    start state W {
        on eNext do (n: int) {
            total += n;
            total *= 10;
            seen[n] = 0;
            seen[n] += 1;
            assert total == 20 && seen[1] == 1, format("{0} {1}", total, seen);
        }
    }
}

test tcAssign [main=Main]: assert Sum in { Main, Worker };
