//@ verify: unsupported
//@ check: pass
// Lean would choose once, before the loop.
event e;
machine Main {
    start state S {
        entry {
            var k: int;
            while (choose(1) == 1) { k = 2; }
        }
        ignore e;
    }
}
test tc {
  system { Main };
  main Main;
}
