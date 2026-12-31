//@ mode: conformance
//@ expect: bug(AssertionFailure)
//@ expect-message: the option is empty
//@ engines: bugfinding, pex, pex+exact, rust-emit

// Every engine stops at the value of an empty option, and has sent what comes before it.

event eGo: option[int];
event eA: int;

machine Reader [buffer = queue] {
    on eGo do (x) {
        send this, eA, x.getOr(1);
        send this, eA, x.value();
        send this, eA, 3;
    }
    ignore eA;
}

machine Main {
    entry {
        var reader = new Reader();
        send reader, eGo, 2;
        send reader, eGo, none;
    }
}

test tcEmpty { system { Main, Reader }; main Main; }
