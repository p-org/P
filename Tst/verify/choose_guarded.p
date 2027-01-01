//@ verify: pass
//@ check: pass
// 'choose' on the right of '&&' runs only if the left side holds.
event e;
machine Main {
    start state S {
        entry {
            var n: int;
            if (n > 0 && choose(n) == 0) { n = 1; }
            assert n == 0;
        }
        ignore e;
    }
}
test tc {
  system { Main };
  main Main;
}
