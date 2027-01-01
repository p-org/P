//@ verify: pass
//@ check: pass --invariants

// An axiom about `weight[1]` also says that the key is there.

event eAdd: int;

const weight: map[int, int];

axiom heavy: weight[1] == 5;

machine Main {
    var n: int;

    entry {
        send this, eAdd, 3;
    }

    on eAdd do (k) {
        n = k + weight[1];
    }
}

invariant known: forall (m: Main) :: weight[1] + m.n >= 5 + m.n;

test tc {
    system { Main };
    main Main;
    define weight = {1: 5};
}
