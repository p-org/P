//@ mode: check
//@ expect: bug(AssertionFailure)
//@ expect-message: the test cannot compute the arguments of 'AtMost': integer division by zero
//@ engines: bugfinding, pex

event eGo: int;

machine Driver {
    entry {
        announce eGo, 1;
    }
}

spec AtLeast(least: int) observes eGo {
    on eGo do (n: int) {
        assert n >= least;
    }
}

spec AtMost(most: int) observes eGo {
    on eGo do (n: int) {
        assert n <= most;
    }
}

test tcShare(servers: int in [0]) {
    system { Driver };
    main Driver;
    check AtLeast(0), AtMost(10 / servers);
}
