//@ mode: check
//@ expect: bug(AssertionFailure)
//@ expect-message: nothing came yet
//@ verify-replay: true
//@ engines: bugfinding, pex, pex+bfs, pex+iddfs, pex+exact, pex+dpor, pex+ample, pex+symmetry, pex+scalarset

// A machine can be idle although a message will still come, and also although one was sent to
// it: that one may still be on its way.

event eWork;

machine Worker {
    var worked: option[bool];

    start state Working {
        on eWork do { worked = true; }
        on idle do {
            if (worked == none) { goto Impatient; }
            goto Over;
        }
    }

    state Impatient {
        on eWork do { assert false, "nothing came yet"; }
    }

    state Over { ignore eWork; }
}

machine Main {
    start state S {
        entry { send new Worker(), eWork; }
    }
}

test tcEarly { system { Main, Worker }; main Main; }
