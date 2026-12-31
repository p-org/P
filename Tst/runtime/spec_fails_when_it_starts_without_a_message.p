//@ mode: check
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ verify-replay: true
//@ expect: bug(AssertionFailure)
//@ expect-message: key not found in map
// The error itself does not name a machine.
event eGo;

machine Driver {
    start state Init {
        entry {
            announce eGo;
        }
    }
}

spec S observes eGo {
    var m: map[int, int];

    start state Init {
        entry {
            m[3] = read(4);
        }
        ignore eGo;
    }

    fun read(k: int): int {
        return m[k]; //~ BUG
    }
}

test tc {
    system { Driver };
    main Driver;
    check S;
}
