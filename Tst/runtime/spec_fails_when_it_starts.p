//@ mode: check
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ verify-replay: true
//@ expect: bug(AssertionFailure)
//@ expect-message: Assertion failed in S(1): 4 is too much
// The start of a spec comes before the first step of a run.
event eGo;

machine Driver {
    start state Init {
        entry {
            announce eGo;
        }
    }
}

spec Fine observes eGo {
    start state Init {
        ignore eGo;
    }
}

spec S(limit: int) observes eGo {
    var n: int;

    start state Init {
        entry {
            n = 4;
            goto Next;
        }
        ignore eGo;
    }

    state Next {
        entry {
            assert n < limit, f"{n} is too much"; //~ BUG
        }
        ignore eGo;
    }
}

test tc {
    system { Driver };
    main Driver;
    check Fine, S(3);
}
