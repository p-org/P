//@ mode: conformance
//@ expect: bug(AssertionFailure)
//@ engines: pex, pex+dpor, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact

event eClaim: Worker;
event eGrant;
event eRelease;

machine Broker {
    var inFlight: int;

    start state Ready {
        on eClaim do (w: Worker) {
            inFlight = inFlight + 1;
            assert inFlight < 2, "concurrent claim race in Broker";
            send w, eGrant;
        }

        on eRelease do {
            inFlight = inFlight - 1;
        }
    }
}

machine Worker {
    var broker: Broker;

    start state Init {
        entry (b: Broker) {
            var unusedPick: int;
            unusedPick = choose(1);
            broker = b;
            send broker, eClaim, this;
            goto Waiting;
        }
    }

    state Waiting {
        on eGrant do {
            send broker, eRelease;
            goto Done;
        }
    }

    state Done {}
}

machine Main {
    start state Boot {
        entry {
            var b: Broker;
            b = new Broker();
            new Worker(b);
            new Worker(b);
            new Worker(b);
        }
    }
}

test tcDporScalarsetEquiv [main=Main]: { Main, Broker, Worker };
