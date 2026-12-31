//@ mode: check
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ expect: bug(AssertionFailure)
//@ expect-message: the leader was second
//@ verify-replay: true
// The two workers are equal except for the definition that names one of them.
event eGo: Counter;
event eDone: bool;
pure leader(): Worker;

machine Worker {
    start state Init {
        on eGo do (c: Counter) {
            send c, eDone, this == leader();
        }
    }
}

machine Counter {
    var count: int;

    start state Init {
        on eDone do (isLeader: bool) {
            count += 1;
            assert count == 1 || !isLeader, "the leader was second"; //~ BUG
        }
    }
}

machine Driver {
    start state Init {
        entry {
            var a = new Worker();
            var b = new Worker();
            var c = new Counter();
            var chosen = if ($) a else b;
            define leader() = chosen;
            send a, eGo, c;
            send b, eGo, c;
        }
    }
}

test tc {
    system { Driver, Worker, Counter };
    main Driver;
}
