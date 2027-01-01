//@ verify: pass
//@ check: pass
// The division runs only if its guard holds.
event e;
machine Main {
    start state S {
        entry {
            var a: int;
            var b: int;
            if (b != 0 && a / b > 1) { a = 1; }
            if (b == 0 || a % b == 0) { a = 2; }
            assert a == 2;
        }
        ignore e;
    }
}
test tc {
  system { Main };
  main Main;
}
