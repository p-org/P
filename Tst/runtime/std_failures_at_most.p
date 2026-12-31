//@ mode: check
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+bfs, pex+iddfs, pex+exact

// At most two of the three nodes fail, each of them once, and no other machine.

import std.{FailureInjector, eNodeFailed};

machine Node {
    start state S {}
}

machine Driver {
    var nodes: set[machine];

    start state S {
        entry {
            for (i in 0 ..< 3) {
                nodes += (new Node());
            }
            new Node();
            new FailureInjector(nodes, 2);
        }
    }
}

spec AtMostTwo observes eNodeFailed {
    var failed: set[machine];

    start state S {
        on eNodeFailed do (node: machine) {
            assert node !in failed;
            failed += (node);
            assert failed.size() <= 2;
        }
    }
}

test tc {
    system { Node, FailureInjector };
    main Driver;
    check AtMostTwo;
    reachable one: exists (f: FailureInjector) :: f.left == 1 && f.running.size() == 2;
    reachable two: exists (f: FailureInjector) :: f.left == 0 && f.running.size() == 1;
}
