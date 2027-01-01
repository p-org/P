//@ mode: check
//@ expect: bug(AssertionFailure)
//@ expect-machine: Collector
//@ expect-message: timeout sent after the ack
//@ buffer: queue=bug(AssertionFailure), perSender=bug(AssertionFailure), bag=bug(AssertionFailure)
//@ verify-replay: true
//@ engines: bugfinding, pex, pex+bfs, pex+iddfs, pex+exact, pex+dpor, pex+scalarset

// A `case null` is chosen because the queue has no message to take.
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

machine Waiter(c: machine) {
    start state Wait {
        entry {
            receive {
                case eAck {}
                case idle {
                    send c, eTimeout;
                }
            }
        }
        ignore eAck;
    }
}

machine Acker(waiter: machine, c: machine) {
    start state S {
        entry {
            send waiter, eAck;
            send c, eAckSeen;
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
            new Acker(waiter = w, c = c);
        }
    }
}

test tcTimeout {
  system { Main, Collector, Waiter, Acker };
  main Main;
}
