//@ verify: unsupported
//@ check: fail --invariants

// There is no formula for when a function that calls itself works.

event ePut: int;

pure down(n: int): int = if (n <= 0) 1 / n else down(n - 1);

machine Main {
    var x: int;

    entry {
        send this, ePut, 2;
    }

    on ePut do (n) {
        x = n;
    }
}

invariant same: forall (m: Main) :: down(m.x) == down(m.x);

test tc {
    system { Main };
    main Main;
}
