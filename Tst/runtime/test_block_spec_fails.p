//@ mode: check
//@ expect: bug(AssertionFailure)
//@ expect-machine: AtMost
//@ expect-message: Assertion failed in AtMost(1): 7 is more than 5
//@ engines: bugfinding, pex
//@ verify-replay: true

// Two copies of one spec: the first one holds, and the second one, with another argument, does not.

event eTotal: int;

spec AtMost(most: int) observes eTotal {
    on eTotal do (total: int) {
        assert total <= most, format("{0} is more than {1}", total, most);
    }
}

machine Driver(total: int) {
    entry {
        announce eTotal, total;
    }
}

test tcTotal {
    system { Driver };
    main Driver(7);
    check AtMost(9), AtMost(5);
}
