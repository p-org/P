//@ mode: check
//@ buffer: queue=bug(LivenessViolation), perSender=bug(LivenessViolation), bag=bug(LivenessViolation)
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ liveness: false
//@ expect-machine: Reply
//@ expect-message: ended in hot state

// A spec that is hot when a run ends is reported by every mode, even with --no-liveness, which only
// turns the search for hot cycles off.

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
            if ($) {
                announce eResp;
            }
        }
    }
}

test tcHotAtEnd {
  system { Main };
  main Main;
  check Reply;
}
