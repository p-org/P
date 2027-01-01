//@ verify: pass
//@ check: pass --invariants

// The cast only has a value for the numbers of the enum, which `known` says `n` is.

event ePaint: int;

enum Color { RED = 2, BLUE = 5 }

machine Main {
    var n: int = 2;

    entry {
        send this, ePaint, 5;
    }

    on ePaint do (c) {
        if (c == 5) {
            n = c;
        }
    }
}

invariant known: forall (m: Main) :: m.n == 2 || m.n == 5;

invariant painted: forall (m: Main) :: m.n > 2 ==> (m.n to Color) == BLUE;

test tc {
    system { Main };
    main Main;
}
