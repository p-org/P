//@ mode: check
//@ expect: expected(AssertionFailure)
//@ expect-machine: Growing
//@ expect-message: went back
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ verify-fmt: true
//@ verify-replay: true
//@ verify-shrink: true

// `Growing` can fail only in a run in which nothing else fails before: 3 and then 1, without 2 as
// the first. The search has to go on after the other bugs, and must not take one of them for the
// expected one, not even that of another spec.
event eValue: int;

machine Sender(to_all: set[int]) {
    start state Init {
        entry {
            var got: int;
            got = choose(to_all);
            announce eValue, got;
            assert got != 0, "a machine fails";
            goto Again;
        }
    }

    state Again {
        entry {
            announce eValue, choose(to_all);
        }
    }
}

machine Driver {
    start state Init {
        entry {
            new Sender({0, 1, 2, 3});
        }
    }
}

spec NotFirst observes eValue {
    var seen: bool;

    start state Watching {
        on eValue do (v: int) {
            assert seen || v != 2, "two came first";
            seen = true;
        }
    }
}

spec Growing observes eValue {
    var last: int;

    start state Watching {
        on eValue do (v: int) {
            assert v >= last, "it went back"; //~ BUG
            last = v;
        }
    }
}

test tcBack {
    system { Sender };
    main Driver;
    check NotFirst, Growing;
    expect violation Growing;
}
