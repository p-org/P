//@ verify: unsupported
//@ check: fail

// `half` does not call itself, but it calls a function that does and that can fail.

event ePut: int;

pure down(n: int): int = if (n <= 0) 1 / n else down(n - 1);
pure half(n: int): int = down(n) / 2;

machine Main {
    var x: int;

    entry {
        send this, ePut, 2;
    }

    on ePut do (n) {
        x = half(n);
    }
}

test tc {
    system { Main };
    main Main;
}
