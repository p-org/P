//@ verify: pass
//@ check: pass
// Sets are equal if they have the same elements, however they were filled.
event e;
machine Main {
    var x: set[int];
    var y: set[int];
    start state S {
        entry {
            x += (1);
            x += (2);
            y += (2);
            y += (1);
        }
        ignore e;
    }
}
Theorem T { invariant same: forall (m: Main) :: m.x == m.y; }
Proof { prove T; }
test tc [main=Main]: { Main };
