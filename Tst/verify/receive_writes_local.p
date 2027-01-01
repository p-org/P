//@ verify: pass
//@ check: pass
// A 'receive' case writes a local of the handler around it.
event e: int;
machine Main {
    start state S {
        entry {
            var z: int;
            z = 1;
            send this, e, 5;
            receive { case e (v: int) { z = 7; } }
            assert z == 7;
        }
        ignore e;
    }
}
test tc {
  system { Main };
  main Main;
}
