//@ verify: fail
//@ check: fail
// What Lean's own division would give.
event e;
machine Main {
    start state S {
        entry {
            var a: int;
            a = -7;
            assert a / 2 == -4;
        }
        ignore e;
    }
}
test tc {
  system { Main };
  main Main;
}
