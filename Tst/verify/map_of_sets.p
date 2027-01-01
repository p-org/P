//@ verify: unsupported
//@ check: fail
// Lean compares inner sets by the order in which they were filled.
event e;
machine Main {
    start state S {
        entry {
            var x: map[int, set[int]];
            var y: map[int, set[int]];
            x[0] = default(set[int]);
            y[0] = default(set[int]);
            x[0].add(1);
            x[0].add(2);
            y[0].add(2);
            y[0].add(1);
            assert x != y;
        }
        ignore e;
    }
}
test tc {
  system { Main };
  main Main;
}
