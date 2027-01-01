//@ verify: fail
//@ check: fail
// The loop variable keeps its last value.
event e;
machine Main {
    start state S {
        entry {
            var s: set[int];
            var x: int;
            s.add(7);
            for (x_2 in s) { x = x_2;  }
            assert x == 0;
        }
        ignore e;
    }
}
test tc {
  system { Main };
  main Main;
}
