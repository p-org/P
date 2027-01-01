//@ verify: unsupported
//@ check: fail
// Lean compares inner sets by the order in which they were filled.
event e;
machine Main {
    start state S {
        entry {
            var x: set[int];
            var y: set[int];
            var a: (s: set[int], n: int);
            var b: (s: set[int], n: int);
            x.add(1);
            x.add(2);
            y.add(2);
            y.add(1);
            a = (s = x, n = 0);
            b = (s = y, n = 0);
            assert a != b;
        }
        ignore e;
    }
}
test tc {
  system { Main };
  main Main;
}
