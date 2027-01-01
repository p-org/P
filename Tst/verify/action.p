//@ verify: unsupported
//@ check: pass
// PLean has no step that a machine takes on its own.
event e;
machine Main {
    var n: int;
    start state S {
        action once when n == 0 {
            n = 1;
            send this, e;
        }
        on e do {
            assert n == 1;
        }
    }
}
test tc {
  system { Main };
  main Main;
}
