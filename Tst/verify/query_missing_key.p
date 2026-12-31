//@ verify: fail
//@ check: fail

// `votes[p]` fails for the member that has not voted, whatever the result for the others is.

event ePut: (names: set[int], votes: map[int, bool]);

machine Main {
    var some: bool;

    entry {
        send this, ePut, (names = {1, 2}, votes = {1: true});
    }

    on ePut do (e) {
        some = exists (p in e.names) :: e.votes[p];
    }
}

test tc {
    system { Main };
    main Main;
}
