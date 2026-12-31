//@ verify: fail
//@ check: fail

// The new set has only the elements for which the condition holds.

event ePut: set[int];

machine Main {
    entry {
        send this, ePut, {1, 5};
    }

    on ePut do (s) {
        assert forall (x in s) :: x in {y for y in s if y > 3};
    }
}

test tc {
    system { Main };
    main Main;
}
