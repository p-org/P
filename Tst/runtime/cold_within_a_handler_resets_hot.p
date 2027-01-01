//@ mode: check
//@ expect: pass
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+exact, pex+symmetry
//@ schedules: 20
//@ max-steps: 200

// Each handler answers the last request and makes a new one. The spec is hot after every handler,
// yet it is cold in each of them, so this is not a liveness bug.

event eReq;
event eResp;
event eNext;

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
            send this, eNext;
        }
        on eNext do {
            announce eResp;
            announce eReq;
            send this, eNext;
        }
    }
}

test tcAnswered {
  system { Main };
  main Main;
  check Reply;
}
