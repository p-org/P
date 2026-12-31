//@ verify: fail
//@ check: pass
// The proof does not use that `top` is 3 in this test.
event eAdd: int;
const top: int;
pure weight(n: int): int;
axiom top_is_positive: top > 0;
axiom weights: forall (n: int) :: weight(n) <= top;

machine Counter {
    var last: int;

    start state Init {
        on eAdd do (n: int) {
            last = weight(n);
        }
    }
}

machine Driver {
    start state Init {
        entry {
            var c = new Counter();
            define weight(n) = if (n > 3) 3 else n;
            send c, eAdd, 3;
        }
        ignore eAdd;
    }
}

init-condition forall (c: Counter) :: c.last <= 3;
invariant small: forall (c: Counter) :: c.last <= 3; // true in the test, where `top` is 3

test tc {
    system { Driver, Counter };
    main Driver;
    define top = 3;
}
