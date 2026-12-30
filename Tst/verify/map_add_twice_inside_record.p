//@ verify: fail
//@ check: fail
// Adding a key that a map inside a record already has.
event e;
type tRec = (m: map[int, int], n: int);
machine Main {
    start state S {
        entry {
            var r: tRec;
            r.m += (2, 6);
            r.m += (2, 7);
        }
        ignore e;
    }
}
test tc [main=Main]: { Main };
