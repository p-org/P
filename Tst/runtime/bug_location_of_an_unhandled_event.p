//@ mode: check
//@ expect: bug(UnhandledEvent)
//@ engines: bugfinding, pex, pex+bfs, pex+dpor, pex+symmetry
//@ verify-replay: true

// A message that the state cannot handle is reported at the state, and a `raise` at the statement.

event eGo: int;
event eStray;

machine Unhandled {
    start state Begin {
        entry {
            send this, eStray;
            goto Waits;
        }
        ignore eStray;
    }

    // No statement fails here: the state has no handler for the event.
    state Waits { //~ BUG
        ignore eGo;
    }
}

machine RaisesUnhandled {
    entry {
        raise eStray; //~ BUG
    }
}

test tcUnhandled {
    system { Unhandled };
    main Unhandled;
}

test tcRaise {
    system { RaisesUnhandled };
    main RaisesUnhandled;
}
