//@ mode: compile-fail

event ePing;

machine Main {
    var nodes: set[machine];
    ghost var spare: machine;

    entry {
        ghost send all nodes, ePing; //~ ERROR E0010: `send all` cannot be `ghost`; write a loop with a `ghost send`
        send all nodes; //~ ERROR E0010: expected ',', found ';'
        send all; //~ ERROR E0010: expected ',', found ';'
        send all nodes ePing; //~ ERROR E0010: expected ',', found identifier
        send all nodes, ePing //~ ERROR E0011: expected ';' at the end of this line
    }
}
