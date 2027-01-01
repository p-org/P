//@ verify: fail
//@ check: fail
// The field starts with 1, not with the default of its type.
event e;
machine Main {
    var count: int = 1;
    start state S {
        entry { assert count == 0; }
        ignore e;
    }
}
invariant first: forall (m: Main) :: m is S ==> m.count == 1;
test tc {
  system { Main };
  main Main;
}
