//@ verify: fail
//@ check: skip

// As `difference_below_zero.p`, in a property.

event ePut;

machine Main {
    entry {
        send this, ePut;
    }

    ignore ePut;
}

invariant wrong: forall (m: Main) :: 3 - 5 == 0;

test tc {
    system { Main };
    main Main;
}
