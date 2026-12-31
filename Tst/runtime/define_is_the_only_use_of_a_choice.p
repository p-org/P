//@ mode: check
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ expect: bug(AssertionFailure)
//@ expect-message: 2
// Only the definition uses what the driver chose.
event eGo;
const top: int;

machine Worker {
    start state Init {
        on eGo do {
            assert top < 2, f"{top}"; //~ BUG
        }
    }
}

machine Driver {
    start state Init {
        entry {
            var chosen = choose(2);
            define top = chosen;
            send new Worker(), eGo;
        }
    }
}

test tc {
    system { Driver, Worker };
    main Driver;
}
