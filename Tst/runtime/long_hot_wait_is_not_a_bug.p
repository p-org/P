//@ mode: check
//@ expect: pass
//@ engines: bugfinding
//@ schedules: 20
//@ max-steps: 10000

// The answer comes after 1500 steps. That is long, not forever: the default liveness threshold is
// half the step bound of fair schedules, as in P 3.

event eReq;
event eResp;
event eNext: int;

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
            send this, eNext, 0;
        }
        on eNext do (n: int) {
            if (n < 1500) {
                send this, eNext, n + 1;
            } else {
                announce eResp;
            }
        }
    }
}

test tcSlowAnswer {
  system { Main };
  main Main;
  check Reply;
}
