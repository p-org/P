//@ mode: check
//@ expect: pass
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ engines: bugfinding, pex, pex+bfs, pex+iddfs, pex+exact, pex+dpor, pex+ample, pex+symmetry, pex+scalarset

// The sender gets a message if it is in the collection. A machine that is twice in a sequence gets
// two messages, and a machine that has halted gets none.

event eAsk: int;
event eCount: int;

spec Count observes eAsk, eCount {
    var asks: int;
    var handled: int;

    on eAsk do (n) {
        asks += 1;
        assert n == 5 && asks <= 5;
    }
    on eCount do (n) {
        handled += n;
        assert handled <= 4;
    }
}

machine Node {
    on eAsk do (n) {
        announce eCount, 1;
    }
}

machine Gone {
    entry {
        raise halt;
    }
}

machine Main {
    var asked: int;

    entry {
        var node = new Node();
        send all [this, node, this, node, new Gone()], eAsk, 5;
    }
    on eAsk do (n) {
        asked += 1;
        assert asked <= 2;
        announce eCount, 1;
    }
}

test tcSender { system { Main, Node, Gone }; main Main; check Count; }
