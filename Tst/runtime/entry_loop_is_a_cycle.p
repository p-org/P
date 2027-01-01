//@ mode: check
//@ expect: bug(LivenessViolation)
//@ engines: bugfinding, pex, pex+ample, pex+symmetry, pex+exact
//@ expect-machine: Reply

// A machine that goes round through its entry code for ever runs for ever: the steps of the loop
// form a cycle, and a spec that stays hot on it is a liveness bug.

event eReq;
event eResp;

spec Reply observes eReq, eResp {
    start cold state Idle {
        on eReq goto Waiting;
        ignore eResp;
    }
    hot state Waiting {
        on eResp goto Idle;
        ignore eReq;
    }
}

machine Main {
    var answers: bool;
    start state Init {
        entry {
            announce eReq;
            goto Loop;
        }
    }
    state Loop {
        entry {
            raise eReq;
        }
        on eReq goto Middle;
    }
    state Middle {
        entry {
            if (answers) {
                announce eResp; // never happens, because nothing sets `answers`
            }
            goto Loop;
        }
    }
}

test tcHotLoop {
  system { Main };
  main Main;
  check Reply;
}
