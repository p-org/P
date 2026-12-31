//@ mode: compile-pass
//@ verify-fmt: true
//@ verify-lsp: true

event ePing;
event eCount: int;
event eNote: (from: machine, text: string);
event eOther: int;

type tNote = (from: machine, text: string);

const TEXT = "hi";

machine Node {
    on ePing do {}
    on eCount do (n) {}
    on eNote do (note) {}
    on eOther do (n) {}
}

machine Main {
    var nodes: set[Node];
    var peers: seq[machine];
    var by_name: map[string, Node];
    var groups: map[int, set[machine]];
    var first: Node;

    entry {
        var held: event = eCount;
        var note: tNote;

        send all nodes, ePing;
        send all peers, eCount, 1;
        send all nodes, eNote, (from = this, text = TEXT);
        send all nodes, eNote, note with (text = f"{sizeof(nodes)}");
        send all by_name.values(), ePing;
        send all groups[0], held, 3;
        send all {first, this}, ePing;
        send all [first, first], ePing;
        send all {}, ePing;
        send all [], ePing;
        send all Everybody(), eCount, choose(3);
        send all (nodes), ePing;
        send all if ($) nodes else {first}, ePing;
        send all if ($) {first} else {}, ePing;
        send all if ($) [] else if ($) [] else [first, this], ePing;
        send all {n for n in nodes if n != this}, ePing;
        send all if ($) {this for n in nodes} else {peer for peer in peers}, ePing;
        send all if ($) [first] else [peer for peer in peers], ePing;
        send all peers, halt;
        if ($) send all nodes, ePing; else send all peers, ePing;
        for (group in groups.values()) {
            send all group, ePing;
        }
    }

    on ePing do {}
    on eNote do (note) { // The other events of this machine can only come through `held`.
        send all nodes, eNote, note;
    }
    on eCount do (n) {
        send /* to */ all /* of */ nodes /* the */, ePing /* event */;
    }

    fun Everybody(): set[Node] {
        return nodes;
    }
}
