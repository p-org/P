//@ verify: fail
//@ check: fail

// The condition of a new collection is evaluated for every element too.

event ePut: (names: set[int], votes: map[int, bool]);

machine Main {
    var yes: set[int];

    entry {
        send this, ePut, (names = {1, 2}, votes = {1: true});
    }

    on ePut do (e) {
        yes = {p for p in e.names if e.votes[p]};
    }
}

test tc {
    system { Main };
    main Main;
}
