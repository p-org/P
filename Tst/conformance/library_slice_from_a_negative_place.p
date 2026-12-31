//@ mode: conformance
//@ expect: bug(AssertionFailure)
//@ expect-message: slice(-1, 2) of a sequence with 3 elements
//@ engines: bugfinding, pex, pex+exact, rust-emit

// Every engine stops at the operation that fails, and has sent what comes before it.

event eGo: seq[int];
event eA: int;

machine Reader [buffer = queue] {
    on eGo do (s) {
        send this, eA, 1;
        send this, eA, s.slice(-1, 2).size();
        send this, eA, 3;
    }
    ignore eA;
}

machine Main {
    entry {
        var reader = new Reader();
        send reader, eGo, [5, 6, 7];
    }
}

test tcFails {
    system { Main, Reader };
    main Main;
}
