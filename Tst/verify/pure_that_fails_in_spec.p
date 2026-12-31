//@ verify: fail
//@ check: fail

event ePut: map[int, bool];

pure vote(votes: map[int, bool], p: int): bool = votes[p];

machine Main {
    entry {
        send this, ePut, {1: true};
    }
    ignore ePut;
}

spec Votes observes ePut {
    var yes: bool;

    on ePut do (votes) {
        yes = vote(votes, 7);
    }
}

test tc {
    system { Main };
    main Main;
    check Votes;
}
