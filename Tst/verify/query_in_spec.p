//@ verify: pass
//@ check: pass

// A spec that uses queries becomes ghost state like any other.

event ePut: (names: set[int], votes: map[int, bool]);

machine Main {
    entry {
        send this, ePut, (names = {1, 2}, votes = {1: true, 2: false});
        send this, ePut, (names = {3}, votes = {1: true});
    }
    ignore ePut;
}

spec Votes observes ePut {
    var yes: set[int];
    var all: bool;

    on ePut do (e) {
        yes = {p for p in e.names if p in e.votes && e.votes[p]};
        all = forall (p in e.names) :: p in yes;
        assert forall (p in yes) :: p in e.names;
        if (exists (p in e.names) :: p > 5) {
            assert !forall (p in e.names) :: p < 4;
        }
    }
}

test tc {
    system { Main };
    main Main;
    check Votes;
}
