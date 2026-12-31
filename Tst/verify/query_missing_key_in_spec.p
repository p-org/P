//@ verify: fail
//@ check: fail

// The same mistake in a spec.

event ePut: (names: set[int], votes: map[int, bool]);

machine Main {
    entry {
        send this, ePut, (names = {1, 2}, votes = {1: true});
    }
    ignore ePut;
}

spec Votes observes ePut {
    var yes: set[int];

    on ePut do (e) {
        yes = {p for p in e.names if e.votes[p]};
    }
}

test tc {
    system { Main };
    main Main;
    check Votes;
}
