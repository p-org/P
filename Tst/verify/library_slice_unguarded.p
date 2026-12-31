//@ verify: fail
//@ check: fail

// An empty sequence has no first element to leave out.

event ePut: seq[int];

machine Main {
    var log: seq[int];

    entry {
        send this, ePut, [];
    }
    on ePut do (s) {
        log = s.slice(1, s.size());
    }
}

test tc {
    system { Main };
    main Main;
}
