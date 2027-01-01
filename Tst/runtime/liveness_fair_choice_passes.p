//@ mode: check
//@ expect: pass
//@ engines: pex

event eLoop;
event eDone;
event eWorking;

spec FairProgress observes eWorking, eDone {
    start hot state Waiting {
        on eWorking do {}
        on eDone goto Satisfied;
    }

    cold state Satisfied {
        ignore eWorking, eDone;
    }
}

machine Main {
    start state Init {
        entry {
            send this, eLoop;
            goto Running;
        }
    }

    state Running {
        on eLoop do {
            announce eWorking;
            if ($$) {
                send this, eLoop;
            } else {
                announce eDone;
                goto Finished;
            }
        }
    }

    state Finished {}
}

test tcFairChoicePasses {
  system { Main };
  main Main;
  check FairProgress;
}
