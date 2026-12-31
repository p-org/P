//@ mode: check
//@ expect: bug(AssertionFailure)
//@ expect-message: only the hint has arrived
//@ buffer: queue=bug(AssertionFailure), perSender=bug(AssertionFailure), bag=bug(AssertionFailure)
//@ verify-replay: true
//@ engines: bugfinding, pex, pex+bfs, pex+iddfs, pex+exact, pex+dpor, pex+ample, pex+symmetry, pex+scalarset

// The hint of node 1 can be all that node 0 has only if Main sends to node 1 first, although node 0
// comes first in the set. This holds for a bag too: no message is taken, but one is missing.

event eAsk;
event eHint;

machine Node {
    var id: int;
    var next: Node;

    start state Waiting {
        entry (config: (id: int, next: Node)) {
            id = config.id;
            next = config.next;
        }
        on eAsk do {
            if (id == 1) {
                send next, eHint;
            }
            goto Asked;
        }
        on eHint goto Hinted;
    }
    state Asked {
        ignore eHint;
    }
    state Hinted {
        on eAsk goto Asked;
        on null do {
            assert false, "only the hint has arrived";
        }
    }
}

machine Main {
    entry {
        var first = new Node((id = 0, next = default(Node)));
        send all {first, new Node((id = 1, next = first))}, eAsk;
    }
}

test tcIdle { system { Main, Node }; main Main; }
