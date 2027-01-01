//@ mode: check
//@ expect: bug(LivenessViolation)
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+exact, pex+symmetry
//@ schedules: 20
//@ max-steps: 200
//@ expect-machine: Reply

// The spec goes from hot to warm and back, and is never cold again.

event eReq;
event eMid;
event eResp;
event eSpin;
event eStop;

spec Reply observes eReq, eMid, eResp {
    start cold state Idle {
        on eReq goto Waiting;
    }
    hot state Waiting {
        on eMid goto Halfway;
        on eResp goto Idle;
        ignore eReq;
    }
    state Halfway {
        ignore eMid;
        on eReq goto Waiting;
    }
}

machine Main {
    var round: int;

    start state Init {
        entry {
            announce eReq;
            send this, eSpin;
        }
        on eSpin do {
            round = 1 - round;
            if (round == 0) {
                announce eMid;
            } else {
                announce eReq;
            }
            announce eReq;
            send this, eSpin;
        }
        // Nobody sends eStop, so the answer never comes.
        on eStop do {
            announce eResp;
        }
    }
}

test tcHalfway {
  system { Main };
  main Main;
  check Reply;
}
