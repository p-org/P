//@ mode: check
//@ expect: expected-not-found
//@ expect-note: Another bug on the way: Assertion failed in Sender
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact

// There are three bugs, and none of them is the expected one: a machine fails, the spec `Small`
// fails, and `Known` stops at a missing key. The last one is a mistake in `Known`, and does not
// show that the model breaks it.
event eValue: int;

machine Sender {
    start state Init {
        entry {
            var got = choose(3);
            announce eValue, got;
            assert got != 0, "zero";
        }
    }
}

machine Driver {
    start state Init {
        entry {
            new Sender();
        }
    }
}

spec Small observes eValue {
    start state Watching {
        on eValue do (v: int) {
            assert v != 3, "three";
        }
    }
}

spec Known observes eValue {
    var names: map[int, int];

    start state Watching {
        on eValue do (v: int) {
            names[0] = 1;
            names[1] = 1;
            names[3] = 1;
            assert names[v] == 1, "never false";
        }
    }
}

test tcOther {
    system { Sender };
    main Driver;
    check Small, Known;
    expect violation Known;
}
