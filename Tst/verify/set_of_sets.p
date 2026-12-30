//@ verify: unsupported
//@ check: fail
// Lean compares inner sets by the order in which they were filled.
event e;
machine Main {
    start state S {
        entry {
            var a: set[int];
            var b: set[int];
            var ss: set[set[int]];
            a += (1);
            a += (2);
            b += (2);
            b += (1);
            ss += (a);
            assert !(b in ss);
        }
        ignore e;
    }
}
test tc [main=Main]: { Main };
