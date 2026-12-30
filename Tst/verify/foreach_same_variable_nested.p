//@ verify: pass
//@ check: pass
// The inner loop overwrites the variable of the outer one.
event e;
machine Main {
    start state S {
        entry {
            var s: set[int];
            var x: int;
            s += (7);
            foreach (x in s) { foreach (x in s) { assert x in s; } }
        }
        ignore e;
    }
}
test tc [main=Main]: { Main };
