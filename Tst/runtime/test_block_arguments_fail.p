//@ mode: check
//@ expect: bug(AssertionFailure)
//@ expect-message: the test cannot compute the arguments of 'Driver': integer division by zero
//@ engines: bugfinding, pex

machine Driver(share: int) {
    entry {}
}

test tcShare(servers: int in [0]) {
    system { Driver };
    main Driver(10 / servers);
}
