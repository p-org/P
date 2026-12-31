//@ mode: check
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ expect: bug(AssertionFailure)
//@ expect-message: 3
//@ verify-replay: true
// After the driver has made its choice, two states can differ only in what it defined.
event eGo;
pure top(n: int): int;

machine Worker {
    start state Init {
        on eGo do {
            assert top(1) != 3, f"{top(1)}"; //~ BUG
        }
    }
}

machine Driver {
    start state Init {
        entry {
            define_top(choose(2));
            send new Worker(), eGo;
        }
    }

    fun define_top(k: int) {
        define top(n) = k + n;
    }
}

test tc {
    system { Driver, Worker };
    main Driver;
}
