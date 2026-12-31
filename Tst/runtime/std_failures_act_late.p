//@ mode: check
//@ buffer: queue=bug(AssertionFailure), perSender=bug(AssertionFailure), bag=bug(AssertionFailure)
//@ expect-message: after its failure
//@ engines: bugfinding, pex, pex+bfs, pex+iddfs, pex+exact, pex+symmetry

// Between `eNodeFailed` and the `halt`, the node can still do something.

import std.{FailureInjector, eNodeFailed};

event eReq;
event eDone;

machine Node {
    start state S {
        on eReq do {
            announce eDone;
        }
    }
}

machine Driver {
    start state S {
        entry {
            var node = new Node();
            send node, eReq;
            new FailureInjector({node}, 1);
        }
    }
}

spec NothingAfterwards observes eNodeFailed, eDone {
    var has_failed: bool;

    start state S {
        on eNodeFailed do {
            has_failed = true;
        }
        on eDone do {
            assert !has_failed, "after its failure"; //~ BUG
        }
    }
}

test tc {
    system { Node, FailureInjector };
    main Driver;
    check NothingAfterwards;
}
