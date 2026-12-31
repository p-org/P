//@ mode: conformance
//@ expect: bug(AssertionFailure)
//@ expect-message: division by zero
//@ engines: bugfinding, pex, pex+exact, rust-emit

// The condition of a collection is evaluated for every element.

event eGo: seq[int];
event eA: bool;

machine Reader [buffer = queue] {
    on eGo do (s) {
        send this, eA, true;
        send this, eA, {x for x in s if 1 / x == 1}.size() == 1;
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
