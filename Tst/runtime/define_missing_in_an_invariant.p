//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ expect: bug(InvariantViolation)
//@ expect-message: Invariant 'small' cannot be evaluated: the driver of the test did not define 'top'
// One of the two runs does not define it.
event eGo;
const top: int;
const other: int;

machine Driver {
    var x: int;

    start state Init {
        entry {
            if ($) {
                define top = 1;
            }
            x = other;
        }
    }
}

invariant small: forall (d: Driver) :: d.x < top; //~ BUG

test tc {
    system { Driver };
    main Driver;
    define other = 0;
}
