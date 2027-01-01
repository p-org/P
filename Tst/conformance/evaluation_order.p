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
            assert a[1] == 20 && a[2] == 0, f"a[i] = e: {a}";
            m[Next()] = Next();
            assert m[3] == 4, f"m[k] = e: {m}";

            // The variable is read before the call changes it.
            assert n + Next() == 9, "field + call";
            assert !(n == Next()), "field == call";
            assert (n, Next()) == (6, 7), "tuple";

            // Membership evaluates its left side first.
            n = 0;
            assert Next() in Single(), "x in f(): x comes first";

            // Adding to a collection reads the collection first.
            Reset();
            a.insert(GrowA(), 5);
            assert a.size() == 4 && a[0] == 5, f"a += (i, v): {a}";
            s = default(set[int]);
            s.add(AddTo(1));
            assert s.size() == 1 && 2 in s, f"s += (e): {s}";
            m = default(map[int, int]);
            m.insertNew(PutM(1), 7);
            assert m.size() == 1 && m[2] == 7, f"m += (k, v): {m}";
            s = default(set[int]);
            s.add(1);
            s.add(2);
            s.remove(AddTo(1));
            assert s.size() == 1 && 1 in s, f"s -= (e): {s}";

            // Also below the top level. The write goes to the collection as it is then.
            nested = default(map[int, seq[int]]);
            nested[1] = default(seq[int]);
            nested[2] = default(seq[int]);
            nested[1].insert(0, GrowNested());
            assert nested[1].size() == 1 && nested[1][0] == 7, f"{nested}";
            assert nested[2].size() == 1, f"{nested}";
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
        r.insert(0, v);
        r.insert(1, v);
        r.insert(2, v);
        return r;
    }

    // Contains the value of 'n' at the time of the call.
    fun Single(): set[int] {
        var r: set[int];
        r.add(n);
        return r;
    }

    fun GrowA(): int {
        a.insert(0, 99);
        return 0;
    }

    fun AddTo(k: int): int {
        s.add(k);
        return k + 1;
    }

    fun PutM(k: int): int {
        m[k] = k;
        return k + 1;
    }

    fun GrowNested(): int {
        nested[1].insert(0, 8);
        nested[2].insert(0, 9);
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

test tcOrder {
  system { Main, Worker };
  main Main;
}
