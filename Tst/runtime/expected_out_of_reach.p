//@ mode: check
//@ expect: incomplete(depth)
//@ expect-note: The test expects a violation of invariant `small`, but none was found so far.
//@ engines: pex, pex+dpor, pex+bfs, pex+iddfs
//@ max-depth: 4

// The search stops before it gets to the violation. So it neither found it, nor can it say that
// there is none.
event eAdd;

machine Counter {
    var count: int;

    start state Counting {
        entry {
            send this, eAdd;
        }
        on eAdd do {
            count += 1;
            if (count < 10) {
                send this, eAdd;
            }
        }
    }
}

machine Driver {
    start state Init {
        entry {
            new Counter();
        }
    }
}

invariant small: forall (c: Counter) :: c.count < 10;

test tcSmall {
    system { Counter };
    main Driver;
    expect violation small;
}
