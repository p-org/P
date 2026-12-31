//@ mode: conformance
//@ expect: pass
//@ engines: bugfinding, pex, pex+dpor, rust-emit, observe

// A variable can be declared anywhere in a block, with a value or a type or both.
// It gets its value each time the declaration runs, and ends with its block.

enum tColor { RED = 3, GREEN = 5 }
type tPoint = (x: int, color: tColor);

event eRun: machine;
event eAgain;
event eLog: int;
event ePoint: tPoint;
event eBack: int;

machine Worker {
    // Fields start with these constants. Going back to the start state does not set them again.
    var count: int = -3;
    var limit = 10;
    var name: string = "abc";
    var color: tColor = GREEN;
    var on1 = true;
    var ratio: float = -2.5;
    var small = -2147483648;
    var point: tPoint = (x = 4, color = GREEN);
    var pair: (int, bool) = (7, true);
    var anything: any = 6;
    var plain: int;
    var plainColor: tColor;

    var calls: int;
    var log: seq[int];
    var out: machine;

    start state Ready {
        entry {
            if (count == -3) {
                assert limit == 10 && name == "abc" && color == GREEN && on1;
                assert ratio == -2.5, format("{0}", ratio);
                assert small + 2147483647 == -1;
                assert point.x == 4 && point.color == GREEN;
                assert pair.0 == 7 && pair.1;
                assert (anything as int) == 6;
                assert plain == 0 && plainColor == RED;
            }
        }
        on eRun do (back: machine) {
            out = back;
            var before = count;
            count = count + 1;
            assert before == -3 && count == -2;

            Blocks();
            var total = Loops(4);
            assert total == 4 * 5, format("{0}", total);
            assert Early(3) == 3 && Early(-3) == 0;

            // A value is computed when the declaration runs, once, and in order.
            calls = 0;
            var first = Next();
            var second: int = Next() * 10 + Next();
            assert first == 1 && second == 23 && calls == 3;

            var copy = log;
            log += (0, 1);
            assert sizeof(copy) == 0 && sizeof(log) == 1;

            var p: tPoint = (x = first, color = GREEN);
            send out, eBack, p.x;
            announce ePoint, p;
            goto Other;
        }
        on eAgain do {
            assert count == -2, "going back must not reset a field";
            announce eLog, count;
        }
        exit {
            var bye = count;
            assert bye == -2;
        }
    }

    state Other {
        entry {
            var here = count;
            goto Ready;
            here = 1 / 0;
        }
    }

    // Two blocks can use the same name, with different types.
    fun Blocks() {
        {
            var v = 1;
            v = v + 1;
            assert v == 2;
        }
        if (on1) {
            var v = "text";
            assert v == "text";
            {
                var w = v;
                assert w == "text";
            }
            var w = 5;
            assert w == 5;
        } else {
            var v = 2.5;
            assert v == 2.5;
        }
        var v: seq[int];
        assert sizeof(v) == 0;
    }

    // Without a value, a variable has the default of its type each time.
    fun Loops(n: int): int {
        var total = 0;
        var i: int = 0;
        while (true) {
            var fresh: int;
            var a, b: int;
            var names: set[string];
            var where: tPoint;
            assert fresh == 0 && a == 0 && b == 0 && sizeof(names) == 0 && where.x == 0;
            assert where.color == RED;
            i = i + 1;
            if (i > n) {
                break;
            }
            fresh = 5;
            a = 1;
            b = 2;
            names += ("x");
            where.x = 9;
            where.color = GREEN;
            if (i == 2) {
                var skipped = fresh;
                total = total + skipped;
                continue;
            }
            var j = 0;
            while (j < fresh) {
                var one = 1;
                total = total + one;
                j = j + one;
            }
        }
        return total;
    }

    fun Early(n: int): int {
        var left = n;
        while (left > 0) {
            var next = left - 1;
            if (next == 0) {
                var result = n;
                return result;
            }
            left = next;
        }
        return 0;
    }

    fun Next(): int {
        calls = calls + 1;
        return calls;
    }
}

machine Main {
    start state S {
        entry {
            var w = new Worker();
            var other: machine = w;
            send w, eRun, this;
            send other, eAgain;
        }
        ignore eBack;
    }
}

spec Watch observes eLog, ePoint {
    var seen: int = 1;
    var last: tColor = GREEN;
    start state W {
        entry {
            assert seen == 1 && last == GREEN;
        }
        on ePoint do (p: tPoint) {
            var next = seen + p.x;
            seen = next;
            last = p.color;
        }
        on eLog do (n: int) {
            assert seen == 2 && last == GREEN && n == -2;
        }
    }
}

test tcVariables [main=Main]: assert Watch in { Main, Worker };
