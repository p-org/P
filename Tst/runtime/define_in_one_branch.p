//@ mode: check
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ expect: bug(AssertionFailure)
//@ expect-message: the driver of the test did not define 'top' in this run
event eGo;
const top: int;

machine Worker {
    start state Init {
        on eGo do {
            assert top == 1; //~ BUG
        }
    }
}

machine Driver {
    start state Init {
        entry {
            if ($) {
                define top = 1;
            }
            send new Worker(), eGo;
        }
    }
}

test tc {
    system { Driver, Worker };
    main Driver;
}
