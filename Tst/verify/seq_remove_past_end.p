//@ verify: fail
//@ check: fail
// Removing the element after the last one.
event e;
machine Main {
    var s: seq[int];
    start state S {
        entry { s += (0, 1); s -= (1); }
        ignore e;
    }
}
test tc [main=Main]: { Main };
