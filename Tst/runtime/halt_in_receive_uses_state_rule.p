//@ mode: check
//@ expect: bug(AssertionFailure)
//@ expect-machine: Worker
//@ expect-state: Down
//@ expect-message: on halt was used
//@ verify-replay: true
//@ engines: bugfinding, pex, pex+bfs, pex+dpor

// The state's own `on halt` applies to a machine that waits in `receive`.

event eNever;

machine Worker {
    start state S {
        entry {
            receive {
                case eNever {}
            }
            assert false, "handler was resumed";
        }
        on halt goto Down;
    }

    state Down {
        entry {
            assert false, "on halt was used";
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
