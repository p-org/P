//@ verify: fail
//@ check: skip

// Most numbers are not in the map, so the assertion has no value.

event eAge: int;

spec Ages observes eAge {
    var ages: map[int, int];

    on eAge do (n) {
        if (n > 0) {
            ages[n] = n;
        }
        assert forall (k: int) :: ages[k] == ages[k];
    }
}

machine Main {
    entry {
        send this, eAge, 3;
    }
    ignore eAge;
}

invariant positive: forall (k: int) :: k in Ages.ages ==> Ages.ages[k] > 0;

test tc {
    system { Main };
    main Main;
    check Ages;
}
