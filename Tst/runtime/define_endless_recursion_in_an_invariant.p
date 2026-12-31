//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ expect: bug(InvariantViolation)
//@ expect-message: are nested too deep; does its recursion end?
event eGo;
pure f(n: int): int;
pure g(n: int): int;

machine Driver {
    var x: int;

    start state Init {
        entry {
            define f(n) = g(n);
            define g(n) = f(n + 1);
            x = 1;
        }
    }
}

invariant small: forall (d: Driver) :: d.x < 1 || f(d.x) > 0; //~ BUG

test tc {
    system { Driver };
    main Driver;
}
