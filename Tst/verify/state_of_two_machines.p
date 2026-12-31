//@ verify: pass
//@ check: skip
// Two states can be compared.
event e;
machine Main {
    start state S { ignore e; }
}
invariant same: forall (a: Main, b: Main) :: stateOf(a) == stateOf(b);
test tc [main=Main]: { Main };
