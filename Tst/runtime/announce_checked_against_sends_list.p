//@ mode: check
//@ expect: bug(AssertionFailure)
//@ expect-message: event 'eOther' is not in the sends set of machine 'Quiet'
//@ verify-replay: true
//@ engines: bugfinding, pex, pex+bfs, pex+dpor

// As sends_set_checked_at_runtime.p, for `announce`.

event eAllowed;
event eOther;

machine Quiet
sends eAllowed;
{
    start state S {
        entry {
            var e: event;
            e = eOther;
            announce eAllowed;
            announce e;
        }
    }
}

test tcAnnounce {
  system { Quiet };
  main Quiet;
}
