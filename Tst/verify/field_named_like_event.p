//@ verify: unsupported
//@ check: pass
// In Lean the field would hide the event.
event e;
event n;
machine Main {
    var n: int;
    start state S {
        entry {
            n = 1;
        }
        ignore e, n;
    }
}
test tc {
  system { Main };
  main Main;
}
