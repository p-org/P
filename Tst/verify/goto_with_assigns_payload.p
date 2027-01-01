//@ verify: fail
//@ check: fail
// The entry code gets what was sent, whatever the transition code does to its parameter.
event e: int;
machine Main {
    start state S {
        entry { send this, e, 1; }
        on e goto T with (n: int) { n = 5; }
    }
    state T {
        entry (v: int) { assert v == 5; }
        ignore e;
    }
}
test tc {
  system { Main };
  main Main;
}
