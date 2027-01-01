//@ mode: check
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ schedules: 20
//@ max-steps: 200

// Between two rounds of a loop through entry code other machines run, but the machine that loops
// takes no message (SEMANTICS 2.5b). The loop goes through a branch, a called function, `raise`,
// an exit function and a transition function.

event ePing;
event eNext;

machine Main {
    start state Init {
        entry {
            var s: machine;
            s = new Spinner();
            send s, ePing;
        }
    }
}

machine Spinner {
    var round: int;

    start state Init {
        defer ePing;
        entry {
            goto Odd;
        }
    }

    state Odd {
        entry {
            turn();
        }
        exit {
            round = 1 - round;
        }
        on ePing do {
            assert false, "took a message in the loop";
        }
    }

    state Even {
        entry {
            raise eNext;
        }
        on eNext goto Odd with {
            assert round == 1;
        }
        on ePing do {
            assert false, "took a message in the loop";
        }
    }

    fun turn() {
        if (round == 0) {
            goto Even;
        }
        round = 0;
        goto Odd;
    }
}

test tcNoMessage {
  system { Main, Spinner };
  main Main;
}
