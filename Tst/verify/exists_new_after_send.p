//@ verify: pass
//@ check: pass
// Some message sent in the loop so far.
event e;
event f: int;
machine Main {
    start state S {
        entry {
            var i: int;
            while (i < 2)
                invariant i > 0 ==> exists new (m: f) :: m.payload == 1;
                decreasing 2 - i;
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
