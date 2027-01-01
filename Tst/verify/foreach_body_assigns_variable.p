//@ verify: fail
//@ check: fail
// The body of a loop can change its variable, which keeps the changed value.
event e;
machine Main {
    start state S {
        entry {
            var s: set[int];
            var x: int;
            s.add(7);
            for (x_2 in s) { x = x_2; x = x + 1; }
            assert x == 0 || x == 7;
        }
        ignore e;
    }
}
test tc {
  system { Main };
  main Main;
}
