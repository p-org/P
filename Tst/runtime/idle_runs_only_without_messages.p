//@ mode: check
//@ expect: pass
//@ engines: bugfinding, pex, pex+bfs, pex+iddfs, pex+exact, pex+dpor, pex+ample, pex+symmetry, pex+scalarset

// `on idle` runs when the machine has no message that it can handle. A deferred one does not count.

event eWork: int;
event eLater;

machine Worker {
    var done: int;
    var later: bool;

    start state Working {
        entry {
            send this, eLater;
            send this, eWork, 1;
            send this, eWork, 2;
        }
        defer eLater;
        on eWork do (n) { done += n; }
        on idle do {
            assert done == 3, "idle with a message left";
            goto Waiting;
        }
    }

    state Waiting {
        entry {
            receive {
                case eLater { later = true; }
                case idle { assert false, "eLater is here"; }
            }
            receive {
                case eWork (n: int) { assert false; }
                case idle { goto Over; }
            }
        }
    }

    state Over {
        entry { assert later; }
    }
}

test tcIdle { system { Worker }; main Worker; }
