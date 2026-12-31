//@ mode: check
//@ buffer: queue=bug(LivenessViolation), perSender=bug(LivenessViolation), bag=bug(LivenessViolation)
//@ expect-message: hot state
//@ engines: bugfinding, pex, pex+bfs, pex+iddfs, pex+exact, pex+symmetry

// A timer that runs has nothing to do for a second start. So two starts can give one `eTimeOut`, and
// who waits for the second one waits forever.

import std.{Timer, StartTimer, eTimeOut};

machine Client {
    start state S {
        entry {
            var timer = new Timer(this);
            StartTimer(timer);
            StartTimer(timer);
        }
        ignore eTimeOut;
    }
}

spec TwoTimeouts observes eTimeOut {
    start hot state None {
        on eTimeOut goto One;
    }

    hot state One {
        on eTimeOut goto Two;
    }

    cold state Two {}
}

test tc {
    system { std.Timer };
    main Client;
    check TwoTimeouts;
}
