//@ mode: check
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ engines: bugfinding, pex, pex+bfs, pex+exact, pex+dpor, pex+symmetry, pex+scalarset

// A test names its machines, starts a driver with arguments, and checks specs with arguments.

event eAdd: int;
event eTotal: int;

machine Adder(limit: int) {
    var total: int;

    on eAdd do (n: int) {
        total = total + n;
        assert total <= limit;
        announce eTotal, total;
    }
}

// The totals are at most 'most', and all of 'adds' come in the end.
spec Totals(most: int, adds: int) observes eTotal {
    var seen: int;

    start hot state Waiting {
        entry {
            assert seen == 0 && adds > 0;
        }
        on eTotal do (total: int) {
            assert total <= most, format("{0} is more than {1}", total, most);
            seen = seen + 1;
            if (seen == adds) {
                goto Done;
            }
        }
    }

    cold state Done {
        ignore eTotal;
    }
}

spec Positive observes eTotal {
    on eTotal do (total: int) {
        assert total > 0;
    }
}

machine Driver(adders: int, steps: seq[int]) {
    entry {
        var i: int;
        var n: int;
        var adder: Adder;
        while (i < adders) {
            adder = new Adder(limit = 6);
            foreach (n in steps) {
                send adder, eAdd, n;
            }
            i = i + 1;
        }
    }
}

machine NoArguments {
    entry {
        send new Adder(1), eAdd, 1;
    }
}

module Adders = { Adder };

fun Steps(n: int): seq[int] {
    var steps: seq[int];
    while (sizeof(steps) < n) {
        steps += (sizeof(steps), sizeof(steps) + 1);
    }
    return steps;
}

// The driver is not in 'system'.
test tcOne {
    system Adders;
    main NoArguments;
    check Totals(1, 1), Positive;
}

test tcNoSpecs {
    main NoArguments;
    system { Adder, NoArguments };
}

test tcMany(adders: int in [1, 2], steps: int in [1, 2, 3], strict: bool in [false, true]) where adders * steps < 5 && (strict ==> steps > 1) cover 2 {
    system union Adders, { Driver };
    main Driver(steps = Steps(steps), adders = adders);
    check Totals(most = steps * (steps + 1) / 2, adds = adders * steps);
    // The same spec again, with other arguments.
    check Totals(10, 1), Positive;
}
