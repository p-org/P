//@ verify: pass
//@ check: pass
// 'choose(0)' is 0.
event e;
machine Main {
    start state S {
        entry { assert choose(0) == 0 && choose(2) <= 2; }
        ignore e;
    }
}
test tc {
  system { Main };
  main Main;
}
