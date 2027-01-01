//@ verify: pass
//@ check: pass
// '==>' evaluates its right side only if the left one holds.
event e;
machine Main {
    start state S {
        entry {
            var x: int;
            assert x != 0 ==> 1 / x <= 1;
            assert x == 0 || 1 / x <= 1;
        }
        ignore e;
    }
}
test tc {
  system { Main };
  main Main;
}
