//@ mode: check
//@ expect: bug(AssertionFailure)
//@ expect-machine: Receiver
//@ expect-message: message was taken
//@ buffer: queue=bug(AssertionFailure), perSender=bug(AssertionFailure), bag=bug(AssertionFailure)
//@ verify-replay: true
//@ engines: bugfinding, pex, pex+bfs, pex+iddfs, pex+exact, pex+dpor, pex+scalarset

// Another machine can react to the send before the false `assume` ends the run.

event eGo;

machine Receiver {
    start state S {
        on eGo do {
            assert false, "message was taken";
        }
    }
}

machine Main {
    start state S {
        entry {
            var r: machine;
            r = new Receiver();
            send r, eGo;
            assume false;
        }
    }
}

test tcAssume {
  system { Main, Receiver };
  main Main;
}
