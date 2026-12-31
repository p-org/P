//@ mode: check
//@ expect: bug(AssertionFailure)
//@ expect-machine: Collector
//@ expect-message: timeout sent after the ack
//@ buffer: queue=bug(AssertionFailure), perSender=bug(AssertionFailure), bag=bug(AssertionFailure)
//@ verify-replay: true
//@ engines: bugfinding, pex, pex+bfs, pex+iddfs, pex+exact, pex+dpor, pex+scalarset

// An `on null` handler starts because the queue has no message to take.
// Messages can arrive between that check and the first send.

event eAck;
event eAckSeen;
event eTimeout;

machine Collector {
    var acked: bool;

    start state S {
        on eAckSeen do {
            acked = true;
        }
        on eTimeout do {
            assert !acked, "timeout sent after the ack";
        }
    }
}

machine Waiter {
    var c: machine;

    start state Wait {
        entry (arg: machine) {
            c = arg;
        }
        on eAck goto Done;
        on null do {
            send c, eTimeout;
            goto Done;
        }
    }

    state Done {
        ignore eAck;
    }
}

machine Acker {
    start state S {
        entry (arg: (waiter: machine, c: machine)) {
            send arg.waiter, eAck;
            send arg.c, eAckSeen;
        }
    }
}

machine Main {
    start state S {
        entry {
            var c: machine;
            var w: machine;
            c = new Collector();
            w = new Waiter(c);
            new Acker((waiter = w, c = c));
        }
    }
}

test tcTimeout [main=Main]: { Main, Collector, Waiter, Acker };
