//@ mode: check
//@ expect: expected(InvariantViolation)
//@ expect-property: invariant forward: VIOLATED
//@ expect-note: The test expects a violation of invariant `forward`, and it was found.
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ verify-fmt: true
//@ verify-replay: true
//@ verify-shrink: true

// The test turns off a rule that the model needs, and shows that `forward` then fails. It also
// breaks the axiom and `never`, and does so earlier. A test that expects a violation looks at
// nothing else, so this does not matter.
event eWrite: (lease: int);

pure fenced(): bool;

machine Store {
    var newest: int;
    var backwards: bool;

    start state Ready {
        on eWrite do (w: (lease: int)) {
            if (fenced() && w.lease < newest) {
                return;
            }
            if (w.lease < newest) {
                backwards = true;
            }
            newest = w.lease;
        }
    }
}

machine Writer(store: Store, lease: int) {
    start state Init {
        entry {
            send store, eWrite, (lease = lease);
        }
    }
}

machine Driver {
    start state Init {
        entry {
            var store = new Store();
            new Writer(store, 1);
            new Writer(store, 2);
        }
    }
}

axiom fencing: fenced();

init exists (s: Store) :: s.newest == 5;

invariant never: forall (s: Store) :: s.newest == 0;

invariant forward: forall (s: Store) :: !s.backwards; //~ BUG

test tcNoFence {
    system { Store, Writer };
    main Driver;
    define fenced() = false;
    expect violation forward;
}
