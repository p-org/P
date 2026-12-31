//@ mode: compile-fail

event ePing: int;
event ePong;

type tNode = (id: int, node: machine);

machine Node {
    on ePing do (n) {}
}

machine Strict
receives ePing;
{
    on ePing do (n) {}
}

machine Main {
    var strict: seq[Strict];
    var nodes: set[Node];
    var ids: seq[int];
    var by_name: map[string, Node];
    var held: event;

    entry {
        var node: Node = new Node();
        var pairs: seq[tNode];
        var anything: any;
        send all node, ePing, 1; //~ ERROR E0201: `send all` needs a set or a sequence of machines, found 'Node'
        send all this, ePing, 1; //~ ERROR E0201: `send all` needs a set or a sequence of machines, found 'Main'
        send all by_name, ePing, 1; //~ ERROR E0201: `send all` needs a set or a sequence of machines, found 'map[string, Node]'
        send all ids, ePing, 1; //~ ERROR E0201: `send all` needs a set or a sequence of machines, found 'seq[int]'
        send all pairs, ePing, 1; //~ ERROR E0201: `send all` needs a set or a sequence of machines, found 'seq[(id: int, node: machine)]'
        send all 3, ePing, 1; //~ ERROR E0201: `send all` needs a set or a sequence of machines, found 'int'
        send all anything, ePing, 1; //~ ERROR E0201: `send all` needs a set or a sequence of machines, found 'any'
        send all [1, 2], ePing, 1; //~ ERROR E0201: type mismatch: expected 'machine', found 'int'
        //~ ERROR E0201: type mismatch: expected 'machine', found 'int'
        send all {node, 2}, ePing, 1; //~ ERROR E0201: type mismatch: expected 'machine', found 'int'
        send all missing, ePing, 1; //~ ERROR E0102: undefined identifier 'missing'
        send all [missing], ePing, 1; //~ ERROR E0102: undefined identifier 'missing'
        send all nodes, ePing; //~ ERROR E0202: missing payload argument: expected 'int', found none
        send all nodes, ePing, "a"; //~ ERROR E0201: type mismatch: expected 'int', found 'string'
        send all nodes, ePing, missing; //~ ERROR E0102: undefined identifier 'missing'
        send all nodes, ePong, 1; //~ ERROR E0201: type mismatch: expected 'null', found 'int'
        send all nodes, ePong;
        send all strict, ePing, 1;
        send all strict, ePong; //~ ERROR E0313: event 'ePong' is not in the receivable set of target type 'Strict'
        send all nodes, nodes; //~ ERROR E0201: type mismatch: expected 'event', found 'set[Node]'
        send all nodes, null; //~ ERROR E0201: cannot send 'null' event
        send all nodes, missing; //~ ERROR E0102: undefined identifier 'missing'
        send all null, ePing, 1; //~ ERROR E0201: `send all` needs a set or a sequence of machines, found 'null'
        held = ePing;
        send all nodes, held, 1;
    }
}

spec Watch observes ePing {
    var nodes: set[machine];
    on ePing do (n) {
        send all nodes, ePing, 1; //~ ERROR E0310: 'send' is not allowed inside a spec/scenario monitor
    }
}

machine Quiet
sends ePong;
{
    var nodes: seq[machine];

    entry {
        send all nodes, ePong;
        send all nodes, ePing, 1; //~ ERROR E0313: machine 'Quiet' sends event 'ePing' which is not in its sends list
    }
}
