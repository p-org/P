//@ verify: fail
//@ check: pass
// The proof covers every value of a parameter, a test only those it lists.
event e;
param size: int;
machine Main {
    start state S {
        entry { assert size == 3; }
        ignore e;
    }
}
test param (size in [3]) tc [main=Main]: { Main };
