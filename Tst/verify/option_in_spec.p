//@ verify: pass
//@ check: pass

// A spec that remembers the last value in an option.

event eSet: int;
event eClear;

machine Main {
    entry {
        send this, eSet, 1;
        send this, eClear;
        send this, eSet, 2;
    }
    ignore eSet, eClear;
}

spec Last observes eSet, eClear {
    var last: option[int];
    var count: int;

    on eSet do (n) {
        last = n;
        count += 1;
        assert last == n && last != none;
    }
    on eClear do {
        last = none;
        assert last == none;
    }
}

test tc {
    system { Main };
    main Main;
    check Last;
}
