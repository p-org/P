//@ mode: check
//@ buffer: queue=bug(AssertionFailure), perSender=bug(AssertionFailure), bag=bug(AssertionFailure)
//@ expect-message: after the cancel
//@ engines: bugfinding, pex, pex+bfs, pex+iddfs, pex+exact, pex+symmetry

// An `eTimeOut` that is on its way still arrives after the cancel.

import std.{Timer, StartTimer, CancelTimer, eTimeOut};

event eReply;

machine Client {
    var timer: Timer;
    var is_cancelled: bool;

    start state S {
        entry {
            timer = new Timer(this);
            StartTimer(timer);
            new Server(this);
        }
        on eReply do {
            CancelTimer(timer);
            is_cancelled = true;
        }
        on eTimeOut do {
            assert !is_cancelled, "after the cancel"; //~ BUG
        }
    }
}

machine Server(client: machine) {
    start state S {
        entry {
            send client, eReply;
        }
    }
}

test tc {
    system { Server, std.Timer };
    main Client;
}
