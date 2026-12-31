//@ mode: compile-pass
//@ verify-fmt: true
//@ verify-lsp: true

// `expect`, `violation` and `reachable` are ordinary names outside of a test.
event expect: (violation: int);

machine Counter {
    var reachable: int;
    start state Counting {
        on expect do (e: (violation: int)) {
            reachable += e.violation;
        }
    }
}

machine Driver(expect_: int) {
    start state Init {
        entry {
            var violation = new Counter();
            send violation, expect, (violation = expect_,);
        }
    }
}

spec Even observes expect {
    start state Watching {
        on expect do (e: (violation: int)) {
            assert e.violation / 2 * 2 == e.violation;
        }
    }
}

invariant small: forall (c: Counter) :: c.reachable < 3;

lemma Sizes {
    invariant positive: forall (c: Counter) :: c.reachable >= 0;
}

reachable done: exists (c: Counter) :: c.reachable == 1;

// The invariant of a lemma has a name of its own.
test tcInvariant {
    system { Counter };
    main Driver(-1);
    expect violation positive;
}

test tcSpec(n: int in [1, 3]) {
    // The order of the clauses does not matter.
    expect violation Even;
    system { Counter };
    check Even;
    main Driver(n);
}

test tcReachable(n: int in [1, 3]) {
    system { Counter };
    main Driver(n);
    reachable added: exists (c: Counter) :: c.reachable == n;
    check Even;
    reachable fresh: forall (c: Counter) :: c.reachable == 0;
}

// The same name in another test is another declaration.
test tcAgain {
    system { Counter };
    main Driver(2);
    check Even;
    reachable added: exists (c: Counter) :: c.reachable == 2;
}
