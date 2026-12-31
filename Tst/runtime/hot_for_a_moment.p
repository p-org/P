//@ mode: check
//@ expect: pass
//@ expect-note: Spec AtStart became hot
//@ expect-note: Spec InOneStep became hot
//@ expect-note: Spec ByEntry became hot
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact

// Three ways to be hot that are easy to miss: from the start, for less than a step, and because the
// entry code of the start state goes on to a hot state.
event eGo;

machine Main {
    start state S {
        entry {
            send this, eGo;
        }
        on eGo do {}
    }
}

spec AtStart observes eGo {
    start hot state Waits {
        on eGo goto Done;
    }

    cold state Done {
        ignore eGo;
    }
}

spec InOneStep observes eGo {
    start state Before {
        on eGo goto Waits;
    }

    hot state Waits {
        entry {
            goto Done;
        }
    }

    state Done {
        ignore eGo;
    }
}

spec ByEntry observes eGo {
    start state Before {
        entry {
            goto Waits;
        }
    }

    hot state Waits {
        on eGo goto Done;
    }

    state Done {
        ignore eGo;
    }
}

test tcMoment {
    system { Main };
    main Main;
    check AtStart, InOneStep, ByEntry;
}
