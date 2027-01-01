//@ verify: fail
//@ check: pass
// Nothing says that the sequence has an element.
event e;
machine Main {
    var log: seq[int];
    start state S {
        entry { log.append(1); send this, e; }
        on e do { var x = log.popFront(); }
    }
}
test tc {
  system { Main };
  main Main;
}
