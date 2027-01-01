//@ verify: pass
//@ check: pass
// The proof does not ask a machine to handle a 'ghost' message.
ghost event g: int;
event e;
machine Main {
    start state S {
        entry { ghost send this, g, 1; }
        ignore e;
    }
}
test tc {
  system { Main };
  main Main;
}
