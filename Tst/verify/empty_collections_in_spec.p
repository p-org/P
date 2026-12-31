//@ verify: pass
//@ check: pass

// A spec that empties its collections and compares them with empty ones.

event eSet: int;

machine Main {
    entry {
        send this, eSet, 1;
    }
    ignore eSet;
}

spec Last observes eSet {
    var m: map[int, int];
    var s: set[int];
    var q: seq[int];

    on eSet do (n) {
        m[1] = 2;
        m = default(map[int, int]);
        assert m == default(map[int, int]);
        s = default(set[int]);
        assert s == default(set[int]);
        q = default(seq[int]);
        assert q == default(seq[int]);
    }
}

test tc {
    system { Main };
    main Main;
    check Last;
}
