//@ verify: unsupported
//@ check: fail

// How often this function calls itself depends on `n`, so there is no formula for when it works.

event ePut: int;

pure down(n: int): int = if (n <= 0) 1 / n else down(n - 1);

machine Main {
    var x: int;

    entry {
        send this, ePut, 2;
    }

    on ePut do (n) {
        x = down(n);
    }
}

test tc {
    system { Main };
    main Main;
}
