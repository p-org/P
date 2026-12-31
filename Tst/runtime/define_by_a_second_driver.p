//@ mode: check
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ expect: bug(AssertionFailure)
//@ expect-message: 'top' can be defined only by a test and by the machine that it starts with
// The second `Driver` is not the driver of the test.
event eGo;
const top: int;

machine Worker {
    start state Init {
        on eGo do {
            if ($) {
                new Driver(false);
            }
        }
    }
}

machine Driver(first: bool) {
    start state Init {
        entry {
            define top = 1; //~ BUG
            if (first) {
                send new Worker(), eGo;
            }
        }
    }
}

test tc {
    system { Driver, Worker };
    main Driver(true);
}
