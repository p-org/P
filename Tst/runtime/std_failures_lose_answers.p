//@ mode: check
//@ buffer: queue=bug(LivenessViolation), perSender=bug(LivenessViolation), bag=bug(LivenessViolation)
//@ expect-message: hot state
//@ engines: bugfinding, pex, pex+bfs, pex+iddfs, pex+exact, pex+symmetry

// A node that fails before it gets the request never answers. The node has no code for failures.

import std.{FailureInjector};

event eReq: machine;
event eResp;

machine Node {
    start state S {
        on eReq do (client: machine) {
            send client, eResp;
        }
    }
}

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

machine Client {
    start state S {
        entry {
            var node = new Node();
            new FailureInjector({node}, 1);
            send node, eReq, this;
        }
        ignore eResp;
    }
}

test tc {
    system { Node, FailureInjector };
    main Client;
    check Answered;
}
