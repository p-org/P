//@ verify: fail
//@ check: fail
// Lean's own insertion past the end does nothing.
event e;
machine Main {
    start state S {
        entry {
            var s: seq[int];
            s.insert(3, 4);
            assert s.size() == 0;
        }
        ignore e;
    }
}
test tc {
  system { Main };
  main Main;
}
