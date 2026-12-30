//@ verify: unsupported
//@ check: fail
// Lean compares inner sets by the order in which they were filled.
event e;
machine Main {
    start state S {
        entry {
            var x: set[int];
            var y: set[int];
            var a: (s: set[int], n: int);
            var b: (s: set[int], n: int);
            x += (1);
            x += (2);
            y += (2);
            y += (1);
            a = (s = x, n = 0);
            b = (s = y, n = 0);
            assert a != b;
        }
        ignore e;
    }
}
test tc [main=Main]: { Main };
