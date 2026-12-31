//@ mode: conformance
//@ expect: pass
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact, rust-emit

// `if (c) a else b` is an option if one of the two is: the other becomes an option that holds it.

event eGo: (x: int, m: map[int, int]);
event eOut: (at: int, o: option[int]);

fun half(n: int): option[int] {
    if (n % 2 == 0) {
        return n / 2;
    }
    return none;
}

machine Worker {
    start state Works {
        on eGo do (r) {
            var x: int = r.x;
            var all: seq[option[int]];
            send this, eOut, (at = 1, o = if (x > 3) half(x) else 7);
            send this, eOut, (at = 2, o = if (x > 3) 7 else half(x));
            send this, eOut, (at = 3, o = if (x > 9) x else if (x == 4) half(x) else 3);
            all = [if (x > 3) x else r.m.get(1), if (x < 3) x else r.m.get(1)];
            for (o in all) {
                send this, eOut, (at = 4, o = o);
            }
            // The other side of `==` is a number.
            assert (if (x > 3) half(x) else x) == 2 && (if (x > 3) x else half(x)) == x;
            assert x - 2 == (if (x > 3) half(x) else x) && (if (x > 3) half(3) else x) != x;
            assert (if (x > 3) x else half(x)).getOr(0) == 4 && (if (x < 3) x else half(3)).getOr(0) == 0;
            assert f"{if (x > 3) x else half(x)} {if (x < 3) x else half(3)}" == f"{x} {half(3)}";
        }
        ignore eOut;
    }
}

machine Main {
    start state S {
        entry {
            send new Worker(), eGo, (x = 4, m = {1: 5});
        }
    }
}

test tc {
    system { Main, Worker };
    main Main;
}
