//@ mode: check
//@ expect: bug(AssertionFailure)
//@ expect-machine: Worker
//@ expect-message: nothing arrived in time
//@ buffer: queue=bug(AssertionFailure), perSender=bug(AssertionFailure), bag=bug(AssertionFailure)
//@ verify-replay: true
//@ engines: bugfinding, pex, pex+bfs, pex+exact, pex+dpor, pex+scalarset

// The run in which Worker takes eGo is dropped. Partial-order reduction still has to try the run
// in which Worker acts before eGo arrives.

event eGo;

machine Worker {
    start state S {
        on eGo do {
            assume false;
        }
        on idle do {
            assert false, "nothing arrived in time";
        }
    }
}

machine Main {
    start state S {
        entry {
            var w: machine;
            w = new Worker();
            send w, eGo;
        }
    }
}

test tcAssume {
  system { Main, Worker };
  main Main;
}
