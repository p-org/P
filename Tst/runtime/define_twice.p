//@ mode: check
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ expect: bug(AssertionFailure)
//@ expect-message: 'top' is defined twice
event eGo;
pure top(n: int): int;

machine Worker {
    start state Init {
        on eGo do {
            assert top(0) == 1;
        }
    }
}

machine Driver {
    start state Init {
        entry {
            for (i in 0 ..< 2) {
                define top(n) = i + n; //~ BUG
            }
            send new Worker(), eGo;
        }
    }
}

test tc {
    system { Driver, Worker };
    main Driver;
}
