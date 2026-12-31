//@ verify: fail
//@ check: fail

// Numbers in P can be negative. Nothing here names a type, so Lean could take 3 and 5 for natural
// numbers, where 3 - 5 is 0.

event ePut;

machine Main {
    entry {
        send this, ePut;
    }

    on ePut do {
        assert 3 - 5 == 0;
    }
}

test tc {
    system { Main };
    main Main;
}
