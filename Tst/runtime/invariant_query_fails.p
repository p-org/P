//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+bfs, pex+exact
//@ expect: bug(InvariantViolation)
//@ expect-message: `m.votes` has no key 3

// The invariant looks at every element, like the code of a machine. So the key that is missing is
// an error although the first element already decides the result.

event eGo;

machine Main {
    var members: set[int];
    var votes: map[int, bool];

    entry {
        send this, eGo;
    }
    on eGo do {
        members = {1, 3};
        votes = {1: true};
    }
}

invariant some_vote: forall (m: Main) :: m.members != {} ==> exists (x in m.members) :: m.votes[x];

test tc {
    system { Main };
    main Main;
}
