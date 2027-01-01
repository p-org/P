//@ verify: fail
//@ check: fail
// 'choose(2)' can be 2.
event e;
machine Main {
    start state S {
        entry { assert choose(2) < 2; }
        ignore e;
    }
}
test tc {
  system { Main };
  main Main;
}
