//@ mode: check
//@ expect: expected(AssertionFailure)
//@ expect-machine: Zero
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact

// Each `Bad` machine fails as soon as it runs, and that ends the run. Its steps have nothing to do
// with those of `Counter`, so a search that tries only one order of them could always run a `Bad`
// machine first. It has to try the others too.
event eTick;
event eCount: int;

machine Bad {
    start state S {
        entry {
            assert false, "bad";
        }
    }
}

machine Counter {
    var n: int;

    start state S {
        entry {
            send this, eTick;
        }
        on eTick do {
            n += 1;
            announce eCount, n;
            if (n < 3) {
                send this, eTick;
            }
        }
    }
}

machine Driver {
    start state S {
        entry {
            new Bad();
            new Counter();
            new Bad();
        }
    }
}

spec Zero observes eCount {
    start state S {
        on eCount do (n: int) {
            assert n < 3; //~ BUG
        }
    }
}

test tcZero {
    system { Bad, Counter };
    main Driver;
    check Zero;
    expect violation Zero;
}
