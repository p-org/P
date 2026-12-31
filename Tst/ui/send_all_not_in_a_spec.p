//@ mode: compile-fail

// A spec cannot send, and neither can a function that it calls.

event ePing: int;
event ePong;

fun Tell(nodes: set[machine]) {
    send all nodes, ePing, 1;
}

machine Main {
    entry {
        Tell({this});
        send this, ePong;
    }
    ignore ePong, ePing;
}

spec Watch observes ePong {
    on ePong do { //~ ERROR E0310: spec/scenario monitor cannot call impure or nondeterministic global function 'Tell'
    //~ ERROR E0310: function '__anon_2' in spec/scenario monitor performs illegal impure or nondeterministic operation
        Tell({});
    }
}
