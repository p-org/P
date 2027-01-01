//@ verify: fail
//@ check: fail
// A loop over a field of the machine changes the field.
event e;
machine Main {
    var x: int;
    start state S {
        entry {
            var s: set[int];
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
