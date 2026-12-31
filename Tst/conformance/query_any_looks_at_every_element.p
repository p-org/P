//@ mode: conformance
//@ expect: bug(AssertionFailure)
//@ expect-message: division by zero
//@ engines: bugfinding, pex, pex+exact, rust-emit

// The first element decides the result, and the second one has no value.

event eGo: seq[int];
event eA: bool;

machine Reader [buffer = queue] {
    on eGo do (s) {
        send this, eA, true;
        send this, eA, exists (x in s) :: 1 / x == 1;
        send this, eA, false;
    }
    ignore eA;
}

machine Main {
    entry {
        var reader = new Reader();
        send reader, eGo, [1, 0, 2];
    }
}

test tcFails {
    system { Main, Reader };
    main Main;
}
