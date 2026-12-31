//@ verify: fail
//@ check: fail

// `0 ..< n` includes 0 and leaves out n.

event ePut: int;

machine Main {
    entry {
        send this, ePut, 2;
    }

    on ePut do (n) {
        assert n < 2 || forall (i in 0 ..< n) :: i > 0;
    }
}

test tc {
    system { Main };
    main Main;
}
