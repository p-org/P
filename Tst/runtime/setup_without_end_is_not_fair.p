//@ mode: check
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ schedules: 20
//@ max-steps: 1000
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact

// Main may choose to go on with the setup for ever, and Worker, which would turn the spec cold,
// waits for the setup to end. Such a run is not fair to Worker, so it shows no liveness bug
// (SEMANTICS 2.1a).

event eDone;

spec Finished observes eDone {
    start hot state Open {
        on eDone goto Closed;
    }

    cold state Closed {
        ignore eDone;
    }
}

machine Worker {
    start state S {
        entry {
            announce eDone;
        }
    }
}

machine Main {
    start state S {
        entry {
            new Worker();
            while ($) { }
        }
    }
}

test tcSetup {
  system { Main, Worker };
  main Main;
  check Finished;
}
