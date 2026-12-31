//@ mode: check
//@ buffer: queue=bug(LivenessViolation), perSender=bug(LivenessViolation), bag=bug(LivenessViolation)
//@ expect-message: hot state
//@ engines: bugfinding, pex, pex+bfs, pex+iddfs, pex+exact, pex+symmetry

// The injector never has to halt a node. A model that needs a failure to go on is wrong.

import std.{FailureInjector, eNodeFailed};

machine Node {
    start state S {}
}

machine Driver {
    start state S {
        entry {
            new FailureInjector({new Node()}, 1);
        }
    }
}

spec SomeFailure observes eNodeFailed {
    start hot state None {
        on eNodeFailed goto Some;
    }

    cold state Some {}
}

test tc {
    system { Node, FailureInjector };
    main Driver;
    check SomeFailure;
}
