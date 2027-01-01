//@ mode: check
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ schedules: 20
//@ max-steps: 1000

// The spec is hot only between the two announcements of one handler. Other machines can run there,
// so searches do see a hot state, and Spinner alone could run on from it for ever. But Main can
// always continue, so in a fair run the spec turns cold again and again (SEMANTICS 8.4 and 8.5).

event eOpen;
event eClose;
event eTurn;
event eSpin;

spec Closed observes eOpen, eClose {
    start cold state Shut {
        on eOpen goto Ajar;
    }

    hot state Ajar {
        on eClose goto Shut;
    }
}

machine Spinner {
    start state Spin {
        entry {
            send this, eSpin;
        }
        on eSpin goto Spin;
    }
}

machine Main {
    start state Init {
        entry {
            new Spinner();
            send this, eTurn;
        }
        on eTurn do {
            announce eOpen;
            announce eClose;
            send this, eTurn;
        }
    }
}

test tcBetween {
  system { Main, Spinner };
  main Main;
  check Closed;
}
