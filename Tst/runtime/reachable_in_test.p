//@ mode: check
//@ expect: pass
//@ expect-property: reachable all: reached
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ verify-fmt: true

// `reachable` in a test needs no `--invariants`, and can use the parameters of the test. The other
// test has one of the same name.
event eAdd;

machine Counter {
    var count: int;

    start state Counting {
        on eAdd do {
            count += 1;
        }
    }
}

machine Driver(adds: int) {
    start state Init {
        entry {
            var counter = new Counter();
            for (i in 0 ..< adds) {
                send counter, eAdd;
            }
        }
    }
}

// Not evaluated here: no option asks for it.
invariant wrong: forall (c: Counter) :: c.count == 0;

test tcAll(n: int in [1, 2, 3]) {
    system { Counter };
    main Driver(n);
    reachable all: exists (c: Counter) :: c.count == n;
    reachable started: exists (c: Counter) :: c.count == 1 && n >= 1;
}

test tcNone {
    system { Counter };
    main Driver(0);
    reachable all: exists (c: Counter) :: c is Counting;
}
