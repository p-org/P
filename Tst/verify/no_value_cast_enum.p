//@ verify: fail
//@ check: fail --invariants

// No color has the number 0.

event ePaint: int;

enum Color { RED = 2, BLUE = 5 }

machine Main {
    var n: int;

    entry {
        send this, ePaint, 5;
    }

    on ePaint do (c) {
        n = c;
    }
}

invariant painted: forall (m: Main) :: (m.n to Color) == (m.n to Color);

test tc {
    system { Main };
    main Main;
}
