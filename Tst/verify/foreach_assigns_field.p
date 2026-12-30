//@ verify: fail
//@ check: fail
// A loop over a field of the machine changes the field.
event e;
machine Main {
    var x: int;
    start state S {
        entry {
            var s: set[int];
            s += (7);
            foreach (x in s) { }
            assert x == 0;
        }
        ignore e;
    }
}
test tc [main=Main]: { Main };
