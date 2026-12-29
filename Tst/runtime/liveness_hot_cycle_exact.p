//@ mode: check
//@ expect: bug(LivenessViolation)
//@ engines: bugfinding, pex

event eTick;
event eComplete;

spec ProgressSpec observes eTick, eComplete {
    start hot state Waiting {
        on eTick do {}
        on eComplete goto Satisfied;
    }

    cold state Satisfied {
        ignore eTick, eComplete;
    }
}

machine Main {
    start state Spin {
        entry {
            send this, eTick;
        }

        on eTick do {
            announce eTick;
            send this, eTick;
        }
    }
}

test tcHotCycle [main=Main]: assert ProgressSpec in { Main };
