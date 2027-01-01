//@ verify: unsupported
//@ check: fail
// Lean compares inner sets by the order in which they were filled.
event e;
machine Main {
    start state S {
        entry {
            var a: set[int];
            var b: set[int];
            var ss: set[set[int]];
            a.add(1);
            a.add(2);
            b.add(2);
            b.add(1);
            ss.add(a);
            assert !(b in ss);
        }
        ignore e;
    }
}
test tc {
  system { Main };
  main Main;
}
