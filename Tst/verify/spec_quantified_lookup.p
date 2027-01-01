//@ verify: pass
//@ check: skip

// The checker does not evaluate a quantifier over all numbers in a spec, a proof does.

event eAge: int;

spec Ages observes eAge {
    var ages: map[int, int];

    on eAge do (n) {
        if (n > 0) {
            ages[n] = n;
        }
        assert forall (k: int) :: k in ages ==> ages[k] > 0;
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
