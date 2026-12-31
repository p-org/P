//@ mode: lint

// A `send all` over a set tries every order, unlike a loop, which has one order.
event ePing;

machine Main {
    var nodes: set[machine];
    var groups: map[int, set[machine]];

    entry {
        nodes = {this, new Node()};
        send all nodes, ePing;
        for (node in nodes) { //~ WARN: loop over unordered set in verifiable subset may be order-dependent
            send node, ePing;
        }
        for (key in groups) { //~ WARN: loop over unordered map in verifiable subset may be order-dependent
            send all groups[key], ePing;
        }
    }

    on ePing do {}
}

machine Node {
    on ePing do {}
}

invariant always: true;

test tcOrder { system { Main, Node }; main Main; }
