//@ mode: check
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ engines: bugfinding, pex, pex+bfs, pex+iddfs, pex+exact, pex+symmetry

// Two starts and no cancel: the timer runs out once or twice, but never more often, and at least
// once after the last start.

import std.{Timer, StartTimer, eStartTimer, eTimeOut};

machine Client {
    var timer: Timer;

    start state S {
        entry {
            timer = new Timer(this);
            StartTimer(timer);
            StartTimer(timer);
        }
        on eTimeOut do (which: Timer) {
            assert which == timer;
        }
    }
}

spec NotMoreOftenThanStarted observes eStartTimer, eTimeOut {
    var started: int;

    start state S {
        on eStartTimer do {
            started += 1;
        }
        on eTimeOut do {
            started -= 1;
            assert started >= 0;
        }
    }
}

spec RunsOut observes eStartTimer, eTimeOut {
    start cold state Stopped {
        on eStartTimer goto Running;
        ignore eTimeOut;
    }

    hot state Running {
        on eTimeOut goto Stopped;
        ignore eStartTimer;
    }
}

test tcTwice {
    system { std.Timer };
    main Client;
    check NotMoreOftenThanStarted, RunsOut;
}
