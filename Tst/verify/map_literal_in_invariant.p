//@ verify: pass
//@ check: pass --invariants

// The map only has a value because its three keys are never equal.

event eTick;

machine Main {
    var n: int;

    entry {
        n = 1;
    }
    ignore eTick;
}

invariant small: forall (m: Main) :: 0 <= m.n && m.n <= 1;

invariant known: forall (m: Main) :: {m.n: 1, m.n + 1: 2, 5: 3}[5] == 3;

test tc {
    system { Main };
    main Main;
}
