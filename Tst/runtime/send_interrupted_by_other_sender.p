//@ mode: check
//@ expect: bug(AssertionFailure)
//@ expect-machine: Collector
//@ expect-message: another sender came between two sends
//@ buffer: queue=bug(AssertionFailure), perSender=bug(AssertionFailure), bag=bug(AssertionFailure)
//@ verify-replay: true
//@ verify-shrink: true
//@ engines: bugfinding, pex, pex+bfs, pex+iddfs, pex+exact, pex+dpor, pex+symmetry, pex+scalarset

// A handler can be interrupted between two sends, so Collector can take e1, e3, e2.

event e1;
event e2;
event e3;

machine Collector {
    var seen: int;

    start state S {
        on e1 do {
            seen = seen * 10 + 1;
        }
        on e3 do {
            seen = seen * 10 + 3;
        }
        on e2 do {
            assert seen != 13, "another sender came between two sends";
        }
    }
}

machine First(c: machine) {
    start state S {
        entry {
            send c, e1;
            send c, e2;
        }
    }
}

machine Second(c: machine) {
    start state S {
        entry {
            send c, e3;
        }
    }
}

machine Main {
    start state S {
        entry {
            var c: machine;
            c = new Collector();
            new First(c);
            new Second(c);
        }
    }
}

test tcInterrupted {
  system { Main, Collector, First, Second };
  main Main;
}
