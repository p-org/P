//@ mode: check
//@ expect: bug(AssertionFailure)
//@ expect-message: the hint came first
//@ verify-replay: true
//@ engines: bugfinding, pex, pex+bfs, pex+iddfs, pex+exact, pex+dpor, pex+ample, pex+symmetry, pex+scalarset

// The hint of node 1 reaches node 0 before the message of Main. In a queue that is possible only if
// Main sends to node 1 first, although node 0 comes first in the set.

event eAsk;
event eHint;

machine Node [buffer = queue] {
    var id: int;
    var next: Node;
    var asked: bool;

    entry (config: (id: int, next: Node)) {
        id = config.id;
        next = config.next;
    }
    on eAsk do {
        asked = true;
        if (id == 1) {
            send next, eHint;
        }
    }
    on eHint do {
        assert asked, "the hint came first";
    }
}

machine Main {
    entry {
        var first = new Node((id = 0, next = default(Node)));
        var second = new Node((id = 1, next = first));
        assert {second, first}[0] == first;
        send all {second, first}, eAsk;
    }
}

test tcSet { system { Main, Node }; main Main; }
