//@ mode: check
//@ expect: pass
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ engines: bugfinding, pex, pex+bfs, pex+iddfs, pex+exact, pex+dpor, pex+ample, pex+symmetry, pex+scalarset

// The targets, the event and the payload are computed once, in this order, before the first send.

event eOne: (from: machine, n: int, pick: int);
event eTwo: (from: machine, n: int, pick: int);
event eDone: (n: int, pick: int);
event eEmpty: int;

machine Node {
    on eOne do (r) {
        send r.from, eDone, (n = r.n, pick = r.pick);
    }
    on eTwo do (r) {
        send r.from, eDone, (n = r.n + 10, pick = r.pick);
    }
}

machine Main {
    var nodes: seq[machine];
    var calls: seq[string];
    var answers: seq[(n: int, pick: int)];
    var gone: map[int, machine];

    entry {
        nodes = [new Node(), new Node()];
        send all Targets(), Kind(), (from = this, n = Count(), pick = choose(1));
        // `Count` has changed `nodes`, but only after the targets were computed.
        assert calls == ["targets", "kind", "count"], f"{calls}";
        assert sizeof(nodes) == 0;

        // Nobody gets a message, but everything is computed.
        send all nodes, Kind(), (from = this, n = Count(), pick = 7);
        assert calls == ["targets", "kind", "count", "kind", "count"], f"{calls}";
        send all gone.values(), eEmpty, 1;
        send all {}, eEmpty, 1;
        send all [], eEmpty, 1;
    }
    on eDone do (r) {
        answers.append(r);
        if (sizeof(answers) == 3) {
            // One payload for all: the same count, and the same choice.
            for (answer in answers) {
                assert answer == (n = 13, pick = r.pick), f"{answers}";
            }
        }
    }
    on eEmpty do (n) {
        assert false, "nobody should get this";
    }

    fun Targets(): seq[machine] {
        calls.append("targets");
        return [nodes[0], nodes[1], nodes[0]];
    }

    fun Kind(): event {
        calls.append("kind");
        return eTwo;
    }

    fun Count(): int {
        calls.append("count");
        nodes = [];
        return sizeof(calls);
    }
}

test tcOnce { system { Main, Node }; main Main; }
