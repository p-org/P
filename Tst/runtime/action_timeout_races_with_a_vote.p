//@ mode: check
//@ buffer: queue=bug(AssertionFailure), perSender=bug(AssertionFailure), bag=bug(AssertionFailure)
//@ engines: bugfinding, pex, pex+bfs, pex+iddfs, pex+exact, pex+symmetry, pex+scalarset
//@ expect-machine: Coordinator
//@ expect-message: decided twice
//@ verify-replay: true

// A timeout without a timer machine: it can happen at any moment before all votes are there. The
// coordinator then aborts, and forgets that a vote may still be on its way.

event eVote;

machine Coordinator {
    var votes: int;
    var decided: bool;

    start state Waiting {
        action timeout {
            decide();
        }

        on eVote do {
            votes = votes + 1;
            if (votes == 2) {
                decide();
            }
        }
    }

    fun decide() {
        assert !decided, "decided twice";
        decided = true;
    }
}

machine Voter(coordinator: machine) {
    start state S {
        entry {
            send coordinator, eVote;
        }
    }
}

machine Main {
    start state S {
        entry {
            var c: machine;
            c = new Coordinator();
            new Voter(c);
            new Voter(c);
        }
    }
}

test tc {
  system { Main, Coordinator, Voter };
  main Main;
}
