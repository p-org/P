//@ verify: unsupported
//@ check: fail

event ePut: seq[int];

machine Main {
    entry {
        send this, ePut, [1, 2, 1];
    }

    on ePut do (log) {
        assert {{x, 1} for x in log}.size() == 3;
    }
}

test tc {
    system { Main };
    main Main;
}
