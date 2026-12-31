//@ verify: fail
//@ check: fail

// The spec wants one element more than there can be.

event ePut: seq[int];

machine Main {
    entry {
        send this, ePut, [1, 2];
    }
    ignore ePut;
}

spec Heads observes ePut {
    var heads: seq[int];

    on ePut do (s) {
        heads = s.slice(0, s.size() + 1);
    }
}

test tc {
    system { Main };
    main Main;
    check Heads;
}
