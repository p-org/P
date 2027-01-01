//@ verify: fail
//@ check: pass --invariants

// Nothing says that every start has the key. The one in the test does.

event eAdd: int;

machine Main(m: map[int, int]) {
    var n: int;

    entry {
        send this, eAdd, 3;
    }

    on eAdd do (k) {
        n = k;
    }
}

invariant same: forall (x: Main) :: x.m[3] == x.m[3];

test tc {
    system { Main };
    main Main(m = {3: 0});
}
