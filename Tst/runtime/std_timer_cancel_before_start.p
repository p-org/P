//@ mode: check
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ engines: bugfinding, pex, pex+bfs, pex+iddfs, pex+exact, pex+symmetry

// The timer handles what its client asks in this order, whatever the default buffer is. So the
// cancel is always about the first start, and the second one always has a timeout.

import std.{Timer, StartTimer, CancelTimer, eTimeOut};

event eDone;

machine Client {
    start state S {
        entry {
            var timer = new Timer(this);
            CancelTimer(timer);
            StartTimer(timer);
            CancelTimer(timer);
            StartTimer(timer);
        }
        on eTimeOut do {
            announce eDone;
        }
    }
}

spec RunsOut observes eDone {
    var count: int;

    start hot state Waiting {
        on eDone do {
            count += 1;
            goto Done;
        }
    }

    cold state Done {
        on eDone do {
            count += 1;
            assert count <= 2;
        }
    }
}

test tc {
    system { std.Timer };
    main Client;
    check RunsOut;
}
