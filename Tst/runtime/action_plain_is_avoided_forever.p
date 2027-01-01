//@ mode: check
//@ buffer: queue=bug(LivenessViolation), perSender=bug(LivenessViolation), bag=bug(LivenessViolation)
//@ engines: pex, pex+exact, pex+symmetry
//@ expect-machine: Finishes
//@ verify-replay: false
//@ verify-shrink: false

// The run never has to end, because `spin` always goes on. `finish` stays possible all the time, but
// a plain action never has to happen.

event eFinished;

spec Finishes observes eFinished {
    start hot state Running {
        on eFinished goto Done;
    }

    cold state Done {}
}

machine Main {
    var phase: bool;
    var done: bool;

    start state S {
        fair action spin {
            phase = !phase;
        }

        action finish when !done {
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
