//@ mode: check
//@ buffer: queue=bug(LivenessViolation), perSender=bug(LivenessViolation), bag=bug(LivenessViolation)
//@ engines: bugfinding, pex, pex+bfs, pex+iddfs, pex+exact, pex+symmetry, pex+scalarset
//@ expect-machine: Answered
//@ expect-message: a plain action never has to happen: `retry` of Client
//@ verify-replay: true

// The first request may get lost, and the client may retry. It has to be a `fair action`: a plain
// one may never happen, and then there is no answer.

event eReq;
event eResp;

spec Answered observes eReq, eResp {
    start cold state Quiet {
        on eReq goto Waiting;
        ignore eResp;
    }

    hot state Waiting {
        on eResp goto Quiet;
        ignore eReq;
    }
}

machine Server {
    var lossy: bool;

    start state S {
        on eReq do {
            if (lossy || $) {
                lossy = true;
                send client, eResp;
            } else {
                lossy = true;
            }
        }

        entry (c: machine) {
            client = c;
        }
    }

    var client: machine;
}

machine Client {
    var server: machine;

    start state Asking {
        entry {
            server = new Server(this);
            send server, eReq;
        }

        action retry {
            send server, eReq;
            goto Retried;
        }

        on eResp goto Done;
    }

    state Retried {
        on eResp goto Done;
    }

    state Done {
        ignore eResp;
    }
}

test tc [main = Client]: assert Answered in { Client, Server };
