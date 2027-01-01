//@ verify: fail
//@ check: fail
// Lean's own write past the end does nothing.
event e;
machine Main {
    start state S {
        entry {
            var s: seq[int];
            var i: int;
            i = 5;
            s[i] = 1;
        }
        ignore e;
    }
}
test tc {
  system { Main };
  main Main;
}
