//@ mode: check
//@ expect: bug(AssertionFailure)
//@ engines: bugfinding, pex, pex+bfs, pex+dpor, pex+symmetry
//@ verify-replay: true

// A bug is reported at the statement that fails, also inside a function or a spec.

event eGo: int;
event eNumber: int;

fun Check(n: int) {
    assert n < 0, "n is too large"; //~ BUG
}

machine InFunction {
    entry {
        send this, eGo, 1;
    }
    on eGo do (n) {
        Check(n);
    }
}

machine EmptyOption {
    var best: option[int];

    entry {
        var n = 1;
        n = best.value(); //~ BUG
    }
}

machine MissingKey {
    var scores: map[string, int];

    entry {
        scores["a"] = 1;
        if (scores["b"] == 1) {} //~ BUG
    }
}

machine Division {
    entry {
        var zero = 0;
        print f"{1 / zero}"; //~ BUG
    }
}

spec Small observes eNumber {
    on eNumber do (n) {
        assert n < 3; //~ BUG
    }
}

machine Numbers {
    entry {
        send this, eNumber, 1;
        send this, eNumber, 3;
    }
    ignore eNumber;
}

test tcInFunction {
    system { InFunction };
    main InFunction;
}

test tcEmptyOption {
    system { EmptyOption };
    main EmptyOption;
}

test tcMissingKey {
    system { MissingKey };
    main MissingKey;
}

test tcDivision {
    system { Division };
    main Division;
}

test tcSpec {
    system { Numbers };
    main Numbers;
    check Small;
}
