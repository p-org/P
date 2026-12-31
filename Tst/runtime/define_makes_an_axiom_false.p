//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ expect: bug(AxiomViolation)
//@ expect-message: xiom 'big'
// A proof uses the axiom, so what a test defines has to satisfy it.
event eGo;
const top: int;
pure weight(n: int): int;
axiom big: weight(3) > 3; //~ BUG

machine Driver {
    start state Init {
        entry {
            define weight(n) = n * top;
        }
    }
}

test tc {
    system { Driver };
    main Driver;
    define top = 1;
}
