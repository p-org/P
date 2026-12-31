//@ verify: unsupported
//@ check: pass

// The lookup in this loop condition can fail, and PLean has no place to check it in every round.

event ePut: map[int, bool];

machine Main {
    var i: int;

    entry {
        send this, ePut, {1: true, 2: false};
    }

    on ePut do (votes) {
        while (exists (k in {1, 2}) :: votes[k] && k > i) {
            i = i + 1;
        }
    }
}

test tc {
    system { Main };
    main Main;
}
