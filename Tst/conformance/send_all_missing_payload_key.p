//@ mode: conformance
//@ expect: bug(AssertionFailure)
//@ expect-message: key not found in map
//@ engines: bugfinding, pex, pex+bfs, pex+exact, rust-emit

// Every engine computes the payload, although there is nobody to send it to.

event eCount: int;
event eGo;

machine Counter {
    var nodes: seq[machine];
    var counts: map[int, int];

    on eGo do {
        send all nodes, eCount, counts[3];
    }
}

machine Main {
    entry {
        send new Counter(), eGo;
    }
}

test tcMissing { system { Main, Counter }; main Main; }
