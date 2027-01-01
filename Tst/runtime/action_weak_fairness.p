//@ mode: check
//@ buffer: queue=bug(LivenessViolation), perSender=bug(LivenessViolation), bag=bug(LivenessViolation)
//@ engines: pex, pex+exact, pex+symmetry
//@ expect-machine: Finishes
//@ verify-replay: false
//@ verify-shrink: false

// A `fair action` must happen if it stays possible. `finish` is possible only in every second
// state, so `flip` can go on forever without it. A random run is almost certain to take `finish`
// at some point, so only the exhaustive search finds this.

event eFinished;

spec Finishes observes eFinished {
    start hot state Running {
        on eFinished goto Done;
    }

    cold state Done {}
}

machine Main {
    var even: bool;
    var done: bool;

    start state S {
        fair action flip when !done {
            even = !even;
        }

        fair action finish when even && !done {
            done = true;
            announce eFinished;
        }
    }
}

test tc {
  system { Main };
  main Main;
  check Finishes;
}
