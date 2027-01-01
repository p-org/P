//@ mode: check
//@ expect: bug(AssertionFailure)
//@ expect-machine: Worker
//@ expect-message: exit code ran
//@ buffer: queue=bug(AssertionFailure), perSender=bug(AssertionFailure), bag=bug(AssertionFailure)
//@ verify-replay: true
//@ engines: bugfinding, pex, pex+bfs, pex+dpor

// A `halt` that finds a machine waiting in `receive` abandons the handler. The state has no rule
// for `halt`, so its exit code runs and the machine stops.

event eNever;

machine Worker {
    start state S {
        entry {
            receive {
                case eNever {}
            }
            assert false, "handler was resumed";
        }
        exit {
            assert false, "exit code ran";
        }
    }
}

machine Main {
    start state S {
        entry {
            send new Worker(), halt;
        }
    }
}

test tcHalt {
  system { Main, Worker };
  main Main;
}
