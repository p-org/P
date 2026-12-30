//@ verify: fail
//@ check: fail
// The loop variable keeps its last value.
event e;
machine Main {
    start state S {
        entry {
            var s: set[int];
            var x: int;
            s += (7);
            foreach (x in s) { }
            assert x == 0;
        }
        ignore e;
    }
}
test tc [main=Main]: { Main };
