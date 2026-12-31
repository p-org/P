//@ mode: check
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ expect: bug(AssertionFailure)
//@ expect-message: 'top' is used before the driver of the test defines it
// A spec starts before the driver. The compiler does not follow the `raise`.
event eGo;
event eFirst;

const top: int;

machine Driver {
    start state Init {
        entry {
            define top = 3;
            announce eGo;
        }
    }
}

spec S observes eGo {
    var limit: int;

    start state Init {
        entry {
            raise eFirst;
        }
        on eFirst do {
            limit = top; //~ BUG
        }
        ignore eGo;
    }
}

test tc {
    system { Driver };
    main Driver;
    check S;
}
