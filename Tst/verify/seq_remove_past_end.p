//@ verify: fail
//@ check: fail
// Removing the element after the last one.
event e;
machine Main {
    var s: seq[int];
    start state S {
        entry { s.insert(0, 1); s.removeAt(1); }
        ignore e;
    }
}
test tc {
  system { Main };
  main Main;
}
