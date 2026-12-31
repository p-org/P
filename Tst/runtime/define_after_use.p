//@ mode: check
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ expect: bug(AssertionFailure)
//@ expect-message: 'top' is used before the driver of the test defines it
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
            var n = top; //~ BUG
            define top = 1;
            send new Worker(), eGo;
        }
    }
}

test tc {
    system { Driver, Worker };
    main Driver;
}
