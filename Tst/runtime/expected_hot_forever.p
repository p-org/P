//@ mode: check
//@ expect: expected(LivenessViolation)
//@ expect-message: Second
//@ engines: bugfinding, pex, pex+ample, pex+symmetry, pex+exact

// The machine sends itself a message for ever. `First` is hot from the first message on, and
// `Second` from the third, so `First` is the first one that is hot for too long. That must not end
// the run.
event eTick: int;
event eNever;

machine Clock {
    start state Running {
        entry {
            send this, eTick, 0;
        }
        on eTick do (n: int) {
            if (n > 5) {
                announce eNever;
            }
            send this, eTick, if (n < 3) n + 1 else n;
        }
    }
}

machine Driver {
    start state Init {
        entry {
            new Clock();
        }
    }
}

spec First observes eTick, eNever {
    start state Idle {
        on eTick goto Waiting;
        ignore eNever;
    }

    hot state Waiting {
        on eNever goto Idle;
        ignore eTick;
    }
}

spec Second observes eTick, eNever {
    start state Idle {
        on eTick do (n: int) {
            if (n == 2) {
                goto Waiting;
            }
        }
        ignore eNever;
    }

    hot state Waiting {
        on eNever goto Idle;
        ignore eTick;
    }
}

test tcSecond {
    system { Clock };
    main Driver;
    check First, Second;
    expect violation Second;
}
