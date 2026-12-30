//@ verify: pass
//@ check: pass
// Sequence writes inside the bounds do not fail.
event e;
machine Main {
    var s: seq[int];
    start state S {
        entry {
            var i: int;
            if (i >= 0 && i < sizeof(s)) { s[i] = 1; }
        }
        on e do { s = default(seq[int]); }
    }
}
test tc [main=Main]: { Main };
