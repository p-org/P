//@ mode: check
//@ expect: expected(AssertionFailure)
//@ expect-machine: Positive
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact

// The spec fails before the first step of the run, and every variant of the test expects that.
event eValue: int;

machine Driver {
    start state Init {
        entry {
            announce eValue, 1;
        }
    }
}

spec Positive(least: int) observes eValue {
    start state Watching {
        entry {
            assert least > 0, "nothing is that small"; //~ BUG
        }
        on eValue do (v: int) {
            assert v >= least;
        }
    }
}

test tcStart(least: int in [-1, 0]) {
    system { Driver };
    main Driver;
    check Positive(least);
    expect violation Positive;
}
