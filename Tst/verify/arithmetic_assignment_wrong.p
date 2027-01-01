//@ verify: fail
//@ check: fail
// 'm[k] += 1' fails without the key.
event e;
machine Main {
    var seen: map[int, int];
    start state S {
        entry { seen[1] += 1; }
        ignore e;
    }
}
test tc {
  system { Main };
  main Main;
}
