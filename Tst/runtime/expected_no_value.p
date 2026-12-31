//@ mode: check
//@ expect: expected-not-found
//@ expect-property: invariant known: HAS NO VALUE in some state
//@ expect-note: Another bug on the way: Invariant 'known' cannot be evaluated
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact

// The invariant has no value, because of the missing key. That is a mistake in the invariant, and
// does not show that the model breaks it.
machine Store {
    var stock: map[int, int];

    start state Ready {
        entry {
            stock[1] = 5;
        }
    }
}

machine Driver {
    start state Init {
        entry {
            new Store();
        }
    }
}

invariant known: forall (s: Store) :: s.stock[2] == 5;

test tcKnown {
    system { Store };
    main Driver;
    expect violation known;
}
