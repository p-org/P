//@ mode: check
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ engines: bugfinding, pex, pex+bfs, pex+iddfs, pex+exact, pex+symmetry

// The same as in std_failures_lose_answers.p, without a failure: the injector may do nothing. In the
// second test it can halt another node, but not the one that is asked.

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

machine Client(failures: int, others: int) {
    start state S {
        entry {
            var node = new Node();
            var nodes: set[machine];
            for (i in 0 ..< others) {
                nodes.add(new Node());
            }
            if (others == 0) {
                nodes.add(node);
            }
            new FailureInjector(nodes, failures);
            send node, eReq, this;
        }
        ignore eResp;
    }
}

test tcNone {
    system { Node, FailureInjector };
    main Client(0, 0);
    check Answered;
}

test tcOther {
    system { Node, FailureInjector };
    main Client(5, 1);
    check Answered;
}
