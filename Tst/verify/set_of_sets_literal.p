//@ verify: unsupported
//@ check: fail

// Both elements are the same set, so the size is 1. Lean would compare them by the order in which
// they were filled, and find 2.

event e;

machine Main {
    entry {
        assert {{1, 2}, {2, 1}}.size() == 2;
    }
    ignore e;
}

test tc {
    system { Main };
    main Main;
}
