//@ mode: check
//@ expect: not-reached
//@ expect-property: reachable more: NOT REACHED
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact

// The first test gets to `more` and the second does not. A `reachable` in a test is about that
// test, so another test cannot stand in for it. Here every variant asks for one too many.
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

test tcMore(n: int in [1, 2]) {
    system { Counter };
    main Driver(n);
    reachable more: exists (c: Counter) :: c.count == n + 1;
}
