//@ mode: check
//@ expect: bug(AssertionFailure)
//@ expect-message: the hint came first
//@ verify-replay: true
//@ engines: bugfinding, pex, pex+bfs, pex+iddfs, pex+exact, pex+dpor, pex+ample, pex+symmetry, pex+scalarset

// Other machines can act between two sends of a `send all`: node 0 gets its message, and its hint
// reaches node 1 before the second message of Main.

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
        if (id == 0) {
            send next, eHint;
        }
    }
    on eHint do {
        assert asked, "the hint came first";
    }
}

machine Main {
    entry {
        var second = new Node((id = 1, next = default(Node)));
        var first = new Node((id = 0, next = second));
        send all [first, second], eAsk;
    }
}

test tcInterrupted { system { Main, Node }; main Main; }
