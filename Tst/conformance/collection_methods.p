//@ mode: conformance
//@ expect: pass
//@ engines: bugfinding, pex, pex+dpor, rust-emit, observe

// Methods of sequences, sets and maps.

event eRun: machine;
event eItem: int;
event eDone;

machine Worker {
    var calls: int;
    var log: seq[int];
    var ids: set[int];
    var ages: map[string, int];
    var boxes: map[int, (items: seq[int], tags: set[string])];

    start state Ready {
        on eRun do (out: machine) {
            Sequences();
            Sets();
            Maps();
            Pops();
            Nested();
            Once();
            Conditions();
            Any();
            log.append(1);
            for (x in log) send out, eItem, x;
            for (x in log) announce eItem, x;
            send out, eDone;
        }
    }

    fun Sequences() {
        var s: seq[int];
        assert s.isEmpty() && s.size() == 0 && !s.contains(0);
        s.append(1);
        s.append(2);
        s.insert(0, 5);
        s.insert(s.size(), 7);
        Same(s, "5 1 2 7 ");
        assert s.first() == 5 && s.last() == 7 && s.size() == 4 && !s.isEmpty();
        assert s.contains(2) && !s.contains(4);
        s.removeAt(1);
        s.removeAt(s.size() - 1);
        Same(s, "5 2 ");
        s.append(s.first());
        s.append(s.last() + s.size());
        Same(s, "5 2 5 8 ");
    }

    fun Sets() {
        var s: set[int];
        assert s.isEmpty() && !s.contains(1);
        s.add(3);
        s.add(1);
        s.add(3);
        assert s.size() == 2 && s.contains(3) && !s.isEmpty();
        s.remove(3);
        s.remove(100);
        assert s.size() == 1 && !s.contains(3) && s.contains(1);
    }

    fun Maps() {
        var m: map[string, int];
        assert m.isEmpty() && m.get("a", -1) == -1 && !m.contains("a");
        m["b"] = 2;
        m.insertNew("a", 1);
        m["b"] = 3;
        assert m.get("a", -1) == 1 && m.get("b", 0) == 3 && m.get("c", 9) == 9;
        assert m.contains("a") && !m.contains("c") && m.size() == 2;

        // The keys are a set, and the values a sequence in the order of the keys.
        var names: set[string];
        names.add("a");
        names.add("b");
        assert m.keys() == names && m.keys().size() == 2 && m.keys().contains("b");
        assert m.values().size() == 2 && m.values().first() == 1 && m.values().last() == 3;
        var text = "";
        for (k in m.keys()) text += k;
        for (v in m.values()) text += format("{0}", v);
        assert text == "ab13", text;

        m.remove("a");
        m.remove("zz");
        assert m.size() == 1 && !m.contains("a");
        assert default(map[string, int]).keys() == default(set[string]);
    }

    fun Pops() {
        var s: seq[int];
        s.append(1);
        s.append(2);
        s.append(3);
        s.append(4);
        var a = s.popFront();
        var b: int = s.popBack();
        assert a == 1 && b == 4;
        Same(s, "2 3 ");

        // The index of the target is read before the element is removed.
        var at: map[int, int];
        at[s.first()] = s.popFront();
        assert at.get(2, 0) == 2 && at.size() == 1;
        Same(s, "3 ");
        a = s.popBack();
        assert a == 3 && s.isEmpty();

        // The target is a part of the sequence, or chooses it.
        s.append(10);
        s.append(20);
        s.append(30);
        s[1] = s.popFront();
        Same(s, "20 10 ");
        var both: seq[seq[int]];
        both.append(s);
        both.append(s);
        var i = 1;
        i = both[i].popBack();
        assert i == 10 && both[0].size() == 2 && both[1].size() == 1;
        var pair = (queue = s, got = 0);
        pair.got = pair.queue.popFront();
        assert pair.got == 20 && pair.queue.size() == 1;
    }

    fun Nested() {
        boxes[1] = (items = default(seq[int]), tags = default(set[string]));
        boxes[1].items.append(4);
        boxes[1].items.append(5);
        boxes[1].tags.add("x");
        assert boxes[1].items.last() == 5 && boxes[1].tags.contains("x");
        var x = boxes[1].items.popFront();
        assert x == 4 && boxes[1].items.size() == 1;
        var groups: map[string, set[int]];
        groups["a"] = default(set[int]);
        groups["a"].add(1);
        groups["a"].add(2);
        assert groups["a"].size() == 2 && groups.get("b", ids) == ids;
        assert groups.get("a", ids).contains(2);
    }

    // Each part is evaluated once, from left to right.
    fun Once() {
        calls = 0;
        log = default(seq[int]);
        var many: map[int, seq[int]];
        many[1] = log;
        many[2] = log;
        many[Next()].append(Next());
        assert calls == 2 && many[1].size() == 1 && many[1].last() == 2;
        assert many[Next() - 2].last() == 2 && calls == 3;
        var x = many[Next() - 3].popBack();
        assert x == 2 && calls == 4 && many[1].isEmpty();

        assert Two().last() == 8 && Two().first() == 7 && calls == 6;
        calls = 4;

        // 'Grow' runs before its result is added, but after the receiver of 'contains' is read.
        log.append(Grow());
        Same(log, "0 1 ");
        assert !log.contains(Grow());
        assert !log.contains(Grow() - 1);
        assert log.contains(Grow() - 2);
        calls = 10;
        assert ages.get(Name(), Next()) == 12 && calls == 12;
        ages["n"] = 5;
        assert ages.get(Name(), Next()) == 5 && calls == 14;
        ages.remove("n");
        log = default(seq[int]);
    }

    fun Conditions() {
        var s: seq[int];
        // Nothing after '&&' or '||' runs too early.
        assert !(s.size() > 0 && s.last() == 1);
        assert s.isEmpty() || s.first() == 1;
        s.append(1);
        s.append(2);
        s.append(3);
        var rounds = 0;
        while (!s.isEmpty() && s.last() > 1) {
            s.removeAt(s.size() - 1);
            rounds += 1;
        }
        assert rounds == 2;
        calls = 0;
        while (s.contains(Next())) rounds += 1;
        assert calls == 2 && rounds == 3;
    }

    fun Any() {
        var s: seq[any];
        s.append(1);
        s.append("b");
        var x: any;
        x = s.popFront();
        assert x == 1 && s.contains("b") && s.size() == 1;
        var m: map[int, any];
        m[1] = 5;
        assert m.get(1, "none") == 5 && m.get(2, "none") == "none";
    }

    fun Next(): int {
        calls += 1;
        return calls;
    }

    fun Two(): seq[int] {
        var s: seq[int];
        s.append(7);
        s.append(8);
        calls += 1;
        return s;
    }

    fun Name(): string {
        calls += 1;
        return "n";
    }

    fun Grow(): int {
        log.append(log.size());
        return log.size();
    }

    fun Same(s: seq[int], expected: string) {
        var text = "";
        for (x in s) text += format("{0} ", x);
        assert text == expected, text;
    }
}

machine Main {
    start state S {
        entry {
            send new Worker(), eRun, this;
        }
        ignore eItem, eDone;
    }
}

spec Items observes eItem {
    var seen: seq[int];
    var counts: map[int, int];
    start state W {
        on eItem do (n: int) {
            seen.append(n);
            counts[n] = counts.get(n, 0) + 1;
            assert counts[n] == seen.size() && counts.keys().contains(n) && seen.last() == n;
            if (seen.size() > 1) {
                var old = seen.popFront();
                assert old == n;
                counts.remove(old);
                seen.removeAt(0);
            }
        }
    }
}

test tcMethods [main=Main]: assert Items in { Main, Worker };
