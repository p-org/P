//@ mode: check
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ engines: bugfinding, pex, pex+bfs, pex+iddfs, pex+exact, pex+symmetry

// The client starts its timer again after each timeout. Each time, the timer runs out some time.

import std.{Timer, StartTimer, eTimeOut};

event eDone;

machine Client {
    var timer: Timer;
    var rounds: int;

    start state S {
        entry {
            timer = new Timer(this);
            StartTimer(timer);
        }
        on eTimeOut do {
            rounds += 1;
            if (rounds < 3) {
                StartTimer(timer);
            } else {
                announce eDone;
            }
        }
    }
}

spec Finishes observes eDone {
    start hot state Running {
        on eDone goto Done;
    }

    cold state Done {
        ignore eDone;
    }
}

test tc {
    system { std.Timer };
    main Client;
    check Finishes;
}
