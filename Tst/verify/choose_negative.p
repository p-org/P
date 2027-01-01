//@ verify: fail
//@ check: fail
// 'choose' of a negative number fails.
event e;
machine Main {
    start state S {
        entry { var n: int; n = choose(0 - 1); }
        ignore e;
    }
}
test tc {
  system { Main };
  main Main;
}
