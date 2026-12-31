//@ verify: fail
//@ check: fail

// The function that is called works, but not the one that it calls.

event ePut: int;

pure share(n: int): int = 10 / n;
pure half(n: int): int = if (n > 5) 0 else share(n) / 2;

machine Main {
    var x: int;

    entry {
        send this, ePut, 0;
    }

    on ePut do (n) {
        x = half(n);
    }
}

test tc {
    system { Main };
    main Main;
}
