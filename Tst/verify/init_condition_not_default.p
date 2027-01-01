//@ verify: fail
//@ check: skip
// An 'init-condition' replaces the default: 'limit' need not start with 0.
event e;
machine Main {
    var limit: int;
    start state S { ignore e; }
}
init forall (m: Main) :: m.limit >= 0;
invariant zero: forall (m: Main) :: m.limit == 0;
test tc {
  system { Main };
  main Main;
}
