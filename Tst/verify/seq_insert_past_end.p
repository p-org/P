//@ verify: fail
//@ check: fail
// Lean's own insertion past the end does nothing.
event e;
machine Main {
    start state S {
        entry {
            var s: seq[int];
            s += (3, 4);
            assert sizeof(s) == 0;
        }
        ignore e;
    }
}
test tc [main=Main]: { Main };
