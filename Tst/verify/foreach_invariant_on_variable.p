//@ verify: pass
//@ check: pass
// The loop variable keeps its last value, and the loop invariant can state it.
event e;
machine Main {
    start state S {
        entry {
            var s: set[int];
            var x: int;
            x = 7;
            s += (7);
            foreach (x in s)
                invariant x == 7;
            { }
            assert x > 6;
        }
        ignore e;
    }
}
test tc [main=Main]: { Main };
