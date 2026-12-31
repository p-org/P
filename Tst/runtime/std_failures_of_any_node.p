//@ mode: check
//@ buffer: queue=bug(AssertionFailure), perSender=bug(AssertionFailure), bag=bug(AssertionFailure)
//@ expect-message: this one can fail
//@ engines: bugfinding, pex, pex+bfs, pex+iddfs, pex+exact

// Each node can be the first one that fails.

import std.{FailureInjector, eNodeFailed};

event eWatch: machine;

machine Node {
    start state S {}
}

machine Driver(watched: int) {
    start state S {
        entry {
            var nodes: seq[machine];
            for (i in 0 ..< 3) {
                nodes.append(new Node());
            }
            announce eWatch, nodes[watched];
            new FailureInjector({nodes[0], nodes[1], nodes[2]}, 1);
        }
    }
}

spec StaysAlive observes eWatch, eNodeFailed {
    var watched: machine;

    start state S {
        on eWatch do (node: machine) {
            watched = node;
        }
        on eNodeFailed do (node: machine) {
            assert node != watched, "this one can fail"; //~ BUG
        }
    }
}

test tcFirst {
    system { Node, FailureInjector };
    main Driver(0);
    check StaysAlive;
}

test tcSecond {
    system { Node, FailureInjector };
    main Driver(1);
    check StaysAlive;
}

test tcThird {
    system { Node, FailureInjector };
    main Driver(2);
    check StaysAlive;
}
