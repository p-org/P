//@ verify: fail
//@ check: fail

// A lookup in a pure function fails in the handler that calls it.

event ePut: map[int, bool];

pure vote(votes: map[int, bool], p: int): bool = votes[p];

machine Main {
    var yes: bool;

    entry {
        send this, ePut, {1: true};
    }

    on ePut do (votes) {
        yes = vote(votes, 7);
    }
}

test tc {
    system { Main };
    main Main;
}
