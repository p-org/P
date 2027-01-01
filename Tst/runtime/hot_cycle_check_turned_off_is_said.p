//@ mode: check
//@ expect: pass
//@ engines: pex, pex+dpor, pex+ample, pex+exact
//@ liveness: false
//@ expect-note: --no-liveness

// As hot_cycle_not_checked_is_said.p, in the modes that can look for hot cycles but were told not to.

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
