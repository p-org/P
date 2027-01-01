//@ verify: pass
//@ check: pass
// 'return' in a 'receive' case ends the whole handler.
event e: int;
machine Main {
    start state S {
        entry {
            send this, e, 5;
            receive { case e (v: int) { return; } }
            assert false;
        }
        ignore e;
    }
}
test tc {
  system { Main };
  main Main;
}
