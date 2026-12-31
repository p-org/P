//@ mode: check
//@ expect: bug(NullTarget)
//@ engines: bugfinding, pex, pex+bfs, pex+dpor, pex+symmetry
//@ verify-replay: true

// The place is the `send` whose target is missing.

event eStray;

machine NoTarget {
    var other: machine;

    entry {
        send other, eStray; //~ BUG
    }
}

test tc {
    system { NoTarget };
    main NoTarget;
}
