//@ mode: check
//@ expect: expected-not-found
//@ expect-note: Another bug on the way: Liveness violation
//@ engines: bugfinding, pex, pex+ample, pex+symmetry, pex+exact

// `First` stays hot for ever, but the test expects that of `Second`, which is never hot.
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
            send this, eTick, n;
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
        on eNever goto Waiting;
        ignore eTick;
    }

    hot state Waiting {
        ignore eNever, eTick;
    }
}

test tcSecond {
    system { Clock };
    main Driver;
    check First, Second;
    expect violation Second;
}
