//@ verify: unsupported
//@ check: pass
event eTick;
machine Main {
    var n: int;
    start state S {
        entry { n = 1; }
        on eTick do { }
    }
}
invariant Same: forall (m: Main) :: 5 in {m.n: 1, m.n + 1: 2, 5: 3};
test tc {
  system { Main };
  main Main;
}
