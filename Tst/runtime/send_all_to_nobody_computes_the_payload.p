//@ mode: check
//@ expect: bug(AssertionFailure)
//@ expect-message: key not found in map
//@ engines: bugfinding, pex, pex+bfs, pex+iddfs, pex+exact, pex+dpor, pex+ample, pex+symmetry, pex+scalarset

// There is nobody to send to, but the payload is computed, and that fails.

event eCount: int;

machine Main {
    var nodes: set[machine];
    var counts: map[string, int];

    entry {
        send all nodes, eCount, counts["a"];
    }
}

test tcNobody { system { Main }; main Main; }
