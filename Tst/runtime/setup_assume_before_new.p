//@ mode: check
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ schedules: 100
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact

// An `assume` before the `new` leaves the case out completely (SEMANTICS 2.1a).

machine Worker(n: int) {
    start state S {
        entry {
            assert n != 2, "two is too many";
        }
    }
}

machine Main {
    start state S {
        entry {
            var n: int;
            n = choose(3);
            assume n != 2;
            new Worker(n);
        }
    }
}

test tcSetup {
  system { Main, Worker };
  main Main;
}
