//@ verify: pass
//@ check: pass
// A proof holds for everything that a test can define, if it satisfies the axioms.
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

init-condition forall (c: Counter) :: c.last <= top;
invariant small: forall (c: Counter) :: c.last <= top;

test tc {
    system { Driver, Counter };
    main Driver;
    define top = 3;
}
