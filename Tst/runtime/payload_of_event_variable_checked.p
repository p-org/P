//@ mode: check
//@ expect: bug(AssertionFailure)
//@ expect-message: does not match the payload type of event 'eCount'
//@ verify-replay: true
//@ engines: bugfinding, pex, pex+bfs, pex+dpor

// The event is known only when the send runs, so its payload type is checked there.

event eCount: int;

machine Main {
    start state S {
        entry {
            var e: event;
            e = eCount;
            send this, e, "three";
        }
        on eCount do (n: int) {}
    }
}

test tcPayload {
  system { Main };
  main Main;
}
