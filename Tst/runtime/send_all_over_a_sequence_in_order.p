//@ mode: check
//@ expect: pass
//@ engines: bugfinding, pex, pex+bfs, pex+iddfs, pex+exact, pex+dpor, pex+ample, pex+symmetry, pex+scalarset

// Main sends to node 0 first, because that is the order of the sequence. So the hint of node 1
// cannot come first. (Compare `send_all_over_a_set_in_any_order.p`.)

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
        send all [first, second], eAsk;
    }
}

test tcSequence { system { Main, Node }; main Main; }
