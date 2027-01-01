//@ verify: unsupported
//@ check: pass
// PLean starts the variables of a spec with hot states with their defaults.
event e;
machine Main {
    start state S {
        entry { send this, e; }
        ignore e;
    }
}
spec Waits observes e {
    var count: int = 1;
    start hot state Waiting { on e goto Done; }
    cold state Done { ignore e; }
}
invariant exists_main: forall (m: Main) :: m is S;
test tc {
  system { Main };
  main Main;
  check Waits;
}
