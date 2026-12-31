//@ mode: check
//@ expect: discarded
//@ engines: bugfinding, pex, pex+dpor, pex+bfs, pex+iddfs

// A false `assume` ends every run before the violation, so there is nothing to expect one from.
machine Counter(count: int) {
    var large: bool;

    start state Counting {
        entry {
            assume count > 5;
            large = true;
        }
    }
}

machine Driver {
    start state Init {
        entry {
            new Counter(choose(4));
        }
    }
}

invariant small: forall (c: Counter) :: !c.large;

test tcSmall {
    system { Counter };
    main Driver;
    expect violation small;
}
