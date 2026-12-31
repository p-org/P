//@ mode: conformance
//@ expect: bug(AssertionFailure)
//@ expect-message: the option is empty
//@ engines: bugfinding, pex, pex+exact, rust-emit, observe

// `p check`, `p observe` and the compiled monitor agree on options in a spec, and all of them fail
// at the value of an empty one.

event eSet: int;
event eClear;
event eRead: int;

machine Main {
    entry {
        announce eRead, 7;
        announce eSet, 1;
        announce eRead, 1;
        announce eSet, 5;
        announce eRead, 5;
        announce eClear;
        announce eRead, 9;
        announce eSet, 4;
    }
}

spec Last observes eSet, eClear, eRead {
    var last: option[int];
    var seen: map[int, option[int]];

    on eSet do (n) {
        seen[n] = last;
        last = n;
    }
    on eClear do { last = none; }
    on eRead do (n) {
        assert last.getOr(n) == n && (last == none || last == n);
        if (n == 5) { assert seen == {1: none, 5: 1} && seen[5].value() == 1; }
        if (n > 7) { assert last.value() == n; }
    }
}

test tcMonitor { system { Main }; main Main; check Last; }
