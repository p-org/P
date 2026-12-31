//@ mode: check
//@ expect: bug(AssertionFailure)
//@ expect-message: node 2 was the first
//@ buffer: queue=bug(AssertionFailure), perSender=bug(AssertionFailure), bag=bug(AssertionFailure)
//@ verify-replay: true
//@ engines: bugfinding, pex, pex+bfs, pex+iddfs, pex+exact, pex+dpor, pex+ample, pex+symmetry, pex+scalarset

// Node 2 is the last one in the set, and yet it can be the first one to get its message.

event eAsk;
event eAsked: int;

machine Node {
    var id: int;
    var main_machine: machine;

    entry (config: (id: int, boss: machine)) {
        id = config.id;
        main_machine = config.boss;
    }
    on eAsk do {
        send main_machine, eAsked, id;
    }
}

spec First observes eAsk, eAsked {
    var asks: int;

    on eAsk do {
        asks += 1;
    }
    on eAsked do (id) {
        assert asks > 1 || id < 2, "node 2 was the first";
    }
}

machine Main {
    entry {
        var nodes: set[Node];
        for (i in 0 ..< 3) {
            nodes.add(new Node((id = i, boss = this)));
        }
        send all nodes, eAsk;
    }
    on eAsked do (id) {}
}

test tcSpec { system { Main, Node }; main Main; check First; }
