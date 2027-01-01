//@ mode: check
//@ expect: pass
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ schedules: 20
//@ max-steps: 200

// Fairness holds for a machine that waits while another one goes round through its entry code: the
// reply comes in every fair run.

event eReq;
event eResp;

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
            new Replier();
            goto Loop;
        }
    }
    state Loop {
        entry {
            goto Loop;
        }
    }
}

machine Replier {
    start state Init {
        entry {
            announce eResp;
        }
    }
}

test tcReplyComes {
  system { Main, Replier };
  main Main;
  check Reply;
}
