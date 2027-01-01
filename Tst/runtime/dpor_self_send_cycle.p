//@ mode: check
//@ buffer: queue=bug(AssertionFailure), perSender=bug(AssertionFailure), bag=bug(AssertionFailure)
//@ engines: pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ expect-machine: Late
//@ expect-message: late bug

// As dpor_goto_cycle.p, but the endless worker keeps itself busy with messages to itself.

event ePoll;

machine Poller {
    start state Polling {
        entry {
            send this, ePoll;
        }
        on ePoll goto Polling;
    }
}

machine Late {
    start state Init {
        entry {
            assert false, "late bug";
        }
    }
}

machine Main {
    start state Init {
        entry {
            new Poller();
            new Late();
        }
    }
}

test tcSelfSendCycle {
  system { Main, Poller, Late };
  main Main;
}
