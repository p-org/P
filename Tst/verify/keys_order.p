//@ verify: unsupported
//@ check: pass
// The first key in Lean need not be the first one in P.
event e;
machine Main {
    start state S {
        entry {
            var m: map[int, int];
            m[1] = 1;
            m[2] = 1;
            assert m.keys()[0] == 1;
        }
        ignore e;
    }
}
test tc {
  system { Main };
  main Main;
}
