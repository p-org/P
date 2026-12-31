//@ mode: check
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ expect: pass
// A proof uses what the model assumes about `isValid`. A test runs with the function that it
// defines, so it leaves out the same runs.
event eGo: int;

pure isValid(n: int): bool;

machine Worker {
    start state Init {
        on eGo do (n: int) {
            assume isValid(n);
            assert n < 2;
        }
    }
}

machine Driver {
    start state Init {
        entry {
            send new Worker(), eGo, choose(3);
        }
    }
}

test tc {
    system { Driver, Worker };
    main Driver;
    define isValid(n) = n < 2;
}
