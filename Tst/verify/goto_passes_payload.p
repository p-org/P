//@ verify: pass
//@ check: pass
// The entry code of the target state gets the payload of the event.
event e: int;
event f: int;
machine Main {
    start state A {
        entry { send this, e, 5; }
        on e goto B with (p: int) { if (p == 5) { return; } }
        on f goto B;
    }
    state B { entry (x: int) { assert x == x; } ignore e, f; }
}
test tc {
  system { Main };
  main Main;
}
