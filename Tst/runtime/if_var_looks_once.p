//@ mode: check
//@ expect: pass
//@ engines: bugfinding, pex, pex+bfs, pex+iddfs, pex+exact, pex+dpor, pex+ample, pex+symmetry, pex+scalarset

// `if (var x = e)` computes `e` once, and `x` keeps the value when the option changes.

machine Main {
    var calls: int;
    var last: option[int];
    var log: seq[int];

    start state S {
        entry {
            if (var n = Next(1)) { log.append(n); } else { assert false, "it has a value"; }
            assert calls == 1 && log == [1], "one call";

            if (var n = Next(0)) { assert false, "it has none"; } else { log.append(100 + calls); }
            assert calls == 2 && log == [1, 102], "one call, and the other block";

            last = 5;
            if (var n = last) {
                last = none;
                log.append(n);
                last = 6;
                assert n == 5, "a copy";
            }
            assert last == 6 && log == [1, 102, 5];

            // Only the first block that fits runs, also in a chain.
            if (var n = Next(0)) {
                assert false;
            } else if (var m = Next(2)) {
                log = [m];
            } else {
                assert false;
            }
            assert log == [2] && calls == 4;

            // Without a block of its own, `else` belongs to the inner `if`.
            log = [];
            if (var n = last) if (var m = Next(0)) log = [m]; else log = [n, 0];
            assert log == [6, 0];

            assert First([none, none, 8, 9]) == 8 && First([none]) == none;
            assert Sum([1, none, 3, none, 4, 90, 5]) == 8;
        }
    }

    fun Next(n: int): option[int] {
        calls += 1;
        return if (n == 0) none else n;
    }

    fun First(all: seq[option[int]]): option[int] {
        for (x in all) {
            if (var n = x) { return n; }
        }
        return none;
    }

    fun Sum(all: seq[option[int]]): int {
        var sum = 0;
        for (x in all) {
            if (var n = x) {
                if (n > 50) { break; }
                sum += n;
            } else {
                continue;
            }
        }
        return sum;
    }
}

test tcOnce { system { Main }; main Main; }
