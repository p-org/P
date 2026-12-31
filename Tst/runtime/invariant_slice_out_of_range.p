//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+bfs, pex+exact
//@ expect: bug(InvariantViolation)
//@ expect-message: slice(0, 1) of a sequence with 0 elements

// An operation that fails is an error in an invariant, too, even if another value of the variable
// already decides the result.

event eGo;

machine Main {
    var log: seq[int];

    entry {
        send this, eGo;
    }
    on eGo do {
        log = [1];
    }
}

invariant first: forall (m: Main) :: exists (n: int) :: n in {0, 1} && m.log.slice(0, n) == [];

test tc {
    system { Main };
    main Main;
}
