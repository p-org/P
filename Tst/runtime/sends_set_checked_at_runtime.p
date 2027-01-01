//@ mode: check
//@ expect: bug(AssertionFailure)
//@ expect-message: event 'eOther' is not in the sends set of machine 'Quiet'
//@ verify-replay: true
//@ engines: bugfinding, pex, pex+bfs, pex+dpor

// `Quiet` may only send eAllowed. The other event goes through a variable.

event eAllowed;
event eOther;

machine Quiet(target: machine)
sends eAllowed;
{
    start state S {
        entry {
            var e: event;
            e = eOther;
            send target, eAllowed;
            send target, e;
        }
    }
}

machine Main {
    start state S {
        entry {
            new Quiet(this);
        }
        ignore eAllowed, eOther;
    }
}

test tcSends {
  system { Main, Quiet };
  main Main;
}
