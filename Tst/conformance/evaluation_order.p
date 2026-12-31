//@ mode: conformance
//@ expect: pass
//@ engines: pex, rust-emit

// Everything is evaluated from left to right, also when a part has side effects.
// 'x += (e)' reads 'x' before 'e' runs, so what 'e' does to 'x' is overwritten.

event eRun: machine;
event eLog: int;

machine Worker {
    var n: int;
    var a: seq[int];
    var s: set[int];
    var m: map[int, int];
    var nested: map[int, seq[int]];
    var out: machine;

    start state Ready {
        on eRun do (back: machine) {
            out = back;
            Reset();

            // The index, then the value.
            a[Next()] = Next() * 10;
            assert a[1] == 20 && a[2] == 0, format("a[i] = e: {0}", a);
            m[Next()] = Next();
            assert m[3] == 4, format("m[k] = e: {0}", m);

            // The variable is read before the call changes it.
            assert n + Next() == 9, "field + call";
            assert !(n == Next()), "field == call";
            assert (n, Next()) == (6, 7), "tuple";

            // Membership evaluates its left side first.
            n = 0;
            assert Next() in Single(), "x in f(): x comes first";

            // Adding to a collection reads the collection first.
            Reset();
            a += (GrowA(), 5);
            assert sizeof(a) == 4 && a[0] == 5, format("a += (i, v): {0}", a);
            s = default(set[int]);
            s += (AddTo(1));
            assert sizeof(s) == 1 && 2 in s, format("s += (e): {0}", s);
            m = default(map[int, int]);
            m += (PutM(1), 7);
            assert sizeof(m) == 1 && m[2] == 7, format("m += (k, v): {0}", m);
            s = default(set[int]);
            s += (1);
            s += (2);
            s -= (AddTo(1));
            assert sizeof(s) == 1 && 1 in s, format("s -= (e): {0}", s);

            // Also below the top level. The write goes to the collection as it is then.
            nested = default(map[int, seq[int]]);
            nested[1] = default(seq[int]);
            nested[2] = default(seq[int]);
            nested[1] += (0, GrowNested());
            assert sizeof(nested[1]) == 1 && nested[1][0] == 7, format("{0}", nested);
            assert sizeof(nested[2]) == 1, format("{0}", nested);
        }
    }

    fun Next(): int {
        n = n + 1;
        send out, eLog, n;
        return n;
    }

    fun Reset() {
        n = 0;
        a = Three(0);
    }

    fun Three(v: int): seq[int] {
        var r: seq[int];
        r += (0, v);
        r += (1, v);
        r += (2, v);
        return r;
    }

    // Contains the value of 'n' at the time of the call.
    fun Single(): set[int] {
        var r: set[int];
        r += (n);
        return r;
    }

    fun GrowA(): int {
        a += (0, 99);
        return 0;
    }

    fun AddTo(k: int): int {
        s += (k);
        return k + 1;
    }

    fun PutM(k: int): int {
        m[k] = k;
        return k + 1;
    }

    fun GrowNested(): int {
        nested[1] += (0, 8);
        nested[2] += (0, 9);
        return 7;
    }
}

machine Main {
    start state S {
        entry {
            send new Worker(), eRun, this;
        }
        ignore eLog;
    }
}

test tcOrder [main=Main]: { Main, Worker };
