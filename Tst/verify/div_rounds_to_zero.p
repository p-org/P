//@ verify: pass
//@ check: pass
// P rounds towards zero; Lean's own division does not.
event e;
machine Main {
    start state S {
        entry {
            var a: int;
            a = -7;
            assert a / 2 == -3 && a % 2 == -1;
            assert a / -2 == 3 && 7 / -2 == -3 && 7 % -2 == 1;
        }
        ignore e;
    }
}
test tc {
  system { Main };
  main Main;
}
