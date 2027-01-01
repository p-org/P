//@ verify: unsupported
//@ check: skip
// A state is not a number in PLean.
event e;
machine Main {
    start state S { ignore e; }
}
invariant first: forall (m: Main) :: stateOf(m) == 0;
test tc {
  system { Main };
  main Main;
}
