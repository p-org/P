//@ verify: unsupported
//@ check: pass
// Both say how the field starts. If they disagreed, every proof would succeed.
event e;
machine Main {
    var count: int = 1;
    start state S { ignore e; }
}
init forall (m: Main) :: m.count == 2;
invariant first: forall (m: Main) :: m.count == 5;
test tc {
  system { Main };
  main Main;
}
