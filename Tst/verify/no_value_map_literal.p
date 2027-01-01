//@ verify: fail
//@ check: fail --invariants

// At first both keys are 0, which a map that is written out must not have.

event eTick;

machine Main {
    var n: int;

    entry {
        send this, eTick;
    }

    on eTick do {
        n = 1;
    }
}

invariant known: forall (m: Main) :: 0 in {m.n: 1, 0: 2};

test tc {
    system { Main };
    main Main;
}
