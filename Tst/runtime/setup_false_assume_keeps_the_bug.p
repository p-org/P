//@ mode: check
//@ expect: bug(AssertionFailure)
//@ expect-machine: Worker
//@ expect-message: worker fails
//@ buffer: queue=bug(AssertionFailure), perSender=bug(AssertionFailure), bag=bug(AssertionFailure)
//@ verify-replay: true
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact

// No other machine runs during the setup, but a false `assume` ends it: a bug found before the
// `assume` still counts (SEMANTICS 2.1a and 2.9).

machine Worker {
    start state S {
        entry {
            assert false, "worker fails";
        }
    }
}

machine Main {
    start state S {
        entry {
            new Worker();
            assume false;
        }
    }
}

test tcSetup {
  system { Main, Worker };
  main Main;
}
