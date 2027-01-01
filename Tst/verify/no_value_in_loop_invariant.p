//@ verify: fail
//@ check: pass

// The checker does not look at the invariant of a loop.

event eAdd: set[int];

machine Main {
    var n: int;

    entry {
        send this, eAdd, {1, 2};
    }

    on eAdd do (ks) {
        var m: map[int, int];
        for (k in ks)
            invariant same: m[7] == m[7];
        {
            n = n + 1;
        }
    }
}

test tc {
    system { Main };
    main Main;
}
