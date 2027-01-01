//@ mode: check
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ engines: bugfinding, pex, pex+exact, pex+symmetry
//@ schedules: 20

// `Ticker` always has a tick to take, and in a bag it could take ticks forever while `eStop` waits.
// Fairness excludes that: a message that can be taken again and again is taken. `eStop` can be
// taken only in every second state, so it is not enough that it cannot wait *continuously*.

event eTick;
event eStop;
event eStopped;

spec Stops observes eStopped {
    start hot state Running {
        on eStopped goto Done;
    }
    cold state Done {}
}

machine Ticker {
    start state Even {
        entry {
            send this, eTick;
        }
        on eTick goto Odd;
        on eStop goto Stopped;
    }
    state Odd {
        entry {
            send this, eTick;
        }
        defer eStop;
        on eTick goto Even;
    }
    state Stopped {
        entry {
            announce eStopped;
        }
        ignore eTick;
    }
}

machine Main {
    start state S {
        entry {
            var t: machine;
            t = new Ticker();
            send t, eStop;
        }
    }
}

test tc {
  system { Main, Ticker };
  main Main;
  check Stops;
}
