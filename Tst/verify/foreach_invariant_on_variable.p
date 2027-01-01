//@ verify: pass
//@ check: pass
// The loop variable keeps its last value, and the loop invariant can state it.
event e;
machine Main {
    start state S {
        entry {
            var s: set[int];
            var x: int;
            x = 7;
            s.add(7);
            for (x_2 in s)
                invariant x == 7;
            { x = x_2;  }
            assert x > 6;
        }
        ignore e;
    }
}
test tc {
  system { Main };
  main Main;
}
