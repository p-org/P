//@ mode: check
//@ buffer: queue=bug(LivenessViolation), perSender=bug(LivenessViolation), bag=bug(LivenessViolation)
//@ expect-message: hot state
//@ engines: bugfinding, pex, pex+bfs, pex+iddfs, pex+exact, pex+symmetry

// If the timer gets the cancel in time, no `eTimeOut` comes, and nobody ends the waiting.

import std.{Timer, StartTimer, CancelTimer, eStartTimer, eTimeOut};

machine Client {
    start state S {
        entry {
            var timer = new Timer(this);
            StartTimer(timer);
            CancelTimer(timer);
        }
        ignore eTimeOut;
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

test tc {
    system { std.Timer };
    main Client;
    check RunsOut;
}
