//@ verify: fail
//@ check: fail
// Lean's own division gives 0 here.
event e;
machine Main {
    start state S {
        entry {
            var a: int;
            a = 5 / a;
            assert a == 0;
        }
        ignore e;
    }
}
test tc {
  system { Main };
  main Main;
}
