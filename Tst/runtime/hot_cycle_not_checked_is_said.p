//@ mode: check
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ engines: pex+scalarset, pex+bfs, pex+iddfs
//@ expect-note: not for specs that stay hot forever

// The spec stays hot forever, which these modes cannot see. Their report must say so.

event eReq;
event eResp;
event eSpin;
event eStop;

spec Reply observes eReq, eResp {
    start cold state Idle {
        on eReq goto Waiting;
    }
    hot state Waiting {
        on eResp goto Idle;
    }
}

machine Main {
    start state Init {
        entry {
            announce eReq;
            send this, eSpin;
        }
        on eSpin do {
            send this, eSpin;
        }
        // Nobody sends eStop, so the answer never comes.
        on eStop do {
            announce eResp;
        }
    }
}

test tcHotCycle {
  system { Main };
  main Main;
  check Reply;
}
