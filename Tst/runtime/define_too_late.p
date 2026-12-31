//@ mode: check
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ expect: bug(AssertionFailure)
//@ expect-message: 'top' is defined too late; the driver defines it before its first `send`, `announce` or `receive`
event eGo;
const top: int;

machine Worker {
    start state Init {
        on eGo do {
            assert top == 1;
        }
    }
}

machine Driver {
    start state Init {
        entry {
            send new Worker(), eGo;
            define top = 1; //~ BUG
        }
    }
}

test tc {
    system { Driver, Worker };
    main Driver;
}
