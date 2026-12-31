//@ mode: check
//@ expect: expected(LivenessViolation)
//@ expect-machine: Second
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+bfs, pex+iddfs, pex+exact
//@ verify-replay: true

// A run ends with no spec hot, with `First` hot, or with both. The report has to name the one that
// the test expects, although `First` comes first.
event eAsk: int;
event eDone;

machine Worker {
    start state Init {
        entry {
            var asked = choose(2);
            announce eAsk, asked;
            if (asked == 2) {
                announce eDone;
            }
        }
    }
}

machine Driver {
    start state Init {
        entry {
            new Worker();
        }
    }
}

spec First observes eAsk, eDone {
    start state Idle {
        on eAsk do {
            goto Waiting;
        }
    }

    hot state Waiting {
        on eDone goto Idle;
    }
}

spec Second observes eAsk, eDone {
    start state Idle {
        on eAsk do (n: int) {
            if (n == 1) {
                goto Waiting;
            }
        }
        ignore eDone;
    }

    hot state Waiting {
        on eDone goto Idle;
    }
}

test tcSecond {
    system { Worker };
    main Driver;
    check First, Second;
    expect violation Second;
}
