//@ verify: fail
//@ check: fail

event ePut: seq[int];

machine Main {
    entry {
        send this, ePut, [3, -1];
    }

    on ePut do (log) {
        assert forall (x in log) :: x > 0;
    }
}

test tc {
    system { Main };
    main Main;
}
