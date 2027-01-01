//@ verify: fail
//@ check: fail
// 'get' gives its second argument only for a missing key.
event e;
machine Main {
    var ages: map[int, int];
    start state S {
        entry {
            ages[1] = 10;
            assert ages.get(1, 5) == 5;
        }
        ignore e;
    }
}
test tc {
  system { Main };
  main Main;
}
