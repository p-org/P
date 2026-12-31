//@ verify: fail
//@ check: fail

// Nothing exists in an empty set.

event ePut: set[int];

machine Main {
    entry {
        send this, ePut, default(set[int]);
    }

    on ePut do (s) {
        assert exists (x in s) :: x == x;
    }
}

test tc {
    system { Main };
    main Main;
}
