//@ verify: fail
//@ check: fail
// Lean would turn the index into 0.
event e;
machine Main {
    start state S {
        entry {
            var s: seq[int];
            s.insert(0, 4);
            s[-1] = 9;
            assert s[0] == 9;
        }
        ignore e;
    }
}
test tc {
  system { Main };
  main Main;
}
