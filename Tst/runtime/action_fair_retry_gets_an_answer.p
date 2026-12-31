//@ mode: check
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ engines: bugfinding, pex, pex+bfs, pex+iddfs, pex+exact, pex+symmetry, pex+scalarset

// The same model as in action_hot_at_end.p, with a retry that has to happen.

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

        fair action retry {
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
