//@ verify: unsupported
//@ check: pass
// PLean halts a machine without running its own handler for 'halt'.
event e;
machine Main {
    start state S {
        ignore e;
        on halt do { assert false; }
    }
}
test tc {
  system { Main };
  main Main;
}
