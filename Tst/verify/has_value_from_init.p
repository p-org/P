//@ verify: pass
//@ check: pass --invariants

// So does an `init`: in every start that it allows, `m[3]` has a value.

event eAdd: int;

machine Main(m: map[int, int]) {
    var n: int;

    entry {
        send this, eAdd, 3;
    }

    on eAdd do (k) {
        n = m[3];
    }
}

init forall (x: Main) :: x.m[3] == 0;

invariant kept: forall (x: Main) :: x.m[3] == 0;

test tc {
    system { Main };
    main Main(m = {3: 0});
}
