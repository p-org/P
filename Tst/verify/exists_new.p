//@ verify: fail
//@ check: pass
// Before the first round nothing has been sent.
event e;
event f: int;
machine Main {
    start state S {
        entry {
            var i: int;
            while (i < 2)
                invariant exists new (m: f) :: m.payload == 1;
            {
                send this, f, 1;
                i = i + 1;
            }
        }
        ignore e, f;
    }
}
test tc {
  system { Main };
  main Main;
}
